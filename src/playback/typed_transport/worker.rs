//! One owning decoder and processor, explicitly cooperatively scheduled off render.
//! Provider operations may block; cancellation never fabricates an I/O deadline.
use super::*;
use std::time::{Duration, Instant};

static NEXT_WORKER_INCARNATION: AtomicU64 = AtomicU64::new(0);

/// Issued only by the original worker after constructed Pipeline/pool/lease
/// admission. A Ready publishes it only after actual source open/seek succeeds.
/// IDs describe this incarnation; they are not numerical or native permits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerIncarnation {
    identity: pcm::Identity,
    representation: crate::eq_contract::RepresentationIncarnation,
    source_binding: crate::eq_contract::SourceBindingSerial,
    supplied: pcm::Representation,
}
impl WorkerIncarnation {
    fn issue(identity: pcm::Identity, supplied: pcm::Representation) -> Result<Self> {
        let previous = NEXT_WORKER_INCARNATION
            .try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                old.checked_add(2)
            })
            .map_err(|_| Error::Capacity)?;
        let representation = crate::eq_contract::RepresentationIncarnation::new(
            std::num::NonZeroU64::new(previous + 1).ok_or(Error::Capacity)?,
        );
        let source_binding = crate::eq_contract::SourceBindingSerial::new(previous + 2)
            .map_err(|_| Error::Capacity)?;
        Ok(Self {
            identity,
            representation,
            source_binding,
            supplied,
        })
    }
    pub fn identity(self) -> pcm::Identity {
        self.identity
    }
    pub fn representation(self) -> crate::eq_contract::RepresentationIncarnation {
        self.representation
    }
    pub fn source_binding(self) -> crate::eq_contract::SourceBindingSerial {
        self.source_binding
    }
    pub fn supplied(self) -> pcm::Representation {
        self.supplied
    }
    pub fn matches(self, facts: processing::ConversionFacts) -> bool {
        self.identity == facts.config().identity && self.supplied == facts.representation()
    }
}

/// Immutable future facts observed from an actual retained worker FloatBridge.
/// This is preparation evidence only; W and publication happen later.
#[derive(Clone, Debug)]
pub struct PreparedBridge {
    pub serial: crate::eq_contract::CutoverSerial,
    pub intent: crate::eq_contract::ProcessingIntent,
    pub previous: WorkerIncarnation,
    pub replacement: WorkerIncarnation,
    pub conversion: Arc<processing::ConversionFacts>,
    pub resources: BridgeResources,
}
#[derive(Clone, Copy, Debug)]
pub struct BridgeResources {
    pub software_peak_bytes: usize,
    pub software_peak_frames: usize,
    pub processing_overlap_bytes: usize,
    pub facts_owner_bytes: usize,
    pub cutover_owner_bytes: usize,
    /// Same original session callback/error and publication-cell owners, once.
    pub session_control_heap_bytes: usize,
    /// Two original BlockPool instance Arc controls; PCM payloads are separate.
    pub publication_control_heap_bytes: usize,
    /// Conservative constructor envelope, distinct from software PCM/staging.
    /// Includes processing overlap, facts, watermark and session-control owners.
    /// Pipeline/FloatBridge inline layout already resides in Worker: the enclosing
    /// ledger must use this as a screen, not add those inline bytes a second time.
    pub conversion_owner_peak_bytes: usize,
}
impl BridgeResources {
    /// Reuse the existing conversion constructor allowance; bridge preparation
    /// cannot obtain a second allowance by constructing a second engine. This
    /// narrower identity-rate I32 route also fits its inline/control owners here.
    pub const CONSTRUCTOR_ALLOWANCE_BYTES: usize = pcm::SCRATCH_BYTES;

