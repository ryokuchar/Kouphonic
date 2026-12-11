//! Windows endpoint negotiation and a single-threaded native WASAPI stream.
//!
//! `wasapi` 0.25 supplies COM setup, endpoint/session discovery and format
//! negotiation. Its stream handle is private, so matching Windows bindings own
//! the active stream to support one combined device/control/notification wait.
use crate::playback::conversion::{AudioFormat, SampleEncoding};
use std::{
    cell::Cell,
    marker::PhantomData,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};
use wasapi::{DeviceEnumerator, Direction, SampleType, SessionState, ShareMode, WaveFormat};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, PROPERTYKEY, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Media::Audio::*,
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance},
            Threading::{CreateEventW, SetEvent, WaitForMultipleObjects},
        },
    },
    core::{PCWSTR, implement},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputMode {
    Shared,
    Exclusive,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EndpointPolicy {
    Default,
    Pinned(String),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeFormat {
    pub rate: u32,
    pub channels: u16,
    pub container_bits: u16,
    pub valid_bits: u16,
    pub channel_mask: u32,
    pub float: bool,
}
impl NativeFormat {
    pub fn audio_format(self) -> AudioFormat {
        AudioFormat {
            sample_rate: self.rate,
            channels: self.channels,
            channel_mask: self.channel_mask as u64,
            container_bits: self.container_bits,
            valid_bits: self.valid_bits,
            encoding: if self.float {
                SampleEncoding::Float
            } else {
                SampleEncoding::SignedInteger
            },
        }
    }
    pub fn from_audio(format: AudioFormat) -> Result<Self, NativeError> {
        if format.channel_mask > u32::MAX as u64 {
            return Err(NativeError::InvalidFormat);
        }
        let native = Self {
            rate: format.sample_rate,
            channels: format.channels,
            channel_mask: format.channel_mask as u32,
            container_bits: format.container_bits,
            valid_bits: format.valid_bits,
            float: format.encoding == SampleEncoding::Float,
        };
        native.wave()?;
        Ok(native)
    }
    pub(crate) fn block_align(self) -> usize {
        self.channels as usize * (self.container_bits / 8) as usize
    }
    fn wave(self) -> Result<WaveFormat, NativeError> {
        if self.rate == 0
            || self.rate > 384_000
            || self.channels == 0
            || self.channels > 8
            || !matches!(self.container_bits, 8 | 16 | 24 | 32 | 64)
            || self.valid_bits == 0
            || self.valid_bits > self.container_bits
            || (self.float
                && !(self.valid_bits == self.container_bits
                    && matches!(self.container_bits, 32 | 64)))
        {
            return Err(NativeError::InvalidFormat);
        }
        Ok(WaveFormat::new(
            self.container_bits as usize,
            self.valid_bits as usize,
            &if self.float {
                SampleType::Float
            } else {
                SampleType::Int
            },
            self.rate as usize,
            self.channels as usize,
            Some(self.channel_mask),
        ))
    }
    fn from_wave(wave: &WaveFormat) -> Result<Self, NativeError> {
        let header = wave.as_waveformatex_ref();
        // The pinned wrapper retains extensible fields after a basic-header
        // conversion. They are not on the wire and must not describe negotiation.
        let (valid_bits, channel_mask, float) = match header.wFormatTag {
            0xfffe => (
                wave.get_validbitspersample(),
                wave.get_dwchannelmask(),
                wave.get_subformat().map_err(map_wasapi)? == SampleType::Float,
            ),
            1 | 3 => (
                header.wBitsPerSample,
                Self::basic_channel_mask(header.nChannels).ok_or(NativeError::UnsupportedFormat)?,
                header.wFormatTag == 3,
            ),
            _ => return Err(NativeError::UnsupportedFormat),
        };
        let value = Self {
            rate: wave.get_samplespersec(),
            channels: wave.get_nchannels(),
            container_bits: wave.get_bitspersample(),
            valid_bits,
            channel_mask,
            float,
        };
        value.wave()?;
        if value.block_align() != wave.get_blockalign() as usize {
            return Err(NativeError::InvalidFormat);
        }
        Ok(value)
    }
    fn basic_channel_mask(channels: u16) -> Option<u32> {
        match channels {
            1 => Some(wasapi::SPEAKER_FRONT_CENTER),
            2 => Some(wasapi::SPEAKER_FRONT_LEFT | wasapi::SPEAKER_FRONT_RIGHT),
            _ => None,
        }
    }
    fn basic_retry(self) -> Result<WaveFormat, NativeError> {
        // Basic mono/stereo imply canonical speaker positions. In particular,
        // zero is direct-out/unspecified, not an alias for the canonical mask.
        if Self::basic_channel_mask(self.channels) != Some(self.channel_mask) {
            return Err(NativeError::UnsupportedFormat);
        }
        // The pinned conversion also rejects packed24 and valid24-in32 because
        // a basic header cannot retain its explicit valid/container distinction.
        let basic = self.wave()?.to_waveformatex().map_err(map_wasapi)?;
        if Self::from_wave(&basic)? != self {
            return Err(NativeError::UnsupportedFormat);
        }
        Ok(basic)
    }
}
#[derive(Clone, Debug)]
pub struct OpenRequest {
    pub mode: OutputMode,
    pub endpoint: EndpointPolicy,
    /// Exclusive uses this exact caller-selected format. No fallback is inferred.
    pub exclusive_format: Option<NativeFormat>,
}
#[derive(Clone, Debug)]
pub struct OutputInfo {
    pub requested_mode: OutputMode,
    pub actual_mode: OutputMode,
    pub endpoint_id: String,
    pub endpoint_policy: EndpointPolicy,
    pub format: AudioFormat,
    pub buffer_frames: u32,
    pub default_period_hns: i64,
    pub minimum_period_hns: i64,
    pub stream_period_hns: i64,
    pub alignment_retry: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeError {
    Windows(i32),
    UnsupportedFormat,
    InvalidFormat,
    InvalidBuffer,
    CompetingSessions(u32),
    DeviceLost,
    WaitFailed,
    /// Both native cleanup operations failed; neither HRESULT is discarded.
    StopAndReset {
        stop: i32,
        reset: i32,
    },
}
impl std::fmt::Display for NativeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WASAPI {self:?}")
    }
}
impl std::error::Error for NativeError {}
impl NativeError {
    pub fn is_device_lost(self) -> bool {
        matches!(self, Self::DeviceLost)
            || matches!(self, Self::StopAndReset { stop, .. } if stop == AUDCLNT_E_DEVICE_INVALIDATED.0)
    }
}
fn map_windows(error: windows::core::Error) -> NativeError {
    if error.code() == AUDCLNT_E_DEVICE_INVALIDATED {
        NativeError::DeviceLost
    } else if error.code() == AUDCLNT_E_UNSUPPORTED_FORMAT {
        NativeError::UnsupportedFormat
    } else {
        NativeError::Windows(error.code().0)
    }
}
fn map_wasapi(error: wasapi::WasapiError) -> NativeError {
    match error {
        wasapi::WasapiError::Windows(error) => map_windows(error),
        wasapi::WasapiError::UnsupportedFormat | wasapi::WasapiError::UnsupportedSubformat(_) => {
            NativeError::UnsupportedFormat
        }
        _ => NativeError::InvalidFormat,
    }
}

// Always attempt Reset after halt, including after a failed Stop. A caller
// need not have separately recorded halt; single errors keep their old mapping.
fn close_native_operations<T>(
    stream: &mut T,
    halt: impl FnOnce(&mut T) -> windows::core::Result<()>,
    reset: impl FnOnce(&mut T) -> windows::core::Result<()>,
) -> Result<(), NativeError> {
    let stop = halt(stream);
    let reset = reset(stream);
    match (stop, reset) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(stop), Err(reset)) => Err(NativeError::StopAndReset {
            stop: stop.code().0,
            reset: reset.code().0,
        }),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(map_windows(error)),
    }
}
struct Event(HANDLE);
// An event is kernel state; only signal and wait are exposed. Arc keeps
// CloseHandle after every waiter/callback/signal clone has retired.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}
impl Event {
    fn new() -> Result<Self, NativeError> {
        // SAFETY: unnamed auto-reset event, no borrowed security descriptor.
        unsafe {
            CreateEventW(None, false, false, PCWSTR::null())
                .map(Self)
                .map_err(map_windows)
        }
    }
    fn signal(&self) {
        // SAFETY: Arc-owned handle remains live for this call.
        let _ = unsafe { SetEvent(self.0) };
    }
}
impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
#[derive(Clone)]
pub(crate) struct ControlWake(Arc<Event>);
impl ControlWake {
    pub(crate) fn new() -> Result<Self, NativeError> {
        Ok(Self(Arc::new(Event::new()?)))
    }
    pub(crate) fn signal(&self) {
        self.0.signal();
    }
    pub(crate) fn wait(&self, timeout_ms: u32) -> Result<bool, NativeError> {
        let value = unsafe { WaitForMultipleObjects(&[self.0.0], false, timeout_ms) };
        if value == WAIT_OBJECT_0 {
            Ok(true)
        } else if value == WAIT_TIMEOUT {
            Ok(false)
        } else {
            Err(NativeError::WaitFailed)
        }
    }
    pub(crate) fn wait_indefinitely(&self) -> Result<(), NativeError> {
        // INFINITE has no timeout outcome; retain pre-wait auto-reset signals.
        match self.wait(u32::MAX)? {
            true => Ok(()),
            false => Err(NativeError::WaitFailed),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WaitOutcome {
    Control,
    Notification,
    Audio,
    Timeout,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct NativeEventFlags {
    pub lost: bool,
    pub default_changed: bool,
}
const LOST: u32 = 1;
const DEFAULT_CHANGED: u32 = 2;
struct Notifications {
    event: Event,
    flags: AtomicU32,
    selected: Box<[u16]>,
    follows_default: bool,
}
impl Notifications {
    fn publish(&self, flag: u32) {
        self.flags.fetch_or(flag, Ordering::Release);
        self.event.signal();
    }
    fn matches(&self, value: &PCWSTR) -> bool {
        if value.is_null() {
            return false;
        }
        // SAFETY: Windows callback gives a NUL-terminated ID for the duration
        // of this call. Compare at most the already bounded selected ID length.
        self.selected
            .iter()
            .enumerate()
            .all(|(i, c)| unsafe { *value.0.add(i) == *c })
    }
}
#[implement(IMMNotificationClient)]
struct NotificationClient {
    state: Arc<Notifications>,
}
#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for NotificationClient_Impl {
    fn OnDeviceStateChanged(&self, id: &PCWSTR, state: DEVICE_STATE) -> windows::core::Result<()> {
        if state != DEVICE_STATE_ACTIVE && self.state.matches(id) {
            self.state.publish(LOST);
        }
        Ok(())
    }
    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, id: &PCWSTR) -> windows::core::Result<()> {
        if self.state.matches(id) {
            self.state.publish(LOST);
        }
        Ok(())
    }
    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _id: &PCWSTR,
    ) -> windows::core::Result<()> {
        if self.state.follows_default && flow == eRender && role == eConsole {
            self.state.publish(DEFAULT_CHANGED);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, id: &PCWSTR, _key: &PROPERTYKEY) -> windows::core::Result<()> {
        // Format changes may invalidate an active client; the actual native API
        // error is authoritative. No unbounded data enters the callback queue.
        if self.state.matches(id) {
            self.state.event.signal();
        }
        Ok(())
    }
}
struct Registration {
    enumerator: IMMDeviceEnumerator,
    callback: IMMNotificationClient,
}
impl Drop for Registration {
    fn drop(&mut self) {
        let _ = unsafe {
            self.enumerator
                .UnregisterEndpointNotificationCallback(&self.callback)
        };
    }
}
struct Com(PhantomData<Rc<()>>);
impl Com {
    fn new() -> Result<Self, NativeError> {
        wasapi::initialize_mta().ok().map_err(map_windows)?;
        Ok(Self(PhantomData))
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        wasapi::deinitialize();
    }
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct NativeClock {
    pub position: u64,
    pub frequency: u64,
    pub qpc_100ns: u64,
}
/// Must be created, serviced, stopped and destroyed on the output owner thread.
/// Field order releases callbacks/services/client/events before COM uninitialize.
pub(crate) struct NativeOutput {
    registration: Registration,
    clock: IAudioClock,
    render: IAudioRenderClient,
    client: IAudioClient,
    audio_event: Event,
    notifications: Arc<Notifications>,
    control: ControlWake,
    info: OutputInfo,
    frequency: u64,
    frame_bytes: usize,
    exclusive_ready: Cell<bool>,
    running: bool,
    _com: Com,
}
impl NativeOutput {
    pub(crate) fn open(request: &OpenRequest, control: ControlWake) -> Result<Self, NativeError> {
        let com = Com::new()?;
        let wasapi_enumerator = DeviceEnumerator::new().map_err(map_wasapi)?;
        let endpoint = match &request.endpoint {
            EndpointPolicy::Default => wasapi_enumerator.get_default_device(&Direction::Render),
            EndpointPolicy::Pinned(id) => wasapi_enumerator.get_device(id),
        }
        .map_err(map_wasapi)?;
        let endpoint_id = endpoint.get_id().map_err(map_wasapi)?;
        if endpoint_id.encode_utf16().count() > 4096 {
            return Err(NativeError::InvalidFormat);
        }
        let negotiation = endpoint.get_iaudioclient().map_err(map_wasapi)?;
        let (default_period_hns, minimum_period_hns) =
            negotiation.get_device_period().map_err(map_wasapi)?;
        let wave = match request.mode {
            OutputMode::Shared => negotiation.get_mixformat().map_err(map_wasapi)?,
            OutputMode::Exclusive => {
                let requested = request
                    .exclusive_format
                    .ok_or(NativeError::InvalidFormat)?
                    .wave()?;
                // Do not change channel masks or suggest rate conversion implicitly.
                match negotiation.is_supported(&requested, &ShareMode::Exclusive) {
                    Ok(None) => requested,
                    Ok(Some(_)) => return Err(NativeError::UnsupportedFormat),
                    Err(error) => {
                        let error = map_wasapi(error);
                        if error != NativeError::UnsupportedFormat {
                            return Err(error);
                        }
                        let basic = NativeFormat::from_wave(&requested)?.basic_retry()?;
                        if negotiation
                            .is_supported(&basic, &ShareMode::Exclusive)
                            .map_err(map_wasapi)?
                            .is_some()
                        {
                            return Err(NativeError::UnsupportedFormat);
                        }
                        basic
                    }
                }
            }
        };
        let format = NativeFormat::from_wave(&wave)?;
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(map_windows)?;
        let endpoint_utf16: Vec<u16> = endpoint_id.encode_utf16().chain(Some(0)).collect();
        let native_endpoint = unsafe { enumerator.GetDevice(PCWSTR(endpoint_utf16.as_ptr())) }
            .map_err(map_windows)?;
        let mut client: IAudioClient =
            unsafe { native_endpoint.Activate(CLSCTX_ALL, None) }.map_err(map_windows)?;
        let exclusive = request.mode == OutputMode::Exclusive;
        if exclusive {
            let active = count_device_sessions(&endpoint)?;
            if active != 0 {
                return Err(NativeError::CompetingSessions(active));
            }
        }
        let mode = if exclusive {
            AUDCLNT_SHAREMODE_EXCLUSIVE
        } else {
            AUDCLNT_SHAREMODE_SHARED
        };
        let mut stream_period_hns = if exclusive { default_period_hns } else { 0 };
        let duration = if exclusive {
            stream_period_hns
        } else {
            500_000.max(default_period_hns)
        };
        let initialize = unsafe {
            client.Initialize(
                mode,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                duration,
                stream_period_hns,
                wave.as_waveformatex_ref(),
                None,
            )
        };
        let mut alignment_retry = false;
        if let Err(error) = initialize {
            if exclusive && error.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
                let frames = unsafe { client.GetBufferSize() }.map_err(map_windows)?;
                stream_period_hns =
                    wasapi::calculate_period_100ns(frames as i64, format.rate as i64);
                drop(client);
                client =
                    unsafe { native_endpoint.Activate(CLSCTX_ALL, None) }.map_err(map_windows)?;
                unsafe {
                    client.Initialize(
                        mode,
                        AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                        stream_period_hns,
                        stream_period_hns,
                        wave.as_waveformatex_ref(),
                        None,
                    )
                }
                .map_err(map_windows)?;
                alignment_retry = true;
            } else {
                return Err(map_windows(error));
            }
        }
        let audio_event = Event::new()?;
        unsafe { client.SetEventHandle(audio_event.0) }.map_err(map_windows)?;
        let buffer_frames = unsafe { client.GetBufferSize() }.map_err(map_windows)?;
        if buffer_frames == 0 || buffer_frames as usize * format.block_align() > 4 * 1024 * 1024 {
            return Err(NativeError::InvalidBuffer);
        }
        let render: IAudioRenderClient = unsafe { client.GetService() }.map_err(map_windows)?;
        let clock: IAudioClock = unsafe { client.GetService() }.map_err(map_windows)?;
        let frequency = unsafe { clock.GetFrequency() }.map_err(map_windows)?;
        if frequency == 0 {
            return Err(NativeError::InvalidFormat);
        }
        let notifications = Arc::new(Notifications {
            event: Event::new()?,
            flags: AtomicU32::new(0),
            selected: endpoint_utf16.into_boxed_slice(),
            follows_default: matches!(request.endpoint, EndpointPolicy::Default),
        });
        let callback: IMMNotificationClient = NotificationClient {
            state: Arc::clone(&notifications),
        }
        .into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&callback) }
            .map_err(map_windows)?;
        let registration = Registration {
            enumerator,
            callback,
        };
        // Close the selection-to-registration notification race before Start.
        if unsafe { native_endpoint.GetState() }.map_err(map_windows)? != DEVICE_STATE_ACTIVE {
            return Err(NativeError::DeviceLost);
        }
        if matches!(request.endpoint, EndpointPolicy::Default) {
            let default_id = wasapi_enumerator
                .get_default_device(&Direction::Render)
                .and_then(|device| device.get_id());
            if default_id
                .as_ref()
                .map(|id| id != &endpoint_id)
                .unwrap_or(true)
            {
                notifications.publish(DEFAULT_CHANGED);
            }
        }
        // No native or borrowed format pointer is retained after Initialize.
        Ok(Self {
            registration,
            clock,
            render,
            client,
            audio_event,
            notifications,
            control,
            info: OutputInfo {
                requested_mode: request.mode,
                actual_mode: request.mode,
                endpoint_id,
                endpoint_policy: request.endpoint.clone(),
                format: format.audio_format(),
                buffer_frames,
                default_period_hns,
                minimum_period_hns,
                stream_period_hns,
                alignment_retry,
            },
            frequency,
            frame_bytes: format.block_align(),
            exclusive_ready: Cell::new(true),
            running: false,
            _com: com,
        })
    }
    pub(crate) fn info(&self) -> &OutputInfo {
        &self.info
    }
    pub(crate) fn start(&mut self) -> Result<(), NativeError> {
        unsafe { self.client.Start() }.map_err(map_windows)?;
        self.running = true;
        Ok(())
    }
    pub(crate) fn halt(&mut self) -> Result<(), NativeError> {
        self.halt_native().map_err(map_windows)
    }
    fn halt_native(&mut self) -> windows::core::Result<()> {
        if self.running {
            unsafe { self.client.Stop() }?;
            self.running = false;
        }
        Ok(())
    }
    pub(crate) fn padding(&self) -> Result<u32, NativeError> {
        unsafe { self.client.GetCurrentPadding() }.map_err(map_windows)
    }
    pub(crate) fn available_frames(&self) -> Result<u32, NativeError> {
        if self.info.actual_mode == OutputMode::Exclusive {
            Ok(if self.exclusive_ready.get() {
                self.info.buffer_frames
            } else {
                0
            })
        } else {
            Ok(self.info.buffer_frames.saturating_sub(self.padding()?))
        }
    }
    pub(crate) fn clock(&self) -> Result<NativeClock, NativeError> {
        let (mut position, mut qpc_100ns) = (0, 0);
        unsafe { self.clock.GetPosition(&mut position, Some(&mut qpc_100ns)) }
            .map_err(map_windows)?;
        Ok(NativeClock {
            position,
            frequency: self.frequency,
            qpc_100ns,
        })
    }
    /// Copies prepared bounded PCM only. Caller supplies the whole Exclusive
    /// period; final short data must be padded on the worker side before service.
    pub(crate) fn write(&self, frames: u32, bytes: &[u8], silent: bool) -> Result<(), NativeError> {
        if frames == 0 {
            return Ok(());
        }
        if frames > self.info.buffer_frames
            || bytes.len() != frames as usize * self.frame_bytes
            || (self.info.actual_mode == OutputMode::Exclusive
                && (frames != self.info.buffer_frames || !self.exclusive_ready.get()))
        {
            return Err(NativeError::InvalidBuffer);
        }
        let ptr = unsafe { self.render.GetBuffer(frames) }.map_err(map_windows)?;
        // SAFETY: successfully acquired device region has exactly requested
        // frames. No panic-capable operation occurs before ReleaseBuffer.
        if !silent {
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
        }
        let release = unsafe {
            self.render.ReleaseBuffer(
                frames,
                if silent {
                    AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
                } else {
                    0
                },
            )
        }
        .map_err(map_windows);
        if release.is_ok() && self.info.actual_mode == OutputMode::Exclusive {
            self.exclusive_ready.set(false);
        }
        release
    }
    pub(crate) fn wait(&self, timeout_ms: u32) -> Result<WaitOutcome, NativeError> {
        wait_render_events(
            &self.control,
            &self.notifications.event,
            &self.audio_event,
            &self.exclusive_ready,
            timeout_ms,
        )
    }
    pub(crate) fn events(&self) -> NativeEventFlags {
        let flags = self.notifications.flags.swap(0, Ordering::AcqRel);
        NativeEventFlags {
            lost: flags & LOST != 0,
            default_changed: flags & DEFAULT_CHANGED != 0,
        }
    }
    pub(crate) fn close(mut self) -> Result<(), NativeError> {
        close_native_operations(&mut self, Self::halt_native, |stream| unsafe {
            stream.client.Reset()
        })
    }
}

