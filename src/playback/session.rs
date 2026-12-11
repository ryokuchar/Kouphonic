//! Application-owned typed session runner. Provider/native objects stay on their
//! original threads; this module does not load a runtime or choose a second decoder.
use super::{output_policy as policy, typed_transport as t};
use crate::{decoder_core, decoder_provider as provider, pcm, settings::audio::AudioSettings};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

#[path = "session/assembly.rs"]
pub(crate) mod assembly;
#[path = "session/construction.rs"]
pub(crate) mod construction;
#[path = "session/content_map.rs"]
pub(crate) mod content_map;
#[path = "session/engine.rs"]
pub mod engine;
#[path = "session/intent.rs"]
pub mod intent;
#[cfg(windows)]
#[path = "session/native.rs"]
pub mod native;
#[path = "session/probe.rs"]
pub mod probe;
#[path = "session/retirement.rs"]
mod retirement;
#[path = "session/serial.rs"]
pub mod serial;
#[path = "session/source.rs"]
pub mod source;
#[path = "session/transport_plan.rs"]
pub mod transport_plan;

#[derive(Clone, Debug)]
pub enum Fault {
    Transport(t::Error),
    Policy(policy::Error),
    Source(provider::Error),
    InvalidRequest,
    CompetingSessions(u32),
    DecoderPanicked,
    OutputPanicked,
    Disconnected,
}
impl From<t::Error> for Fault {
    fn from(e: t::Error) -> Self {
        Self::Transport(e)
    }
}
impl From<policy::Error> for Fault {
    fn from(e: policy::Error) -> Self {
        Self::Policy(e)
    }
}
impl From<provider::Error> for Fault {
    fn from(e: provider::Error) -> Self {
        Self::Source(e)
    }
}
impl From<pcm::Error> for Fault {
    fn from(e: pcm::Error) -> Self {
        Self::Transport(t::Error::Pcm(e))
    }
}
pub type Result<T> = std::result::Result<T, Fault>;

/// Target intent is independent of source position and actual device consumption.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DesiredState {
    Playing,
    Paused,
    Stopped,
}

/// One immutable startup capture. Representation selection grants no processing,
/// source, output or successful-write admission. The profile owner derives the
/// boolean from this same stamped intent and its actual captured profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitialProcessingSetup {
    intent: crate::eq_contract::ProcessingIntent,
    requires_initial_float: bool,
}
impl InitialProcessingSetup {
    pub fn new(
        intent: crate::eq_contract::ProcessingIntent,
        requires_initial_float: bool,
    ) -> t::Result<Self> {
        if intent.bypassed() && requires_initial_float {
            return Err(t::Error::Stale);
        }
        Ok(Self {
            intent,
            requires_initial_float,
        })
    }
    pub const fn intent(self) -> crate::eq_contract::ProcessingIntent {
        self.intent
    }
    pub const fn requires_initial_float(self) -> bool {
        self.requires_initial_float
    }
}

/// Setup-only publication. A prepared target has passed seek, buffering and the
/// initial processing barrier; it has not necessarily submitted or consumed PCM.
pub(super) struct StartGate {
    desired: AtomicU8,
    validated: AtomicBool,
    registration: std::sync::OnceLock<Arc<t::boundary::Session>>,
}
impl StartGate {
    fn new(desired: DesiredState) -> Self {
        Self {
            desired: AtomicU8::new(desired as u8),
            validated: AtomicBool::new(false),
            registration: std::sync::OnceLock::new(),
        }
    }
    #[cfg(test)]
    fn startup_bits(&self, cancel: &Cancellation) -> usize {
        let desired = self.desired.load(Ordering::Acquire);
        usize::from(desired == DesiredState::Playing as u8)
            | (usize::from(desired == DesiredState::Paused as u8) << 1)
            | (usize::from(self.validated.load(Ordering::Acquire)) << 2)
            | (usize::from(self.registration.get().is_some()) << 3)
            | (usize::from(self.registration.get().is_some_and(|s| s.enabled())) << 4)
            | (usize::from(cancel.requested()) << 5)
    }
    fn check_activation_notification(&self) -> t::Result<()> {
        self.registration
            .get()
            .and_then(|session| session.activation_notification_error())
            .map_or(Ok(()), Err)
    }
    fn hold(
        &self,
        cancel: &Cancellation,
        content: bool,
        mut wait: impl FnMut() -> t::Result<bool>,
    ) -> t::Result<()> {
        if cancel.requested() {
            return Err(t::Error::Canceled);
        }
        self.check_activation_notification()?;
        self.validated.store(true, Ordering::Release);
        while self.desired.load(Ordering::Acquire) != DesiredState::Playing as u8
            || (content && self.registration.get().is_some_and(|s| !s.enabled()))
        {
            if cancel.requested() {
                return Err(t::Error::Canceled);
            }
            self.check_activation_notification()?;
            wait()?;
        }
        if cancel.requested() {
            Err(t::Error::Canceled)
        } else {
            self.check_activation_notification()
        }
    }
}

#[cfg(test)]
#[path = "../../dev/tests/session_boundary_wake.rs"]
mod boundary_wake_controls;

struct PendingBridgeCommit {
    serial: crate::eq_contract::CutoverSerial,
    reply: mpsc::SyncSender<t::Result<bool>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}
fn publish_bridge_completion<P: t::worker::Provider>(
    worker: &mut t::worker::Worker<P>,
    pending: &mut Option<PendingBridgeCommit>,
) -> t::Result<()> {
    if let Some((serial, result)) = worker.take_bridge_completion() {
        let original = pending.take().ok_or(t::Error::Invariant)?;
        if original.serial != serial {
            *pending = Some(original);
            return Err(t::Error::Invariant);
        }
        let _ = original.reply.try_send(result.map(|()| true));
        (original.wake)();
    }
    Ok(())
}
/// One original owner subscribes to one R level channel. Its callback only
/// signals the existing event and records the first real notification failure.
/// It captures no commands mutex, rendering state, or reference back to progress.
#[derive(Clone)]
pub(crate) struct SignalProgress {
    progress: Arc<t::dsp::RenderProgress>,
    failure: Arc<std::sync::OnceLock<t::Error>>,
}
impl SignalProgress {
    pub(crate) const HEAP_RESERVATION: usize = std::mem::size_of::<std::sync::OnceLock<t::Error>>()
        + 4 * std::mem::size_of::<usize>()
        + std::mem::size_of::<Arc<dyn Signal>>()
        + std::mem::size_of::<Arc<std::sync::OnceLock<t::Error>>>();
    pub(crate) fn install(
        progress: Arc<t::dsp::RenderProgress>,
        signal: Arc<dyn Signal>,
    ) -> t::Result<Self> {
        let failure = Arc::new(std::sync::OnceLock::new());
        let recorded = failure.clone();
        let callback = move || {
            if let Err(error) = signal.wake() {
                let _ = recorded.set(error);
            }
        };
        // Check the actual spawn capture against the requested allocation charge.
        // The two Arc payloads retained by these handles are original owners.
        if std::mem::size_of_val(&callback)
            > std::mem::size_of::<Arc<dyn Signal>>()
                + std::mem::size_of::<Arc<std::sync::OnceLock<t::Error>>>()
        {
            return Err(t::Error::Capacity);
        }
        progress.install_wake(Arc::new(callback))?;
        Ok(Self { progress, failure })
    }
    pub(crate) fn check(&self) -> t::Result<()> {
        self.failure.get().copied().map_or(Ok(()), Err)
    }
    pub(crate) fn snapshot(&self) -> t::Result<u64> {
        self.check()?;
        Ok(self.progress.snapshot())
    }
    /// Called after a real owner predicate/drain attempt. First registration
    /// always requests one owner-turn recheck; a stable second failure may wait.
    pub(crate) fn before_wait(
        &self,
        observed: u64,
        registered: &mut Option<u64>,
    ) -> t::Result<bool> {
        self.check()?;
        if self.progress.acknowledge(observed) || self.progress.subscribe(observed) {
            *registered = None;
            return Ok(true);
        }
        if *registered != Some(observed) {
            *registered = Some(observed);
            return Ok(true);
        }
        if self.progress.snapshot() != observed {
            *registered = None;
            return Ok(true);
        }
        Ok(false)
    }
    pub(crate) fn after_wait(&self, observed: u64) {
        let _ = self.progress.acknowledge(observed);
    }
    pub(crate) fn unsubscribe(&self) {
        self.progress.unsubscribe();
    }
}
/// Two distinct OS events in production. No render-side control mutex/Condvar.
pub trait Signal: t::Wake + Send + Sync + 'static {
    fn wait(&self, timeout_ms: u32) -> t::Result<bool>;
}
#[derive(Clone)]
pub struct Signals {
    pub decoder: Arc<dyn Signal>,
    pub output: Arc<dyn Signal>,
}

struct Level {
    gain: AtomicU64,
    muted: AtomicBool,
}
impl Level {
    fn load(&self) -> t::Result<pcm::Gain<f64>> {
        Ok(pcm::Gain::new(
            f64::from_bits(self.gain.load(Ordering::Acquire)),
            self.muted.load(Ordering::Acquire),
        )?)
    }
}

struct CancellationState {
    epoch: u64,
    canceled: AtomicBool,
    settings_restart: AtomicBool,
    native: decoder_core::Cancellation,
    transport: Mutex<Option<Arc<t::Control>>>,
    attachments:Mutex<serial::AttachmentSet>,
    signals: Signals,
    #[cfg(test)]
    decoder_outcome: AtomicU8,
}
#[derive(Clone)]
pub struct Cancellation(Arc<CancellationState>);
impl Cancellation {
    fn new(epoch: u64, signals: Signals) -> Self {
        Self(Arc::new(CancellationState {
            epoch,
            canceled: AtomicBool::new(false),
            settings_restart: AtomicBool::new(false),
            native: Default::default(),
            transport: Mutex::new(None),
            attachments:Mutex::new(serial::AttachmentSet::default()),
            signals,
            #[cfg(test)]
            decoder_outcome: AtomicU8::new(0),
        }))
    }
    pub fn requested(&self) -> bool {
        self.0.canceled.load(Ordering::Acquire)
    }
    pub fn flag(&self) -> &AtomicBool {
        &self.0.canceled
    }
    pub fn native(&self) -> decoder_core::Cancellation {
        self.0.native.clone()
    }
    /// Request/wake only. Never an ACK, native completion, join or reuse permit.
    pub fn request(&self) -> t::Result<()> {
        self.0.canceled.store(true, Ordering::Release);
        self.0.native.request();
        let mut first = None;
        let control = self.0.transport.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(control) = &*control
            && control.requested() == self.0.epoch
            && let Err(e) = control.request(self.0.epoch + 1)
        {
            first = Some(e);
        }
        drop(control);
        for signal in [&self.0.signals.decoder, &self.0.signals.output] {
            if let Err(e) = signal.wake() {
                first.get_or_insert(e);
            }
        }
        first.map_or(Ok(()), Err)
    }
    fn install(&self, control: Arc<t::Control>) -> t::Result<()> {
        let mut slot = self.0.transport.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return Err(t::Error::Invariant);
        }
        if self.requested() {
            control.request(self.0.epoch + 1)?;
        }
        *slot = Some(control);
        Ok(())
    }
}