    pub(super) fn reserve(
        old: processing::Resources,
        new: processing::Resources,
        software_peak_bytes: usize,
        software_peak_frames: usize,
    ) -> Result<Self> {
        let processing_overlap_bytes = old
            .processing_scratch_bytes
            .checked_add(old.filter_state_bytes)
            .and_then(|n| n.checked_add(new.processing_scratch_bytes))
            .and_then(|n| n.checked_add(new.filter_state_bytes))
            .and_then(|n| n.checked_add(std::mem::size_of::<processing::Pipeline>()))
            .and_then(|n| n.checked_add(processing::FloatBridge::INLINE_BYTES))
            .ok_or(Error::Capacity)?;
        let facts_owner_bytes = processing::ConversionFacts::BYTES
            .checked_add(2 * std::mem::size_of::<usize>())
            .ok_or(Error::Capacity)?;
        let cutover_owner_bytes = std::mem::size_of::<crate::eq_contract::RepresentationCutover>()
            .checked_add(2 * std::mem::size_of::<usize>())
            .ok_or(Error::Capacity)?;
        let session_control_heap_bytes = crate::playback::session::CONTROL_HEAP_RESERVATION_BYTES;
        // Each actual old/new BlockPool has one Arc<()> allocation. Leased
        // token clones retain that allocation instead of creating another one.
        let publication_control_heap_bytes = 4 * std::mem::size_of::<usize>();
        let conversion_owner_peak_bytes = processing_overlap_bytes
            .checked_add(facts_owner_bytes)
            .and_then(|n| n.checked_add(cutover_owner_bytes))
            .and_then(|n| n.checked_add(session_control_heap_bytes))
            .and_then(|n| n.checked_add(publication_control_heap_bytes))
            .ok_or(Error::Capacity)?;
        if conversion_owner_peak_bytes > Self::CONSTRUCTOR_ALLOWANCE_BYTES {
            return Err(Error::Capacity);
        }
        Ok(Self {
            software_peak_bytes,
            software_peak_frames,
            processing_overlap_bytes,
            facts_owner_bytes,
            cutover_owner_bytes,
            session_control_heap_bytes,
            publication_control_heap_bytes,
            conversion_owner_peak_bytes,
        })
    }
}
struct PendingBridge {
    view: PreparedBridge,
    bridge: processing::FloatBridge,
    publication: pcm::BlockPool,
    cutover: Arc<crate::eq_contract::RepresentationCutover>,
}
/// Borrowed native data ends before the next read/seek/retirement operation.
/// Provider must expose a backend-native borrow OR copy directly to the selected
/// precision before any app-owned destination. No fabricated codec acceptance.
// A chunk is a fixed borrowed descriptor. Boxing it would add an allocation to
// every provider read just to shrink the stack-only EOF variant.
#[allow(clippy::large_enum_variant)]
pub enum Read<'a> {
    Chunk(processing::Input<'a>),
    VerifiedEnd { source_end: u64 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceFence {
    pub identity: pcm::Identity,
    pub decode_generation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadStatus {
    Chunk,
    VerifiedEnd { source_end: u64 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadFailure {
    Source(SourceFault),
    Consumer(Error),
}
/// Object-safe consumption inside a backend's higher-ranked native callback.
/// Pipeline copies the chunk before any native sample or plane borrow expires.
pub trait ChunkConsumer {
    fn push(&mut self, input: processing::Input<'_>) -> Result<()>;
}
pub trait Source {
    fn decode_generation(&self) -> u64;
    /// Optional returned-borrow convenience. Callback-only decoders implement
    /// consume instead; no borrow may escape Decoder::with_native's callback.
    fn read(&mut self, _expected: pcm::Identity) -> core::result::Result<Read<'_>, SourceFault> {
        Err(SourceFault::Unsupported)
    }
    fn consume(
        &mut self,
        expected: SourceFence,
        consumer: &mut dyn ChunkConsumer,
    ) -> core::result::Result<ReadStatus, ReadFailure> {
        if self.decode_generation() != expected.decode_generation {
            return Err(ReadFailure::Source(SourceFault::SourceChanged));
        }
        match self.read(expected.identity).map_err(ReadFailure::Source)? {
            Read::Chunk(input) => {
                consumer.push(input).map_err(ReadFailure::Consumer)?;
                Ok(ReadStatus::Chunk)
            }
            Read::VerifiedEnd { source_end } => Ok(ReadStatus::VerifiedEnd { source_end }),
        }
    }
    /// Exact presentation seek to the processor's feed anchor (not target).
    fn seek(
        &mut self,
        expected: SourceFence,
        source_anchor: u64,
    ) -> core::result::Result<(), SourceFault>;
    /// Cancel/wake and wait for real I/O completion before closing native state.
    /// Must retain unsafe-to-release pending resources on error, until Drop/join.
    fn retire(&mut self) -> core::result::Result<(), SourceFault>;
}
/// No paths are exposed to render. This descriptor binds the caller's admitted
/// physical object, selected stream and immutable membership/query observation.
#[derive(Clone, Debug)]
pub struct Segment {
    pub spec: pcm::StreamSpec,
    pub identity: pcm::Identity,
    pub decision: Decision,
    pub membership_revision: u64,
    pub query_revision: u64,
    pub lossless_integer: bool,
    /// Backend read/seek generation, independent of source-generation/session.
    pub decode_generation: u64,
}
struct PipelineConsumer<'a> {
    pipeline: &'a mut processing::Pipeline,
    control: &'a Control,
    epoch: u64,
    calls: usize,
    fault: Option<Error>,
}
impl ChunkConsumer for PipelineConsumer<'_> {
    fn push(&mut self, input: processing::Input<'_>) -> Result<()> {
        #[cfg(test)]
        let diagnostic = (
            Instant::now(),
            input.identity,
            input.source_start,
            input.frames,
            self.pipeline.pending_frames(),
        );
        let result = if self.calls != 0 || input.frames == 0 {
            Err(Error::Invariant)
        } else if self.control.requested() != self.epoch {
            Err(Error::Canceled)
        } else {
            self.pipeline.push(input).map_err(Error::Processing)
        };
        self.calls += 1;
        #[cfg(test)]
        if let Some(log) = self.control.diagnostic.get() {
            log.record([
                0,
                2,
                diagnostic.1.output_epoch,
                diagnostic.1.segment,
                diagnostic.2,
                diagnostic.3 as u64,
                0,
                diagnostic.4 as u64,
                0,
                self.pipeline.pending_frames() as u64,
                diagnostic.0.elapsed().as_nanos() as u64,
                u64::from(result.is_ok()),
            ]);
        }
        if let Err(e) = result {
            self.fault.get_or_insert(e);
        }
        result
    }
}
/// A verified read-only physical-object/stream observation outlives its decoder.
/// Drop only on this worker after actual consumed EOF or stop ACK + I/O retire.
pub trait Lease {
    fn validate(&mut self) -> core::result::Result<(), SourceFault>;
}
pub trait Provider {
    /// Exact uncommitted candidate disposition, after native retirement and all
    /// software/processing returns. This is never a consumed EOF notification.
    fn discarded(&mut self, _identity: pcm::Identity) -> core::result::Result<(), SourceFault> {
        Err(SourceFault::Unsupported)
    }
    /// Called after the consumed predecessor's lease is dropped on this owner.
    fn consumed(&mut self, _identity: pcm::Identity) -> core::result::Result<(), SourceFault> {
        Ok(())
    }
    /// Recheck source lease, stream fingerprint, final membership and ticket.
    /// No path-based substitution, metadata reread, alternate stream or fallback.
    fn validate(&mut self, segment: &Segment) -> core::result::Result<(), SourceFault>;
    fn pin(&mut self, segment: &Segment) -> core::result::Result<Box<dyn Lease>, SourceFault>;
    /// Owns at most one returned decoder. Called only after predecessor retire
    /// succeeds AND its decoder object has been destroyed on this worker.
    fn open(
        &mut self,
        segment: &Segment,
        cancel: Cancellation,
    ) -> core::result::Result<Box<dyn Source>, SourceFault>;
}
pub trait Clock {
    fn now(&self) -> Duration;
}
pub struct Monotonic(Instant);
impl Default for Monotonic {
    fn default() -> Self {
        Self(Instant::now())
    }
}
impl Clock for Monotonic {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Synchronous source/processing or segment activation advanced. Repump
    /// through the outer cancellation/background checks; no signal is needed.
    Advanced,
    /// At least one prepared frame was copied into writer-owned storage.
    Produced,
    Blocked,
    ProducedEnd(pcm::Identity),
    CommittedNext(pcm::Identity),
    Interrupted(Error),
    Idle,
}
impl Progress {
    /// Only lack of work/capacity requires a wakeup. Forward progress is one
    /// bounded pump step, never permission to bypass the session's outer loop.
    pub(crate) fn needs_wait(self) -> bool {
        matches!(self, Self::Blocked | Self::Idle)
    }
}
/// The prepared pool lease and its publication cursor have one owner. Keep the
/// lease until Writer has copied the last range into queue-owned storage.
struct PendingBlock {
    token: pcm::SlotToken,
    meta: pcm::BlockMeta,
    offset: usize,
}
struct Active {
    segment: Segment,
    incarnation: WorkerIncarnation,
    source: Box<dyn Source>,
    pipeline: processing::Pipeline,
    scratch: pcm::BlockPool,
    pending: Option<PendingBlock>,
    verified_eof: Option<u64>,
    source_retired: bool,
    output_origin: u64,
    /// Verified retained-content extent is distinct from source retirement.
    /// Latch once so retries/short-successor commit cannot duplicate notices.
    end_notice: Option<(End, Duration)>,
    bridge: Option<PendingBridge>,
}
fn retire_source(a: &mut Active) -> Result<()> {
    if !a.source_retired {
        a.source.retire().map_err(Error::Source)?;
        a.source_retired = true;
    }
    Ok(())
}
struct Retained {
    identity: pcm::Identity,
    lease: Box<dyn Lease>,
    consumed: bool,
}
struct Speculation {
    candidate: pcm::Identity,
    phase: processing::FramePhase,
    produced: End,
    deadline: Option<Duration>,
    last_segment: Segment,
    trim_unknown: bool,
}
/// Retains two source/segment facts, one candidate and one active decoder. The
/// consumed feedback lane releases A before C can open. No history or pool list.
pub struct Worker<P: Provider> {
    provider: P,
    writer: Writer,
    active: Option<Active>,
    next: Option<Segment>,
    awaiting_next: bool,
    logical_exhaustion: bool,
    retained: [Option<Retained>; 2],
    phase: processing::FramePhase,
    produced: Option<End>,
    deadline: Option<Duration>,
    target: usize,
    staged_frames: usize,
    first_pending: bool,
    interrupted: Option<Error>,
    fault: Option<Error>,
    ticket: u64,
    trim_unknown: bool,
    restart: Option<Segment>,
    retired: bool,
    last_segment: Option<Segment>,
    period_guard: usize,
    speculation: Option<Speculation>,
    discarding: Option<pcm::Identity>,
    speculation_paused: bool,
    cutovers: Option<dsp::WorkerCutoverLane>,
    bridge_inflight: Option<crate::eq_contract::CutoverSerial>,
    cutover_failed: Option<Arc<crate::eq_contract::RepresentationCutover>>,
    cutover_progress: Option<crate::playback::session::SignalProgress>,
    bridge_request: Option<crate::eq_contract::CutoverSerial>,
    bridge_completion: Option<(crate::eq_contract::CutoverSerial, Result<()>)>,
    bridge_wait_sequence: Option<u64>,
}
impl<P: Provider> Worker<P> {
    pub fn new(provider: P, writer: Writer) -> Self {
        Self::new_with_cutovers(provider, writer, None, None)
    }
    pub(crate) fn new_with_cutovers(
        provider: P,
        writer: Writer,
        cutovers: Option<dsp::WorkerCutoverLane>,
        cutover_progress: Option<crate::playback::session::SignalProgress>,
    ) -> Self {
        let period_guard = writer.limits.buffer_frames;
        Self {
            provider,
            writer,
            active: None,
            next: None,
            awaiting_next: false,
            logical_exhaustion: false,
            retained: [None, None],
            phase: processing::FramePhase::ZERO,
            produced: None,
            deadline: None,
            target: 0,
            staged_frames: 0,
            first_pending: false,
            interrupted: None,
            fault: None,
            ticket: 0,
            trim_unknown: false,
            restart: None,
            retired: false,
            last_segment: None,
            period_guard,
            speculation: None,
            discarding: None,
            speculation_paused: false,
            cutovers,
            bridge_inflight: None,
            cutover_failed: None,
            cutover_progress,
            bridge_request: None,
            bridge_completion: None,
            bridge_wait_sequence: None,
        }
    }
    pub fn writer(&self) -> &Writer {
        &self.writer
    }
    /// Scalar render descriptor only, issued by the original serial candidate
    /// owner. Source open/validation and PCM prime keep their existing owners.
    pub(crate) fn publish_successor_authorization(
        &mut self,
        value: super::SuccessorAuthorization,
    ) -> Result<()> {
        self.writer.authorize_successor(value)
    }
    #[cfg(test)]
    pub(crate) fn install_cutovers(&mut self, lane: dsp::WorkerCutoverLane) -> Result<()> {
        if self.cutovers.is_some() {
            return Err(Error::Busy);
        }
        self.cutovers = Some(lane);
        Ok(())
    }
    /// Construct future numerical/publication owners without mutating Pipeline
    /// or freezing W. A prepares against exactly this reserved worker ID pair.
    pub fn prepare_bridge(
        &mut self,
        identity: pcm::Identity,
        intent: crate::eq_contract::ProcessingIntent,
    ) -> Result<PreparedBridge> {
        self.writer.check()?;
        if let Some(error) = self.fault {
            return Err(error);
        }
        if self.bridge_inflight.is_some()
            || self.cutovers.is_none()
            || self.first_pending
            || self.speculation.is_some()
        {
            return Err(Error::Busy);
        }
        let a = self.active.as_mut().ok_or(Error::HandoffNotReady)?;
        if a.segment.identity != identity {
            return Err(Error::Stale);
        }
        if let Some(pending) = a.bridge.as_ref() {
            return if pending.view.intent == intent {
                Ok(pending.view.clone())
            } else {
                Err(Error::Busy)
            };
        }
        let old_facts = a.pipeline.conversion_facts()?;
        if !matches!(old_facts.representation(), pcm::Representation::I32 { .. })
            || old_facts.config().source.rate != old_facts.config().output_rate
        {
            return Err(Error::Processing(processing::Error::Pcm(
                pcm::Error::Precision,
            )));
        }
        // Plan contains no replacement engine allocation. Reserve all simultaneous
        // constructor owners before constructing the FloatBridge or advertising
        // its immutable prepared facts. Constructed facts are checked below.
        let replacement_plan = processing::Plan::for_processing(old_facts.config())?;
        // During construction the real old I32 pool and replacement pool coexist.
        // The base transport reservation already includes the future F64 pool;
        // charge the additional old actual payload once, never duplicate staging.
        let software_peak_bytes = self
            .writer
            .limits
            .prepared_bytes
            .checked_add(a.scratch.allocated_payload_bytes())
            .ok_or(Error::Capacity)?;
        let software_peak_frames = self
            .writer
            .limits
            .prepared_frame_capacity
            .checked_add(self.writer.limits.slot_frames.min(512) * pcm::POOL_SLOTS)
            .ok_or(Error::Capacity)?;
        if software_peak_bytes > pcm::POOL_BYTES
            || software_peak_frames > self.writer.tuple.rate() as usize / 2
        {
            return Err(Error::Capacity);
        }
        let resources = BridgeResources::reserve(
            old_facts.resources(),
            replacement_plan.resources(),
            software_peak_bytes,
            software_peak_frames,
        )?;
        let bridge = a.pipeline.prepare_float_bridge()?;
        let facts = bridge.conversion_facts()?;
        let actual = BridgeResources::reserve(
            old_facts.resources(),
            facts.resources(),
            software_peak_bytes,
            software_peak_frames,
        )?;
        if facts.config().identity != identity
            || facts.representation() != replacement_plan.representation()
            || matches!(facts.representation(), pcm::Representation::I32 { .. })
            || actual.conversion_owner_peak_bytes != resources.conversion_owner_peak_bytes
        {
            return Err(Error::Invariant);
        }
        let publication = pcm::BlockPool::new(pcm::PoolPlan::new(
            self.writer.tuple.layout(),
            self.writer.tuple.rate(),
            [facts.representation(); pcm::POOL_SLOTS],
            self.writer.limits.slot_frames.min(512),
        )?)?;
        let serial_value = NEXT_WORKER_INCARNATION
            .try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                old.checked_add(1)
            })
            .map_err(|_| Error::Capacity)?
            .checked_add(1)
            .ok_or(Error::Capacity)?;
        let number = std::num::NonZeroU64::new(serial_value).ok_or(Error::Capacity)?;
        let serial = crate::eq_contract::CutoverSerial::new(number);
        let replacement = WorkerIncarnation {
            identity,
            representation: crate::eq_contract::RepresentationIncarnation::new(number),
            source_binding: a.incarnation.source_binding,
            supplied: facts.representation(),
        };
        let conversion = Arc::new(facts);
        // Reserve the immutable watermark allocation now. This private placeholder
        // is never published; unique mutation installs actual W after worker apply.
        let cutover = Arc::new(
            crate::eq_contract::RepresentationCutover::from_worker(
                0,
                a.incarnation.representation,
                replacement.representation,
                a.incarnation.supplied,
                conversion.clone(),
                intent,
                serial,
            )
            .map_err(|_| Error::Invariant)?,
        );
        let view = PreparedBridge {
            serial,
            intent,
            previous: a.incarnation,
            replacement,
            conversion,
            resources,
        };
        a.bridge = Some(PendingBridge {
            view: view.clone(),
            bridge,
            publication,
            cutover,
        });
        Ok(view)
    }
    /// Accept one original queued commit, retaining it across actual Busy.
    /// Application receives completion only from that original request owner.
    pub(crate) fn request_bridge_commit(
        &mut self,
        serial: crate::eq_contract::CutoverSerial,
    ) -> Result<()> {
        self.writer.check()?;
        if let Some(error) = self.fault {
            return Err(error);
        }
        if self.bridge_request.is_some() || self.bridge_completion.is_some() {
            return Err(Error::Busy);
        }
        let active = self.active.as_ref().ok_or(Error::HandoffNotReady)?;
        if active
            .bridge
            .as_ref()
            .is_none_or(|p| p.view.serial != serial || p.view.previous != active.incarnation)
        {
            return Err(Error::Stale);
        }
        self.bridge_request = Some(serial);
        self.bridge_wait_sequence = None;
        Ok(())
    }
    pub(crate) fn take_bridge_completion(
        &mut self,
    ) -> Option<(crate::eq_contract::CutoverSerial, Result<()>)> {
        self.bridge_completion.take()
    }
    fn finish_bridge_request(&mut self, result: Result<()>) {
        if let Some(serial) = self.bridge_request.take() {
            assert!(self.bridge_completion.is_none());
            self.bridge_completion = Some((serial, result));
        }
        self.bridge_wait_sequence = None;
        self.writer
            .control
            .cutover_waiting
            .store(0, Ordering::Release);
        if let Some(lane) = self.cutovers.as_ref() {
            lane.disarm();
        }
    }
    /// Original owner predicate. Never arm while old publication is incomplete.
    /// While a frozen transaction needs old PCM, its producer continues normally.
    fn progress_bridge_request(&mut self) -> Result<Option<Progress>> {
        let Some(serial) = self.bridge_request else {
            return Ok(None);
        };
        let Some(active) = self.active.as_ref() else {
            self.finish_bridge_request(Err(Error::HandoffNotReady));
            return Ok(None);
        };
        if active.pending.is_some() {
            return Ok(None);
        }
        self.writer
            .control
            .cutover_waiting
            .store(serial.get(), Ordering::Release);
        if self.writer.control.assembly_missing.load(Ordering::Acquire) != 0 {
            return Ok(None);
        }
        let lane = self.cutovers.as_ref().ok_or(Error::HandoffNotReady)?;
        let observed = lane.progress().snapshot();
        if self.bridge_wait_sequence == Some(observed) && !lane.ready() {
            return Ok(Some(Progress::Blocked));
        }
        match self.commit_bridge_inner(serial) {
            Ok(true) => {
                self.finish_bridge_request(Ok(()));
                Ok(Some(Progress::Advanced))
            }
            Ok(false) => {
                self.bridge_wait_sequence = Some(observed);
                Ok(Some(Progress::Blocked))
            }
            Err(error) => {
                self.finish_bridge_request(Err(error));
                Err(error)
            }
        }
    }
    pub(crate) fn cutover_watch(&self) -> Result<Option<u64>> {
        self.cutover_progress
            .as_ref()
            .map(|p| p.snapshot())
            .transpose()
    }
    pub(crate) fn before_cutover_wait(
        &self,
        observed: Option<u64>,
        registered: &mut Option<u64>,
    ) -> Result<bool> {
        match (self.cutover_progress.as_ref(), observed) {
            (Some(p), Some(observed)) => p.before_wait(observed, registered),
            _ => Ok(false),
        }
    }
    pub(crate) fn after_cutover_wait(&self, observed: Option<u64>) -> Result<()> {
        if let (Some(p), Some(observed)) = (self.cutover_progress.as_ref(), observed) {
            p.after_wait(observed);
            p.check()?;
        }
        Ok(())
    }
    pub fn discard_bridge(&mut self, serial: crate::eq_contract::CutoverSerial) -> Result<()> {
        self.writer.check()?;
        let a = self.active.as_mut().ok_or(Error::HandoffNotReady)?;
        if a.bridge
            .as_ref()
            .is_none_or(|pending| pending.view.serial != serial)
        {
            return Err(Error::Stale);
        }
        a.bridge = None;
        if self.bridge_request == Some(serial) {
            self.finish_bridge_request(Err(Error::Canceled));
        } else if let Some(lane) = self.cutovers.as_ref() {
            lane.disarm();
        }
        Ok(())
    }
    /// Called only after A has submitted the matching actual candidate/desire.
    /// Busy retains the original bridge; new typed publication remains forbidden.
    pub fn commit_bridge(&mut self, serial: crate::eq_contract::CutoverSerial) -> Result<bool> {
        let result = self.commit_bridge_inner(serial);
        if let Err(error) = result {
            self.fault = Some(error);
        }
        result
    }
    fn commit_bridge_inner(&mut self, serial: crate::eq_contract::CutoverSerial) -> Result<bool> {
        self.writer.check()?;
        let a = self.active.as_ref().ok_or(Error::HandoffNotReady)?;
        let pending = a.bridge.as_ref().ok_or(Error::Stale)?;
        if pending.view.serial != serial || pending.view.previous != a.incarnation {
            return Err(Error::Stale);
        }
        if a.pending.is_some() {
            return Ok(false);
        }
        if self.writer.control.assembly_missing.load(Ordering::Acquire) != 0 {
            return Ok(false);
        }
        self.provider.validate(&a.segment).map_err(Error::Source)?;
        self.retained
            .iter_mut()
            .flatten()
            .find(|r| r.identity == a.segment.identity)
            .ok_or(Error::Invariant)?
            .lease
            .validate()
            .map_err(Error::Source)?;
        self.writer.flush(false)?;
        let lane = self.cutovers.as_mut().ok_or(Error::HandoffNotReady)?;
        let permit = match lane.try_begin() {
            Ok(permit) => permit,
            Err(Error::Busy) => return Ok(false),
            Err(e) => return Err(e),
        };
        let a = self.active.as_mut().unwrap();
        let mut pending = a.bridge.take().unwrap();
        let cut = a.pipeline.apply_float_bridge(pending.bridge)?;
        if cut.identity != a.segment.identity
            || cut.old_representation != pending.view.previous.supplied
            || cut.new_representation != pending.view.replacement.supplied
            || !pending
                .view
                .replacement
                .matches(a.pipeline.conversion_facts()?)
        {
            return Err(Error::Invariant);
        }
        a.pipeline.publication_facts(&pending.publication)?;
        let actual = crate::eq_contract::RepresentationCutover::from_worker(
            cut.output_ordinal,
            pending.view.previous.representation,
            pending.view.replacement.representation,
            cut.old_representation,
            pending.view.conversion.clone(),
            pending.view.intent,
            serial,
        )
        .map_err(|_| Error::Invariant)?;
        *Arc::get_mut(&mut pending.cutover).ok_or(Error::Invariant)? = actual;
        a.scratch = pending.publication;
        a.incarnation = pending.view.replacement;
        if let Err(owner) = permit.publish(pending.cutover) {
            // Queue capacity was reserved by the sole producer before apply.
            // Retain the actual watermark on the worker and poison publication.
            self.fault = Some(Error::Invariant);
            self.cutover_failed = Some(owner);
            return Err(Error::Invariant);
        }
        self.bridge_inflight = Some(serial);
        self.writer.notify_output()?;
        Ok(true)
    }
    fn collect_bridge_return(&mut self) -> Result<()> {
        if let Some(owner) = self.cutovers.as_mut().and_then(|lane| lane.take_return()) {
            if self.bridge_inflight != Some(owner.serial()) {
                return Err(Error::Invariant);
            }
            self.bridge_inflight = None; // owner drops here, on original worker only
        }
        Ok(())
    }
    pub fn provider_mut(&mut self) -> &mut P {
        &mut self.provider
    }
    pub(crate) fn begin_speculation(&mut self, candidate: pcm::Identity) -> Result<()> {
        if self.speculation.is_some() || self.active.is_some() || self.discarding.is_some() {
            return Err(Error::Busy);
        }
        let produced = self.produced.ok_or(Error::Invariant)?;
        self.speculation = Some(Speculation {
            candidate,
            phase: self.phase,
            produced,
            deadline: self.deadline,
            last_segment: self.last_segment.clone().ok_or(Error::Invariant)?,
            trim_unknown: self.trim_unknown,
        });
        Ok(())
    }
    pub(crate) fn confirm_speculation(&mut self, identity: pcm::Identity) -> Result<()> {
        if self
            .speculation
            .as_ref()
            .is_none_or(|s| s.candidate != identity)
        {
            return Err(Error::Stale);
        }
        self.speculation = None;
        self.speculation_paused = false;
        Ok(())
    }
    pub(crate) fn pause_speculation(&mut self, paused: bool) {
        self.speculation_paused = paused;
    }
    /// Only uncommitted B; A's already retired decoder is not recreated. Its
    /// produced End, rational phase, tail and original deadline remain intact.
    pub(crate) fn begin_discard(&mut self, identity: pcm::Identity) -> Result<()> {
        if self.discarding == Some(identity) {
            return Ok(());
        }
        let saved = self.speculation.as_ref().ok_or(Error::Stale)?;
        if saved.candidate != identity {
            return Err(Error::Stale);
        }
        if let Some(active) = &mut self.active {
            if active.segment.identity != identity {
                return Err(Error::Stale);
            }
            retire_source(active)?;
        }
        self.active = None; // Actual native retire above precedes decoder destruction.
        self.next = None;
        self.restart = None;
        self.writer.discard_local(identity);
        self.phase = saved.phase;
        self.produced = Some(saved.produced);
        self.deadline = saved.deadline;
        self.last_segment = Some(saved.last_segment.clone());
        self.trim_unknown = saved.trim_unknown;
        self.first_pending = false;
        self.staged_frames = 0;
        self.target = 0;
        self.interrupted = None;
        self.awaiting_next = true;
        self.logical_exhaustion = true;
        self.discarding = Some(identity);
        Ok(())
    }
    pub(crate) fn complete_discard(&mut self, identity: pcm::Identity) -> Result<()> {
        if self.discarding != Some(identity) || self.active.is_some() {
            return Err(Error::Stale);
        }
        // The original serial owner has joined render returns and the real
        // processing-owner cleanup ACK before it invokes this disposition.
        for retained in &mut self.retained {
            if retained.as_ref().is_some_and(|r| r.identity == identity) {
                *retained = None;
            }
        }
        self.provider.discarded(identity).map_err(Error::Source)?;
        self.speculation = None;
        self.discarding = None;
        self.speculation_paused = false;
        Ok(())
    }
    /// Original active worker only; never reconstruct a requested Plan as proof.
    pub fn conversion_facts(&self) -> Result<processing::ConversionFacts> {
        Ok(self
            .active
            .as_ref()
            .ok_or(Error::Invariant)?
            .pipeline
            .conversion_facts()?)
    }
    /// Actual original-worker representation/source binding, never guessed from
    /// source ID, decoded position, a profile revision or a synthetic default.
    pub fn incarnation(&self) -> Result<WorkerIncarnation> {
        let active = self.active.as_ref().ok_or(Error::HandoffNotReady)?;
        if !active
            .incarnation
            .matches(active.pipeline.conversion_facts()?)
        {
            return Err(Error::Invariant);
        }
        Ok(active.incarnation)
    }
    /// Actual observed native scheduling period, independent of buffer capacity.
    pub fn set_period_guard(&mut self, frames: usize) -> Result<()> {
        if self.active.is_some() {
            return Err(Error::Busy);
        }
        if frames == 0 || frames > self.writer.limits.buffer_frames {
            return Err(Error::Capacity);
        }
        self.period_guard = frames;
        Ok(())
    }
    /// Reserve only a bounded decision, never a decoder or a third source pin.
    pub fn expect_next(&mut self) {
        self.awaiting_next = true;
        self.logical_exhaustion = false;
    }
    /// A no-next lookup is revocable while A still owns the boundary. Keep A's
    /// nonterminal End and original preparation budget; render may physically
    /// drain at the verified A extent without an early irreversible Finish.
    pub fn prepare_exhaustion(&mut self) {
        self.awaiting_next = true;
        self.logical_exhaustion = true;
    }
    /// The queue owner has proved the frozen query has no successor. A late
    /// terminal promotion updates the same End; it is not another consumed ACK.
    pub fn finish_next(&mut self) -> Result<()> {
        self.awaiting_next = false;
        self.logical_exhaustion = false;
        if self.active.is_none()
            && self.next.is_none()
            && let Some(mut end) = self.produced
        {
            end.terminal = true;
            self.writer.publish_end(end)?;
            self.produced = Some(end);
        }
        Ok(())
    }
    pub fn fault(&self) -> Option<Error> {
        self.fault
    }
    pub fn interruption(&self) -> Option<Error> {
        self.interrupted
    }
    /// Contiguous decoded samples do not prove intended encoder trim removal.
    pub fn trim_unknown(&self) -> bool {
        self.trim_unknown
    }
    /// A disclosed capacity/readiness/tuple interruption retains the exact
    /// candidate for ordinary drain/close/reopen. Taking it grants no overlap.
    pub fn take_restart(&mut self) -> Option<Segment> {
        if self.interrupted.is_some() {
            self.restart.take()
        } else {
            None
        }
    }
    // Refusal must return the owning object, not destroy a still-live decoder.
    #[allow(clippy::result_large_err)]
    pub fn into_provider(self) -> core::result::Result<P, Self> {
        if !self.retired {
            return Err(self);
        }
        Ok(self.provider)
    }
    fn commit_next(&mut self, clock: &impl Clock) -> Result<Progress> {
        if (self.writer.incremental_plan.is_none()
            && clock.now() >= self.deadline.ok_or(Error::Invariant)?)
            || self.writer.control.padding.load(Ordering::Acquire) != 0
        {
            return self.interrupt(Error::HandoffNotReady);
        }
        let a = self.active.as_ref().ok_or(Error::Invariant)?;
        self.provider.validate(&a.segment).map_err(Error::Source)?;
        let retained = self
            .retained
            .iter_mut()
            .flatten()
            .find(|r| r.identity == a.segment.identity)
            .ok_or(Error::Invariant)?;
        retained.lease.validate().map_err(Error::Source)?;
        self.writer.check()?;
        if self.writer.incremental_plan.is_none()
            && clock.now() >= self.deadline.ok_or(Error::Invariant)?
        {
            return self.interrupt(Error::HandoffNotReady);
        }
        let identity = a.segment.identity;
        self.writer.release_staged()?;
        self.first_pending = false;
        self.deadline = None;
        self.restart = None;
        Ok(Progress::CommittedNext(identity))
    }
    fn validate_segment(&self, s: &Segment) -> Result<()> {
        if !self.writer.fence.accepts(s.identity)
            || s.decision.endpoint != self.writer.endpoint
            || s.decision.mode != self.writer.mode
            || s.decision.requested != self.writer.preferences
            || s.identity.spec_revision != s.spec.revision
            || s.decision.endpoint.generation != self.writer.fence.device
            || s.decision.source.rate != s.spec.rate
            || s.decision.source.layout != s.spec.layout
            || s.decision.source.native != s.spec.native
            || s.decision.endpoint.id.encode_utf16().count() > 4096
        {
            return Err(Error::Stale);
        }
        Ok(())
    }
    fn make_active(&mut self, s: Segment, target: Option<u64>) -> Result<(Active, Retained)> {
        self.make_active_with_processing(s, target, false)
    }
    fn make_active_with_processing(
        &mut self,
        s: Segment,
        target: Option<u64>,
        initial_processing: bool,
    ) -> Result<(Active, Retained)> {
        self.validate_segment(&s)?;
        if s.decision.wire.tuple() != self.writer.tuple {
            return Err(Error::IncompatibleTuple);
        }
        self.provider.validate(&s).map_err(Error::Source)?;
        self.writer.check()?;
        let t = self.writer.tuple;
        let p = s.decision.requested;
        let mut config = processing::ConversionConfig {
            source: s.spec,
            identity: s.identity,
            output_rate: t.rate(),
            output_layout: t.layout(),
            encoding: t.encoding(),
            precision: p.precision,
            explicit_f64_stage: p.explicit_f64_stage,
            include_lfe: p.include_lfe,
            lossless_integer_decoder: s.lossless_integer,
            ordinary_eq: false,
            phase: self.phase,
            slot_frames: self.writer.limits.slot_frames,
            native_period_frames: self.writer.limits.buffer_frames,
        };
        if target.is_some() {
            // Construct the one q=0 seek processor with its predecessor epoch.
            // reset_seek installs the admitted identity after lease validation;
            // no throwaway current-epoch pipeline/storage is needed first.
            config.identity.output_epoch = config.identity.output_epoch
                .checked_sub(1)
                .ok_or(Error::Stale)?;
        }
        let plan = if initial_processing {
            processing::Plan::for_processing(config)
        } else {
            processing::Plan::new(config)
        }?;
        let mut pipeline = processing::Pipeline::new(plan)?;
        // Retain a live <=512-frame scratch lease across partial transfers.
        // Each pump borrows it only while copying into owned transport slots.
        let scratch_frames = self.writer.limits.slot_frames.min(512);
        // P constructs the publication geometry from the actual Pipeline;
        // validate its real allocation before any source acquisition/publication.
        let scratch = pcm::BlockPool::new(pipeline.publication_pool_plan()?)?;
        let publication = pipeline.publication_facts(&scratch)?;
        let reserved_publication = pcm::align_up(
            pcm::byte_count(scratch_frames, t.layout().channels(), 8)?,
            64,
        )?
        .checked_mul(pcm::POOL_SLOTS)
        .ok_or(Error::Capacity)?;
        if publication.frames() != scratch_frames
            || publication.reservation_bytes() > reserved_publication
            || publication.payload_bytes() > publication.reservation_bytes()
        {
            return Err(Error::Capacity);
        }
        let mut lease = self.provider.pin(&s).map_err(Error::Source)?;
        lease.validate().map_err(Error::Source)?;
        // Pin/validation may block. An obsolete setup must not enter another
        // source operation after that owner has returned.
        self.writer.check()?;
        let anchor = if let Some(target) = target {
            let seek = pipeline.reset_seek(s.identity, target)?;
            Some(seek.source_anchor)
        } else {
            None
        };
        // Reserve identities only after real Pipeline/pool and source lease
        // admission. Failed open/seek never publishes these reserved IDs.
        let incarnation = WorkerIncarnation::issue(s.identity, pipeline.plan().representation())?;
        let mut source = self
            .provider
            .open(
                &s,
                self.writer.control.cancellation(self.writer.fence.epoch),
            )
            .map_err(Error::Source)?;
        let positioned = (|| {
            self.writer.check()?;
            if let Some(anchor) = anchor {
                source
                    .seek(
                        SourceFence {
                            identity: s.identity,
                            decode_generation: s.decode_generation,
                        },
                        anchor,
                    )
                    .map_err(Error::Source)?;
            }
            // A successful seek can finish after cancellation. It must not
            // publish an Active/Ready owner or make its old PCM eligible.
            self.writer.check()
        })();
        if let Err(primary) = positioned {
            return Err(match source.retire() {
                Ok(()) => primary,
                Err(cleanup) => Error::SourceCleanup {
                    primary: match primary {
                        Error::Canceled => SourceFault::Canceled,
                        Error::Source(error) => error,
                        _ => unreachable!("positioning returns cancellation or a source fault"),
                    },
                    cleanup,
                },
            });
        }
        let retained = Retained {
            identity: s.identity,
            lease,
            consumed: false,
        };
        let output_origin = pipeline.output_next();
        Ok((
            Active {
                segment: s,
                incarnation,
                source,
                pipeline,
                scratch,
                pending: None,
                verified_eof: None,
                source_retired: false,
                output_origin,
                end_notice: None,
                bridge: None,
            },
            retained,
        ))
    }
    pub fn start(&mut self, s: Segment, target: Option<u64>) -> Result<()> {
        self.start_initial(s, target, false)
    }
    /// Original setup owner only, before issuing Ready or publishing any PCM.
    /// The caller must carry the actual stamped profile's float requirement;
    /// bypass=false alone does not establish it. This chooses conversion storage,
    /// not DSP admission or a write receipt. Live changes retain the W protocol.
    pub(crate) fn start_for_processing(&mut self, s: Segment, target: Option<u64>) -> Result<()> {
        self.start_initial(s, target, true)
    }
    fn start_initial(
        &mut self,
        s: Segment,
        target: Option<u64>,
        initial_processing: bool,
    ) -> Result<()> {
        self.writer.check()?;
        if self.active.is_some() || self.retained.iter().any(Option::is_some) {
            return Err(Error::Busy);
        }
        if s.identity.handoff_ticket != 0 {
            return Err(Error::Stale);
        }
        let (a, retained) = self.make_active_with_processing(s, target, initial_processing)?;
        self.retained[0] = Some(retained);
        self.active = Some(a);
        self.retired = false;
        Ok(())
    }
    /// At most one coalesced candidate; no decoder is opened by this operation.
    pub fn next(&mut self, s: Segment) -> Result<()> {
        self.collect()?;
        self.validate_segment(&s)?;
        if self.retained.iter().all(Option::is_some) {
            return Err(Error::Busy);
        }
        let active = self
            .active
            .as_ref()
            .map(|a| &a.segment)
            .or(self.last_segment.as_ref())
            .ok_or(Error::Busy)?;
        if s.identity.segment <= active.identity.segment
            || s.identity.handoff_ticket <= self.ticket
            || s.decision.endpoint != active.decision.endpoint
            || s.decision.mode != active.decision.mode
            || s.decision.requested != active.decision.requested
        {
            return Err(Error::Stale);
        }
        self.trim_unknown = active.spec.trim == pcm::TrimStatus::Unavailable
            || s.spec.trim == pcm::TrimStatus::Unavailable
            || active.spec.exact_presentation_total.is_none()
            || s.spec.exact_presentation_total.is_none();
        self.ticket = s.identity.handoff_ticket;
        self.next = Some(s);
        self.awaiting_next = false;
        self.logical_exhaustion = false;
        Ok(())
    }
    fn collect(&mut self) -> Result<()> {
        while let Ok(id) = self.writer.consumed.pop() {
            for r in self.retained.iter_mut().flatten() {
                if r.identity == id {
                    r.consumed = true;
                }
            }
        }
        // An early end notice can be consumed before a short successor's next
        // pump retires its source. Keep its pin until that original owner drops.
        let active = self.active.as_ref().map(|a| a.segment.identity);
        for r in &mut self.retained {
            if r.as_ref()
                .is_some_and(|r| r.consumed && Some(r.identity) != active)
            {
                let identity = r.as_ref().unwrap().identity;
                *r = None;
                self.provider.consumed(identity).map_err(Error::Source)?;
            }
        }
        Ok(())
    }
    fn interrupt(&mut self, e: Error) -> Result<Progress> {
        self.next = None;
        self.deadline = None;
        self.interrupted = Some(e);
        if self.restart.is_none() {
            self.restart = self.active.as_ref().map(|a| a.segment.clone());
        }
        // Staged slots and active source stay worker-owned until orderly retire.
        self.first_pending = false;
        if let Some(a) = &mut self.active {
            retire_source(a)?;
        }
        self.active = None;
        for slot in self.writer.staged.iter_mut().flatten() {
            slot.meta = None; // Keep these original movable slots for owned discard/reuse.
        }
        Ok(Progress::Interrupted(e))
    }
    fn begin_next(&mut self, clock: &impl Clock) -> Result<Progress> {
        let Some(s) = self.next.take() else {
            if self.writer.incremental_plan.is_none()
                && self.awaiting_next
                && !self.logical_exhaustion
                && self.deadline.is_some_and(|d| clock.now() >= d)
            {
                return self.interrupt(Error::HandoffNotReady);
            }
            return Ok(Progress::Idle);
        };
        if self.retained.iter().all(Option::is_some) {
            self.next = Some(s);
            return Ok(Progress::Blocked);
        }
        let e = self.produced.ok_or(Error::Invariant)?;
        self.restart = Some(s.clone());
        if s.decision.wire.tuple() != self.writer.tuple {
            return self.interrupt(Error::IncompatibleTuple);
        }
        if let Some(plan) = self.writer.incremental_plan {
            if self.writer.control.padding.load(Ordering::Acquire) != 0 {
                return self.interrupt(Error::HandoffNotReady);
            }
            // No full native buffer/two-slot staging or universal wall deadline.
            // Supply the actual next transaction suffix incrementally from the
            // same movable slots; B first publication is guarded by render CAS.
            self.target = s
                .spec
                .exact_presentation_total
                .map(|n| self.phase.advance(n, s.spec.rate, self.writer.tuple.rate()))
                .transpose()
                .map_err(|_| Error::HandoffPhaseLimit)?
                .map_or(plan.slot_frames() as u64, |n| {
                    n.frames.min(plan.slot_frames() as u64)
                }) as usize;
            if self.target == 0 {
                return self.interrupt(Error::HandoffCapacity);
            }
            let (active, retained) = self.make_active(s, None)?;
            let place = self
                .retained
                .iter_mut()
                .find(|slot| slot.is_none())
                .ok_or(Error::Invariant)?;
            *place = Some(retained);
            self.active = Some(active);
            self.first_pending = true;
            self.staged_frames = 0;
            return Ok(Progress::Advanced);
        }
        let Some((segment, position)) = self.writer.control.consumed_position() else {
            return self.interrupt(Error::HandoffNotReady);
        };
        let consumed = if segment == e.identity.segment {
            position
        } else {
            e.output_start
        };
        let remaining = e.output_end.saturating_sub(consumed);
        let guard = self.period_guard as u64;
        if remaining <= guard || self.writer.control.padding.load(Ordering::Acquire) != 0 {
            return self.interrupt(Error::HandoffNotReady);
        }
        let available =
            Duration::from_secs_f64((remaining - guard) as f64 / self.writer.tuple.rate() as f64)
                .min(Duration::from_millis(250));
        // ProducedEnd timestamp includes actual predecessor retirement time.
        let produced_at = self
            .deadline
            .ok_or(Error::Invariant)?
            .saturating_sub(Duration::from_millis(250));
        let deadline = self
            .deadline
            .ok_or(Error::Invariant)?
            .min(produced_at + available);
        self.deadline = Some(deadline);
        self.target = s
            .spec
            .exact_presentation_total
            .map(|n| self.phase.advance(n, s.spec.rate, self.writer.tuple.rate()))
            .transpose()
            .map_err(|_| Error::HandoffPhaseLimit)?
            .map_or(self.writer.limits.buffer_frames as u64, |n| {
                n.frames.min(self.writer.limits.buffer_frames as u64)
            }) as usize;
        if self.target == 0
            || self.target > 2 * self.writer.limits.slot_frames
            || self.writer.queued_slots() > 6
        {
            return self.interrupt(Error::HandoffCapacity);
        }
        // Free members of the one queue supply the two B reservations. No extra
        // per-track pool; scratch is independent conservatively charged workspace.
        if self.writer.returned.slots() + usize::from(self.writer.held.is_some()) < 2 {
            return self.interrupt(Error::HandoffCapacity);
        }
        if clock.now() >= deadline {
            return self.interrupt(Error::HandoffNotReady);
        }
        let (a, retained) = self.make_active(s, None)?;
        let place = self
            .retained
            .iter_mut()
            .find(|x| x.is_none())
            .ok_or(Error::Invariant)?;
        *place = Some(retained);
        self.active = Some(a);
        if clock.now() >= deadline {
            return self.interrupt(Error::HandoffNotReady);
        }
        self.first_pending = true;
        self.staged_frames = 0;
        Ok(Progress::Advanced)
    }
    pub fn pump(&mut self, clock: &impl Clock) -> Result<Progress> {
        if let Some(e) = self.fault {
            return Err(e);
        }
        #[cfg(test)]
        let diagnostic = (
            Instant::now(),
            self.writer.queued_slots(),
            self.active
                .as_ref()
                .map(|a| a.segment.identity)
                .or(self.last_segment.as_ref().map(|s| s.identity))
                .unwrap_or_default(),
            self.active
                .as_ref()
                .map_or(0, |a| a.pipeline.pending_frames()),
        );
        let result = self.pump_inner(clock);
        #[cfg(test)]
        if let Some(log) = self.writer.control.diagnostic.get() {
            let outcome = match result {
                Ok(Progress::Advanced) => 7,
                Ok(Progress::Produced) => 1,
                Ok(Progress::Blocked) => 2,
                Ok(Progress::ProducedEnd(_)) => 3,
                Ok(Progress::CommittedNext(_)) => 4,
                Ok(Progress::Interrupted(_)) => 5,
                Ok(Progress::Idle) => 6,
                Err(_) => 0,
            };
            log.record([
                0,
                1,
                diagnostic.2.output_epoch,
                diagnostic.2.segment,
                0,
                0,
                diagnostic.1 as u64,
                diagnostic.3 as u64,
                self.writer.queued_slots() as u64,
                self.active
                    .as_ref()
                    .map_or(0, |a| a.pipeline.pending_frames()) as u64,
                diagnostic.0.elapsed().as_nanos() as u64,
                outcome,
            ]);
        }
        if let Err(e) = result {
            self.finish_bridge_request(Err(e));
            self.fault = Some(e);
        }
        result
    }
    fn pump_inner(&mut self, clock: &impl Clock) -> Result<Progress> {
        self.writer.check()?;
        self.collect_bridge_return()?;
        self.collect()?;
        if let Some(progress) = self.progress_bridge_request()? {
            return Ok(progress);
        }
        // Both unconsumed segments retain live source/membership observations,
        // including A after its decoder retired and B after decoded EOF.
        for retained in self.retained.iter_mut().flatten() {
            let paused = self.speculation_paused
                && self
                    .speculation
                    .as_ref()
                    .is_some_and(|s| s.candidate == retained.identity);
            if Some(retained.identity) != self.discarding && !paused {
                retained.lease.validate().map_err(Error::Source)?;
            }
        }
        if self.discarding.is_some() || self.speculation_paused {
            return Ok(Progress::Idle);
        }
        if self.first_pending
            && self.writer.incremental_plan.is_none()
            && (clock.now() >= self.deadline.ok_or(Error::Invariant)?
                || self.writer.control.padding.load(Ordering::Acquire) != 0)
        {
            return self.interrupt(Error::HandoffNotReady);
        }
        if self.active.is_none() {
            return self.begin_next(clock);
        }
        let a = self.active.as_mut().ok_or(Error::Invariant)?;
        if a.pipeline.pending_frames() > 0 || a.pending.is_some() {
            // Render can retain one partially consumed slot. Five queued A
            // slots plus that member leave two genuinely free B reservations.
            if self.writer.incremental_plan.is_none()
                && (self.next.is_some() || self.awaiting_next)
                && !self.first_pending
                && self.writer.queued_slots() >= 5
            {
                return Ok(Progress::Blocked);
            }
            if self.bridge_request.is_some() && a.pending.is_none() {
                let required = if self.writer.held.is_some() { 1 } else { 2 };
                if self.writer.returned.slots() < required {
                    return Ok(Progress::Blocked);
                }
            }
            if !self.writer.take()? {
                return Ok(Progress::Blocked);
            }
            let representation = a.pipeline.plan().representation();
            if a.pending.is_none() {
                let token = a.scratch.checkout(representation)?;
                let meta = a
                    .pipeline
                    .publish(&mut a.scratch, &token)?
                    .ok_or(Error::Invariant)?;
                a.pending = Some(PendingBlock {
                    token,
                    meta,
                    offset: 0,
                });
            }
            let pending = a.pending.as_mut().ok_or(Error::Invariant)?;
            let block = a.scratch.prepared(&pending.token, a.segment.identity)?;
            let n = self.writer.publish(
                block,
                a.pipeline.plan().config().precision,
                &mut pending.offset,
                self.first_pending && self.writer.incremental_plan.is_none(),
                a.incarnation,
            )?;
            if pending.offset == pending.meta.frames {
                // Writer has copied the final range into queue-owned storage.
                // Its local borrow ends before the live lease is recycled.
                a.scratch.recycle(&pending.token)?;
                a.pending = None;
            }
            if self.first_pending {
                self.staged_frames += n;
                if self.staged_frames >= self.target
                    && (self.writer.incremental_plan.is_some()
                        || self.target == self.writer.limits.buffer_frames)
                {
                    self.writer.flush(self.writer.incremental_plan.is_none())?;
                    return self.commit_next(clock);
                }
            }
            return Ok(if n == 0 {
                Progress::Blocked
            } else {
                Progress::Produced
            });
        }
        if let Some(end) = a.verified_eof {
            if let Some(advance) = a.pipeline.completion()? {
                if self.first_pending && self.staged_frames == 0 {
                    return self.interrupt(Error::HandoffCapacity);
                }
                if a.end_notice.is_none() {
                    let notice = End {
                        identity: a.segment.identity,
                        output_end: a.pipeline.output_next(),
                        output_start: a.output_origin,
                        source_end: end,
                        terminal: self.next.is_none() && !self.awaiting_next,
                    };
                    let produced_at = clock.now();
                    // Publish retained-content knowledge before making the
                    // final tail eligible, and before possibly blocking retire.
                    self.writer.publish_end(notice)?;
                    a.end_notice = Some((notice, produced_at));
                }
                self.writer
                    .flush(self.first_pending && self.writer.incremental_plan.is_none())?;
                if self.first_pending {
                    // Unknown extent: only verified EOF proves a short first
                    // buffer. Retain all actual samples and disclose trim facts.
                    return self.commit_next(clock);
                }
                let identity = a.segment.identity;
                let (notice, produced_at) = a.end_notice.ok_or(Error::Invariant)?;
                // Retire latency and a short-successor commit consume, rather
                // than restart, the original ProducedEnd readiness budget.
                self.deadline = Some(produced_at + Duration::from_millis(250));
                retire_source(a)?;
                self.phase = advance.next;
                self.produced = Some(notice);
                self.last_segment = Some(a.segment.clone());
                self.active = None;
                if self.bridge_request.is_some() {
                    self.finish_bridge_request(Err(Error::HandoffNotReady));
                }
                return Ok(Progress::ProducedEnd(identity));
            }
            a.pipeline
                .finish_after_verified_eof(a.segment.identity, end)?;
        } else {
            if a.source.decode_generation() != a.segment.decode_generation {
                return Err(Error::Stale);
            }
            let mut sink = PipelineConsumer {
                pipeline: &mut a.pipeline,
                control: &self.writer.control,
                epoch: self.writer.fence.epoch,
                calls: 0,
                fault: None,
            };
            let result = a.source.consume(
                SourceFence {
                    identity: a.segment.identity,
                    decode_generation: a.segment.decode_generation,
                },
                &mut sink,
            );
            // Actual backend failures retain their class despite cancellation.
            // Callback failure cannot be ignored or replayed as a successful read.
            let status = match result {
                Ok(status) => status,
                Err(ReadFailure::Source(e)) => return Err(Error::Source(e)),
                Err(ReadFailure::Consumer(e)) => return Err(e),
            };
            if let Some(e) = sink.fault {
                return Err(e);
            }
            let calls = sink.calls;
            #[cfg(feature="native-owner-hooks")]
            crate::decoder_provider::ffmpeg::native_final::continuation::join_resources(&a.segment,&a.pipeline.conversion_facts()?,self.writer.incremental_plan);
            self.writer.check()?;
            match status {
                ReadStatus::Chunk => {
                    if calls != 1 {
                        return Err(Error::Invariant);
                    }
                }
                ReadStatus::VerifiedEnd { source_end } => {
                    if calls != 0 {
                        return Err(Error::Invariant);
                    }
                    self.writer.check()?;
                    a.verified_eof = Some(source_end);
                    a.pipeline
                        .finish_after_verified_eof(a.segment.identity, source_end)?;
                }
            }
        }
        // A successful nonempty callback or verified EOF/finish step performed
        // bounded synchronous work. Pending PCM/drain needs the next pump, not
        // an external render wakeup; actual capacity checks stay above.
        Ok(Progress::Advanced)
    }
    /// After render output-stop ACK only. Retain this object until real source
    /// retirement completes; callers must join its original worker before drop.
    pub fn retire(&mut self) -> Result<()> {
        if self.writer.control.acknowledged() != self.writer.control.requested() {
            return Err(Error::Busy);
        }
        self.collect_bridge_return()?;
        if self.bridge_inflight.is_some() {
            return Err(Error::Busy);
        }
        if self.bridge_request.is_some() {
            self.finish_bridge_request(Err(Error::Canceled));
        }
        if let Some(progress) = self.cutover_progress.as_ref() {
            progress.unsubscribe();
        }
        if let Some(a) = &mut self.active {
            retire_source(a)?;
        }
        self.active = None;
        self.next = None;
        self.retained = [None, None];
        self.writer.held = None;
        for s in &mut self.writer.staged {
            *s = None;
        }
        self.retired = true;
        Ok(())
    }
    /// Device failure can prevent a safe output ACK. Cancel/retire actual I/O
    /// independently, retaining the bounded source/lease/pool owners and fatal
    /// output fence. This does not authorize reuse or fabricate a clock/ACK.
    pub fn retire_canceled_source(&mut self) -> Result<()> {
        if self.writer.control.requested() == self.writer.fence.epoch {
            return Err(Error::Busy);
        }
        if let Some(a) = &mut self.active {
            a.pipeline.cancel();
            retire_source(a)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/audio_pending_block.rs"]
mod pending_tests;

#[cfg(test)]
#[path = "../../../dev/tests/producer_progress_20261024.rs"]
mod producer_progress_tests;

#[cfg(test)]
#[path = "../../../dev/tests/playback_candidate_rollback.rs"]
mod candidate_rollback_tests;