#[cfg(test)]
#[path = "../../dev/tests/native_close_boundary.rs"]
mod close_boundary;
impl Drop for NativeOutput {
    fn drop(&mut self) {
        // Cleanup is owner-thread scoped even on service failure/unwind. Fields
        // unregister callbacks and release COM interfaces before Com::drop.
        let _ = self.halt();
        let _ = unsafe { self.client.Reset() };
        let _ = &self.registration;
    }
}
/// Read-only preflight. Failure is not evidence of an idle endpoint. Count all
/// active sessions, including this process, before any Exclusive acquisition.
pub(crate) fn active_session_count(policy: &EndpointPolicy) -> Result<u32, NativeError> {
    let _com = Com::new()?;
    let enumerator = DeviceEnumerator::new().map_err(map_wasapi)?;
    let endpoint = match policy {
        EndpointPolicy::Default => enumerator.get_default_device(&Direction::Render),
        EndpointPolicy::Pinned(id) => enumerator.get_device(id),
    }
    .map_err(map_wasapi)?;
    count_device_sessions(&endpoint)
}
fn count_device_sessions(endpoint: &wasapi::Device) -> Result<u32, NativeError> {
    let manager = endpoint.get_iaudiosessionmanager().map_err(map_wasapi)?;
    let sessions = manager.get_audiosessionenumerator().map_err(map_wasapi)?;
    let mut active = 0;
    for index in 0..sessions.get_count().map_err(map_wasapi)? {
        if sessions
            .get_session(index)
            .map_err(map_wasapi)?
            .get_state()
            .map_err(map_wasapi)?
            == SessionState::Active
        {
            active += 1;
        }
    }
    Ok(active)
}

