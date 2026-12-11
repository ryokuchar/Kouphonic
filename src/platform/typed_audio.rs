//! Separate exact-wire WASAPI owner for typed transport. Legacy audio is untouched.
//! Acquire/initialize/service/close/drop must all run on the same COM owner thread.
use crate::playback::{
    output_policy::{self as policy, Decision, InitFailure, Mode},
    typed_transport::{Device, Error, Result},
};
use std::{marker::PhantomData, rc::Rc, sync::Arc};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Media::Audio::*,
        System::{
            Com::*,
            Threading::{CreateEventW, SetEvent, WaitForMultipleObjects},
        },
    },
    core::PCWSTR,
};

fn code(e: windows::core::Error) -> Error {
    Error::Device(e.code().0)
}
struct Apartment(PhantomData<Rc<()>>);
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
struct Event(HANDLE);
// Windows event operations are thread safe. The last Arc closes the handle only
// after callers have stopped waiting and joined; COM interfaces never use this.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}
impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
#[derive(Clone)]
pub struct ControlEvent(Arc<Event>);
impl ControlEvent {
    pub fn new() -> Result<Self> {
        Ok(Self(Arc::new(Event(
            unsafe { CreateEventW(None, false, false, None) }.map_err(code)?,
        ))))
    }
    pub fn wait(&self, timeout_ms: u32) -> Result<bool> {
        let r = unsafe { WaitForMultipleObjects(&[self.0.0], false, timeout_ms) };
        if r == WAIT_OBJECT_0 {
            Ok(true)
        } else if r == WAIT_TIMEOUT {
            Ok(false)
        } else {
            Err(code(windows::core::Error::from_thread()))
        }
    }
}
impl crate::playback::typed_transport::Wake for ControlEvent {
    fn wake(&self) -> Result<()> {
        unsafe { SetEvent(self.0.0) }.map_err(code)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub buffer_frames: usize,
    pub default_period_hns: i64,
    pub minimum_period_hns: i64,
    pub period_hns: i64,
    pub clock_frequency: u64,
}
#[derive(Debug)]
pub struct OpenFailure {
    pub primary: Error,
    pub initialization: Option<InitFailure>,
    pub aligned_frames: Option<u32>,
    pub cleanup: Option<Error>,
    pub initialized: bool,
}

/// Acquired client retained before Initialize, period/buffer/service/clock checks.
/// Explicit failure cleanup retains its own error alongside the primary cause.
pub struct Opening {
    client: Option<IAudioClient>,
    device: Option<IMMDevice>,
    enumerator: Option<IMMDeviceEnumerator>,
    // Retain the registered event through cleanup AND final client release,
    // including any failure after SetEventHandle. Stop/Reset do not retire it.
    event: Option<Event>,
    apartment: Apartment,
    decision: Decision,
    initialized: bool,
}
impl Opening {
    /// Read-only eligibility preflight. Failure is not evidence of an idle
    /// endpoint; count all active sessions, including this process.
    pub fn active_sessions(decision: &Decision) -> Result<u32> {
        let acquired = Self::acquire(decision.clone())?;
        let manager: IAudioSessionManager2 = unsafe {
            acquired
                .device
                .as_ref()
                .ok_or(Error::Invariant)?
                .Activate(CLSCTX_ALL, None)
        }
        .map_err(code)?;
        let sessions = unsafe { manager.GetSessionEnumerator() }.map_err(code)?;
        let count = unsafe { sessions.GetCount() }.map_err(code)?;
        if !(0..=256).contains(&count) {
            return Err(Error::Capacity);
        }
        let mut active = 0;
        for i in 0..count {
            let session = unsafe { sessions.GetSession(i) }.map_err(code)?;
            if unsafe { session.GetState() }.map_err(code)? == AudioSessionStateActive {
                active += 1;
            }
        }
        Ok(active)
    }
    pub fn acquire(decision: Decision) -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(code)?;
        let apartment = Apartment(PhantomData);
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(code)?;
        if !super::output_query::valid_endpoint_id(&decision.endpoint.id) {
            return Err(Error::Capacity);
        }
        let id = crate::fallible_storage::terminated_utf16(&decision.endpoint.id)
            .map_err(|_| Error::Capacity)?;
        let device = unsafe { enumerator.GetDevice(PCWSTR(id.as_ptr())) }.map_err(code)?;
        let client = unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(code)?;
        Ok(Self {
            client: Some(client),
            device: Some(device),
            enumerator: Some(enumerator),
            event: None,
            apartment,
            decision,
            initialized: false,
        })
    }
    /// Caller must fence the SAME policy Search immediately before this call.
    /// Alignment uses reported frames, releases this owner, then fresh acquire;
    /// policy Search permits at most one same-tuple retry, no Shared fallback.
    pub fn initialize(
        self,
        duration_hns: Option<i64>,
    ) -> core::result::Result<NativeOutput, OpenFailure> {
        self.initialize_checked(duration_hns, || Ok(()))
    }
    /// A returning native Initialize can be stale. Recheck current owner fences
    /// before publishing Ready; rejection still owns and explicitly cleans it.
    pub fn initialize_checked(
        mut self,
        duration_hns: Option<i64>,
        current: impl FnOnce() -> Result<()>,
    ) -> core::result::Result<NativeOutput, OpenFailure> {
        let result = self
            .initialize_inner(duration_hns)
            .and_then(|admitted| current().map(|()| admitted));
        match result {
            Ok((render, clock, info)) => Ok(NativeOutput {
                render,
                clock,
                opening: self,
                info,
                running: false,
                exclusive_ready: true,
            }),
            Err(primary) => {
                let initialization = if let Error::Device(c) = primary {
                    policy::interpret_initialization_hresult(c).err()
                } else {
                    None
                };
                let aligned_frames = if initialization == Some(InitFailure::BufferNotAligned) {
                    self.client
                        .as_ref()
                        .and_then(|c| unsafe { c.GetBufferSize() }.ok())
                } else {
                    None
                };
                let initialized = self.initialized;
                let cleanup = self.cleanup().err();
                Err(OpenFailure {
                    primary,
                    initialization,
                    aligned_frames,
                    cleanup,
                    initialized,
                })
            }
        }
    }
    fn initialize_inner(
        &mut self,
        duration: Option<i64>,
    ) -> Result<(IAudioRenderClient, IAudioClock, Info)> {
        let c = self.client.as_ref().ok_or(Error::Invariant)?;
        let (mut default, mut minimum) = (0, 0);
        unsafe { c.GetDevicePeriod(Some(&mut default), Some(&mut minimum)) }.map_err(code)?;
        if default <= 0 || minimum <= 0 {
            return Err(Error::Clock);
        }
        let exclusive = self.decision.mode == Mode::Exclusive;
        let period = if exclusive {
            duration.unwrap_or(default)
        } else {
            0
        };
        let duration = if exclusive {
            period
        } else {
            duration.unwrap_or(default.max(500_000))
        };
        if duration <= 0 || duration > 20_000_000 {
            return Err(Error::Capacity);
        }
        let mut format = WAVEFORMATEXTENSIBLE::default();
        let bytes = self.decision.wire.as_bytes();
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                (&mut format as *mut WAVEFORMATEXTENSIBLE).cast::<u8>(),
                bytes.len(),
            )
        };
        // Shared must still match GetMixFormat at acquisition, not a stale cache.
        if !exclusive {
            let raw = unsafe { c.GetMixFormat() }.map_err(code)?;
            let checked = (|| {
                if raw.is_null() {
                    return Err(Error::Invariant);
                }
                let extra = unsafe { (*raw).cbSize } as usize;
                if !matches!(extra, 0 | 22) {
                    return Err(Error::Capacity);
                }
                let wire = policy::WireFormat::parse(unsafe {
                    std::slice::from_raw_parts(raw.cast::<u8>(), 18 + extra)
                })
                .map_err(|_| Error::Stale)?;
                if wire != self.decision.wire {
                    return Err(Error::Stale);
                }
                Ok(())
            })();
            unsafe { CoTaskMemFree(Some(raw.cast())) };
            checked?;
        }
        unsafe {
            c.Initialize(
                if exclusive {
                    AUDCLNT_SHAREMODE_EXCLUSIVE
                } else {
                    AUDCLNT_SHAREMODE_SHARED
                },
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                duration,
                period,
                &format.Format,
                None,
            )
        }
        .map_err(code)?;
        self.initialized = true;
        self.event = Some(Event(unsafe { CreateEventW(None, false, false, None) }.map_err(code)?));
        unsafe { c.SetEventHandle(self.event.as_ref().ok_or(Error::Invariant)?.0) }.map_err(code)?;
        let frames = unsafe { c.GetBufferSize() }.map_err(code)? as usize;
        if frames == 0
            || frames
                .checked_mul(self.decision.wire.tuple().block_align() as usize)
                .is_none_or(|n| n > 512 * 1024)
        {
            return Err(Error::Capacity);
        }
        let render: IAudioRenderClient = unsafe { c.GetService() }.map_err(code)?;
        let clock: IAudioClock = unsafe { c.GetService() }.map_err(code)?;
        let frequency = unsafe { clock.GetFrequency() }.map_err(code)?;
        let mut position = 0;
        unsafe { clock.GetPosition(&mut position, None) }.map_err(code)?;
        if frequency == 0 {
            return Err(Error::Clock);
        }
        Ok((
            render,
            clock,
            Info {
                buffer_frames: frames,
                default_period_hns: default,
                minimum_period_hns: minimum,
                period_hns: period,
                clock_frequency: frequency,
            },
        ))
    }
    fn cleanup(&mut self) -> Result<()> {
        let (mut stop, mut reset) = (None, None);
        if self.initialized
            && let Some(c) = &self.client
        {
            stop = unsafe { c.Stop() }.err().map(|e| e.code().0);
            reset = unsafe { c.Reset() }.err().map(|e| e.code().0);
        }
        if stop.is_some() || reset.is_some() {
            return Err(Error::Cleanup {
                primary: None,
                stop,
                reset,
            });
        }
        self.initialized = false;
        Ok(())
    }
}
impl Drop for Opening {
    fn drop(&mut self) {
        let _ = self.cleanup();
        self.client = None;
        self.device = None;
        self.enumerator = None;
        self.event = None;
        let _ = &self.apartment;
    }
}
/// Native buffer/clock operations are bounded service calls; no provider work.
/// No endpoint policy, volume, notification callback, or OS setter is installed.
pub struct NativeOutput {
    render: IAudioRenderClient,
    clock: IAudioClock,
    opening: Opening,
    info: Info,
    running: bool,
    exclusive_ready: bool,
}
impl NativeOutput {
    pub fn info(&self) -> Info {
        self.info
    }
    pub fn start(&mut self) -> Result<()> {
        unsafe {
            self.opening
                .client
                .as_ref()
                .ok_or(Error::Invariant)?
                .Start()
        }
        .map_err(code)?;
        self.running = true;
        Ok(())
    }
    pub fn available(&self) -> Result<usize> {
        if self.opening.decision.mode == Mode::Exclusive {
            return Ok(if self.exclusive_ready {
                self.info.buffer_frames
            } else {
                0
            });
        }
        let padding = unsafe {
            self.opening
                .client
                .as_ref()
                .ok_or(Error::Invariant)?
                .GetCurrentPadding()
        }
        .map_err(code)? as usize;
        self.info
            .buffer_frames
            .checked_sub(padding)
            .ok_or(Error::Clock)
    }
    /// Optional independent caller control event wakes Stop even on an empty
    /// stream. Caller owns that handle through wait; timeout is not an I/O join.
    pub fn wait(&mut self, control: Option<&ControlEvent>, timeout_ms: u32) -> Result<bool> {
        let event = self.opening.event.as_ref().ok_or(Error::Invariant)?.0;
        let handles = [control.map_or(event, |c| c.0.0), event];
        let handles = if control.is_some() {
            &handles[..]
        } else {
            &handles[1..]
        };
        let result = unsafe { WaitForMultipleObjects(handles, false, timeout_ms) };
        if result == WAIT_TIMEOUT {
            return Ok(false);
        }
        let audio = WAIT_OBJECT_0.0 + u32::from(control.is_some());
        if result.0 == audio {
            self.exclusive_ready = true;
            return Ok(true);
        }
        if control.is_some() && result == WAIT_OBJECT_0 {
            return Ok(false);
        }
        Err(code(windows::core::Error::from_thread()))
    }
    pub fn close(mut self) -> Result<()> {
        self.opening.cleanup()
    }
    /// Preserve service/opening cause alongside both Stop/Reset cleanup results.
    /// The integrator must use explicit close on error, rather than infer safety
    /// or successful cleanup from Drop's best-effort fallback.
    pub fn close_after(self, primary: Error) -> crate::playback::typed_transport::Failure {
        crate::playback::typed_transport::Failure {
            primary,
            cleanup: self.close().err(),
        }
    }
    pub fn classify(error: Error) -> Option<policy::Fault> {
        if let Error::Device(code) = error {
            Some(crate::platform::output_query::classify_hresult(code))
        } else {
            None
        }
    }
    pub fn aligned_duration(frames: u32, rate: u32) -> Result<i64> {
        if frames == 0 || !crate::pcm::sample_rate_supported(rate) {
            return Err(Error::Capacity);
        }
        Ok(((u64::from(frames) * 10_000_000 + u64::from(rate) / 2) / u64::from(rate)) as i64)
    }
}
impl Device for NativeOutput {
    fn clock(&mut self) -> Result<(u64, u64)> {
        let mut p = 0;
        unsafe { self.clock.GetPosition(&mut p, None) }.map_err(code)?;
        Ok((p, self.info.clock_frequency))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> Result<()> {
        if frames == 0
            || frames > self.available()?
            || bytes.len() != frames * self.opening.decision.wire.tuple().block_align() as usize
            || (self.opening.decision.mode == Mode::Exclusive && frames != self.info.buffer_frames)
        {
            return Err(Error::Capacity);
        }
        let ptr = unsafe { self.render.GetBuffer(frames as u32) }.map_err(code)?;
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
        unsafe { self.render.ReleaseBuffer(frames as u32, 0) }.map_err(code)?;
        if self.opening.decision.mode == Mode::Exclusive {
            self.exclusive_ready = false;
        }
        Ok(())
    }
    fn halt(&mut self) -> Result<()> {
        if self.running {
            unsafe { self.opening.client.as_ref().ok_or(Error::Invariant)?.Stop() }
                .map_err(code)?;
            self.running = false;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../dev/tests/support/output_event_lifetime_20261108.rs"]
mod event_lifetime_controls;
