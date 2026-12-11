//! Real-device playback; decoder/converter and Windows output have separate owners.
use super::{
    conversion::{AudioFormat, ConversionLimits, Converter, render_prepared},
    decoder::{Decoder, DecoderFormat, DecoderIo, SeekPreparation},
    device_transport::{self, ClockLedger, DeviceConsumer, DeviceProducer},
};
use crate::platform::audio::{ControlWake, NativeClock, NativeEventFlags, NativeOutput};
pub use crate::platform::audio::{
    EndpointPolicy, NativeError, NativeFormat, OpenRequest, OutputInfo, OutputMode,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[cfg(test)]
pub(crate) use super::test_hooks::Gate as DeviceTestGate;

const MIN_INPUT_FRAMES: usize = 128;
const MAX_INPUT_FRAMES: usize = 512;
const CONVERSION_HEADROOM_FRAMES: usize = 2048;
const OUTPUT_FRAMES: usize = 8192;
const OUTPUT_BYTES: usize = OUTPUT_FRAMES * 8 * 4;
// Float32 preparation is at most twice the bytes of supported native PCM16.
// This preserves every previously byte-admitted complete Exclusive period.
const PREPARED_RENDER_BYTES: usize = OUTPUT_BYTES * 2;
// A bounded scalar identity, never a cache. Device-owner recreation must not
// make a delayed UI command look current for a different source admission.
static NEXT_SOURCE_SESSION: AtomicU64 = AtomicU64::new(1);

// One per-generation policy: about 10 ms of source input, no less than the old
// batch and no more than 512 frames. Reserve existing output headroom even for
// the largest admitted rate ratio; Converter still checks native state per call.
pub(super) fn conversion_limits(
    source_rate: u32,
    output_rate: u32,
) -> Result<ConversionLimits, DeviceFailure> {
    if !(8000..=384_000).contains(&source_rate) || !(8000..=384_000).contains(&output_rate) {
        return Err(DeviceFailure::Conversion);
    }
    let source = source_rate as usize;
    let output = output_rate as usize;
    let ratio_limit = (OUTPUT_FRAMES - CONVERSION_HEADROOM_FRAMES)
        .checked_mul(source)
        .ok_or(DeviceFailure::Conversion)?
        / output;
    let input_frames = (source / 100)
        .clamp(MIN_INPUT_FRAMES, MAX_INPUT_FRAMES)
        .min(ratio_limit);
    if input_frames < MIN_INPUT_FRAMES {
        return Err(DeviceFailure::Conversion);
    }
    let output_frames = input_frames
        .checked_mul(output)
        .and_then(|frames| frames.checked_add(source - 1))
        .map(|frames| frames / source)
        .and_then(|frames| frames.checked_add(CONVERSION_HEADROOM_FRAMES))
        .filter(|frames| *frames <= OUTPUT_FRAMES)
        .ok_or(DeviceFailure::Conversion)?;
    Ok(ConversionLimits {
        max_input_frames: input_frames,
        max_output_frames: output_frames,
        byte_cap: 524_288,
    })
}

#[derive(Default)]
struct RenderStaging {
    native: Box<[u8]>,
    prepared: Box<[u8]>,
}
impl RenderStaging {
    // Only during setup before negotiation is published. Physical buffers can
    // exceed a transport block; retain the existing independent byte ceilings.
    fn configure(&mut self, info: &OutputInfo) -> Result<(), DeviceFailure> {
        if info.buffer_frames == 0 {
            return Err(DeviceFailure::Transport);
        }
        let frame_bytes = info
            .format
            .frame_bytes()
            .map_err(|_| DeviceFailure::Conversion)?;
        let frames = info.buffer_frames as usize;
        let native_bytes = frames
            .checked_mul(frame_bytes)
            .filter(|bytes| *bytes <= OUTPUT_BYTES)
            .ok_or(DeviceFailure::Transport)?;
        let prepared_bytes = frames
            .checked_mul(usize::from(info.format.channels) * size_of::<f32>())
            .filter(|bytes| *bytes <= PREPARED_RENDER_BYTES)
            .ok_or(DeviceFailure::Transport)?;
        if self.native.len() != native_bytes {
            self.native = vec![0; native_bytes].into_boxed_slice();
        }
        if self.prepared.len() != prepared_bytes {
            self.prepared = vec![0; prepared_bytes].into_boxed_slice();
        }
        Ok(())
    }
}

/// Only copy_into's reported padding suffix is skipped: it contains byte-zero
/// positive float32 zeros. Real content, including negative zero, is packed.
fn render_content_prefix(
    prepared: &[u8],
    format: AudioFormat,
    gain: f32,
    output: &mut [u8],
    content_frames: usize,
) -> Result<(), DeviceFailure> {
    let native_align = format
        .frame_bytes()
        .map_err(|_| DeviceFailure::Conversion)?;
    let prepared_align = usize::from(format.channels) * size_of::<f32>();
    if !prepared.len().is_multiple_of(prepared_align) {
        return Err(DeviceFailure::Conversion);
    }
    let frames = prepared.len() / prepared_align;
    let used = frames
        .checked_mul(native_align)
        .ok_or(DeviceFailure::Conversion)?;
    if content_frames > frames
        || prepared.len() > super::conversion::MAX_CONVERSION_BYTES
        || used > super::conversion::MAX_CONVERSION_BYTES
        || output.len() < used
    {
        return Err(DeviceFailure::Conversion);
    }
    let content_prepared = content_frames * prepared_align;
    let content_native = content_frames * native_align;
    // Call even for an empty prefix: the existing format/gain admission must
    // still run before clearing any output, including fully silent requests.
    render_prepared(
        &prepared[..content_prepared],
        format,
        gain,
        &mut output[..content_native],
    )
    .map_err(|_| DeviceFailure::Conversion)?;
    output[content_native..used].fill(0);
    #[cfg(test)]
    tests::silence_suffix::record(content_prepared / prepared_align, used - content_native);
    Ok(())
}

/// Read-only session preflight. Acquisition repeats this check for Exclusive.
pub fn active_session_count(policy: &EndpointPolicy) -> Result<u32, NativeError> {
    crate::platform::audio::active_session_count(policy)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DeviceState {
    Stopped,
    Opening,
    Playing,
    Paused,
    StoppingIO,
    Draining,
    Ended,
    DeviceLost,
    Error,
    Closing,
    Closed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceFailure {
    Native(NativeError),
    Source(super::PlaybackFailure),
    Conversion,
    Transport,
    WorkerPanicked,
}
/// One failed stream teardown, retained independently of later command identity.
/// Clock observation failure alone does not imply failed output release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceTeardownFailure {
    pub stream_generation: u64,
    pub halt_error: Option<NativeError>,
    pub clock_error: Option<DeviceFailure>,
    pub close_error: Option<NativeError>,
}
impl DeviceTeardownFailure {
    pub fn release_failed(self) -> bool {
        self.halt_error.is_some() || self.close_error.is_some()
    }
}
/// Exclusive conversion requires an explicit caller choice of the target format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExclusiveConversion {
    ExactSourceRateAndChannels,
    SelectedFormat,
}
#[derive(Debug)]
pub enum DeviceControlError {
    Native(NativeError),
    Thread(std::io::Error),
    InvalidSource,
    NoSource,
    Closed,
    Exhausted,
    InvalidGain,
    WorkerPanicked,
    Teardown(DeviceTeardownFailure),
}
impl std::fmt::Display for DeviceControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Device playback control failed: {self:?}")
    }
}
impl std::error::Error for DeviceControlError {}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationPhase {
    Opening,
    Preparing,
    Positioning,
    Buffering,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevicePreparation {
    pub generation: u64,
    pub device_generation: u64,
    pub source_session: u64,
    pub target_frame: u64,
    pub phase: PreparationPhase,
    pub prefix: Option<SeekPreparation>,
    pub io: DecoderIo,
}
#[derive(Clone, Debug)]
pub struct DeviceSnapshot {
    pub generation: u64,
    /// Admission identity, retained across Pause/Resume/Stop/replay, never paths.
    pub source_session: u64,
    /// Verified source frames; None is unknown, Some(0) is actual zero.
    pub duration_frames: Option<u64>,
    pub source_sample_rate: u32,
    pub device_generation: u64,
    pub state: DeviceState,
    /// Effective control origin retained for compatibility; not consumed audio.
    pub position_frames: u64,
    pub played_position_frames: u64,
    pub requested_position_frames: Option<u64>,
    pub preparation: Option<DevicePreparation>,
    pub seek_available: bool,
    pub clock_available: bool,
    pub output_stop_acknowledged: bool,
    pub worker_completed: bool,
    pub failure: Option<DeviceFailure>,
    pub teardown_failure: Option<DeviceTeardownFailure>,
    /// Immutable negotiation data shared by owner/application/frontend reads.
    /// This carries no driver/COM ownership; retained snapshots cannot delay close.
    pub output: Option<Arc<OutputInfo>>,
    pub silent_frames: u64,
    pub starvation_frames: u64,
    pub padding_frames: u64,
    pub submitted_content_frames: u64,
}
#[derive(Clone)]
struct Source {
    path: PathBuf,
    format: DecoderFormat,
    session: u64,
    duration_frames: Option<u64>,
    // Retained across decoder recreation. This makes duration reuse depend on
    // a verified filesystem object held against ordinary writes/deletion.
    pin: Option<Arc<SourcePin>>,
}
struct SourcePin {
    identity: crate::import_source::IdentifiedSource,
    _file: std::fs::File,
}
#[derive(Clone, Copy)]
enum Position {
    Exact(u64),
    Consumed { generation: u64, fallback: u64 },
}
impl Position {
    fn resolve(self, clock: (u64, u64)) -> u64 {
        match self {
            Self::Exact(v) => v,
            Self::Consumed {
                generation,
                fallback,
            } => {
                if clock.0 == generation {
                    clock.1
                } else {
                    fallback
                }
            }
        }
    }
}
struct Desired {
    generation: u64,
    source: Option<Source>,
    play: bool,
    position: Position,
    cancel: Arc<AtomicBool>,
    negotiated: Option<(u64, AudioFormat)>,
    closed: bool,
    last_clock: (u64, u64),
    played_position: u64,
    played_floor: u64,
    requested_position: Option<u64>,
    preparation: Option<DevicePreparation>,
    failure: Option<(u64, DeviceFailure)>,
    teardown_failure: Option<DeviceTeardownFailure>,
    output: Option<Arc<OutputInfo>>,
}
struct Shared {
    desired: Mutex<Desired>,
    worker_wake: Condvar,
    output_wake: ControlWake,
    generation: AtomicU64,
    device_generation: AtomicU64,
    state: AtomicU64,
    acknowledged: AtomicU64,
    stop_ack: AtomicU64,
    completed: AtomicU64,
    active: AtomicU64,
    eof: AtomicU64,
    decoder_end: AtomicU64,
    clock_sequence: AtomicU64,
    clock_generation: AtomicU64,
    clock_source_session: AtomicU64,
    position: AtomicU64,
    gain: AtomicU32,
    terminated: AtomicBool,
    silent: AtomicU64,
    starvation: AtomicU64,
    padding: AtomicU64,
    content: AtomicU64,
    #[cfg(test)]
    command_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    terminal_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    decoder_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    duration_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    preparation_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    preparation_steps: AtomicU64,
    #[cfg(test)]
    duration_observed_position: AtomicU64,
    #[cfg(test)]
    panic_decoder: AtomicBool,
    #[cfg(test)]
    publication_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    decoder_eof_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    first_publication: AtomicU64,
    #[cfg(test)]
    abort_count: AtomicU64,
    #[cfg(test)]
    fail_commit: AtomicBool,
    #[cfg(test)]
    idle_wait_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    idle_wait_calls: AtomicU64,
    #[cfg(test)]
    fail_idle_wait: AtomicBool,
}
impl Shared {
    // Preparation owner only. Duration and its identity share the bounded
    // control transaction; render never calls this or touches the decoder.
    fn discover_duration(
        &self,
        generation: u64,
        device_generation: u64,
        source_session: u64,
        cancel: &AtomicBool,
        decoder: &Decoder,
    ) {
        let duration = decoder
            .total_frames_known()
            .then(|| decoder.format().total_frames);
        if duration.is_none() {
            return; // A reopened unknown decoder must not downgrade a discovery.
        }
        #[cfg(test)]
        self.duration_observed_position
            .store(decoder.position(), Ordering::Release);
        #[cfg(test)]
        self.duration_gate.pass();
        let mut desired = self.desired.lock().unwrap_or_else(|e| e.into_inner());
        let state = self.state.load(Ordering::Acquire);
        if desired.generation != generation
            || desired.closed
            || !desired.play
            || cancel.load(Ordering::Acquire)
            || self.terminated.load(Ordering::Acquire)
            || desired.teardown_failure.is_some()
            || desired.negotiated.map(|v| v.0) != Some(device_generation)
            || self.device_generation.load(Ordering::Acquire) != device_generation
            || self.acknowledged.load(Ordering::Acquire) != generation
            || state >> 8 != generation
            || matches!(state as u8, v if v == DeviceState::Error as u8 || v == DeviceState::DeviceLost as u8 || v == DeviceState::Ended as u8 || v == DeviceState::Closed as u8)
        {
            return;
        }
        if let Some(source) = &mut desired.source
            && source.session == source_session
            && source.pin.is_some()
            && source.format.sample_rate == decoder.format().sample_rate
        {
            source.duration_frames = source.duration_frames.or(duration);
        }
    }
    fn preparation(&self, update: DevicePreparation, cancel: &AtomicBool) -> bool {
        #[cfg(test)]
        if update.prefix.is_some() {
            let step = self.preparation_steps.fetch_add(1, Ordering::AcqRel) + 1;
            if step >= 2 {
                self.preparation_gate.pass();
            }
        }
        let mut desired = self.desired.lock().unwrap_or_else(|e| e.into_inner());
        let state = self.state.load(Ordering::Acquire);
        if desired.generation != update.generation
            || desired.closed
            || !desired.play
            || cancel.load(Ordering::Acquire)
            || self.terminated.load(Ordering::Acquire)
            || desired.teardown_failure.is_some()
            || desired.negotiated.map(|v| v.0) != Some(update.device_generation)
            || self.device_generation.load(Ordering::Acquire) != update.device_generation
            || self.acknowledged.load(Ordering::Acquire) != update.generation
            || state >> 8 != update.generation
            || matches!(state as u8, v if v == DeviceState::Error as u8 || v == DeviceState::DeviceLost as u8 || v == DeviceState::Ended as u8 || v == DeviceState::Closing as u8 || v == DeviceState::Closed as u8)
            || !desired.source.as_ref().is_some_and(|source| {
                source.session == update.source_session && source.pin.is_some()
            })
        {
            return false;
        }
        desired.preparation = Some(update);
        desired.requested_position = if update.phase == PreparationPhase::Buffering {
            None
        } else {
            Some(update.target_frame)
        };
        true
    }
    fn observe_played(&self, desired: &mut Desired) {
        if let Some((generation, session, position)) = self.clock_tagged()
            && generation >= desired.played_floor
            && desired
                .source
                .as_ref()
                .is_some_and(|source| source.session == session)
        {
            desired.played_position = position;
        }
    }
    fn state(&self, generation: u64, state: DeviceState) {
        let _ = self
            .state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |v| {
                let terminal = matches!(v as u8, value if value == DeviceState::Error as u8 || value == DeviceState::DeviceLost as u8 || value == DeviceState::Ended as u8 || value == DeviceState::Closed as u8);
                let terminal_update = matches!(state, DeviceState::Error | DeviceState::DeviceLost | DeviceState::Closed);
                (v >> 8 == generation && (!terminal || terminal_update)).then_some((generation << 8) | state as u64)
            });
    }
    fn clock(&self) -> Option<(u64, u64)> {
        self.clock_tagged()
            .map(|(generation, _, position)| (generation, position))
    }
    fn clock_tagged(&self) -> Option<(u64, u64, u64)> {
        for _ in 0..2 {
            let before = self.clock_sequence.load(Ordering::SeqCst);
            if before & 1 != 0 {
                continue;
            }
            let value = (
                self.clock_generation.load(Ordering::SeqCst),
                self.clock_source_session.load(Ordering::SeqCst),
                self.position.load(Ordering::SeqCst),
            );
            if self.clock_sequence.load(Ordering::SeqCst) == before {
                return Some(value);
            }
        }
        None
    }
    fn publish(&self, generation: u64, session: u64, position: u64) {
        self.clock_sequence.fetch_add(1, Ordering::SeqCst);
        self.position.store(position, Ordering::SeqCst);
        self.clock_source_session.store(session, Ordering::SeqCst);
        self.clock_generation.store(generation, Ordering::SeqCst);
        self.clock_sequence.fetch_add(1, Ordering::SeqCst);
    }
    fn wake(&self) {
        self.output_wake.signal();
        // After a failed control-event wait, both owners can wait on this
        // command predicate. A command must wake each owner, not either one.
        self.worker_wake.notify_all();
    }
    fn wait_output_idle(&self) -> Result<(), NativeError> {
        #[cfg(test)]
        {
            self.idle_wait_calls.fetch_add(1, Ordering::AcqRel);
            self.idle_wait_gate.pass();
            if self.fail_idle_wait.swap(false, Ordering::AcqRel) {
                return Err(NativeError::WaitFailed);
            }
        }
        self.output_wake.wait_indefinitely()
    }
    fn wait_worker(&self) {
        let guard = self.desired.lock().unwrap_or_else(|e| e.into_inner());
        drop(
            self.worker_wake
                .wait_timeout(guard, Duration::from_millis(5))
                .unwrap_or_else(|e| e.into_inner()),
        );
    }
    fn fail(&self, generation: u64, failure: DeviceFailure) {
        let mut desired = self.desired.lock().unwrap_or_else(|e| e.into_inner());
        if desired.generation != generation {
            return;
        }
        self.fail_locked(&mut desired, failure);
    }
    fn fail_locked(&self, desired: &mut Desired, failure: DeviceFailure) {
        let generation = desired.generation;
        desired.failure = Some((generation, failure));
        desired.play = false;
        desired.preparation = None;
        desired.requested_position = None;
        desired.cancel.store(true, Ordering::Release);
        self.active.store(u64::MAX, Ordering::Release);
        self.state(
            generation,
            if failure == DeviceFailure::Native(NativeError::DeviceLost) {
                DeviceState::DeviceLost
            } else {
                DeviceState::Error
            },
        );
        self.wake();
    }
    fn continuation(&self, desired: &mut Desired) -> Position {
        if self.acknowledged.load(Ordering::Acquire) == desired.generation {
            if let Some(clock) = self.clock() {
                desired.last_clock = clock;
                Position::Consumed {
                    generation: desired.generation,
                    fallback: desired.position.resolve(clock),
                }
            } else {
                match desired.position {
                    Position::Exact(fallback) => Position::Consumed {
                        generation: desired.generation,
                        fallback,
                    },
                    capture => capture,
                }
            }
        } else {
            desired.position
        }
    }
    fn teardown_failed(&self, failure: DeviceTeardownFailure) {
        let mut desired = self.desired.lock().unwrap_or_else(|e| e.into_inner());
        desired.teardown_failure.get_or_insert(failure);
        // Fail closed even if a newer explicit command arrived during teardown.
        // Its generation/origin survive; the error identifies the old stream.
        desired.play = false;
        desired.preparation = None;
        desired.requested_position = None;
        desired.cancel.store(true, Ordering::Release);
        self.active.store(u64::MAX, Ordering::Release);
        self.state(desired.generation, DeviceState::Error);
        self.wake();
    }
    fn issue(
        &self,
        source: Option<Source>,
        exact: Option<u64>,
        play: bool,
        state: DeviceState,
    ) -> Result<u64, DeviceControlError> {
        let mut desired = self.desired.lock().unwrap_or_else(|e| e.into_inner());
        self.issue_locked(&mut desired, source, exact, play, state)
    }
    // An endpoint event belongs to the stream that captured it. Check the
    // generation and playing intent in the same transaction as publication.
    fn default_changed(&self, generation: u64) -> Result<Option<u64>, DeviceControlError> {
        let mut desired = self.desired.lock().unwrap_or_else(|e| e.into_inner());
        if desired.generation != generation || !desired.play || desired.closed {
            return Ok(None);
        }
        self.issue_locked(&mut desired, None, None, true, DeviceState::StoppingIO)
            .map(Some)
    }
    fn issue_locked(
        &self,
        desired: &mut Desired,
        source: Option<Source>,
        exact: Option<u64>,
        play: bool,
        state: DeviceState,
    ) -> Result<u64, DeviceControlError> {
        if desired.closed {
            return Err(DeviceControlError::Closed);
        }
        if self.terminated.load(Ordering::Acquire) {
            return Err(DeviceControlError::WorkerPanicked);
        }
        if play && let Some(failure) = desired.teardown_failure {
            return Err(DeviceControlError::Teardown(failure));
        }
        #[cfg(test)]
        self.command_gate.pass();
        if play && source.is_none() && desired.source.is_none() {
            return Err(DeviceControlError::NoSource);
        }
        let generation = desired
            .generation
            .checked_add(1)
            .filter(|v| *v < u64::MAX >> 8)
            .ok_or(DeviceControlError::Exhausted)?;
        self.observe_played(desired);
        let replaced = source.is_some();
        if let Some(mut source) = source {
            source.session = NEXT_SOURCE_SESSION
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                    value.checked_add(1)
                })
                .map_err(|_| DeviceControlError::Exhausted)?;
            desired.source = Some(source);
        }
        let position = exact
            .map(Position::Exact)
            .unwrap_or_else(|| self.continuation(desired));
        desired.cancel.store(true, Ordering::Release);
        desired.cancel = Arc::new(AtomicBool::new(false));
        desired.position = position;
        desired.preparation = None;
        desired.requested_position = if play {
            Some(position.resolve(self.clock().unwrap_or(desired.last_clock)))
        } else {
            exact.filter(|_| state == DeviceState::Paused)
        };
        if replaced || state == DeviceState::Stopped {
            desired.played_position = 0;
            desired.played_floor = generation;
        }
        desired.play = play;
        desired.generation = generation;
        desired.negotiated = None;
        self.active.store(u64::MAX, Ordering::Release);
        self.state.store(
            (generation << 8)
                | if desired.teardown_failure.is_some() {
                    DeviceState::Error
                } else {
                    state
                } as u64,
            Ordering::Release,
        );
        self.generation.store(generation, Ordering::Release);
        self.wake();
        Ok(generation)
    }
    fn panic(&self, decoder_exited: bool) {
        #[cfg(test)]
        self.terminal_gate.pass();
        // Terminal publication and command admission own the same generation
        // transaction. No admitted command can erase this terminal result.
        let mut desired = self.desired.lock().unwrap_or_else(|e| e.into_inner());
        self.terminated.store(true, Ordering::Release);
        self.fail_locked(&mut desired, DeviceFailure::WorkerPanicked);
        if decoder_exited {
            self.completed.store(desired.generation, Ordering::Release);
        }
        self.wake();
    }
}

