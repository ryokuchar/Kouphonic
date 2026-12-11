use super::{
    decoder::{Decoder, DecoderError},
    pcm::{self, PcmConfig, PcmConsumer, PcmProducer, RenderReport, WriteError},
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PlaybackState {
    Stopped,
    Opening,
    Playing,
    Paused,
    StoppingIO,
    Draining,
    Ended,
    Error,
    Closing,
    Closed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackError {
    InvalidPath,
    NoTrack,
    Closed,
    GenerationExhausted,
    WorkerPanicked,
    InvalidGain,
}
#[derive(Debug)]
pub enum PlaybackCreateError {
    Buffer(pcm::PcmConfigError),
    Thread(std::io::Error),
}
impl From<pcm::PcmConfigError> for PlaybackCreateError {
    fn from(error: pcm::PcmConfigError) -> Self {
        Self::Buffer(error)
    }
}
impl std::fmt::Display for PlaybackCreateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Buffer(error) => write!(f, "Invalid bounded PCM configuration: {error:?}"),
            Self::Thread(error) => write!(f, "Playback worker creation failed: {error}"),
        }
    }
}
impl std::error::Error for PlaybackCreateError {}
#[derive(Clone, Copy, Debug)]
pub struct Snapshot {
    pub generation: u64,
    pub state: PlaybackState,
    pub position_frames: u64,
    /// False means position display used the last coherent pair/logical origin.
    pub clock_available: bool,
    pub output_stop_acknowledged: bool,
    pub worker_completed: bool,
    pub source_failed: bool,
    pub format_mismatch: bool,
    pub failure: Option<PlaybackFailure>,
}
/// Fixed-size diagnostic categories; no private paths/native text are retained.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PlaybackFailure {
    Unsupported = 1,
    InvalidInput,
    Storage,
    Limit,
    Native,
    NativeVersion,
    Exhausted,
    FormatMismatch,
    Transport,
    WorkerPanicked,
}
impl From<DecoderError> for PlaybackFailure {
    fn from(error: DecoderError) -> Self {
        match error {
            DecoderError::Unsupported(_) => Self::Unsupported,
            DecoderError::Invalid(_) => Self::InvalidInput,
            DecoderError::Io(_) => Self::Storage,
            DecoderError::Limit(_) => Self::Limit,
            DecoderError::Native(ffmpeg_next::Error::InvalidData) => Self::InvalidInput,
            DecoderError::Native(ffmpeg_next::Error::DecoderNotFound) => Self::Unsupported,
            DecoderError::Native(ffmpeg_next::Error::Other { errno: 12 }) => Self::Exhausted,
            DecoderError::Native(_) | DecoderError::Canceled => Self::Native,
            DecoderError::NativeVersion => Self::NativeVersion,
        }
    }
}
struct Request {
    path: PathBuf,
    position: Position,
    cancel: Arc<AtomicBool>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Position {
    Exact(u64),
    Consumed { generation: u64, fallback: u64 },
}
impl Position {
    fn resolve(self, clock: (u64, u64)) -> u64 {
        match self {
            Self::Exact(frame) => frame,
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
    fn fallback(self) -> u64 {
        match self {
            Self::Exact(frame)
            | Self::Consumed {
                fallback: frame, ..
            } => frame,
        }
    }
}
struct Desired {
    generation: u64,
    request: Option<Request>,
    position: Position,
    // Display-only fallback. Final worker origin resolution never uses it.
    last_clock: (u64, u64),
    closed: bool,
}
struct Shared {
    desired: Mutex<Desired>,
    wake: Condvar,
    generation: AtomicU64,
    state: AtomicU64,
    active: AtomicU64,
    acknowledged: AtomicU64,
    stop_acknowledged: AtomicU64,
    completed: AtomicU64,
    eof: AtomicU64,
    position: AtomicU64,
    clock_generation: AtomicU64,
    clock_sequence: AtomicU64,
    gain: AtomicU32,
    failed: AtomicU64,
    mismatch: AtomicU64,
    failure: AtomicU64,
    terminated: AtomicBool,
    #[cfg(test)]
    hold_worker: AtomicBool,
    #[cfg(test)]
    worker_held: AtomicBool,
    #[cfg(test)]
    reset_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    activation_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    clock_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    clock_pair_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    eof_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    publication_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    panic_worker: AtomicBool,
    #[cfg(test)]
    position_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    activation_lock_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    capture_gate: Arc<super::test_hooks::Gate>,
    #[cfg(test)]
    force_clock_unavailable: AtomicBool,
    #[cfg(test)]
    clock_waiting: AtomicBool,
    #[cfg(test)]
    first_publication: AtomicU64,
    #[cfg(test)]
    abort_count: AtomicU64,
    #[cfg(test)]
    fail_commit: AtomicBool,
    #[cfg(test)]
    decoder_eof_gate: Arc<super::test_hooks::Gate>,
}
impl Shared {
    fn failure(&self, generation: u64, reason: PlaybackFailure) {
        self.failure
            .store((generation << 8) | reason as u64, Ordering::Release);
        self.failed.store(generation, Ordering::Release);
    }
    fn terminal_unwind(&self) {
        let mut desired = self.desired.lock().unwrap_or_else(|e| e.into_inner());
        desired.request = None;
        self.terminated.store(true, Ordering::Release);
        self.active.store(u64::MAX, Ordering::Release);
        self.failure(desired.generation, PlaybackFailure::WorkerPanicked);
        self.completed.store(desired.generation, Ordering::Release);
        self.state(
            desired.generation,
            if desired.closed {
                PlaybackState::Closed
            } else {
                PlaybackState::Error
            },
        );
        self.wake.notify_one();
    }
    // Only the single output owner writes this pair. Readers may retry; the
    // render writer performs a fixed number of atomics and never waits.
    fn publish_clock(&self, generation: u64, position: u64) {
        self.clock_sequence.fetch_add(1, Ordering::SeqCst);
        self.position.store(position, Ordering::SeqCst);
        #[cfg(test)]
        self.clock_pair_gate.pass();
        self.clock_generation.store(generation, Ordering::SeqCst);
        self.clock_sequence.fetch_add(1, Ordering::SeqCst);
    }
    fn try_clock(&self) -> Option<(u64, u64)> {
        #[cfg(test)]
        if self.force_clock_unavailable.load(Ordering::Acquire) {
            return None;
        }
        for _ in 0..2 {
            let before = self.clock_sequence.load(Ordering::SeqCst);
            if before & 1 != 0 {
                continue;
            }
            let generation = self.clock_generation.load(Ordering::SeqCst);
            let position = self.position.load(Ordering::SeqCst);
            if self.clock_sequence.load(Ordering::SeqCst) == before {
                return Some((generation, position));
            }
        }
        None
    }
    fn read_clock(&self, desired: &mut Desired) -> Option<(u64, u64)> {
        let clock = self.try_clock();
        if let Some(clock) = clock {
            desired.last_clock = clock;
        }
        clock
    }
    fn state(&self, generation: u64, state: PlaybackState) {
        let mut old = self.state.load(Ordering::Acquire);
        while old >> 8 == generation {
            match self.state.compare_exchange_weak(
                old,
                (generation << 8) | state as u64,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(value) => old = value,
            }
        }
    }
    fn wait(&self) {
        let guard = self.desired.lock().unwrap_or_else(|e| e.into_inner());
        drop(
            self.wake
                .wait_timeout(guard, Duration::from_millis(5))
                .unwrap_or_else(|e| e.into_inner()),
        );
    }
}
/// Control-side owner. Requests are coalesced; no command history is retained.
/// Drop cancels and joins; a nonresponsive storage driver can delay that join.
pub struct Playback {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    track: Option<PathBuf>,
    cancel: Option<Arc<AtomicBool>>,
}
/// Single output owner. Service/quiesce from the output thread only. Dropping
/// this port is teardown and can free pool storage; never drop it in rendering.
pub struct RenderPort {
    shared: Arc<Shared>,
    consumer: PcmConsumer,
    channels: usize,
    quiesced_generation: u64,
}
impl Playback {
    pub fn new(config: PcmConfig) -> Result<(Self, RenderPort), PlaybackCreateError> {
        let (producer, consumer) = pcm::transport(config)?;
        let shared = Arc::new(Shared {
            desired: Mutex::new(Desired {
                generation: 0,
                request: None,
                position: Position::Exact(0),
                last_clock: (u64::MAX, 0),
                closed: false,
            }),
            wake: Condvar::new(),
            generation: AtomicU64::new(0),
            state: AtomicU64::new(PlaybackState::Stopped as u64),
            active: AtomicU64::new(u64::MAX),
            acknowledged: AtomicU64::new(0),
            stop_acknowledged: AtomicU64::new(0),
            completed: AtomicU64::new(0),
            eof: AtomicU64::new(u64::MAX),
            position: AtomicU64::new(0),
            clock_generation: AtomicU64::new(u64::MAX),
            clock_sequence: AtomicU64::new(0),
            gain: AtomicU32::new(0.0f32.to_bits()),
            failed: AtomicU64::new(u64::MAX),
            mismatch: AtomicU64::new(u64::MAX),
            failure: AtomicU64::new(u64::MAX),
            terminated: AtomicBool::new(false),
            #[cfg(test)]
            hold_worker: AtomicBool::new(false),
            #[cfg(test)]
            worker_held: AtomicBool::new(false),
            #[cfg(test)]
            reset_gate: Arc::new(super::test_hooks::Gate::default()),
            #[cfg(test)]
            activation_gate: Arc::new(super::test_hooks::Gate::default()),
            #[cfg(test)]
            clock_gate: Arc::new(super::test_hooks::Gate::default()),
            #[cfg(test)]
            clock_pair_gate: Arc::new(super::test_hooks::Gate::default()),
            #[cfg(test)]
            eof_gate: Arc::new(super::test_hooks::Gate::default()),
            #[cfg(test)]
            publication_gate: producer.publication_gate.clone(),
            #[cfg(test)]
            panic_worker: AtomicBool::new(false),
            #[cfg(test)]
            position_gate: Arc::new(super::test_hooks::Gate::default()),
            #[cfg(test)]
            activation_lock_gate: Arc::new(super::test_hooks::Gate::default()),
            #[cfg(test)]
            capture_gate: Arc::new(super::test_hooks::Gate::default()),
            #[cfg(test)]
            force_clock_unavailable: AtomicBool::new(false),
            #[cfg(test)]
            clock_waiting: AtomicBool::new(false),
            #[cfg(test)]
            first_publication: AtomicU64::new(0),
            #[cfg(test)]
            abort_count: AtomicU64::new(0),
            #[cfg(test)]
            fail_commit: AtomicBool::new(false),
            #[cfg(test)]
            decoder_eof_gate: Arc::default(),
        });
        let owner = shared.clone();
        let worker = thread::Builder::new()
            .name("kouphonic-decoder".into())
            .spawn(move || {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    worker(owner.clone(), producer, config)
                }))
                .is_err()
                {
                    owner.terminal_unwind();
                }
            })
            .map_err(PlaybackCreateError::Thread)?;
        Ok((
            Self {
                shared: shared.clone(),
                worker: Some(worker),
                track: None,
                cancel: None,
            },
            RenderPort {
                shared,
                consumer,
                channels: config.channels,
                quiesced_generation: 0,
            },
        ))
    }
    fn issue(
        &mut self,
        position: Option<u64>,
        play: bool,
        state: PlaybackState,
    ) -> Result<u64, PlaybackError> {
        let mut desired = self
            .shared
            .desired
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if desired.closed {
            return Err(PlaybackError::Closed);
        }
        if self.shared.terminated.load(Ordering::Acquire) {
            return Err(PlaybackError::WorkerPanicked);
        }
        let generation = desired
            .generation
            .checked_add(1)
            .filter(|v| *v < u64::MAX >> 8)
            .ok_or(PlaybackError::GenerationExhausted)?;
        // Select the continuation and publish its command under the same lock
        // that guards decoder activation. No new source can start in between.
        let position = position
            .map(Position::Exact)
            .unwrap_or_else(|| self.continuation(&mut desired));
        #[cfg(test)]
        self.shared.position_gate.pass();
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.shared.active.store(u64::MAX, Ordering::Release);
        let request = if play {
            let cancel = Arc::new(AtomicBool::new(false));
            self.cancel = Some(cancel.clone());
            Some(Request {
                path: self.track.as_ref().ok_or(PlaybackError::NoTrack)?.clone(),
                position,
                cancel,
            })
        } else {
            None
        };
        desired.generation = generation;
        desired.request = request;
        desired.position = position;
        self.shared
            .state
            .store((generation << 8) | state as u64, Ordering::Release);
        self.shared.generation.store(generation, Ordering::Release);
        self.shared.wake.notify_one();
        Ok(generation)
    }
    pub fn play(&mut self, path: &Path) -> Result<u64, PlaybackError> {
        if path.as_os_str().as_encoded_bytes().len() > crate::import_source::MAX_PATH_BYTES
            || !path.is_absolute()
        {
            return Err(PlaybackError::InvalidPath);
        }
        self.track = Some(path.into());
        self.issue(Some(0), true, PlaybackState::StoppingIO)
    }
    fn continuation(&self, desired: &mut Desired) -> Position {
        // Observe the fence before reading its final clock, never in reverse.
        let acknowledged = self.shared.acknowledged.load(Ordering::Acquire) == desired.generation;
        #[cfg(test)]
        self.shared.capture_gate.pass();
        if acknowledged {
            let Some(clock) = self.shared.read_clock(desired) else {
                // Do not resolve/rebind an earlier capture from a stale display
                // value. An Exact origin can start a capture for the current
                // in-flight callback; its final clock arrives before reset ack.
                return match desired.position {
                    Position::Exact(fallback) => Position::Consumed {
                        generation: desired.generation,
                        fallback,
                    },
                    capture @ Position::Consumed { .. } => capture,
                };
            };
            // After this fence, any future callback belongs to this generation.
            // Keep capturing it even if a source error cleared activity before
            // its first consumed-clock publication. Resolve the previous capture
            // into the fallback if this generation never consumes any content.
            Position::Consumed {
                generation: desired.generation,
                fallback: if clock.0 == desired.generation {
                    clock.1
                } else {
                    desired.position.resolve(clock)
                },
            }
        } else {
            // Preserve an unresolved capture through repeated Pause/Resume.
            // An explicit Seek/Stop/track replacement replaces it with Exact.
            desired.position
        }
    }
    pub fn pause(&mut self) -> Result<u64, PlaybackError> {
        self.issue(None, false, PlaybackState::Paused)
    }
    pub fn stop(&mut self) -> Result<u64, PlaybackError> {
        self.issue(Some(0), false, PlaybackState::Stopped)
    }
    pub fn resume(&mut self) -> Result<u64, PlaybackError> {
        if self.track.is_none() {
            return Err(PlaybackError::NoTrack);
        }
        self.issue(None, true, PlaybackState::StoppingIO)
    }
    pub fn seek(&mut self, frame: u64) -> Result<u64, PlaybackError> {
        if self.track.is_none() {
            return Err(PlaybackError::NoTrack);
        }
        let paused = self.snapshot().state == PlaybackState::Paused;
        self.issue(
            Some(frame),
            !paused,
            if paused {
                PlaybackState::Paused
            } else {
                PlaybackState::StoppingIO
            },
        )
    }
    pub fn set_gain(&self, gain: f32) -> Result<(), PlaybackError> {
        if self.shared.terminated.load(Ordering::Acquire) {
            return Err(PlaybackError::WorkerPanicked);
        }
        if !gain.is_finite() || !(0.0..=1.0).contains(&gain) {
            return Err(PlaybackError::InvalidGain);
        }
        self.shared.gain.store(gain.to_bits(), Ordering::Release);
        Ok(())
    }
    pub fn snapshot(&self) -> Snapshot {
        // Control publication and origin resolution share this short lock.
        // No decoder work or output callback takes it while reading files.
        let mut desired = self
            .shared
            .desired
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let generation = desired.generation;
        let packed = self.shared.state.load(Ordering::Acquire);
        let state = match packed as u8 {
            0 => PlaybackState::Stopped,
            1 => PlaybackState::Opening,
            2 => PlaybackState::Playing,
            3 => PlaybackState::Paused,
            4 => PlaybackState::StoppingIO,
            5 => PlaybackState::Draining,
            6 => PlaybackState::Ended,
            7 => PlaybackState::Error,
            8 => PlaybackState::Closing,
            _ => PlaybackState::Closed,
        };
        let acknowledged = self.shared.acknowledged.load(Ordering::Acquire) == generation;
        let fresh_clock = self.shared.read_clock(&mut desired);
        let clock = fresh_clock.unwrap_or(desired.last_clock);
        let position_frames = if clock.0 == generation {
            clock.1
        } else {
            // Display may lag or show a coherent old consumed position before
            // reset. It never supplies the worker's final resume origin.
            desired.position.resolve(clock)
        };
        Snapshot {
            generation,
            state,
            position_frames,
            clock_available: fresh_clock.is_some(),
            output_stop_acknowledged: acknowledged
                && self.shared.stop_acknowledged.load(Ordering::Acquire) == generation
                && self.shared.active.load(Ordering::Acquire) != generation,
            worker_completed: self.shared.completed.load(Ordering::Acquire) >= generation,
            source_failed: self.shared.failed.load(Ordering::Acquire) == generation,
            format_mismatch: self.shared.mismatch.load(Ordering::Acquire) == generation,
            failure: {
                let failure = self.shared.failure.load(Ordering::Acquire);
                if failure >> 8 != generation {
                    None
                } else {
                    match failure as u8 {
                        1 => Some(PlaybackFailure::Unsupported),
                        2 => Some(PlaybackFailure::InvalidInput),
                        3 => Some(PlaybackFailure::Storage),
                        4 => Some(PlaybackFailure::Limit),
                        5 => Some(PlaybackFailure::Native),
                        6 => Some(PlaybackFailure::NativeVersion),
                        7 => Some(PlaybackFailure::Exhausted),
                        8 => Some(PlaybackFailure::FormatMismatch),
                        9 => Some(PlaybackFailure::Transport),
                        10 => Some(PlaybackFailure::WorkerPanicked),
                        _ => None,
                    }
                }
            },
        }
    }
    pub fn request_close(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        let mut desired = self
            .shared
            .desired
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if desired.closed {
            return;
        }
        self.shared.active.store(u64::MAX, Ordering::Release);
        desired.closed = true;
        desired.request = None;
        desired.generation = desired.generation.saturating_add(1);
        self.shared.state.store(
            (desired.generation << 8) | PlaybackState::Closing as u64,
            Ordering::Release,
        );
        self.shared
            .generation
            .store(desired.generation, Ordering::Release);
        if self.shared.terminated.load(Ordering::Acquire) {
            self.shared
                .completed
                .store(desired.generation, Ordering::Release);
            self.shared
                .failure(desired.generation, PlaybackFailure::WorkerPanicked);
            self.shared.state(desired.generation, PlaybackState::Closed);
        }
        self.shared.wake.notify_one();
    }
    pub fn join(mut self) -> Result<(), PlaybackError> {
        self.request_close();
        self.join_worker()
    }
    fn join_worker(&mut self) -> Result<(), PlaybackError> {
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| PlaybackError::WorkerPanicked)?;
        }
        if self.shared.terminated.load(Ordering::Acquire) {
            return Err(PlaybackError::WorkerPanicked);
        }
        Ok(())
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.request_close();
        let _ = self.join_worker();
    }
}
impl RenderPort {
    fn reset(&mut self, generation: u64) {
        // A cancelled producer may publish after an earlier reset. Reclaim it
        // every silent service, but retain the first matching new block.
        self.consumer.discard_stale(generation);
        if self.quiesced_generation != generation {
            self.quiesced_generation = generation;
            #[cfg(test)]
            self.shared.reset_gate.pass();
            self.shared
                .acknowledged
                .store(generation, Ordering::Release);
        }
        self.shared
            .stop_acknowledged
            .store(generation, Ordering::Release);
    }
    /// Allocation/lock/I/O-free output service. Silence does not advance clock.
    pub fn render_into(&mut self, out: &mut [f32]) -> RenderReport {
        let generation = self.shared.generation.load(Ordering::Acquire);
        if self.shared.active.load(Ordering::Acquire) != generation {
            out.fill(0.0);
            self.reset(generation);
            return RenderReport {
                content_frames: 0,
                silent_frames: out.len() / self.channels,
                ..RenderReport::default()
            };
        }
        // The opening fence remains a worker admission token. It cannot also
        // acknowledge a same-generation failure while this callback is still
        // in flight. Only the single output owner writes the stop token.
        self.shared
            .stop_acknowledged
            .store(u64::MAX, Ordering::Release);
        let report = self.consumer.render_into(
            out,
            generation,
            f32::from_bits(self.shared.gain.load(Ordering::Acquire)),
        );
        if let Some(position) = report.source_frame_end {
            #[cfg(test)]
            if report.content_frames != 0 {
                self.shared.clock_gate.pass();
            }
            self.shared.publish_clock(generation, position);
        }
        #[cfg(test)]
        self.shared.eof_gate.pass();
        if self.shared.generation.load(Ordering::Acquire) == generation
            && self.shared.eof.load(Ordering::Acquire) == generation
            && self.consumer.is_empty()
            && self
                .shared
                .active
                .compare_exchange(generation, u64::MAX, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            self.shared.state(generation, PlaybackState::Ended);
        }
        report
    }
    /// Service the latest requested reset on the single output owner. Issue a
    /// control Pause/Stop/Seek first; repeating service must not halt a generation
    /// that already activated after its fence. M2b must reset the actual device
    /// before calling this seam, and service it before restarting that device.
    pub fn quiesce(&mut self) {
        let generation = self.shared.generation.load(Ordering::Acquire);
        self.reset(generation);
    }
}
fn worker(shared: Arc<Shared>, mut producer: PcmProducer, config: PcmConfig) {
    let mut handled = 0;
    loop {
        let request = {
            let mut desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
            while desired.generation == handled && !desired.closed {
                desired = shared.wake.wait(desired).unwrap_or_else(|e| e.into_inner());
            }
            if desired.closed {
                break;
            }
            if shared.acknowledged.load(Ordering::Acquire) != desired.generation {
                drop(desired);
                shared.wait();
                continue;
            }
            // Output acknowledgment fences the last old callback. Resolve a
            // preserved Pause/Resume capture only after that fence.
            let Some(clock) = shared.read_clock(&mut desired) else {
                #[cfg(test)]
                shared.clock_waiting.store(true, Ordering::Release);
                drop(desired);
                shared.wait();
                continue;
            };
            #[cfg(test)]
            shared.clock_waiting.store(false, Ordering::Release);
            handled = desired.generation;
            let position = desired.position.resolve(clock);
            desired.position = Position::Exact(position);
            desired.request.take().map(|mut request| {
                request.position = Position::Exact(position);
                request
            })
        };
        let Some(request) = request else {
            shared.completed.store(handled, Ordering::Release);
            continue;
        };
        shared.state(handled, PlaybackState::Opening);
        #[cfg(test)]
        {
            while shared.hold_worker.load(Ordering::Acquire) {
                shared.worker_held.store(true, Ordering::Release);
                shared.wait();
            }
            shared.worker_held.store(false, Ordering::Release);
            assert!(
                !shared.panic_worker.swap(false, Ordering::AcqRel),
                "injected worker unwind"
            );
        }
        let result = (|| {
            let mut decoder = Decoder::open(&request.path, request.cancel.clone())?;
            if decoder.format().sample_rate != config.sample_rate
                || usize::from(decoder.format().channels) != config.channels
            {
                shared.mismatch.store(handled, Ordering::Release);
                shared.failure(handled, PlaybackFailure::FormatMismatch);
                return Ok(());
            }
            let origin = request.position.fallback();
            if origin != 0 {
                decoder.seek_frame(origin)?;
            }
            let mut position = origin;
            let mut started = false;
            while !request.cancel.load(Ordering::Acquire) {
                #[cfg(test)]
                assert!(
                    !shared.panic_worker.swap(false, Ordering::AcqRel),
                    "injected active worker unwind"
                );
                match producer.prepare(position, |out| decoder.read(out)) {
                    Ok(0) => {
                        #[cfg(test)]
                        shared.decoder_eof_gate.pass();
                        let desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
                        if desired.generation != handled
                            || desired.closed
                            || request.cancel.load(Ordering::Acquire)
                            || shared.terminated.load(Ordering::Acquire)
                        {
                            break;
                        }
                        shared.state(
                            handled,
                            if started {
                                PlaybackState::Draining
                            } else {
                                PlaybackState::Ended
                            },
                        );
                        // Publish EOF last: output cannot mark Ended before a
                        // late decoder-side Draining publication overwrites it.
                        shared.eof.store(handled, Ordering::Release);
                        break;
                    }
                    Ok(frames) => {
                        position += frames as u64;
                        if !started {
                            #[cfg(test)]
                            shared.activation_gate.pass();
                            // Serialize activation with command publication. This
                            // lock is decoder-side; rendering never takes it.
                            #[cfg(test)]
                            shared.activation_lock_gate.pass();
                        }
                        let desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
                        if desired.generation != handled
                            || desired.closed
                            || request.cancel.load(Ordering::Acquire)
                            || shared.terminated.load(Ordering::Acquire)
                            || shared.failed.load(Ordering::Acquire) == handled
                            || shared.mismatch.load(Ordering::Acquire) == handled
                        {
                            drop(desired);
                            #[cfg(test)]
                            shared.abort_count.fetch_add(1, Ordering::Release);
                            producer.abort_prepared();
                            break;
                        }
                        #[cfg(test)]
                        {
                            producer.fail_commit = shared.fail_commit.swap(false, Ordering::AcqRel);
                        }
                        if producer.commit_prepared(handled).is_err() {
                            #[cfg(test)]
                            shared.abort_count.fetch_add(1, Ordering::Release);
                            producer.abort_prepared();
                            shared.failure(handled, PlaybackFailure::Transport);
                            break;
                        }
                        #[cfg(test)]
                        let _ = shared.first_publication.compare_exchange(
                            0,
                            handled,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        );
                        if !started {
                            shared.active.store(handled, Ordering::Release);
                            shared.state(handled, PlaybackState::Playing);
                            started = true;
                        }
                    }
                    Err(WriteError::Full) => shared.wait(),
                    Err(WriteError::Fill(error)) => return Err(error),
                    Err(_) => {
                        shared.failure(handled, PlaybackFailure::Transport);
                        break;
                    }
                }
            }
            Ok(())
        })();
        producer.abort_prepared();
        // Decoder drops on this owner before another request can open one.
        let desired = shared.desired.lock().unwrap_or_else(|e| e.into_inner());
        if desired.generation == handled
            && !desired.closed
            && !shared.terminated.load(Ordering::Acquire)
            && !request.cancel.load(Ordering::Acquire)
            && (result.is_err()
                || shared.failed.load(Ordering::Acquire) == handled
                || shared.mismatch.load(Ordering::Acquire) == handled)
        {
            if let Err(error) = result {
                shared.failure(handled, error.into());
            }
            let _ = shared.active.compare_exchange(
                handled,
                u64::MAX,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            shared.state(handled, PlaybackState::Error);
        }
        drop(desired);
        shared.completed.store(handled, Ordering::Release);
    }
    shared
        .completed
        .store(shared.generation.load(Ordering::Acquire), Ordering::Release);
    shared.state(
        shared.generation.load(Ordering::Acquire),
        PlaybackState::Closed,
    );
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