/// Factory creates this !Send owner inside the decoder thread. The application
/// must supply current SQL/membership authority and one shared provider instance.
pub trait DecodeOwner: t::worker::Provider + 'static {
    fn register_boundary(
        &mut self,
        work: Box<crate::worker::playback_authority::BoundaryRegistrationWork>,
    ) {
        work.refuse();
    }
    fn dsp_facts(&self) -> Option<Arc<source::DspFacts>> {
        None
    }
    /// Called only after the previous decoder was destroyed by Worker. Transfer
    /// the dequeued input so preparation can retain its original owned fields.
    fn successor(
        &mut self,
        _input: engine::Input,
        _decision: &policy::Decision,
        _cancel: decoder_core::Cancellation,
    ) -> Result<t::worker::Segment> {
        Err(t::Error::HandoffNotReady.into())
    }
    fn inspect(&mut self, cancel: decoder_core::Cancellation) -> Result<pcm::StreamSpec>;
    fn activate(
        &mut self,
        decision: policy::Decision,
        stamp: provider::Stamp,
    ) -> Result<t::worker::Segment>;
    /// Explicitly retire registrations and verify native/runtime safety, including
    /// failed inspection/setup before a transport exists. Err denies all reuse.
    fn release(&mut self) -> Result<()>;
    /// Owner-local observation of the real Source::VerifiedEnd. Required for
    /// zero-PCM readiness when inspection has no exact presentation total.
    fn verified_end(&self) -> Option<Box<dyn Fn() -> Option<u64>>> {
        None
    }
    fn background(&self) -> Option<Box<dyn FnMut()>> {
        None
    }
}
#[cfg(test)]
#[derive(Clone, Copy)]
pub enum StartupObservation {
    BarrierPassed,
    FirstRefill,
    RenderBegin {
        frames: usize,
        initial: bool,
    },
    RenderEnd {
        frames: usize,
        initial: bool,
        successful: bool,
        error: Option<t::Error>,
        revision: u64,
        guard: u32,
        fade: u32,
        scalar_revision: u64,
        scalar_frames: u32,
        unfinished_topology: bool,
        submitted: u64,
        consumed: u64,
    },
    ClockCursor {
        cursor: t::Cursor,
        submitted: u64,
        consumed: u64,
        origin: Option<(u64, u64)>,
        content: u64,
        silence: u64,
        starvation: u64,
        padding: u64,
    },
}
pub trait Output: t::Device + 'static {
    #[cfg(test)]
    fn test_worker_probe(&self) -> Option<Arc<t::diagnostic_events::EventLog>> {
        None
    }
    #[cfg(test)]
    fn test_transport_resources(&mut self, _limits: t::Limits, _native_staging_bytes: usize) {}
    #[cfg(test)]
    fn test_initial_dsp_permitted(&self) -> bool {
        true
    }
    #[cfg(test)]
    fn test_startup_observe(&mut self, _stage: StartupObservation) {}
    fn start(&mut self) -> t::Result<()>;
    fn available(&mut self) -> t::Result<usize>;
    fn wait(&mut self, timeout_ms: u32) -> t::Result<bool>;
    fn close(self) -> t::Result<()>;
}
pub trait OutputFactory: Send + 'static {
    type Device: Output;
    /// Structural control only, on the original output owner after format
    /// receipt and before its cancellation fence. Grants no acquisition permit.
    #[cfg(feature = "application-integration-controls")]
    fn observe_format_received(&self) {}
    /// Setup/provider owner only, never render. Native adapters may query the
    /// retained endpoint's permitted best tuple without initializing a stream.
    fn successor_plan(
        previous: &policy::Decision,
        source: policy::Source,
        _cancel: &decoder_core::Cancellation,
    ) -> Result<policy::Decision> {
        previous
            .successor(source)
            .map_err(|_| t::Error::IncompatibleTuple.into())
    }
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &Cancellation,
    ) -> std::result::Result<Opened<Self::Device>, OpenFailure>;
}
pub struct Opened<D> {
    pub device: D,
    pub decision: policy::Decision,
    pub buffer_frames: usize,
    pub period_frames: usize,
}
#[derive(Debug)]
pub struct OpenFailure {
    pub primary: Fault,
    pub cleanup: Option<t::Error>,
    pub close: Option<t::Error>,
}
#[derive(Clone, Copy)]
pub struct Request {
    pub stamp: provider::Stamp,
    pub settings: AudioSettings,
    pub target: Option<u64>,
    pub gain: f64,
    pub muted: bool,
}
impl Request {
    fn validate(self) -> Result<()> {
        if self.stamp.output_epoch == 0
            || self.stamp.output_epoch == u64::MAX
            || self.stamp.session == 0
            || self.stamp.source_generation == 0
            || self.stamp.device_generation == 0
            || self.stamp.decode_generation == 0
            || self.stamp.track_segment == 0
            || self.stamp.settings_revision != self.settings.revision
            || self.settings.validate().is_err()
            || self.stamp.handoff_ticket != 0
        {
            return Err(Fault::InvalidRequest);
        }
        pcm::Gain::new(self.gain, self.muted)?;
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct Ready {
    pub identity: pcm::Identity,
    pub spec: pcm::StreamSpec,
    pub decision: policy::Decision,
    pub period_frames: usize,
    pub buffer_frames: usize,
    /// Qualification of the boundary entering this segment, not decoder trim.
    pub boundary_trim_unknown: bool,
    pub dsp_facts: Option<Arc<source::DspFacts>>,
    /// Actual constructed worker Pipeline facts; absent in synthetic legacy
    /// Ready fixtures. Absence cannot qualify a new processing capability.
    pub conversion: Option<crate::processing::ConversionFacts>,
    /// Original worker-issued actual representation/source-binding IDs. None
    /// in legacy fixtures or before the real source/Pipeline is constructed.
    pub incarnation: Option<t::worker::WorkerIncarnation>,
}
struct Plan {
    decision: policy::Decision,
    buffer_frames: usize,
    period_frames: usize,
    #[cfg(test)]
    worker_probe: Option<Arc<t::diagnostic_events::EventLog>>,
}
pub(crate) const CURRENT_WORKER_PUBLICATION_HEAP_BYTES: usize =
    std::mem::size_of::<std::sync::OnceLock<t::worker::WorkerIncarnation>>()
        + 2 * std::mem::size_of::<usize>();
/// Maximum simultaneously installed production hooks and the one current-worker
/// publication cell. This is additional allocation payload/control storage only;
/// original RenderProgress and kernel Signal payloads are charged by their owners.
/// Worker bridge admission includes this charge once in its constructor envelope.
/// An enclosing ledger using that envelope must not add this same charge again.
pub(crate) const CONTROL_HEAP_RESERVATION_BYTES: usize =
    2 * SignalProgress::HEAP_RESERVATION + CURRENT_WORKER_PUBLICATION_HEAP_BYTES;

mod renderer_owner;
use renderer_owner::RendererOwner;

struct RenderPacket {
    renderer: RendererOwner,
    identity: pcm::Identity,
    ready: Arc<AtomicU8>,
    terminal_frame: Arc<AtomicU64>,
    initial_dsp: Option<t::dsp::InitialDspSetup>,
    preparation_worker: Arc<std::sync::OnceLock<t::worker::WorkerIncarnation>>,
}
struct DecodeExit {
    // Original unbound construction guard: retained through output join/finalize.
    unbound_retirement: Option<construction::Owner>,
    fault: Option<Fault>,
    cleanup: Option<t::Error>,
    retired: bool,
}
// One original Renderer payload moves through a small transfer and join result.
// Application's existing result/source envelope covers two retained session rows.
pub(crate) const RENDERER_TRANSFER_ENVELOPE_BYTES: usize =
    std::mem::size_of::<t::Renderer>() + std::mem::size_of::<RenderPacket>()
        + std::mem::size_of::<OutputExit>();
// Layouts are containing values, not extra Renderer heap requests.
pub(crate) const SETUP_TRANSPORT_INLINE_BYTES: usize = std::mem::size_of::<(
    t::Writer, RendererOwner, Arc<t::Control>,
)>();
pub(crate) const RENDERER_PAYLOAD_BYTES: usize = std::mem::size_of::<t::Renderer>();
pub(crate) const RENDER_PACKET_INLINE_BYTES: usize = std::mem::size_of::<RenderPacket>();
pub(crate) const OUTPUT_EXIT_INLINE_BYTES: usize = std::mem::size_of::<OutputExit>();
pub(crate) const DECODE_EXIT_INLINE_BYTES: usize = std::mem::size_of::<DecodeExit>();
#[derive(Clone, Copy)]
struct Observation {
    cursor: t::Cursor,
    submissions: t::Submissions,
}
struct OutputExit {
    fault: Option<OpenFailure>,
    cursor: t::Cursor,
    submissions: t::Submissions,
    ack: bool,
    renderer: Option<RendererOwner>,
}
#[derive(Debug)]
pub struct Joined {
    pub decoder: Option<Fault>,
    pub source_cleanup: Option<t::Error>,
    pub output: Option<OpenFailure>,
    pub cursor: t::Cursor,
    pub submissions: t::Submissions,
    pub output_ack: bool,
    pub source_retired: bool,
    pub output_released: bool,
}
impl Joined {
    /// Canceled/stale work can be ordinary retirement, but failed cleanup/panic
    /// never authorizes another owner. Caller additionally fences current intent.
    pub fn reusable(&self) -> bool {
        retirement::reusable(
            &self.decoder,
            &self.source_cleanup,
            &self.output,
            self.source_retired,
            self.output_released,
        )
    }
}
/// Application/setup host only. poll/try_join are bounded; join belongs to an
/// asynchronous retirement owner, never a UI callback. Drop joins originals.
pub struct Session {
    cancel: Cancellation,
    decoder: Option<JoinHandle<DecodeExit>>,
    output: Option<JoinHandle<OutputExit>>,
    ready: mpsc::Receiver<Ready>,
    cursors: Consumer<Observation>,
    last: t::Cursor,
    submissions: t::Submissions,
    state: Arc<AtomicU8>,
    started: Arc<AtomicBool>,
    gain: Arc<Level>,
}
impl Session {
    pub fn spawn<P, F, O>(
        request: Request,
        factory: F,
        output: O,
        signals: Signals,
    ) -> std::io::Result<Self>
    where
        P: DecodeOwner,
        F: FnOnce() -> Result<P> + Send + 'static,
        O: OutputFactory,
    {
        request
            .validate()
            .map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        let cancel = Cancellation::new(request.stamp.output_epoch, signals);
        let (spec_tx, spec_rx) = mpsc::sync_channel(1);
        let (plan_tx, plan_rx) = mpsc::sync_channel(1);
        let (render_tx, render_rx) = mpsc::sync_channel(1);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (cursor_tx, cursor_rx) = RingBuffer::new(4);
        let state = Arc::new(AtomicU8::new(0));
        let started = Arc::new(AtomicBool::new(false));
        let gain = Arc::new(Level {
            gain: AtomicU64::new(request.gain.to_bits()),
            muted: AtomicBool::new(request.muted),
        });
        let output_done = Arc::new(AtomicBool::new(false));
        let started_output = started.clone();
        let (c, s, g, d) = (
            cancel.clone(),
            state.clone(),
            gain.clone(),
            output_done.clone(),
        );
        let output_owner = thread::Builder::new()
            .name("kouphonic-typed-output".into())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    output_run(
                        output,
                        request.settings,
                        &c,
                        spec_rx,
                        plan_tx,
                        render_rx,
                        cursor_tx,
                        &s,
                        &started_output,
                        &g,
                    )
                }));
                let result = result.unwrap_or_else(|_| OutputExit {
                    fault: Some(OpenFailure {
                        primary: Fault::OutputPanicked,
                        cleanup: Some(t::Error::Invariant),
                        close: None,
                    }),
                    cursor: Default::default(),
                    submissions: Default::default(),
                    ack: false,
                    renderer: None,
                });
                let _ = c.request();
                d.store(true, Ordering::Release);
                let _ = c.0.signals.decoder.wake();
                result
            })?;
        let c = cancel.clone();
        let decoder = match thread::Builder::new()
            .name("kouphonic-typed-decoder".into())
            .spawn(move || {
                // Outside the unwind scope: an escaped unbound Renderer still
                // owns this original reservation until output join/finalize.
                let mut unbound_retirement = None;
                let result = catch_unwind(AssertUnwindSafe(|| {
                    decode_run(
                        request,
                        factory,
                        &c,
                        spec_tx,
                        plan_rx,
                        render_tx,
                        ready_tx,
                        &output_done,
                        None,
                        None,
                        None,
                        None,
                        false,
                        None,
                        None,
                        None,
                        &mut unbound_retirement,
                    )
                }));
                let mut result = result.unwrap_or(DecodeExit {
                    unbound_retirement: None,
                    fault: Some(Fault::DecoderPanicked),
                    cleanup: None,
                    retired: false,
                });
                result.unbound_retirement = unbound_retirement;
                let _ = c.request();
                result
            }) {
            Ok(owner) => owner,
            Err(error) => {
                let _ = cancel.request();
                let _ = output_owner.join();
                return Err(error);
            }
        };
        Ok(Self {
            cancel,
            decoder: Some(decoder),
            output: Some(output_owner),
            ready: ready_rx,
            cursors: cursor_rx,
            last: Default::default(),
            submissions: Default::default(),
            state,
            started,
            gain,
        })
    }
    pub fn cancellation(&self) -> Cancellation {
        self.cancel.clone()
    }
    pub fn request_stop(&self) -> t::Result<()> {
        self.cancel.request()
    }
    pub fn set_gain(&self, gain: f64) -> t::Result<()> {
        pcm::Gain::new(gain, false)?;
        self.gain.gain.store(gain.to_bits(), Ordering::Release);
        Ok(())
    }
    pub fn set_muted(&self, muted: bool) {
        self.gain.muted.store(muted, Ordering::Release);
    }
    pub fn applied(&self) -> bool {
        self.started.load(Ordering::Acquire)
    }
    pub fn take_ready(&self) -> Option<Ready> {
        self.ready.try_recv().ok()
    }
    pub fn submissions(&self) -> t::Submissions {
        self.submissions
    }
    pub fn cursor(&mut self) -> t::Cursor {
        for _ in 0..4 {
            match self.cursors.pop() {
                Ok(value) => {
                    self.last = value.cursor;
                    self.submissions = value.submissions;
                }
                Err(_) => break,
            }
        }
        self.last
    }
    pub fn ended(&self) -> bool {
        self.state.load(Ordering::Acquire) == 2
    }
    pub fn try_join(&mut self) -> Option<Joined> {
        if !self.decoder.as_ref()?.is_finished() || !self.output.as_ref()?.is_finished() {
            return None;
        }
        Some(self.join_originals())
    }
    pub fn join(mut self) -> Joined {
        let _ = self.cancel.request();
        self.join_originals()
    }
    fn join_originals(&mut self) -> Joined {
        let output = self
            .output
            .take()
            .expect("single original output join")
            .join()
            .unwrap_or(OutputExit {
                fault: Some(OpenFailure {
                    primary: Fault::OutputPanicked,
                    cleanup: Some(t::Error::Invariant),
                    close: None,
                }),
                cursor: self.last,
                submissions: self.submissions,
                ack: false,
                renderer: None,
            });
        let decoder = self
            .decoder
            .take()
            .expect("single original decoder join")
            .join()
            .unwrap_or(DecodeExit {
                unbound_retirement: None,
                fault: Some(Fault::DecoderPanicked),
                cleanup: None,
                retired: false,
            });
        // Both producers have finished. Discard the bounded display backlog
        // before installing the authoritative final output observation.
        self.cursor();
        self.last = output.cursor;
        self.submissions = output.submissions;
        // Both original threads have joined before final queue return.
        retirement::finalize(decoder, output).into()
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if self.decoder.is_some() {
            let _ = self.cancel.request();
            let _ = self.join_originals();
        }
    }
}