/// Headless real-device owner. Source format is a hint checked against the owning
/// decoder before any PCM is published. Gain starts at zero for safe diagnostics.
/// Join may wait for a nonresponsive storage/native driver; no worker is detached.
pub struct DevicePlayback {
    shared: Arc<Shared>,
    decoder: Option<JoinHandle<()>>,
    output: Option<JoinHandle<()>>,
}
impl DevicePlayback {
    pub fn new(request: OpenRequest) -> Result<Self, DeviceControlError> {
        Self::new_with_conversion(request, ExclusiveConversion::ExactSourceRateAndChannels)
    }
    pub fn new_with_conversion(
        request: OpenRequest,
        policy: ExclusiveConversion,
    ) -> Result<Self, DeviceControlError> {
        Self::with_driver_policy(request, policy, |request, wake| {
            NativeOutput::open(request, wake)
        })
    }
    #[cfg(test)]
    pub(crate) fn with_driver<
        D: Driver + 'static,
        F: Fn(&OpenRequest, ControlWake) -> Result<D, NativeError> + Send + 'static,
    >(
        request: OpenRequest,
        factory: F,
    ) -> Result<Self, DeviceControlError> {
        Self::with_driver_policy(
            request,
            ExclusiveConversion::ExactSourceRateAndChannels,
            factory,
        )
    }
    fn with_driver_policy<
        D: Driver + 'static,
        F: Fn(&OpenRequest, ControlWake) -> Result<D, NativeError> + Send + 'static,
    >(
        request: OpenRequest,
        policy: ExclusiveConversion,
        factory: F,
    ) -> Result<Self, DeviceControlError> {
        if let EndpointPolicy::Pinned(id) = &request.endpoint
            && (id.len() > 16_384 || id.encode_utf16().count() > 4096 || id.contains('\0'))
        {
            return Err(DeviceControlError::InvalidSource);
        }
        let wake = ControlWake::new().map_err(DeviceControlError::Native)?;
        let (producer, consumer) = device_transport::transport(384_000, 32)
            .map_err(|_| DeviceControlError::InvalidSource)?;
        let shared = Arc::new(Shared {
            desired: Mutex::new(Desired {
                generation: 0,
                source: None,
                play: false,
                position: Position::Exact(0),
                cancel: Arc::new(AtomicBool::new(false)),
                negotiated: None,
                closed: false,
                last_clock: (u64::MAX, 0),
                played_position: 0,
                played_floor: 0,
                requested_position: None,
                preparation: None,
                failure: None,
                teardown_failure: None,
                output: None,
            }),
            worker_wake: Condvar::new(),
            output_wake: wake,
            generation: AtomicU64::new(0),
            device_generation: AtomicU64::new(0),
            state: AtomicU64::new(0),
            acknowledged: AtomicU64::new(0),
            stop_ack: AtomicU64::new(0),
            completed: AtomicU64::new(0),
            active: AtomicU64::new(u64::MAX),
            eof: AtomicU64::new(u64::MAX),
            decoder_end: AtomicU64::new(0),
            clock_sequence: AtomicU64::new(0),
            clock_generation: AtomicU64::new(u64::MAX),
            clock_source_session: AtomicU64::new(0),
            position: AtomicU64::new(0),
            gain: AtomicU32::new(0.0f32.to_bits()),
            terminated: AtomicBool::new(false),
            silent: AtomicU64::new(0),
            starvation: AtomicU64::new(0),
            padding: AtomicU64::new(0),
            content: AtomicU64::new(0),
            #[cfg(test)]
            command_gate: Arc::default(),
            #[cfg(test)]
            terminal_gate: Arc::default(),
            #[cfg(test)]
            decoder_gate: Arc::default(),
            #[cfg(test)]
            duration_gate: Arc::default(),
            #[cfg(test)]
            preparation_gate: Arc::default(),
            #[cfg(test)]
            preparation_steps: AtomicU64::new(0),
            #[cfg(test)]
            duration_observed_position: AtomicU64::new(0),
            #[cfg(test)]
            panic_decoder: AtomicBool::new(false),
            #[cfg(test)]
            publication_gate: producer.publication_gate.clone(),
            #[cfg(test)]
            decoder_eof_gate: Arc::default(),
            #[cfg(test)]
            first_publication: AtomicU64::new(0),
            #[cfg(test)]
            abort_count: AtomicU64::new(0),
            #[cfg(test)]
            fail_commit: AtomicBool::new(false),
            #[cfg(test)]
            idle_wait_gate: Arc::default(),
            #[cfg(test)]
            idle_wait_calls: AtomicU64::new(0),
            #[cfg(test)]
            fail_idle_wait: AtomicBool::new(false),
        });
        let owner = shared.clone();
        let output = thread::Builder::new()
            .name("kouphonic-wasapi".into())
            .spawn(move || {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    output_worker(owner.clone(), consumer, request, policy, factory)
                }))
                .is_err()
                {
                    owner.panic(false);
                    owner
                        .stop_ack
                        .store(owner.generation.load(Ordering::Acquire), Ordering::Release);
                }
            })
            .map_err(DeviceControlError::Thread)?;
        let owner = shared.clone();
        let decoder = match thread::Builder::new()
            .name("kouphonic-device-decoder".into())
            .spawn(move || {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    decode_worker(owner.clone(), producer)
                }))
                .is_err()
                {
                    owner.panic(true);
                }
            }) {
            Ok(worker) => worker,
            Err(error) => {
                {
                    let mut desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
                    desired.closed = true;
                    desired.generation = 1;
                }
                shared.generation.store(1, Ordering::Release);
                shared.wake();
                let _ = output.join();
                return Err(DeviceControlError::Thread(error));
            }
        };
        Ok(Self {
            shared,
            decoder: Some(decoder),
            output: Some(output),
        })
    }
    pub fn play(&mut self, path: &Path, format: DecoderFormat) -> Result<u64, DeviceControlError> {
        if !path.is_absolute()
            || path.as_os_str().as_encoded_bytes().len() > crate::import_source::MAX_PATH_BYTES
            || !(8000..=384_000).contains(&format.sample_rate)
            || !(1..=2).contains(&format.channels)
        {
            return Err(DeviceControlError::InvalidSource);
        }
        self.shared.issue(
            Some(Source {
                path: path.into(),
                format,
                session: 0,
                duration_frames: None,
                pin: None,
            }),
            Some(0),
            true,
            DeviceState::StoppingIO,
        )
    }
    pub fn pause(&mut self) -> Result<u64, DeviceControlError> {
        self.shared.issue(None, None, false, DeviceState::Paused)
    }
    pub fn stop(&mut self) -> Result<u64, DeviceControlError> {
        self.shared
            .issue(None, Some(0), false, DeviceState::Stopped)
    }
    pub fn resume(&mut self) -> Result<u64, DeviceControlError> {
        self.shared.issue(None, None, true, DeviceState::StoppingIO)
    }
    /// Replay the same pinned selection; a new Play admission replaces identity.
    pub(crate) fn replay(&mut self) -> Result<u64, DeviceControlError> {
        self.shared
            .issue(None, Some(0), true, DeviceState::StoppingIO)
    }
    pub fn seek(&mut self, frame: u64) -> Result<u64, DeviceControlError> {
        let snapshot = self.snapshot();
        let paused = snapshot.state == DeviceState::Paused;
        let frame = snapshot
            .duration_frames
            .map_or(frame, |total| frame.min(total));
        self.shared.issue(
            None,
            Some(frame),
            !paused,
            if paused {
                DeviceState::Paused
            } else {
                DeviceState::StoppingIO
            },
        )
    }
    /// Applies at the next native submission, including already prepared bytes.
    /// Device-submitted PCM retains its old gain; no immediate mute is promised.
    pub fn set_gain(&self, gain: f32) -> Result<(), DeviceControlError> {
        if !gain.is_finite() || !(0.0..=1.0).contains(&gain) {
            return Err(DeviceControlError::InvalidGain);
        }
        self.shared.gain.store(gain.to_bits(), Ordering::Release);
        self.shared.output_wake.signal();
        Ok(())
    }
    pub fn snapshot(&self) -> DeviceSnapshot {
        let mut desired = self
            .shared
            .desired
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.shared.observe_played(&mut desired);
        let fresh = self.shared.clock();
        if let Some(clock) = fresh {
            desired.last_clock = clock;
        }
        let clock = fresh.unwrap_or(desired.last_clock);
        let generation = desired.generation;
        let state = match self.shared.state.load(Ordering::Acquire) as u8 {
            0 => DeviceState::Stopped,
            1 => DeviceState::Opening,
            2 => DeviceState::Playing,
            3 => DeviceState::Paused,
            4 => DeviceState::StoppingIO,
            5 => DeviceState::Draining,
            6 => DeviceState::Ended,
            7 => DeviceState::DeviceLost,
            8 => DeviceState::Error,
            9 => DeviceState::Closing,
            _ => DeviceState::Closed,
        };
        DeviceSnapshot {
            generation,
            source_session: desired.source.as_ref().map_or(0, |source| source.session),
            duration_frames: desired
                .source
                .as_ref()
                .and_then(|source| source.duration_frames),
            source_sample_rate: desired
                .source
                .as_ref()
                .map_or(0, |source| source.format.sample_rate),
            device_generation: self.shared.device_generation.load(Ordering::Acquire),
            state,
            position_frames: if clock.0 == generation {
                clock.1
            } else {
                desired.position.resolve(clock)
            },
            played_position_frames: desired.played_position,
            requested_position_frames: desired.requested_position,
            preparation: desired.preparation,
            seek_available: !desired.closed
                && !self.shared.terminated.load(Ordering::Acquire)
                && desired.teardown_failure.is_none()
                && desired.source.is_some()
                && (state == DeviceState::Paused
                    || desired.play
                        && matches!(
                            state,
                            DeviceState::Opening
                                | DeviceState::StoppingIO
                                | DeviceState::Playing
                                | DeviceState::Draining
                        )),
            clock_available: self
                .shared
                .clock_tagged()
                .is_some_and(|(clock_gen, session, _)| {
                    clock_gen == generation
                        && desired
                            .source
                            .as_ref()
                            .is_some_and(|source| source.session == session)
                })
                && matches!(state, DeviceState::Playing | DeviceState::Draining),
            output_stop_acknowledged: self.shared.stop_ack.load(Ordering::Acquire) == generation
                && !desired
                    .teardown_failure
                    .is_some_and(DeviceTeardownFailure::release_failed),
            worker_completed: self.shared.completed.load(Ordering::Acquire) >= generation,
            failure: desired.failure.filter(|f| f.0 == generation).map(|f| f.1),
            teardown_failure: desired.teardown_failure,
            output: desired.output.clone(),
            silent_frames: self.shared.silent.load(Ordering::Acquire),
            starvation_frames: self.shared.starvation.load(Ordering::Acquire),
            padding_frames: self.shared.padding.load(Ordering::Acquire),
            submitted_content_frames: self.shared.content.load(Ordering::Acquire),
        }
    }
    pub fn request_close(&mut self) {
        let mut desired = self
            .shared
            .desired
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if desired.closed {
            return;
        }
        desired.closed = true;
        desired.play = false;
        desired.preparation = None;
        desired.requested_position = None;
        desired.cancel.store(true, Ordering::Release);
        desired.generation += 1;
        self.shared.active.store(u64::MAX, Ordering::Release);
        self.shared.state.store(
            (desired.generation << 8) | DeviceState::Closing as u64,
            Ordering::Release,
        );
        self.shared
            .generation
            .store(desired.generation, Ordering::Release);
        self.shared.wake();
    }
    /// Actual thread completion, independent of output acknowledgment or command counters.
    pub(crate) fn workers_finished(&self) -> bool {
        self.output.as_ref().is_none_or(JoinHandle::is_finished)
            && self.decoder.as_ref().is_none_or(JoinHandle::is_finished)
    }
    #[cfg(test)]
    pub(crate) fn preparation_gate(&self) -> Arc<super::test_hooks::Gate> {
        self.shared.preparation_gate.clone()
    }
    #[cfg(test)]
    pub(crate) fn decoder_gate(&self) -> Arc<super::test_hooks::Gate> {
        self.shared.decoder_gate.clone()
    }
    pub fn join(mut self) -> Result<(), DeviceControlError> {
        self.request_close();
        self.join_workers()
    }
    pub(crate) fn join_with_snapshot(mut self) -> (DeviceSnapshot, Result<(), DeviceControlError>) {
        self.request_close();
        let result = self.join_workers();
        (self.snapshot(), result)
    }
    fn join_workers(&mut self) -> Result<(), DeviceControlError> {
        let mut failed = false;
        if let Some(worker) = self.output.take() {
            failed |= worker.join().is_err();
        }
        if let Some(worker) = self.decoder.take() {
            failed |= worker.join().is_err();
        }
        // Both owners have actually joined. Final close publication cannot
        // depend on which worker observed the last generation before exiting.
        let desired = self
            .shared
            .desired
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.shared
            .completed
            .store(desired.generation, Ordering::Release);
        self.shared
            .stop_ack
            .store(desired.generation, Ordering::Release);
        self.shared.state(desired.generation, DeviceState::Closed);
        if failed || self.shared.terminated.load(Ordering::Acquire) {
            Err(DeviceControlError::WorkerPanicked)
        } else if let Some(failure) = desired.teardown_failure {
            Err(DeviceControlError::Teardown(failure))
        } else {
            Ok(())
        }
    }
}
impl Drop for DevicePlayback {
    fn drop(&mut self) {
        self.request_close();
        let _ = self.join_workers();
    }
}