fn wait_render_events(
    control: &ControlWake,
    notification: &Event,
    audio: &Event,
    exclusive_ready: &Cell<bool>,
    timeout_ms: u32,
) -> Result<WaitOutcome, NativeError> {
    let handles = [control.0.0, notification.0, audio.0];
    let event = unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) };
    match event.0 {
        x if x == WAIT_OBJECT_0.0 => Ok(WaitOutcome::Control),
        x if x == WAIT_OBJECT_0.0 + 1 => Ok(WaitOutcome::Notification),
        x if x == WAIT_OBJECT_0.0 + 2 => {
            exclusive_ready.set(true);
            Ok(WaitOutcome::Audio)
        }
        x if x == WAIT_TIMEOUT.0 => Ok(WaitOutcome::Timeout),
        _ => Err(NativeError::WaitFailed),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_control_wake_works_without_device_event() {
        let wake = ControlWake::new().unwrap();
        assert!(!wake.wait(0).unwrap());
        let signal = wake.clone();
        std::thread::spawn(move || signal.signal()).join().unwrap();
        assert!(wake.wait(500).unwrap());
        assert!(!wake.wait(0).unwrap());
    }
    #[test]
    fn indefinite_control_wait_retains_a_signal_before_wait() {
        let wake = ControlWake::new().unwrap();
        wake.signal();
        wake.wait_indefinitely().unwrap();
        assert!(!wake.wait(0).unwrap());
    }
    #[test]
    fn control_and_notifications_do_not_grant_an_exclusive_period() {
        let control = ControlWake::new().unwrap();
        let notification = Event::new().unwrap();
        let audio = Event::new().unwrap();
        let ready = Cell::new(false);
        audio.signal();
        notification.signal();
        control.signal();
        assert_eq!(
            wait_render_events(&control, &notification, &audio, &ready, 0).unwrap(),
            WaitOutcome::Control
        );
        assert!(!ready.get());
        assert_eq!(
            wait_render_events(&control, &notification, &audio, &ready, 0).unwrap(),
            WaitOutcome::Notification
        );
        assert!(!ready.get());
        assert_eq!(
            wait_render_events(&control, &notification, &audio, &ready, 0).unwrap(),
            WaitOutcome::Audio
        );
        assert!(ready.get());
        ready.set(false);
        assert_eq!(
            wait_render_events(&control, &notification, &audio, &ready, 0).unwrap(),
            WaitOutcome::Timeout
        );
        assert!(!ready.get());
    }
    #[test]
    fn notifications_coalesce_and_preserve_device_loss_priority() {
        let selected: Box<[u16]> = "selected"
            .encode_utf16()
            .chain(Some(0))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let state = Notifications {
            event: Event::new().unwrap(),
            flags: AtomicU32::new(0),
            selected,
            follows_default: true,
        };
        let wrong: Vec<u16> = "other".encode_utf16().chain(Some(0)).collect();
        assert!(!state.matches(&PCWSTR(wrong.as_ptr())));
        assert!(state.matches(&PCWSTR(state.selected.as_ptr())));
        for _ in 0..1000 {
            state.publish(DEFAULT_CHANGED);
        }
        state.publish(LOST);
        assert_eq!(
            state.flags.swap(0, Ordering::AcqRel),
            LOST | DEFAULT_CHANGED
        );
        assert_eq!(state.flags.load(Ordering::Acquire), 0);
    }
    #[test]
    fn native_format_keeps_valid_bits_and_container_distinct() {
        let format = NativeFormat {
            rate: 48_000,
            channels: 2,
            container_bits: 32,
            valid_bits: 24,
            channel_mask: 3,
            float: false,
        };
        let wave = format.wave().unwrap();
        assert_eq!(wave.get_bitspersample(), 32);
        assert_eq!(wave.get_validbitspersample(), 24);
        assert_eq!(wave.get_blockalign(), 8);
        assert!(wave.to_waveformatex().is_err());
        assert_eq!(NativeFormat::from_wave(&wave).unwrap(), format);
        assert_eq!(
            NativeFormat::from_audio(format.audio_format()).unwrap(),
            format
        );
    }
    fn selected_format(channels: u16, channel_mask: u32) -> NativeFormat {
        NativeFormat {
            rate: 48_000,
            channels,
            container_bits: 16,
            valid_bits: 16,
            channel_mask,
            float: false,
        }
    }
    #[test]
    fn basic_retry_preserves_canonical_mono_stereo_on_the_wire() {
        for (channels, mask) in [(1, 4), (2, 3)] {
            for (bits, float) in [(16, false), (32, false), (32, true), (64, true)] {
                let selected = NativeFormat {
                    container_bits: bits,
                    valid_bits: bits,
                    float,
                    ..selected_format(channels, mask)
                };
                let basic = selected.basic_retry().unwrap();
                let header = *basic.as_waveformatex_ref();
                assert_eq!({ header.cbSize }, 0);
                assert_eq!({ header.wFormatTag }, if float { 3 } else { 1 });
                assert_eq!({ header.nChannels }, channels);
                assert_eq!({ header.wBitsPerSample }, bits);
                assert_eq!({ header.nBlockAlign } as usize, selected.block_align());
                assert_eq!(NativeFormat::from_wave(&basic).unwrap(), selected);
            }
        }
    }
    #[test]
    fn basic_retry_rejects_noncanonical_selected_speaker_positions() {
        for (channels, mask) in [(1, 1), (1, 8), (2, 12), (2, 6), (6, 63)] {
            let selected = selected_format(channels, mask);
            assert_eq!(
                NativeFormat::from_wave(&selected.wave().unwrap()).unwrap(),
                selected
            );
            assert!(matches!(
                selected.basic_retry(),
                Err(NativeError::UnsupportedFormat)
            ));
        }
    }
    #[test]
    fn zero_mask_stays_unspecified_and_cannot_retry_as_basic_default_layout() {
        for channels in [1, 2] {
            let selected = selected_format(channels, 0);
            assert_eq!(
                NativeFormat::from_wave(&selected.wave().unwrap()).unwrap(),
                selected
            );
            assert!(matches!(
                selected.basic_retry(),
                Err(NativeError::UnsupportedFormat)
            ));
        }
    }
    #[test]
    fn basic_report_ignores_retained_out_of_band_channel_mask() {
        for (channels, selected_mask, actual_mask) in [(1, 8, 4), (2, 12, 3)] {
            let selected = selected_format(channels, selected_mask);
            // This is deliberately the raw wrapper operation that production
            // guards. Its accessor still retains a mask absent from the header.
            let basic = selected.wave().unwrap().to_waveformatex().unwrap();
            assert_eq!(basic.get_dwchannelmask(), selected_mask);
            assert_eq!(
                NativeFormat::from_wave(&basic).unwrap().channel_mask,
                actual_mask
            );
            assert!(selected.basic_retry().is_err());
        }
    }
    #[test]
    fn basic_retry_rejects_both_24_bit_storage_representations() {
        for container_bits in [24, 32] {
            let selected = NativeFormat {
                container_bits,
                valid_bits: 24,
                ..selected_format(2, 3)
            };
            assert_eq!(
                NativeFormat::from_wave(&selected.wave().unwrap()).unwrap(),
                selected
            );
            assert!(matches!(
                selected.basic_retry(),
                Err(NativeError::UnsupportedFormat)
            ));
        }
    }
}