// Each channel has one distinct owner and direction; keeping these explicit
// makes the thread transfer and closure on each early return visible.
#[allow(clippy::too_many_arguments)]
fn decode_run<P, F>(
    request: Request,
    factory: F,
    cancel: &Cancellation,
    specs: mpsc::SyncSender<Result<pcm::StreamSpec>>,
    plans: mpsc::Receiver<Result<Plan>>,
    renders: mpsc::SyncSender<RenderPacket>,
    ready: mpsc::SyncSender<Ready>,
    output_done: &AtomicBool,
    successors: Option<mpsc::Receiver<serial::Continuation>>,
    dsp_lane: Option<mpsc::SyncSender<t::Result<t::dsp::Port>>>,
    output_setup: Option<crate::eq_contract::OutputSetupIntent>,
    initial_dsp_setup: Option<InitialProcessingSetup>,
    terminal_ready_without_successor: bool,
    boundary: Option<Arc<t::boundary::Session>>,
    bridge_commands: Option<mpsc::Receiver<serial::BridgeCommand>>,
    construction_gate: Option<Arc<dyn construction::Gate>>,
    unbound_retirement: &mut Option<construction::Owner>,
) -> DecodeExit
where
    P: DecodeOwner,
    F: FnOnce() -> Result<P>,
{
    let mut owner = match factory() {
        Ok(owner) => owner,
        Err(fault) => {
            let _ = specs.send(Err(fault.clone()));
            return DecodeExit {
                unbound_retirement: None,
                fault: Some(fault),
                cleanup: None,
                retired: true,
            };
        }
    };
    // The factory may have blocked after acceptance. Keep its original owner
    // for explicit release, but do not inspect an already superseded source.
    if cancel.requested() {
        let fault = Fault::Transport(t::Error::Canceled);
        let _ = specs.send(Err(fault.clone()));
        return release_owner(owner, Some(fault), None);
    }
    let spec = match owner.inspect(cancel.native()) {
        Ok(spec) => spec,
        Err(fault) => {
            let _ = specs.send(Err(fault.clone()));
            return release_owner(owner, Some(fault), None);
        }
    };
    // A successful inspection can race Stop/replacement. Earlier inspection
    // failures above retain their identity; only success reaches this fence.
    if cancel.requested() {
        let fault = Fault::Transport(t::Error::Canceled);
        let _ = specs.send(Err(fault.clone()));
        return release_owner(owner, Some(fault), None);
    }
    if specs.send(Ok(spec)).is_err() {
        return release_owner(owner, Some(Fault::Disconnected), None);
    }
    let mut background = owner.background();
    let plan = loop {
        match plans.recv_timeout(std::time::Duration::from_millis(5)) {
            Ok(Ok(p)) => break p,
            Ok(Err(fault)) => return release_owner(owner, Some(fault), None),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return release_owner(owner, Some(Fault::Disconnected), None);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(service) = &mut background {
                    service();
                }
            }
        }
    };
    let verified_end = owner.verified_end();
    let transport_plan = transport_plan::TransportPlan::from_layout(
        plan.decision.wire.tuple().rate(),
        plan.decision.wire.tuple().layout(),
        plan.decision.wire.tuple().encoding(),
        plan.buffer_frames,
        plan.period_frames,
    )
    .map_err(|_| Fault::Transport(t::Error::Capacity));
    let transport_plan = match transport_plan {
        Ok(plan) => plan,
        Err(fault) => return release_owner(owner, Some(fault), None),
    };
    let slot = transport_plan.slot_frames();
    // Keep ownership available for explicit cleanup until the final transfer.
    let mut owner = Some(owner);
    let setup = construction::construct(
        construction_gate.as_ref(),
        std::num::NonZeroU64::new(request.stamp.output_epoch).expect("validated original epoch"),
        |construction| {
            let terminal_frame = Arc::new(AtomicU64::new(0));
            if cancel.requested() {
                return Err(t::Error::Canceled.into());
            }
            let segment = owner
                .as_mut()
                .unwrap()
                .activate(plan.decision.clone(), request.stamp)?;
            #[cfg(feature="worker-stack-verification")]crate::playback::app_engine::stack_verification::observe(20);
            let (mut writer, mut renderer, control) = RendererOwner::transport(
                &plan.decision,
                t::Fence {
                    epoch: request.stamp.output_epoch,
                    device: request.stamp.device_generation,
                    session: request.stamp.session,
                    settings: request.settings.revision,
                },
                slot,
                plan.buffer_frames,
            )?;
            #[cfg(feature="worker-stack-verification")]crate::playback::app_engine::stack_verification::observe(21);
            writer.install_incremental_plan(transport_plan)?;
            renderer.enable_incremental(transport_plan)?;
            writer.install_output_signal(cancel.0.signals.output.clone())?;
            renderer.install_decoder_signal(cancel.0.signals.decoder.clone())?;
            if let Some(boundary) = &boundary {
                renderer.prepare_boundary_cutoff(
                    &mut writer,
                    boundary.clone(),
                    segment.identity,
                )?;
            }
            let dsp_facts = owner.as_ref().unwrap().dsp_facts();
            #[cfg(test)]
            if let Some(log) = plan.worker_probe.clone() {
                control.test_attach_diagnostics(log)?;
            }
            let initial_dsp = initial_dsp_setup
                .map(|setup| {
                    Ok::<_, Fault>(t::dsp::InitialDspSetup {
                        intent: setup.intent(),
                        facts: dsp_facts
                            .clone()
                            .ok_or(Fault::Transport(t::Error::HandoffNotReady))?,
                        active_channels: plan.decision.active_channels,
                    })
                })
                .transpose()?;
            let mut cutover_lane = None;
            if let Some(lane) = dsp_lane {
                let precision = plan.decision.processing_precision;
                // Failed feature reservation is explicit and does not fail ordinary
                // playback or raise its transport/native staging caps.
                let reserved = renderer.reserve_dsp(precision).and_then(|mut port| {
                    construction.bind(port.resource_progress_owners())?;
                    let service = SignalProgress::install(
                        port.service_progress().clone(),
                        cancel.0.signals.output.clone(),
                    )?;
                    renderer.install_service_progress(service)?;
                    cutover_lane = Some(port.take_worker_cutover_lane()?);
                    Ok(port)
                });
                if output_setup.is_some() || initial_dsp_setup.is_some() {
                    let mut port = reserved?;
                    if let Some(intent) = output_setup {
                        port.install_initial_output(
                            intent,
                            std::num::NonZeroU64::new(request.stamp.output_epoch)
                                .ok_or(Fault::InvalidRequest)?,
                            plan.decision.wire.tuple().rate(),
                        )?;
                    }
                    if let Some(setup) = initial_dsp_setup {
                        port.install_initial_processing_intent(setup.intent())?;
                    }
                    // The plan is owned by Renderer before its transfer to the
                    // original output thread and its first service/Start below.
                    let _ = lane.send(Ok(port));
                } else {
                    let _ = lane.send(reserved);
                }
            } else if output_setup.is_some() || initial_dsp_setup.is_some() {
                return Err(Fault::Transport(t::Error::HandoffNotReady));
            }
            cancel.install(control.clone())?;
            let latch = Arc::new(AtomicU8::new(0));
            let preparation_worker = Arc::new(std::sync::OnceLock::new());
            // Optional DSP failure may legitimately continue ordinary playback
            // without progress witnesses. Move its original reservation outside
            // this decoder unwind scope BEFORE the unbound Renderer can escape.
            construction.retain_unbound_for_retirement(unbound_retirement)?;
            renders
                .send(RenderPacket {
                    renderer,
                    identity: segment.identity,
                    ready: latch.clone(),
                    terminal_frame: terminal_frame.clone(),
                    initial_dsp,
                    preparation_worker: preparation_worker.clone(),
                })
                .map_err(|_| Fault::Disconnected)?;
            #[cfg(feature="worker-stack-verification")]crate::playback::app_engine::stack_verification::observe(22);
            let mut projection = Ready {
                identity: segment.identity,
                spec,
                decision: plan.decision,
                period_frames: plan.period_frames,
                buffer_frames: plan.buffer_frames,
                boundary_trim_unknown: false,
                dsp_facts,
                conversion: None,
                incarnation: None,
            };
            let cutover_progress = cutover_lane
                .as_ref()
                .map(|lane| {
                    SignalProgress::install(
                        lane.progress().clone(),
                        cancel.0.signals.decoder.clone(),
                    )
                })
                .transpose()?;
            let mut worker = t::worker::Worker::new_with_cutovers(
                owner.take().unwrap(),
                writer,
                cutover_lane,
                cutover_progress,
            );
            if successors.is_some() {
                worker.expect_next();
            }
            let result = worker
                .set_period_guard(plan.period_frames)
                .and_then(|()| {
                    if initial_dsp_setup.is_some_and(InitialProcessingSetup::requires_initial_float)
                    {
                        worker.start_for_processing(segment, request.target)
                    } else {
                        worker.start(segment, request.target)
                    }
                })
                .and_then(|()| {
                    projection.conversion = Some(worker.conversion_facts()?);
                    let incarnation = worker.incarnation()?;
                    projection.incarnation = Some(incarnation);
                    preparation_worker
                        .set(incarnation)
                        .map_err(|_| t::Error::Invariant)?;
                    Ok(())
                });
            Ok::<_, Fault>((worker, control, latch, projection, result, terminal_frame))
        },
    );
    let ((mut worker, control, latch, projection, start, terminal_frame), mut construction) =
        match setup {
            Ok(v) => v,
            Err(fault) => return release_owner(owner.take().unwrap(), Some(fault), None),
        };
    #[cfg(feature="worker-stack-verification")]crate::playback::app_engine::stack_verification::observe(23);
    let clock = t::worker::Monotonic::default();
    let mut fault = start.err().map(Fault::Transport);
    let mut advertised = false;
    let mut queued = None;
    // One original non-source control may arrive while Next waits for A's
    // decoder retirement. Registration must not wait until the boundary just
    // because the sole source slot is retained. Other controls retain FIFO.
    let mut deferred_control = None;
    let mut predecessor_retired = false;
    let mut next_projection = None;
    let mut next_advertised = false;
    let mut prepared_authorization: Option<t::SuccessorAuthorization> = None;
    let mut predecessor_projection: Option<Ready> = None;
    let mut discarding: Option<pcm::Identity> = None;
    let mut canceling_unopened: Option<u64> = None;
    let mut current_projection = projection;
    let mut interrupted = None;
    let mut continuation_finished = false;
    let mut empty_initial = None;
    let mut initial_terminal = false;
    // Release actual metadata/first slot to the assembler. Startup coverage is
    // now owned by the output transaction loop, not a five-slot ring threshold.
    let target = 1;
    let mut pending_commit: Option<PendingBridgeCommit> = None;
    let mut cutover_registered = None;
    while fault.is_none() && !cancel.requested() {
        let cutover_observed = match worker.cutover_watch() {
            Ok(observed) => observed,
            Err(error) => {
                fault = Some(error.into());
                break;
            }
        };
        if let Some(command) = bridge_commands
            .as_ref()
            .and_then(|receiver| receiver.try_recv().ok())
        {
            match command {
                serial::BridgeCommand::Prepare {
                    identity,
                    intent,
                    reply,
                    wake,
                } => {
                    let _ = reply.try_send(worker.prepare_bridge(identity, intent));
                    wake();
                }
                serial::BridgeCommand::Commit {
                    serial,
                    reply,
                    wake,
                } => {
                    let request = if pending_commit.is_some() {
                        Err(t::Error::Busy)
                    } else {
                        worker.request_bridge_commit(serial)
                    };
                    match request {
                        Ok(()) => {
                            pending_commit = Some(PendingBridgeCommit {
                                serial,
                                reply,
                                wake,
                            })
                        }
                        Err(error) => {
                            let _ = reply.try_send(Err(error));
                            wake();
                        }
                    }
                }
                serial::BridgeCommand::Discard {
                    serial,
                    reply,
                    wake,
                } => {
                    let _ = reply.try_send(worker.discard_bridge(serial));
                    wake();
                }
            }
        }
        if let Err(error) = publish_bridge_completion(&mut worker, &mut pending_commit) {
            fault = Some(error.into());
            break;
        }
        if let Some(service) = &mut background {
            service();
        }
        // Service is an external owner turn. Recheck before taking/prefetching
        // a continuation; cancellation never grants a new source admission.
        if cancel.requested() {
            break;
        }
        if let (Some(b), Some(descriptor)) = (&boundary, prepared_authorization) {
            if b.committed_source() == descriptor.successor.source_generation {
                if let Err(error) = worker.confirm_speculation(descriptor.successor) {
                    fault = Some(error.into());
                    break;
                }
                prepared_authorization = None;
                predecessor_projection = None;
            } else {
                let gate = b.gate.snapshot();
                worker.pause_speculation(
                    gate.authorization() != descriptor.serial
                        || !matches!(gate.state(), t::boundary::State::Eligible),
                );
            }
        }
        if let Some(source) = canceling_unopened {
            let b = boundary.as_ref().unwrap();
            if b.processing_discarded(source) {
                if b.finish_unopened_discard(source).is_err() {
                    fault = Some(t::Error::Invariant.into());
                    break;
                }
                canceling_unopened = None;
            }
        }
        if let Some(identity) = discarding {
            let b = boundary.as_ref().unwrap();
            if b.discard_returns_complete(identity.source_generation) {
                if let Err(error) = worker.complete_discard(identity) {
                    fault = Some(error.into());
                    break;
                }
                if b.finish_discard(identity.source_generation).is_err() {
                    fault = Some(t::Error::Invariant.into());
                    break;
                }
                discarding = None;
                prepared_authorization = None;
            } else {
                if let Err(error) = worker.pump(&clock) {
                    fault = Some(error.into());
                    break;
                }
                if let Err(error) = cancel.0.signals.decoder.wait(2) {
                    fault = Some(error.into());
                }
                continue;
            }
        }
        if queued.is_none() {
            queued = deferred_control.take();
        }
        if (queued.is_none()
            || (queued.as_ref().is_some_and(serial::Continuation::is_next)
                && deferred_control.is_none()))
            && !initial_terminal
            && let Some(receiver) = &successors
        {
            match receiver.try_recv() {
                Ok(command) => {
                    if queued.is_none() {
                        queued = Some(command);
                    } else {
                        deferred_control = Some(command);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => (),
                Err(mpsc::TryRecvError::Disconnected) => {
                    fault = Some(Fault::Disconnected);
                    break;
                }
            }
        }
        if matches!(
            deferred_control,
            Some(serial::Continuation::RegisterBoundary(_))
        ) {
            let Some(serial::Continuation::RegisterBoundary(work)) = deferred_control.take() else {
                unreachable!()
            };
            worker.provider_mut().register_boundary(work);
            continue;
        }
        if matches!(queued, Some(serial::Continuation::RegisterBoundary(_))) {
            let Some(serial::Continuation::RegisterBoundary(work)) = queued.take() else {
                unreachable!()
            };
            worker.provider_mut().register_boundary(work);
            continue;
        }
        // The original accepted B can still be an unopened Input behind A.
        // Retire that exact owned input, without opening it merely to discard
        // it or fabricating native/Ready/Consumed/SourceRetired evidence.
        if let Some(serial::Continuation::Discard { source }) = deferred_control.as_ref()
            && prepared_authorization.is_none()
            && matches!(queued.as_ref(), Some(serial::Continuation::PreparedNext { input, .. })
                if input.request.stamp.source_generation == *source)
        {
            let source = *source;
            drop(queued.take());
            deferred_control = None;
            worker.prepare_exhaustion();
            boundary.as_ref().unwrap().publish_unopened_discard(source);
            canceling_unopened = Some(source);
            continue;
        }
        let pending_rebind = if matches!(
            deferred_control,
            Some(serial::Continuation::RebindPending { .. })
        ) {
            deferred_control.take()
        } else if matches!(queued, Some(serial::Continuation::RebindPending { .. })) {
            queued.take()
        } else {
            None
        };
        if let Some(serial::Continuation::RebindPending {
            source,
            serial,
            policy,
            predecessor,
        }) = pending_rebind
        {
            let current = interrupted.is_none()
                && boundary.as_ref().is_some_and(|b| {
                    let gate = b.gate.snapshot();
                    !b.physical_finished()
                        && gate.authorization() == serial
                        && gate.state() == t::boundary::State::Ineligible
                        && b.policy().map(|p| p.load().mode()) == Some(policy.mode())
                });
            if current {
                if let Some(serial::Continuation::PreparedNext {
                    input,
                    serial: old_serial,
                    policy: old_policy,
                }) = queued.as_mut()
                    && input.request.stamp.source_generation == source
                    && current_projection.identity == predecessor
                {
                    // Original same source input, not a replacement decoder or
                    // invented B identity. Provider activation still proves B.
                    *old_serial = serial;
                    *old_policy = policy;
                    continue;
                }
                if let Some(old) = prepared_authorization.filter(|d| {
                    d.predecessor == predecessor && d.successor.source_generation == source
                }) && queued.is_none()
                {
                    queued = Some(serial::Continuation::Rebind(t::SuccessorAuthorization {
                        serial,
                        policy,
                        predecessor,
                        successor: old.successor,
                    }));
                }
            }
        }
        if let Some(serial::Continuation::Discard { source }) = queued.as_ref() {
            let source = *source;
            let Some(descriptor) =
                prepared_authorization.filter(|d| d.successor.source_generation == source)
            else {
                if interrupted.is_some() {
                    // A failed/unopened original candidate has no selective
                    // native receipt. Keep the request owned through actual
                    // whole-task retirement; never invent source retirement.
                    queued = None;
                    continue;
                }
                fault = Some(t::Error::Stale.into());
                break;
            };
            if let Err(error) = worker.begin_discard(descriptor.successor) {
                fault = Some(error.into());
                break;
            }
            next_projection = None;
            let Some(previous) = predecessor_projection.take() else {
                fault = Some(t::Error::Invariant.into());
                break;
            };
            current_projection = previous;
            predecessor_retired = true;
            let b = boundary.as_ref().unwrap();
            b.publish_native_discard(source);
            if b.request_discard(source).is_err() {
                fault = Some(t::Error::Stale.into());
                break;
            }
            discarding = Some(descriptor.successor);
            queued = None;
            continue;
        }
        if interrupted.is_some() {
            // Physical Finish stays sticky. Discard above may still discharge
            // uncommitted B while A follows its original safe drain path.
            if let Err(error) = worker.pump(&clock) {
                fault = Some(error.into());
                break;
            }
            #[cfg(test)]
            if matches!(
                interrupted.as_ref(),
                Some(Fault::Transport(t::Error::IncompatibleTuple))
            ) {
                // This real pump accepted the retained interruption. It is NOT
                // the final decoder result: a later pump/error can still win.
                cancel.test_publish_decoder_drain();
                if let Some(boundary) = &boundary {
                    // Reuse the original fixture gate, after this drain pump.
                    // Once held, output can finish EOF before the next outer
                    // cancellation check. Production has neither this hold nor
                    // the acknowledgement scalar.
                    boundary.decoder_terminal_pump_test_gate.pass();
                }
            }
            if let Err(error) = cancel.0.signals.decoder.wait(2) {
                fault = Some(error.into());
            }
            continue;
        }
        if let Some(serial::Continuation::Rebind(descriptor)) = queued.as_ref() {
            let descriptor = *descriptor;
            // The issuer may refresh policy only for the exact original B.
            // Neither a new scalar serial nor a same TrackId grants retargeting.
            let same = prepared_authorization.is_some_and(|old| {
                old.predecessor == descriptor.predecessor && old.successor == descriptor.successor
            });
            let current = boundary.as_ref().is_some_and(|b| {
                let gate = b.gate.snapshot();
                gate.authorization() == descriptor.serial
                    && gate.state() == t::boundary::State::Ineligible
                    && b.policy().map(|p| p.load().mode()) == Some(descriptor.policy.mode())
            });
            if same && current {
                match worker.publish_successor_authorization(descriptor) {
                    Ok(()) => {
                        prepared_authorization = Some(descriptor);
                        if let Some(b) = &boundary {
                            let _ = b.gate.authorize(descriptor.serial);
                        }
                        queued = None;
                    }
                    Err(t::Error::Busy) => (), // Original ring backpressure, no replay/open.
                    Err(error) => {
                        fault = Some(error.into());
                        break;
                    }
                }
            } else {
                queued = None; // Accepted but superseded scalar, no source ownership.
            }
        }
        // A verified zero-output initial source needs no native write or DSP
        // bank. The presence of a successor channel alone is not a successor:
        // wait for its actual Finish/Next decision before classifying handoff.
        if let Some(position) = empty_initial {
            if queued.is_none() && !continuation_finished {
                if let Err(error) = cancel.0.signals.decoder.wait(2) {
                    fault = Some(error.into());
                }
                continue;
            }
            if queued.as_ref().is_some_and(serial::Continuation::is_next) {
                interrupted = Some(t::Error::HandoffCapacity.into());
            }
            if let Err(error) = worker.finish_next() {
                fault = Some(error.into());
                break;
            }
            queued = None;
            terminal_frame.store(position, Ordering::Release);
            latch.store(2, Ordering::Release);
            let _ = cancel.0.signals.output.wake();
            empty_initial = None;
            continue;
        }
        if matches!(queued, Some(serial::Continuation::Finish)) {
            if let Some(b) = &boundary {
                b.publish_physical_finish();
            }
            if let Err(error) = worker.finish_next() {
                fault = Some(error.into());
                break;
            }
            queued = None;
            continuation_finished = true;
        } else if matches!(queued, Some(serial::Continuation::Exhausted)) {
            worker.prepare_exhaustion();
            queued = None;
            continuation_finished = true;
        } else if predecessor_retired && queued.as_ref().is_some_and(serial::Continuation::is_next)
        {
            let (input, authorization) = queued.take().unwrap().into_next().unwrap();
            let prepared = worker.provider_mut().successor(
                *input,
                &current_projection.decision,
                cancel.native(),
            );
            match prepared {
                Ok(segment) => {
                    let descriptor =
                        authorization.map(|(serial, policy)| t::SuccessorAuthorization {
                            serial,
                            policy,
                            predecessor: current_projection.identity,
                            successor: segment.identity,
                        });
                    next_advertised = false;
                    next_projection = Some(Ready {
                        identity: segment.identity,
                        spec: segment.spec,
                        decision: segment.decision.clone(),
                        period_frames: plan.period_frames,
                        buffer_frames: plan.buffer_frames,
                        boundary_trim_unknown: false,
                        dsp_facts: worker.provider_mut().dsp_facts(),
                        conversion: None,
                        incarnation: None,
                    });
                    if let Some(descriptor) = descriptor {
                        if let Err(error) = worker.begin_speculation(descriptor.successor) {
                            fault = Some(error.into());
                            break;
                        }
                        let mut previous = current_projection.clone();
                        previous.dsp_facts = None;
                        predecessor_projection = Some(previous);
                    }
                    if let Err(error) = worker.next(segment) {
                        fault = Some(error.into());
                        break;
                    }
                    if let Some(descriptor) = descriptor {
                        if let Err(error) = worker.publish_successor_authorization(descriptor) {
                            fault = Some(error.into());
                            break;
                        }
                        if let Some(boundary) = &boundary {
                            // Validated candidate descriptor is delivered first.
                            // A raced invalidation never reopens its old serial.
                            let _ = boundary.gate.authorize(descriptor.serial);
                        }
                        prepared_authorization = Some(descriptor);
                    }
                    worker.expect_next();
                    predecessor_retired = false;
                }
                Err(error) => {
                    if matches!(error, Fault::Transport(t::Error::IncompatibleTuple)) {
                        if let Some(b) = &boundary {
                            b.publish_physical_finish();
                        }
                        interrupted = Some(error);
                        if let Err(error) = worker.finish_next() {
                            fault = Some(error.into());
                        }
                        continue;
                    }
                    fault = Some(error);
                    break;
                }
            }
        }
        #[cfg(test)]
        if let Some(boundary) = &boundary {
            boundary.decoder_terminal_pump_test_gate.pass();
        }
        // Publish B's actual constructed binding before its first PCM can
        // enter the transport. The facade already treats this as Successor
        // readiness; only a consumed cursor may promote B into presentation.
        // A/R can prepare B from real facts while A remains queued/audible.
        let next_incarnation = if !next_advertised && next_projection.is_some() {
            match worker.incarnation() {
                Ok(incarnation) => Some(incarnation),
                Err(t::Error::HandoffNotReady) => None,
                Err(error) => {
                    fault = Some(error.into());
                    break;
                }
            }
        } else {
            None
        };
        if !next_advertised
            && let Some(next) = next_projection.as_mut()
            && let Some(incarnation) = next_incarnation
            && incarnation.identity() == next.identity
        {
            let conversion = match worker.conversion_facts() {
                Ok(facts) => facts,
                Err(error) => {
                    fault = Some(error.into());
                    break;
                }
            };
            if !incarnation.matches(conversion) {
                fault = Some(t::Error::Invariant.into());
                break;
            }
            next.conversion = Some(conversion);
            next.incarnation = Some(incarnation);
            next.boundary_trim_unknown = worker.trim_unknown();
            match ready.try_send(next.clone()) {
                Ok(()) => next_advertised = true,
                Err(mpsc::TrySendError::Full(_)) => {
                    // Port consumption performs the real level wake. Do not
                    // advance B while its bounded readiness channel is full.
                    if let Err(error) = cancel.0.signals.decoder.wait(u32::MAX) {
                        fault = Some(error.into());
                    }
                    continue;
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    fault = Some(Fault::Disconnected);
                    break;
                }
            }
        }
        let pumped = worker.pump(&clock);
        if let Err(error) = publish_bridge_completion(&mut worker, &mut pending_commit) {
            fault = Some(error.into());
            break;
        }
        let progress = match pumped {
            Ok(v) => v,
            Err(e) => {
                fault = Some(e.into());
                break;
            }
        };
        let end = matches!(progress, t::worker::Progress::ProducedEnd(_));
        if end {
            predecessor_retired = true;
        }
        if let t::worker::Progress::Interrupted(error) = progress {
            if let Some(b) = &boundary {
                b.publish_physical_finish();
            }
            interrupted = Some(Fault::Transport(error));
            if let Err(error) = worker.finish_next() {
                fault = Some(error.into());
            }
            continue;
        }
        if matches!(progress, t::worker::Progress::CommittedNext(_)) {
            let Some(mut next) = next_projection.take() else {
                fault = Some(t::Error::Invariant.into());
                break;
            };
            next.boundary_trim_unknown = worker.trim_unknown();
            match worker.conversion_facts() {
                Ok(conversion) => {
                    next.conversion = Some(conversion);
                    match worker.incarnation() {
                        Ok(incarnation) => next.incarnation = Some(incarnation),
                        Err(error) => {
                            fault = Some(error.into());
                            break;
                        }
                    }
                }
                Err(error) => {
                    fault = Some(error.into());
                    break;
                }
            }
            current_projection = next;
            if !next_advertised && ready.try_send(current_projection.clone()).is_err() {
                fault = Some(Fault::Disconnected);
                break;
            }
            next_advertised = false;
        }
        if !advertised && (worker.writer().queued_slots() >= target || end) {
            #[cfg(test)]
            control.test_record_diagnostic([
                0,
                3,
                current_projection.identity.output_epoch,
                current_projection.identity.segment,
                u64::from(current_projection.spec.rate),
                current_projection
                    .spec
                    .exact_presentation_total
                    .unwrap_or(u64::MAX),
                worker.writer().queued_slots() as u64,
                current_projection.buffer_frames as u64,
                current_projection.period_frames as u64,
                0,
                0,
                0,
            ]);
            if ready.send(current_projection.clone()).is_err() {
                fault = Some(Fault::Disconnected);
                break;
            }
            construction.publish_ready();
            if end && worker.writer().queued_slots() == 0 {
                // ProducedEnd confirms pipeline completion and actual Source
                // retirement. Publish its absolute extent before the ready latch.
                let position = verified_end
                    .as_ref()
                    .and_then(|read| read())
                    .or(spec.exact_presentation_total);
                let Some(position) = position else {
                    fault = Some(Fault::Transport(t::Error::Invariant));
                    break;
                };
                if request.target.is_some_and(|target| target > position) {
                    fault = Some(Fault::Transport(t::Error::Source(
                        t::SourceFault::SeekLimit,
                    )));
                    break;
                }
                if successors.is_some()
                    && !continuation_finished
                    && !terminal_ready_without_successor
                {
                    empty_initial = Some(position);
                    advertised = true;
                    continue;
                }
                terminal_frame.store(position, Ordering::Release);
                if terminal_ready_without_successor {
                    if let Err(error) = worker.finish_next() {
                        fault = Some(error.into());
                        break;
                    }
                    queued = None;
                    initial_terminal = true;
                }
            }
            latch.store(
                if end && worker.writer().queued_slots() == 0 {
                    2
                } else {
                    1
                },
                Ordering::Release,
            );
            let _ = cancel.0.signals.output.wake();
            advertised = true;
        }
        if progress.needs_wait() {
            match worker.before_cutover_wait(cutover_observed, &mut cutover_registered) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    fault = Some(error.into());
                    break;
                }
            }
            // Retain the existing serial owner's background-service cadence.
            // This does not replay a commit: worker retries its armed permit
            // only on the real level/sequence and the original request is held.
            if let Err(error) = cancel.0.signals.decoder.wait(2) {
                fault = Some(error.into());
                break;
            }
            if let Err(error) = worker.after_cutover_wait(cutover_observed) {
                fault = Some(error.into());
                break;
            }
            cutover_registered = None;
        }
    }
    // A peer can cancel the pump after consuming the terminal drain. Keep
    // the cause of the drain unless the decoder encountered a new fault.
    if let Some(interrupted) = interrupted
        && matches!(fault, None | Some(Fault::Transport(t::Error::Canceled)))
    {
        fault = Some(interrupted);
    }
    if let Some(original) = pending_commit.take() {
        let error = match fault.as_ref() {
            Some(Fault::Transport(error)) => *error,
            _ => t::Error::Canceled,
        };
        let _ = original.reply.try_send(Err(error));
        (original.wake)();
    }
    #[cfg(test)]
    cancel.test_publish_decoder_outcome(serial::DecoderOutcomeStage::PumpFixed, fault.as_ref());
    let _ = cancel.request();
    let mut cleanup = worker.retire_canceled_source().err();
    while !output_done.load(Ordering::Acquire) {
        if let Some(service) = &mut background {
            service();
        }
        if let Err(e) = cancel.0.signals.decoder.wait(10) {
            cleanup.get_or_insert(e);
        }
    }
    let mut retired = false;
    if control.acknowledged() == control.requested() {
        match worker.retire() {
            Ok(()) => retired = true,
            Err(e) => {
                cleanup.get_or_insert(e);
            }
        }
    }
    if retired {
        match worker.into_provider() {
            Ok(provider) => return release_owner(provider, fault, cleanup),
            Err(_) => unreachable!("retired worker returns provider"),
        }
    }
    // A failed ACK/retirement is fatal. Drop is never a positive cleanup result.
    drop(worker);
    DecodeExit {
        unbound_retirement: None,
        fault,
        cleanup,
        retired,
    }
}