fn decode_worker(shared: Arc<Shared>, mut producer: DeviceProducer) {
    let mut handled = 0;
    loop {
        let next = {
            let mut desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
            while desired.generation == handled && !desired.closed {
                desired = shared
                    .worker_wake
                    .wait(desired)
                    .unwrap_or_else(|e| e.into_inner());
            }
            if desired.closed {
                break;
            }
            if shared.acknowledged.load(Ordering::Acquire) != desired.generation {
                drop(desired);
                shared.wait_worker();
                continue;
            }
            let Some(clock) = shared.clock() else {
                drop(desired);
                shared.wait_worker();
                continue;
            };
            handled = desired.generation;
            let origin = desired.position.resolve(clock);
            desired.position = Position::Exact(origin);
            if desired.play {
                desired
                    .source
                    .clone()
                    .zip(desired.negotiated.map(|v| v.1))
                    .map(|(source, format)| {
                        (
                            source,
                            format,
                            origin,
                            desired.cancel.clone(),
                            shared.device_generation.load(Ordering::Acquire),
                        )
                    })
            } else {
                None
            }
        };
        #[cfg(test)]
        if next.is_some() {
            shared.decoder_gate.pass();
            assert!(
                !shared.panic_decoder.load(Ordering::Acquire),
                "injected decoder owner panic"
            );
        }
        let Some((source, target, origin, cancel, device_gen)) = next else {
            shared.completed.store(handled, Ordering::Release);
            continue;
        };
        let result = (|| -> Result<(), DeviceFailure> {
            // All identity I/O stays on preparation. An existing session pin
            // remains alive while paused/stopped; a new admission resets it.
            let pin = match source.pin.clone() {
                Some(pin) => pin,
                None => {
                    let identity = crate::import_source::identify(&source.path)
                        .map_err(|_| DeviceFailure::Source(super::PlaybackFailure::Storage))?;
                    let file = crate::import_source::open_verified(&identity)
                        .map_err(|_| DeviceFailure::Source(super::PlaybackFailure::Storage))?;
                    Arc::new(SourcePin {
                        identity,
                        _file: file,
                    })
                }
            };
            {
                let mut desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
                if desired.generation != handled
                    || desired.closed
                    || !desired.play
                    || cancel.load(Ordering::Acquire)
                    || shared.terminated.load(Ordering::Acquire)
                {
                    return Ok(());
                }
                if let Some(current) = &mut desired.source
                    && current.session == source.session
                {
                    current.pin = Some(pin.clone());
                } else {
                    return Ok(());
                }
            }
            // Keep the exact pin alive until the decoder owns its newly checked
            // read handle. A changed path cannot silently replace this selection.
            let mut decoder = Decoder::open_source(&pin.identity, cancel.clone())
                .map_err(|e| DeviceFailure::Source(e.into()))?;
            drop(pin);
            if decoder.format().sample_rate != source.format.sample_rate
                || decoder.format().channels != source.format.channels
                || decoder.format().bits_per_sample != source.format.bits_per_sample
            {
                return Err(DeviceFailure::Source(
                    super::PlaybackFailure::FormatMismatch,
                ));
            }
            shared.discover_duration(handled, device_gen, source.session, &cancel, &decoder);
            let mut observed_duration = decoder
                .total_frames_known()
                .then(|| decoder.format().total_frames);
            let mut update = DevicePreparation {
                generation: handled,
                device_generation: device_gen,
                source_session: source.session,
                target_frame: origin,
                phase: PreparationPhase::Opening,
                prefix: None,
                io: decoder.work().io,
            };
            if !shared.preparation(update, &cancel) {
                return Ok(());
            }
            if origin != 0 {
                loop {
                    let progress = decoder
                        .prepare_seek_step(origin)
                        .map_err(|e| DeviceFailure::Source(e.into()))?;
                    update.phase = if progress.ready {
                        PreparationPhase::Positioning
                    } else {
                        PreparationPhase::Preparing
                    };
                    update.prefix = Some(progress);
                    update.io = decoder.work().io;
                    if !shared.preparation(update, &cancel) {
                        return Ok(());
                    }
                    if progress.ready {
                        break;
                    }
                }
                decoder
                    .seek_frame(origin)
                    .map_err(|e| DeviceFailure::Source(e.into()))?;
            }
            update.phase = PreparationPhase::Buffering;
            update.io = decoder.work().io;
            if !shared.preparation(update, &cancel) {
                return Ok(());
            }
            let limits = conversion_limits(source.format.sample_rate, target.sample_rate)?;
            let conversion_frames = limits.max_output_frames;
            let mut converter = Converter::new(
                AudioFormat::float32(source.format.sample_rate, source.format.channels, 0),
                target,
                limits,
            )
            .map_err(|_| DeviceFailure::Conversion)?;
            let prepared_align = usize::from(target.channels) * size_of::<f32>();
            // Configuration is permitted only after the prior producer finished
            // and the output owner recycled every old-generation payload.
            while producer
                .configure(target.sample_rate, prepared_align)
                .is_err()
            {
                if cancel.load(Ordering::Acquire) {
                    return Ok(());
                }
                shared.wait_worker();
            }
            let mut input =
                vec![0.0; limits.max_input_frames * usize::from(source.format.channels)]
                    .into_boxed_slice();
            // Accumulate several bounded conversion calls per reserved slot.
            // Keep the existing roughly 50ms publication goal independently of
            // conversion batch size. Pending storage holds the full admitted
            // converter output, including a tail split across transport slots.
            let mut converted = vec![0u8; converter.max_prepared_bytes()].into_boxed_slice();
            let align = prepared_align;
            let chunk_goal = (target.sample_rate as usize / 20).clamp(1, OUTPUT_FRAMES);
            let mut pending_frames = 0;
            let mut pending_offset = 0;
            let mut ended = false;
            let mut position = origin;
            loop {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                if producer
                    .limits()
                    .frame_cap
                    .saturating_sub(producer.outstanding_frames())
                    < conversion_frames
                {
                    shared.wait_worker();
                    continue;
                }
                let write = producer.prepare(|bytes| -> Result<(usize, usize), DeviceFailure> {
                    let goal = chunk_goal.min(bytes.len() / align);
                    let mut frames = 0;
                    while frames < goal && !cancel.load(Ordering::Acquire) {
                        if pending_offset == pending_frames {
                            pending_offset = 0;
                            pending_frames = if ended {
                                converter.drain_prepared(&mut converted)
                            } else {
                                let count = decoder
                                    .read(&mut input)
                                    .map_err(|e| DeviceFailure::Source(e.into()))?;
                                // EOF can be discovered inside a nonzero final read.
                                let format = decoder.format();
                                let duration =
                                    decoder.total_frames_known().then_some(format.total_frames);
                                if duration != observed_duration {
                                    shared.discover_duration(
                                        handled,
                                        device_gen,
                                        source.session,
                                        &cancel,
                                        &decoder,
                                    );
                                    observed_duration = duration;
                                }
                                position += count as u64;
                                if count == 0 {
                                    ended = true;
                                    converter.drain_prepared(&mut converted)
                                } else {
                                    converter.prepare(
                                        &input[..count * usize::from(source.format.channels)],
                                        &mut converted,
                                    )
                                }
                            }
                            .map_err(|_| DeviceFailure::Conversion)?;
                            if pending_frames == 0 {
                                if converter.is_drained() {
                                    break;
                                }
                                continue;
                            }
                        }
                        let copy = (goal - frames).min(pending_frames - pending_offset);
                        bytes[frames * align..(frames + copy) * align].copy_from_slice(
                            &converted[pending_offset * align..(pending_offset + copy) * align],
                        );
                        frames += copy;
                        pending_offset += copy;
                    }
                    Ok((frames, frames * align))
                });
                match write {
                    Ok(0) if ended && converter.is_drained() => {
                        #[cfg(test)]
                        shared.decoder_eof_gate.pass();
                        let mut desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
                        if desired.generation != handled
                            || desired.closed
                            || !desired.play
                            || cancel.load(Ordering::Acquire)
                            || shared.terminated.load(Ordering::Acquire)
                        {
                            break;
                        }
                        desired.preparation = None;
                        desired.requested_position = None;
                        shared.decoder_end.store(position, Ordering::Release);
                        shared.eof.store(handled, Ordering::Release);
                        shared.state(handled, DeviceState::Draining);
                        shared.wake();
                        break;
                    }
                    Ok(frames) => {
                        if frames != 0 {
                            let mut desired =
                                shared.desired.lock().unwrap_or_else(|e| e.into_inner());
                            if desired.generation != handled
                                || desired.closed
                                || !desired.play
                                || cancel.load(Ordering::Acquire)
                                || shared.terminated.load(Ordering::Acquire)
                                || desired.teardown_failure.is_some()
                                || desired.negotiated.map(|v| v.0) != Some(device_gen)
                                || shared.device_generation.load(Ordering::Acquire) != device_gen
                                || shared.acknowledged.load(Ordering::Acquire) != handled
                            {
                                drop(desired);
                                #[cfg(test)]
                                shared.abort_count.fetch_add(1, Ordering::Release);
                                producer.abort_prepared();
                                break;
                            }
                            #[cfg(test)]
                            {
                                producer.fail_commit =
                                    shared.fail_commit.swap(false, Ordering::AcqRel);
                            }
                            if producer.commit_prepared(handled, device_gen).is_err() {
                                drop(desired);
                                #[cfg(test)]
                                shared.abort_count.fetch_add(1, Ordering::Release);
                                producer.abort_prepared();
                                return Err(DeviceFailure::Transport);
                            }
                            #[cfg(test)]
                            let _ = shared.first_publication.compare_exchange(
                                0,
                                handled,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            );
                            // Publication clears only the matching request's progress.
                            desired.preparation = None;
                            shared.active.store(handled, Ordering::Release);
                            shared.state(handled, DeviceState::Playing);
                            shared.output_wake.signal();
                        }
                    }
                    Err(device_transport::WriteError::Full) => shared.wait_worker(),
                    Err(device_transport::WriteError::Fill(error)) => return Err(error),
                    Err(_) => return Err(DeviceFailure::Transport),
                }
            }
            Ok(())
        })();
        producer.abort_prepared();
        if !cancel.load(Ordering::Acquire)
            && let Err(error) = result
        {
            shared.fail(handled, error);
        }
        shared.completed.store(handled, Ordering::Release);
        shared.wake();
    }
    let generation = shared.generation.load(Ordering::Acquire);
    shared.completed.store(generation, Ordering::Release);
    if shared.stop_ack.load(Ordering::Acquire) == generation {
        shared.state(generation, DeviceState::Closed);
    }
    shared.wake();
}

pub(crate) trait Driver {
    fn info(&self) -> &OutputInfo;
    fn start(&mut self) -> Result<(), NativeError>;
    fn halt(&mut self) -> Result<(), NativeError>;
    fn padding(&self) -> Result<u32, NativeError>;
    fn available_frames(&self) -> Result<u32, NativeError>;
    fn clock(&self) -> Result<NativeClock, NativeError>;
    fn write(&mut self, frames: u32, bytes: &[u8], silent: bool) -> Result<(), NativeError>;
    fn wait(&self, timeout: u32) -> Result<(), NativeError>;
    fn events(&self) -> NativeEventFlags;
    fn close(self) -> Result<(), NativeError>;
}
impl Driver for NativeOutput {
    fn info(&self) -> &OutputInfo {
        NativeOutput::info(self)
    }
    fn start(&mut self) -> Result<(), NativeError> {
        NativeOutput::start(self)
    }
    fn halt(&mut self) -> Result<(), NativeError> {
        NativeOutput::halt(self)
    }
    fn padding(&self) -> Result<u32, NativeError> {
        NativeOutput::padding(self)
    }
    fn available_frames(&self) -> Result<u32, NativeError> {
        NativeOutput::available_frames(self)
    }
    fn clock(&self) -> Result<NativeClock, NativeError> {
        NativeOutput::clock(self)
    }
    fn write(&mut self, frames: u32, bytes: &[u8], silent: bool) -> Result<(), NativeError> {
        NativeOutput::write(self, frames, bytes, silent)
    }
    fn wait(&self, timeout: u32) -> Result<(), NativeError> {
        NativeOutput::wait(self, timeout).map(|_| ())
    }
    fn events(&self) -> NativeEventFlags {
        NativeOutput::events(self)
    }
    fn close(self) -> Result<(), NativeError> {
        NativeOutput::close(self)
    }
}
struct Timeline {
    ledger: ClockLedger,
    clock_origin: u64,
    source_origin: u64,
    source_rate: u32,
    output_rate: u32,
    last_played: u64,
    last_source: u64,
    source_session: u64,
    started: bool,
}
impl Timeline {
    // Clock must precede padding. Return that same padding observation for
    // optional capacity reuse before this owner performs any further write.
    fn update<D: Driver>(
        &mut self,
        driver: &D,
        shared: &Shared,
        generation: u64,
    ) -> Result<u32, DeviceFailure> {
        let clock = driver.clock().map_err(DeviceFailure::Native)?;
        // QPC identifies the raw sample; no speculative wall-clock extrapolation.
        let _sample_qpc_100ns = clock.qpc_100ns;
        if clock.frequency == 0 || clock.position < self.clock_origin {
            return Err(DeviceFailure::Transport);
        }
        let hardware = ((u128::from(clock.position - self.clock_origin)
            * u128::from(self.output_rate))
            / u128::from(clock.frequency))
        .min(u128::from(u64::MAX)) as u64;
        let padding = driver.padding().map_err(DeviceFailure::Native)?;
        let played = hardware
            .min(
                self.ledger
                    .submitted_frames()
                    .saturating_sub(u64::from(padding)),
            )
            .max(self.last_played);
        let content = self
            .ledger
            .consumed(played)
            .map_err(|_| DeviceFailure::Transport)?;
        let source = self.source_origin.saturating_add(
            ((u128::from(content) * u128::from(self.source_rate)) / u128::from(self.output_rate))
                .min(u128::from(u64::MAX)) as u64,
        );
        self.last_played = played;
        self.last_source = source;
        if self.started {
            shared.publish(generation, self.source_session, source);
        }
        Ok(padding)
    }
}