/// One result path for every acquired owner. Keep primary and cleanup separate.
fn release_owner<P: DecodeOwner>(
    mut owner: P,
    fault: Option<Fault>,
    mut cleanup: Option<t::Error>,
) -> DecodeExit {
    let release = owner.release();
    if let Err(error) = &release {
        cleanup.get_or_insert(match error {
            Fault::Transport(e) => *e,
            Fault::Source(e) => t::Error::Source(e.fault),
            _ => t::Error::Invariant,
        });
    }
    DecodeExit {
        unbound_retirement: None,
        fault,
        cleanup,
        retired: release.is_ok(),
    }
}

#[allow(clippy::too_many_arguments)] // Explicit one-way setup/telemetry endpoints.
fn output_run<O: OutputFactory>(
    factory: O,
    settings: AudioSettings,
    cancel: &Cancellation,
    specs: mpsc::Receiver<Result<pcm::StreamSpec>>,
    plans: mpsc::SyncSender<Result<Plan>>,
    renders: mpsc::Receiver<RenderPacket>,
    cursors: Producer<Observation>,
    state: &AtomicU8,
    started: &AtomicBool,
    gain: &Level,
) -> OutputExit {
    output_run_gated(
        factory, settings, cancel, specs, plans, renders, cursors, state, started, gain, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn output_run_gated<O: OutputFactory>(
    factory: O,
    settings: AudioSettings,
    cancel: &Cancellation,
    specs: mpsc::Receiver<Result<pcm::StreamSpec>>,
    plans: mpsc::SyncSender<Result<Plan>>,
    renders: mpsc::Receiver<RenderPacket>,
    mut cursors: Producer<Observation>,
    state: &AtomicU8,
    started: &AtomicBool,
    gain: &Level,
    gate: Option<&StartGate>,
) -> OutputExit {
    let failed = |fault| OutputExit {
        fault: Some(OpenFailure {
            primary: fault,
            cleanup: None,
            close: None,
        }),
        cursor: Default::default(),
        submissions: Default::default(),
        ack: false,
        renderer: None,
    };
    let spec = match specs.recv() {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => return failed(e),
        Err(_) => return failed(Fault::Disconnected),
    };
    #[cfg(feature = "application-integration-controls")]
    factory.observe_format_received();
    // Observe cancellation again on the original output owner, after transfer
    // and before its factory can acquire native/COM resources.
    if cancel.requested() {
        let fault = Fault::Transport(t::Error::Canceled);
        let _ = plans.send(Err(fault.clone()));
        return failed(fault);
    }
    let mut opened = match factory.open(spec, settings, cancel) {
        Ok(v) => v,
        Err(failure) => {
            let _ = plans.send(Err(Fault::Transport(t::Error::Canceled)));
            return OutputExit {
                fault: Some(failure),
                cursor: Default::default(),
                submissions: Default::default(),
                ack: false,
                renderer: None,
            };
        }
    };
    // Explicit diagnostic-only selector, evaluated off service before setup.
    // Default tests and every production binary allocate no extra trace owner.
    #[cfg(test)]
    let startup_trace_enabled = std::env::var_os("KOUPHONIC_TEST_FIRST_WRITE_TRACE").is_some();
    #[cfg(test)]
    let startup_trace = opened.device.test_worker_probe().or_else(|| {
        startup_trace_enabled.then(|| {
            Arc::new(t::diagnostic_events::EventLog::new(
                t::diagnostic_events::CAPACITY,
            ))
        })
    });
    let plan = Plan {
        decision: opened.decision,
        buffer_frames: opened.buffer_frames,
        period_frames: opened.period_frames,
        #[cfg(test)]
        worker_probe: startup_trace.clone(),
    };
    if plans.send(Ok(plan)).is_err() {
        let cleanup = opened.device.close().err();
        return OutputExit {
            fault: Some(OpenFailure {
                primary: Fault::Disconnected,
                cleanup,
                close: None,
            }),
            cursor: Default::default(),
            submissions: Default::default(),
            ack: false,
            renderer: None,
        };
    }
    let RenderPacket {
        mut renderer,
        identity,
        ready,
        terminal_frame,
        initial_dsp,
        preparation_worker,
    } = match renders.recv() {
        Ok(v) => v,
        Err(_) => {
            let cleanup = opened.device.close().err();
            return OutputExit {
                fault: Some(OpenFailure {
                    primary: Fault::Disconnected,
                    cleanup,
                    close: None,
                }),
                cursor: Default::default(),
                submissions: Default::default(),
                ack: false,
                renderer: None,
            };
        }
    };
    let mut cursor = t::Cursor::default();
    let result = catch_unwind(AssertUnwindSafe(|| -> t::Result<()> {
        while ready.load(Ordering::Acquire) == 0 && !cancel.requested() {
            opened.device.wait(u32::MAX)?;
        }
        if cancel.requested() {
            return Err(t::Error::Canceled);
        }
        if let Some(worker) = preparation_worker.get().copied() {
            renderer.install_preparation_worker(identity, worker)?;
        } else if renderer.incremental_enabled() {
            return Err(t::Error::Invariant);
        }
        renderer.poll_control_turn()?;
        if ready.load(Ordering::Acquire) == 2 {
            if let Some(gate) = gate {
                let service = renderer.service_progress().cloned();
                let mut registered = None;
                gate.hold(cancel, false, || {
                    let observed = service.as_ref().map(SignalProgress::snapshot).transpose()?;
                    renderer.poll_control_turn()?;
                    wait_output_progress(
                        &mut opened.device,
                        service.as_ref(),
                        observed,
                        &mut registered,
                    )
                })?;
            }
            // Absolute terminal extent crosses the readiness publication, not
            // a physical-consumption claim or a fabricated source-frame zero.
            cursor = t::Cursor {
                identity: Some(identity),
                source_frame: terminal_frame.load(Ordering::Acquire),
                ended: true,
                ..Default::default()
            };
            state.store(2, Ordering::Release);
            return Ok(());
        }
        #[cfg(test)]
        {
            let (limits, native_bytes) = renderer.diagnostic_resources();
            opened.device.test_transport_resources(limits, native_bytes);
        }
        if let Some(setup) = initial_dsp {
            let service = renderer.service_progress().cloned();
            let mut registered = None;
            loop {
                let observed = service.as_ref().map(SignalProgress::snapshot).transpose()?;
                #[cfg(test)]
                let permitted = opened.device.test_initial_dsp_permitted();
                #[cfg(not(test))]
                let permitted = true;
                if permitted && renderer.prepare_initial_dsp(&setup, identity)? {
                    break;
                }
                if cancel.requested() {
                    return Err(t::Error::Canceled);
                }
                // The same real predicate is retried after registration; only
                // the independent service event may release a stable wait.
                wait_output_progress(
                    &mut opened.device,
                    service.as_ref(),
                    observed,
                    &mut registered,
                )?;
            }
            #[cfg(test)]
            opened
                .device
                .test_startup_observe(StartupObservation::BarrierPassed);
        }
        if cancel.requested() {
            return Err(t::Error::Canceled);
        }
        if let Some(gate) = gate {
            let service = renderer.service_progress().cloned();
            let mut registered = None;
            #[cfg(test)]
            renderer.test_startup_trace(40, gate.startup_bits(cancel));
            gate.hold(cancel, true, || {
                #[cfg(test)]
                renderer.test_startup_trace(41, gate.startup_bits(cancel));
                let observed = service.as_ref().map(SignalProgress::snapshot).transpose()?;
                renderer.poll_control_turn()?;
                #[cfg(test)]
                renderer.test_startup_trace(42, gate.startup_bits(cancel));
                let result = wait_output_progress(
                    &mut opened.device,
                    service.as_ref(),
                    observed,
                    &mut registered,
                );
                #[cfg(test)]
                renderer.test_startup_trace(43, gate.startup_bits(cancel));
                result
            })?;
            #[cfg(test)]
            renderer.test_startup_trace(44, gate.startup_bits(cancel));
        }
        if renderer.incremental_enabled() {
            cursor = incremental_output_loop(
                &mut renderer,
                &mut opened.device,
                cancel,
                &mut cursors,
                state,
                started,
                gain,
                gate,
            )?;
            return Ok(());
        }
        let initial = opened.device.available()?;
        if initial == 0 {
            return Err(t::Error::Capacity);
        }
        let service_gain = gain.load()?;
        #[cfg(test)]
        opened
            .device
            .test_startup_observe(StartupObservation::RenderBegin {
                frames: initial,
                initial: true,
            });
        let service_result = renderer.service(&mut opened.device, initial, service_gain);
        #[cfg(test)]
        {
            let accepted = renderer.dsp().map(|d| d.topology_progress().1);
            let scalar = renderer.dsp().and_then(|d| d.transition_progress());
            let unfinished = renderer.dsp().is_some_and(|d| {
                matches!(
                    d.topology_progress().0.phase,
                    t::dsp::TopologyPhase::Guard
                        | t::dsp::TopologyPhase::Fade
                        | t::dsp::TopologyPhase::Restore
                )
            });
            opened
                .device
                .test_startup_observe(StartupObservation::RenderEnd {
                    frames: initial,
                    initial: true,
                    successful: service_result.is_ok(),
                    error: service_result.as_ref().err().copied(),
                    revision: accepted.and_then(|p| p.revision).map_or(0, |r| r.get()),
                    guard: accepted.map_or(0, |p| p.guard_frames),
                    fade: accepted.map_or(0, |p| p.fade_frames),
                    scalar_revision: scalar.as_ref().map_or(0, |p| p.revision.get()),
                    scalar_frames: scalar.as_ref().map_or(0, |p| p.accepted_frames),
                    unfinished_topology: unfinished,
                    submitted: renderer.timeline().submitted(),
                    consumed: renderer.timeline().consumed(),
                });
        }
        service_result?;
        let _ = cursors.push(Observation {
            cursor,
            submissions: renderer.submissions(),
        });
        if cancel.requested() {
            return Err(t::Error::Canceled);
        }
        opened.device.start()?;
        started.store(true, Ordering::Release);
        state.store(1, Ordering::Release);
        while !cancel.requested() {
            cursor = renderer.poll(&mut opened.device)?;
            #[cfg(test)]
            {
                let submissions = renderer.submissions();
                opened
                    .device
                    .test_startup_observe(StartupObservation::ClockCursor {
                        cursor,
                        submitted: renderer.timeline().submitted(),
                        consumed: renderer.timeline().consumed(),
                        origin: renderer.timeline().qualification_clock_origin(),
                        content: submissions.content,
                        silence: submissions.silence,
                        starvation: submissions.starvation,
                        padding: submissions.padding,
                    });
            }
            let _ = cursors.push(Observation {
                cursor,
                submissions: renderer.submissions(),
            });
            if renderer.terminal_consumed() {
                state.store(2, Ordering::Release);
                break;
            }
            if opened.device.wait(10)? {
                let frames = opened.device.available()?;
                if frames > 0 {
                    let service_gain = gain.load()?;
                    #[cfg(test)]
                    opened
                        .device
                        .test_startup_observe(StartupObservation::RenderBegin {
                            frames: frames,
                            initial: false,
                        });
                    let service_result = renderer.service(&mut opened.device, frames, service_gain);
                    #[cfg(test)]
                    {
                        let accepted = renderer.dsp().map(|d| d.topology_progress().1);
                        let scalar = renderer.dsp().and_then(|d| d.transition_progress());
                        let unfinished = renderer.dsp().is_some_and(|d| {
                            matches!(
                                d.topology_progress().0.phase,
                                t::dsp::TopologyPhase::Guard
                                    | t::dsp::TopologyPhase::Fade
                                    | t::dsp::TopologyPhase::Restore
                            )
                        });
                        opened
                            .device
                            .test_startup_observe(StartupObservation::RenderEnd {
                                frames: frames,
                                initial: false,
                                successful: service_result.is_ok(),
                                error: service_result.as_ref().err().copied(),
                                revision: accepted.and_then(|p| p.revision).map_or(0, |r| r.get()),
                                guard: accepted.map_or(0, |p| p.guard_frames),
                                fade: accepted.map_or(0, |p| p.fade_frames),
                                scalar_revision: scalar.as_ref().map_or(0, |p| p.revision.get()),
                                scalar_frames: scalar.as_ref().map_or(0, |p| p.accepted_frames),
                                unfinished_topology: unfinished,
                                submitted: renderer.timeline().submitted(),
                                consumed: renderer.timeline().consumed(),
                            });
                    }
                    service_result?;
                    #[cfg(test)]
                    opened
                        .device
                        .test_startup_observe(StartupObservation::FirstRefill);
                    let _ = cancel.0.signals.decoder.wake();
                }
            }
        }
        Ok(())
    }));
    let mut primary = match result {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(Fault::Transport(e)),
        Err(_) => Some(Fault::OutputPanicked),
    };
    let record_cleanup_panic = |primary: &mut Option<Fault>| {
        // Cancellation explains why cleanup ran. Preserve an operational
        // failure, but let a cleanup panic take precedence over cancellation.
        if matches!(primary, None | Some(Fault::Transport(t::Error::Canceled))) {
            *primary = Some(Fault::OutputPanicked);
        }
    };
    let _ = cancel.request();
    let quiesced = catch_unwind(AssertUnwindSafe(|| {
        let last = renderer.quiesce(&mut opened.device)?;
        if cancel.0.settings_restart.load(Ordering::Acquire)
            && started.load(Ordering::Acquire)
            && primary.as_ref().is_none_or(|fault| matches!(fault, Fault::Transport(t::Error::Canceled)))
            && renderer.settle_terminal_at_halt()
        {
            state.store(2, Ordering::Release);
        }
        Ok(last)
    }));
    let (ack, quiesce_error) = match quiesced {
        Ok(Ok(last)) => {
            if ready.load(Ordering::Acquire) != 2 {
                cursor = last;
            }
            (true, None)
        }
        Ok(Err(e)) => (false, Some(e)),
        Err(_) => {
            record_cleanup_panic(&mut primary);
            (false, Some(t::Error::Invariant))
        }
    };
    let close = catch_unwind(AssertUnwindSafe(|| opened.device.close()));
    let close_error = match close {
        Ok(v) => v.err(),
        Err(_) => {
            record_cleanup_panic(&mut primary);
            Some(t::Error::Invariant)
        }
    };
    // Read/format only after original output halt/consuming close, never service.
    #[cfg(test)]
    if startup_trace_enabled && let Some(trace) = startup_trace.as_ref() {
        let records = trace.snapshot();
        eprintln!(
            "T_STARTUP_TRACE capacity={} requested_slot_bytes={} overflow={} records={}",
            trace.capacity(),
            trace.requested_slot_bytes(),
            trace.overflowed(),
            records.len()
        );
        // Select T/R records BEFORE applying the text cap. Worker records may
        // occupy the raw prefix/tail and must not hide a single middle wait.
        let selected: Vec<_> = records
            .iter()
            .enumerate()
            .filter(|(_, fields)| (90..=94).contains(&fields[1]))
            .collect();
        eprintln!("T_STARTUP_TRACE selected_T_R={}", selected.len());
        for (selected_index, (index, fields)) in selected
            .iter()
            .enumerate()
            .filter(|(index, _)| *index < 64 || *index >= selected.len().saturating_sub(16))
        {
            eprintln!("T_STARTUP_TRACE selected={selected_index} raw={index}: {fields:?}");
        }
    }
    let source_return_error = renderer
        .retire_source_bindings(ack && close_error.is_none())
        .err()
        .filter(|e| *e != t::Error::Busy);
    let cleanup = quiesce_error.or(source_return_error);
    // Final cursor never depends on bounded intermediate telemetry delivery.
    let _ = cursors.push(Observation {
        cursor,
        submissions: renderer.submissions(),
    });
    OutputExit {
        fault: primary
            .map(|primary| OpenFailure {
                primary,
                cleanup,
                close: close_error,
            })
            .or_else(|| {
                cleanup.or(close_error).map(|e| OpenFailure {
                    primary: Fault::Transport(e),
                    cleanup: Some(e),
                    close: close_error,
                })
            }),
        cursor,
        submissions: renderer.submissions(),
        ack,
        renderer: Some(renderer),
    }
}

/// Test-only probe of the actual original output loop. Setup supplies the same
/// preinstalled lane and renderer as decode_run; no native endpoint is opened.
#[cfg(test)]
pub(crate) fn source_runtime_prestart_probe(
    renderer: t::Renderer,
    control: Arc<t::Control>,
    decision: policy::Decision,
    identity: pcm::Identity,
    fail: bool,
) -> (t::Renderer, Vec<u8>, bool, usize, bool) {
    initial_dsp_prestart_probe(renderer, control, decision, identity, fail, None, None)
}
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn initial_dsp_prestart_probe(
    renderer: t::Renderer,
    control: Arc<t::Control>,
    decision: policy::Decision,
    identity: pcm::Identity,
    fail: bool,
    initial_dsp: Option<t::dsp::InitialDspSetup>,
    prestart: Option<Box<dyn FnMut() -> bool + Send>>,
) -> (t::Renderer, Vec<u8>, bool, usize, bool) {
    initial_dsp_target_prestart_probe(
        renderer,
        control,
        decision,
        identity,
        fail,
        initial_dsp,
        prestart,
        None,
    )
}
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn initial_dsp_target_prestart_probe(
    renderer: t::Renderer,
    control: Arc<t::Control>,
    decision: policy::Decision,
    identity: pcm::Identity,
    fail: bool,
    initial_dsp: Option<t::dsp::InitialDspSetup>,
    prestart: Option<Box<dyn FnMut() -> bool + Send>>,
    desired: Option<DesiredState>,
) -> (t::Renderer, Vec<u8>, bool, usize, bool) {
    struct Wake;
    impl t::Wake for Wake {
        fn wake(&self) -> t::Result<()> {
            Ok(())
        }
    }
    impl Signal for Wake {
        fn wait(&self, _: u32) -> t::Result<bool> {
            Ok(false)
        }
    }
    #[derive(Default)]
    struct Record {
        bytes: Vec<u8>,
        started: bool,
        closed: usize,
    }
    struct Device {
        gate: Option<Arc<StartGate>>,
        held_waits: usize,
        record: Arc<Mutex<Record>>,
        cancel: Cancellation,
        fail: bool,
        prestart: Option<Box<dyn FnMut() -> bool + Send>>,
    }
    impl t::Device for Device {
        fn clock(&mut self) -> t::Result<(u64, u64)> {
            Ok((0, 48000))
        }
        fn write(&mut self, _: usize, bytes: &[u8]) -> t::Result<()> {
            let mut record = self.record.lock().unwrap();
            assert!(!record.started, "First physical write precedes Start");
            if self.fail {
                return Err(t::Error::WriteFailed);
            }
            record.bytes.extend_from_slice(bytes);
            Ok(())
        }
        fn halt(&mut self) -> t::Result<()> {
            Ok(())
        }
    }
    impl Output for Device {
        fn start(&mut self) -> t::Result<()> {
            let mut record = self.record.lock().unwrap();
            assert!(!record.bytes.is_empty());
            record.started = true;
            Ok(())
        }
        fn available(&mut self) -> t::Result<usize> {
            Ok(32)
        }
        fn wait(&mut self, _: u32) -> t::Result<bool> {
            if let Some(gate) = &self.gate
                && gate.validated.load(Ordering::Acquire)
                && gate.desired.load(Ordering::Acquire) != DesiredState::Playing as u8
            {
                let record = self.record.lock().unwrap();
                assert!(record.bytes.is_empty() && !record.started);
                self.held_waits += 1;
                if self.held_waits == 2 {
                    gate.desired
                        .store(DesiredState::Playing as u8, Ordering::Release);
                }
                return Ok(false);
            }
            if !self.record.lock().unwrap().started
                && let Some(probe) = &mut self.prestart
                && probe()
            {
                return Ok(false);
            }
            self.cancel.request()?;
            Ok(false)
        }
        fn close(self) -> t::Result<()> {
            self.record.lock().unwrap().closed += 1;
            Ok(())
        }
    }
    struct Factory {
        gate: Option<Arc<StartGate>>,
        record: Arc<Mutex<Record>>,
        decision: policy::Decision,
        fail: bool,
        prestart: Option<Box<dyn FnMut() -> bool + Send>>,
    }
    impl OutputFactory for Factory {
        type Device = Device;
        fn open(
            self,
            _: pcm::StreamSpec,
            _: AudioSettings,
            cancel: &Cancellation,
        ) -> std::result::Result<Opened<Device>, OpenFailure> {
            Ok(Opened {
                device: Device {
                    gate: self.gate,
                    held_waits: 0,
                    record: self.record,
                    cancel: cancel.clone(),
                    fail: self.fail,
                    prestart: self.prestart,
                },
                decision: self.decision,
                buffer_frames: 512,
                period_frames: 32,
            })
        }
    }
    let layout = decision.wire.tuple().layout();
    let spec = pcm::StreamSpec {
        rate: 48000,
        layout,
        native: pcm::NativeSample::F64,
        organization: pcm::Organization::Interleaved,
        exact_presentation_total: None,
        trim_owner: pcm::TrimOwner::Symphonia,
        trim: pcm::TrimStatus::Unavailable,
        timebase: pcm::Rational::new(1, 48000).unwrap(),
        revision: 1,
    };
    let record = Arc::new(Mutex::new(Record::default()));
    let cancel = Cancellation::new(
        identity.output_epoch,
        Signals {
            decoder: Arc::new(Wake),
            output: Arc::new(Wake),
        },
    );
    cancel.install(control).unwrap();
    let (spec_send, specs) = mpsc::sync_channel(1);
    spec_send.send(Ok(spec)).unwrap();
    let (plans, _plan_receive) = mpsc::sync_channel(1);
    let (render_send, renders) = mpsc::sync_channel(1);
    render_send
        .send(RenderPacket {
            renderer: RendererOwner::new(renderer).unwrap(),
            identity,
            ready: Arc::new(AtomicU8::new(1)),
            terminal_frame: Arc::new(AtomicU64::new(0)),
            initial_dsp,
            // Legacy probe constructs no Worker; absence grants no preparation authority.
            preparation_worker: Arc::new(std::sync::OnceLock::new()),
        })
        .unwrap_or_else(|_| panic!("probe packet"));
    let (cursors, _) = RingBuffer::new(4);
    let state = AtomicU8::new(0);
    let started = AtomicBool::new(false);
    let gain = Level {
        gain: AtomicU64::new(0.9f64.to_bits()),
        muted: AtomicBool::new(false),
    };
    let gate = desired.map(|desired| Arc::new(StartGate::new(desired)));
    let exit = output_run_gated(
        Factory {
            gate: gate.clone(),
            record: record.clone(),
            decision,
            fail,
            prestart,
        },
        AudioSettings::default(),
        &cancel,
        specs,
        plans,
        renders,
        cursors,
        &state,
        &started,
        &gain,
        gate.as_deref(),
    );
    if let Some(gate) = gate {
        assert!(gate.validated.load(Ordering::Acquire));
        assert_eq!(
            gate.desired.load(Ordering::Acquire),
            DesiredState::Playing as u8
        );
    }
    let mut record = record.lock().unwrap();
    (
        exit.renderer.unwrap().into_inner(),
        std::mem::take(&mut record.bytes),
        record.started,
        record.closed,
        exit.fault.is_none(),
    )
}

#[cfg(test)]
#[path = "../../dev/tests/session_native_scheduling.rs"]
mod native_scheduling_probe;

/// Report whether an actual device wait reported a signal. A progress change
/// or first registration returns false without waiting: the owner must recheck
/// its real predicate. This bool grants no Start/DSP/content readiness.
fn wait_output_progress<D: Output>(
    device: &mut D,
    progress: Option<&SignalProgress>,
    observed: Option<u64>,
    registered: &mut Option<u64>,
) -> t::Result<bool> {
    if let (Some(progress), Some(observed)) = (progress, observed) {
        if progress.before_wait(observed, registered)? {
            return Ok(false); // No device wait/signal was observed on this retry.
        }
        let signaled = device.wait(u32::MAX)?;
        progress.after_wait(observed);
        progress.check()?;
        *registered = None;
        Ok(signaled)
    } else {
        device.wait(u32::MAX)
    }
}
/// Original output owner only. Every turn is bounded by the adopted q/a plan;
/// waiting holds no native buffer and publication/returns wake original events.
#[allow(clippy::too_many_arguments)]
fn incremental_output_loop<D: Output>(
    renderer: &mut t::Renderer,
    device: &mut D,
    cancel: &Cancellation,
    cursors: &mut Producer<Observation>,
    state: &AtomicU8,
    started: &AtomicBool,
    gain: &Level,
    gate: Option<&StartGate>,
) -> t::Result<t::Cursor> {
    let mut prefilled = false;
    let mut running = false;
    #[cfg(test)]
    let mut refilled = false;
    let service = renderer.service_progress().cloned();
    let mut registered = None;
    loop {
        let observed = service.as_ref().map(SignalProgress::snapshot).transpose()?;
        if cancel.requested() {
            return Err(t::Error::Canceled);
        }
        let cursor = renderer.poll(device)?;
        let _ = cursors.push(Observation {
            cursor,
            submissions: renderer.submissions(),
        });
        if running && renderer.terminal_consumed() {
            state.store(2, Ordering::Release);
            return Ok(cursor);
        }
        if !running && prefilled {
            let _ = renderer.resolve_startup_boundary()?;
        }
        if !running && prefilled && renderer.continuing_start_covered() {
            if let Some(gate) = gate {
                gate.hold(cancel, true, || {
                    let observed = service.as_ref().map(SignalProgress::snapshot).transpose()?;
                    renderer.poll_control_turn()?;
                    wait_output_progress(device, service.as_ref(), observed, &mut registered)
                })?;
            }
            if cancel.requested() {
                return Err(t::Error::Canceled);
            }
            device.start()?;
            started.store(true, Ordering::Release);
            state.store(1, Ordering::Release);
            running = true;
        }
        let available = device.available()?;
        #[cfg(test)]
        renderer.test_startup_trace(1, available);
        if renderer.assembly_ready() && (running || !prefilled) && available > 0 {
            #[cfg(test)]
            renderer.test_startup_trace(10, available);
            if renderer.submit_assembly(device, available)? > 0 {
                #[cfg(test)]
                if running && !refilled {
                    device.test_startup_observe(StartupObservation::FirstRefill);
                    refilled = true;
                }
                prefilled = true;
                continue;
            }
        }
        if !renderer.assembly_active() {
            // Exclusive assembles its next full transaction during native-covered
            // time, independently of current GetBuffer availability.
            if !renderer.begin_assembly(available, gain.load()?)? {
                #[cfg(test)]
                renderer.test_startup_trace(3, available);
                wait_output_progress(device, service.as_ref(), observed, &mut registered)?;
                continue;
            }
        }
        if !renderer.assembly_ready() {
            #[cfg(test)]
            renderer.test_startup_trace(5, available);
            let turn = renderer.assemble_turn(running.then_some(available))?;
            #[cfg(test)]
            renderer.test_startup_trace(
                match turn {
                    t::AssemblyTurn::Advanced => 6,
                    t::AssemblyTurn::Ready => 7,
                    t::AssemblyTurn::AwaitInput => 8,
                    t::AssemblyTurn::AwaitControl => 9,
                },
                available,
            );
            match turn {
                t::AssemblyTurn::Advanced => {
                    cancel.0.signals.output.wake()?;
                    thread::yield_now();
                    continue;
                }
                t::AssemblyTurn::Ready => continue,
                t::AssemblyTurn::AwaitInput | t::AssemblyTurn::AwaitControl => {
                    if !running && renderer.exhausted_startup_window() {
                        // A third retained source cannot be fabricated to satisfy
                        // coverage. Preserve the actual two-source limit visibly.
                        return Err(t::Error::HandoffCapacity);
                    }
                }
            }
        }
        if !running && prefilled && renderer.continuing_start_covered() {
            continue;
        }
        #[cfg(test)]
        renderer.test_startup_trace(12, available);
        wait_output_progress(device, service.as_ref(), observed, &mut registered)?;
    }
}