fn available_for_iteration<D: Driver>(
    driver: &D,
    queued: usize,
    observed_padding: Option<u32>,
) -> Result<u32, NativeError> {
    if driver.info().actual_mode == OutputMode::Shared
        && queued != 0
        && let Some(padding) = observed_padding
    {
        // Only one writer owns this stream. Before its next write, consumption
        // can reduce padding, so earlier padding gives conservative capacity.
        // Empty/startup paths retain fresh observations; Exclusive retains its
        // independently acquired event credit. Never retain this across writes.
        Ok(driver.info().buffer_frames.saturating_sub(padding))
    } else {
        driver.available_frames()
    }
}
fn finish<D: Driver>(
    driver: Option<D>,
    timeline: &mut Option<Timeline>,
    shared: &Shared,
    generation: u64,
) -> Option<DeviceTeardownFailure> {
    let mut timeline = timeline.take();
    if let Some(mut driver) = driver {
        let halt_error = driver.halt().err();
        let clock_error = if let Some(timeline) = timeline.as_mut() {
            timeline.update(&driver, shared, generation).err()
        } else {
            None
        };
        let close_error = driver.close().err();
        if halt_error.is_some() || clock_error.is_some() || close_error.is_some() {
            return Some(DeviceTeardownFailure {
                stream_generation: generation,
                halt_error,
                clock_error,
                close_error,
            });
        }
    }
    None
}
fn output_worker<D: Driver, F: Fn(&OpenRequest, ControlWake) -> Result<D, NativeError>>(
    shared: Arc<Shared>,
    mut consumer: DeviceConsumer,
    request: OpenRequest,
    policy: ExclusiveConversion,
    factory: F,
) {
    let mut handled = 0;
    let mut driver: Option<D> = None;
    let mut timeline = None;
    let mut running = false;
    let mut idle_wait_failure = None;
    let mut staging = RenderStaging::default();
    loop {
        let generation = shared.generation.load(Ordering::Acquire);
        if generation != handled {
            if let Some(failure) = finish(driver.take(), &mut timeline, &shared, handled) {
                shared.teardown_failed(failure);
            }
            running = false;
            consumer.discard_all();
            let next = {
                let desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
                (
                    desired.generation,
                    desired.closed,
                    desired.play,
                    desired.source.clone(),
                    desired.position,
                )
            };
            handled = next.0;
            if next.1 {
                shared.stop_ack.store(handled, Ordering::Release);
                shared.acknowledged.store(handled, Ordering::Release);
                shared.worker_wake.notify_one();
                if shared.completed.load(Ordering::Acquire) >= handled {
                    shared.state(handled, DeviceState::Closed);
                }
                break;
            }
            if let Some(error) = idle_wait_failure {
                // Never reacquire output after its independent wake failed.
                // Publish once per command, preserving Stop/Close fences.
                shared.fail(handled, DeviceFailure::Native(error));
            } else if next.2
                && let Some(source) = next.3
            {
                shared.state(handled, DeviceState::Opening);
                let opened = (|| -> Result<Timeline, DeviceFailure> {
                    // Retain acquired ownership through every admission check so
                    // rejected/stale opens use recorded teardown, not just Drop.
                    let device = driver.insert(
                        factory(&request, shared.output_wake.clone())
                            .map_err(DeviceFailure::Native)?,
                    );
                    let info = device.info();
                    let target = info.format;
                    if request.mode == OutputMode::Exclusive
                        && policy == ExclusiveConversion::ExactSourceRateAndChannels
                        && (target.sample_rate != source.format.sample_rate
                            || target.channels != source.format.channels)
                    {
                        return Err(DeviceFailure::Native(NativeError::UnsupportedFormat));
                    }
                    staging.configure(info)?;
                    let clock = device.clock().map_err(DeviceFailure::Native)?;
                    let origin = next.4.resolve(shared.clock().unwrap_or((u64::MAX, 0)));
                    let timeline = Timeline {
                        ledger: ClockLedger::new(),
                        clock_origin: clock.position,
                        source_origin: origin,
                        source_rate: source.format.sample_rate,
                        output_rate: target.sample_rate,
                        last_played: 0,
                        last_source: origin,
                        source_session: source.session,
                        started: false,
                    };
                    let mut desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
                    if desired.generation != handled || desired.closed {
                        return Err(DeviceFailure::Transport);
                    }
                    let device_gen = shared
                        .device_generation
                        .load(Ordering::Acquire)
                        .checked_add(1)
                        .ok_or(DeviceFailure::Transport)?;
                    shared
                        .device_generation
                        .store(device_gen, Ordering::Release);
                    desired.negotiated = Some((device_gen, target));
                    desired.output = Some(Arc::new(info.clone()));
                    Ok(timeline)
                })();
                match opened {
                    Ok(time) => timeline = Some(time),
                    Err(error) => {
                        shared.fail(handled, error);
                        // No timeline was admitted. Keep the opening failure
                        // separate from cleanup, including after supersession.
                        if let Some(failure) =
                            finish(driver.take(), &mut timeline, &shared, handled)
                        {
                            shared.teardown_failed(failure);
                        }
                    }
                }
            }
            shared.stop_ack.store(
                if driver.is_none() { handled } else { u64::MAX },
                Ordering::Release,
            );
            shared.acknowledged.store(handled, Ordering::Release);
            shared.worker_wake.notify_one();
        }
        let device_gen = shared.device_generation.load(Ordering::Acquire);
        consumer.discard_stale(handled, device_gen);
        let Some(device) = driver.as_mut() else {
            if idle_wait_failure.is_some() {
                // No native output exists. The desired mutex synchronizes the
                // predicate with commands, including commands before this wait.
                let mut desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
                while desired.generation == handled && !desired.closed {
                    desired = shared
                        .worker_wake
                        .wait(desired)
                        .unwrap_or_else(|e| e.into_inner());
                }
            } else if let Err(error) = shared.wait_output_idle() {
                idle_wait_failure = Some(error);
                shared.fail(handled, DeviceFailure::Native(error));
            }
            continue;
        };
        let flags = device.events();
        if flags.lost {
            shared.fail(handled, DeviceFailure::Native(NativeError::DeviceLost));
        } else if flags.default_changed && request.endpoint == EndpointPolicy::Default {
            let _ = shared.default_changed(handled);
            continue;
        }
        // Source failures and cancellation stop the real device even if events
        // cease. This path samples the stopped hardware clock before reset.
        if shared.active.load(Ordering::Acquire) != handled
            && (shared.state.load(Ordering::Acquire) as u8 == DeviceState::Error as u8
                || shared.state.load(Ordering::Acquire) as u8 == DeviceState::DeviceLost as u8)
        {
            if let Some(failure) = finish(driver.take(), &mut timeline, &shared, handled) {
                shared.teardown_failed(failure);
            }
            running = false;
            consumer.discard_all();
            shared.stop_ack.store(handled, Ordering::Release);
            continue;
        }
        let result = (|| -> Result<bool, DeviceFailure> {
            let time = timeline.as_mut().ok_or(DeviceFailure::Transport)?;
            let observed_padding = if running {
                Some(time.update(device, &shared, handled)?)
            } else {
                None
            };
            let eof = shared.eof.load(Ordering::Acquire) == handled;
            if eof && consumer.is_empty() {
                if time.last_played >= time.ledger.submitted_frames()
                    && device.padding().map_err(DeviceFailure::Native)? == 0
                {
                    shared.publish(
                        handled,
                        time.source_session,
                        shared.decoder_end.load(Ordering::Acquire),
                    );
                    shared.state(handled, DeviceState::Ended);
                    return Ok(true);
                }
                device.wait(100).map_err(DeviceFailure::Native)?;
                return Ok(false);
            }
            if shared.active.load(Ordering::Acquire) != handled {
                device.wait(20).map_err(DeviceFailure::Native)?;
                return Ok(false);
            }
            let queued = consumer.outstanding_frames();
            let prebuffer = (device.info().buffer_frames as usize)
                .min(device.info().format.sample_rate as usize / 10)
                .min(OUTPUT_FRAMES * device_transport::MAX_BLOCKS);
            if !running && !eof && queued < prebuffer {
                device.wait(20).map_err(DeviceFailure::Native)?;
                return Ok(false);
            }
            let available = available_for_iteration(device, queued, observed_padding)
                .map_err(DeviceFailure::Native)? as usize;
            // Shared can submit a content-only partial region. Leave spare
            // capacity for the next worker block instead of padding each one.
            // A fully empty running endpoint gets explicit starvation silence.
            let frames = if device.info().actual_mode == OutputMode::Shared {
                if queued != 0 {
                    available.min(queued)
                } else if !running || device.padding().map_err(DeviceFailure::Native)? != 0 {
                    0
                } else {
                    available
                }
            } else {
                available
            };
            if frames != 0 {
                let align = device
                    .info()
                    .format
                    .frame_bytes()
                    .map_err(|_| DeviceFailure::Conversion)?;
                let bytes = frames
                    .checked_mul(align)
                    .filter(|v| *v <= staging.native.len())
                    .ok_or(DeviceFailure::Transport)?;
                let prepared_align = usize::from(device.info().format.channels) * size_of::<f32>();
                let prepared_bytes = frames
                    .checked_mul(prepared_align)
                    .filter(|v| *v <= staging.prepared.len())
                    .ok_or(DeviceFailure::Transport)?;
                let report = consumer.copy_into(
                    &mut staging.prepared[..prepared_bytes],
                    frames,
                    prepared_align,
                    handled,
                    device_gen,
                );
                if report.invalid_output || report.transport_invariant {
                    return Err(DeviceFailure::Transport);
                }
                if shared.generation.load(Ordering::Acquire) != handled {
                    return Ok(false);
                }
                let gain = f32::from_bits(shared.gain.load(Ordering::Acquire));
                // Preserve preparation headroom until current gain, then perform
                // the only final representable clip and integer quantization.
                render_content_prefix(
                    &staging.prepared[..prepared_bytes],
                    device.info().format,
                    gain,
                    &mut staging.native[..bytes],
                    report.content_frames,
                )?;
                device
                    .write(
                        frames as u32,
                        &staging.native[..bytes],
                        report.content_frames == 0 || gain == 0.0,
                    )
                    .map_err(DeviceFailure::Native)?;
                // A failed native submission must never enter the audible
                // timeline. Ledger failure after a write stops visibly and
                // retains the last conservative position.
                time.ledger
                    .append(report.content_frames, frames)
                    .map_err(|_| DeviceFailure::Transport)?;
                shared
                    .content
                    .fetch_add(report.content_frames as u64, Ordering::Relaxed);
                shared
                    .silent
                    .fetch_add(report.silent_frames as u64, Ordering::Relaxed);
                if eof || !running {
                    shared
                        .padding
                        .fetch_add(report.silent_frames as u64, Ordering::Relaxed);
                } else {
                    shared
                        .starvation
                        .fetch_add(report.silent_frames as u64, Ordering::Relaxed);
                }
                shared.worker_wake.notify_one();
                if !running {
                    device.start().map_err(DeviceFailure::Native)?;
                    running = true;
                    time.started = true;
                    shared.state(
                        handled,
                        if eof {
                            DeviceState::Draining
                        } else {
                            DeviceState::Playing
                        },
                    );
                }
            }
            device.wait(100).map_err(DeviceFailure::Native)?;
            Ok(false)
        })();
        match result {
            Ok(true) => {
                let final_position = shared.decoder_end.load(Ordering::Acquire);
                let final_session = timeline.as_ref().map_or(0, |v| v.source_session);
                let closed = finish(driver.take(), &mut timeline, &shared, handled);
                shared.publish(handled, final_session, final_position);
                running = false;
                shared.active.store(u64::MAX, Ordering::Release);
                shared.stop_ack.store(handled, Ordering::Release);
                if let Some(failure) = closed {
                    shared.teardown_failed(failure);
                }
            }
            Err(error) => shared.fail(handled, error),
            Ok(false) => {}
        }
    }
}

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
