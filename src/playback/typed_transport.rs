//! Typed, movable SPSC slots. Setup/destruction belong to joined non-render owners.
//! No raw shared pool borrows: every slot has exactly one owner at any instant.
use super::output_policy::{Decision, EndpointKey, Mode, Preferences, Tuple};
use kouphonic_pcm_core as pcm;
use kouphonic_processing as processing;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

#[path = "typed_transport/boundary.rs"]
pub mod boundary;
#[cfg(test)]
#[path = "../../dev/diagnostics/support/gate_b_eventlog_20261024.rs"]
pub mod diagnostic_events;
#[path = "typed_transport/dsp.rs"]
pub mod dsp;
#[path = "typed_transport/timeline.rs"]
mod timeline;
#[path = "typed_transport/worker.rs"]
pub mod worker;
#[cfg(windows)]
pub use crate::platform::typed_audio as native;
pub use timeline::{Cursor, Timeline};

#[cfg(test)]
#[path = "../../dev/tests/playback_boundary_renderer.rs"]
mod boundary_renderer_tests;
#[cfg(test)]
#[path = "../../dev/tests/playback_submission_controls.rs"]
mod submission_controls;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Pcm(pcm::Error),
    Processing(processing::Error),
    Dsp(processing::eq::DspError),
    Stale,
    Capacity,
    HandoffCapacity,
    HandoffNotReady,
    InitialDspRejected(crate::eq_contract::DspReason),
    HandoffPhaseLimit,
    IncompatibleTuple,
    Source(SourceFault),
    Device(i32),
    /// Selected/default endpoint or its format changed; no invented HRESULT.
    DeviceChanged,
    Clock,
    LedgerFull,
    WriteFailed,
    Underrun,
    SourceCleanup {
        primary: SourceFault,
        cleanup: SourceFault,
    },
    Cleanup {
        primary: Option<i32>,
        stop: Option<i32>,
        reset: Option<i32>,
    },
    Busy,
    Canceled,
    Invariant,
}
impl From<pcm::Error> for Error {
    fn from(e: pcm::Error) -> Self {
        Self::Pcm(e)
    }
}
impl From<processing::Error> for Error {
    fn from(e: processing::Error) -> Self {
        Self::Processing(e)
    }
}
pub type Result<T> = core::result::Result<T, Error>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub primary: Error,
    pub cleanup: Option<Error>,
}

/// Backend classification is preserved; this layer never requests an alternate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceFault {
    Unsupported,
    RuntimeUnavailable,
    Malformed,
    InvalidTrim,
    Truncated,
    SourceChanged,
    ReadIo(i32),
    Canceled,
    ResourceLimit,
    SeekLimit,
    Internal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fence {
    pub epoch: u64,
    pub device: u64,
    pub session: u64,
    pub settings: u64,
}
impl Fence {
    pub fn accepts(self, i: pcm::Identity) -> bool {
        i.output_epoch == self.epoch
            && i.device_generation == self.device
            && i.session == self.session
            && i.settings_revision == self.settings
    }
}
/// Request is a fence, not an output-stop acknowledgment. Renderer publishes ACK
/// only after the device halted and all old software slots returned to worker.
pub struct Control {
    requested: AtomicU64,
    acknowledged: AtomicU64,
    canceled: AtomicBool,
    snapshot: AtomicU64,
    segment: AtomicU64,
    position: AtomicU64,
    underruns: AtomicU64,
    padding: AtomicU64,
    published_content: AtomicU64,
    assembled_content: AtomicU64,
    withdrawn_content: AtomicU64,
    assembly_missing: AtomicU64,
    cutover_waiting: AtomicU64,
    #[cfg(test)]
    diagnostic: std::sync::OnceLock<Arc<diagnostic_events::EventLog>>,
}
/// Provider-owned cancellation borrow. It pins no PCM and is never sent to
/// render. Native source adapters can use the same stable flag in cancellable
/// reads, while retaining their real completion and backend cancellation owner.
#[derive(Clone)]
pub struct Cancellation {
    control: Arc<Control>,
    epoch: u64,
}
impl Cancellation {
    pub(crate) fn same_original(&self,other:&Self)->bool{self.epoch==other.epoch&&Arc::ptr_eq(&self.control,&other.control)}
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn final_lifetime_exclusive(&mut self)->bool{Arc::get_mut(&mut self.control).is_some()}
    pub fn flag(&self) -> &AtomicBool {
        &self.control.canceled
    }
    pub fn is_requested(&self) -> bool {
        self.control.requested() != self.epoch
    }
}
/// Integration supplies independent worker/render/kernel-control wakeups. It
/// must not synchronously join a decoder or wait for an audio callback here.
pub trait Wake {
    fn wake(&self) -> Result<()>;
}
impl Control {
    #[cfg(test)]
    pub fn test_attach_diagnostics(&self, log: Arc<diagnostic_events::EventLog>) -> Result<()> {
        self.diagnostic.set(log).map_err(|_| Error::Invariant)
    }
    #[cfg(test)]
    pub fn test_record_diagnostic(&self, fields: [u64; diagnostic_events::FIELDS]) {
        if let Some(log) = self.diagnostic.get() {
            log.record(fields);
        }
    }
    pub fn request(&self, epoch: u64) -> Result<()> {
        self.requested
            .try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                (epoch > old).then_some(epoch)
            })
            .map_err(|_| Error::Stale)?;
        self.canceled.store(true, Ordering::Release);
        Ok(())
    }
    pub fn request_and_wake(&self, epoch: u64, wake: &impl Wake) -> Result<()> {
        self.request(epoch)?;
        wake.wake()
    }
    pub fn cancellation(self: &Arc<Self>, epoch: u64) -> Cancellation {
        Cancellation {
            control: self.clone(),
            epoch,
        }
    }
    /// Actual published minus copied content, read conservatively by the
    /// original consumer. Silence and decoded-ahead source frames are absent.
    pub fn queued_content_frames(&self) -> u64 {
        let published = self.published_content.load(Ordering::Acquire);
        let assembled = self.assembled_content.load(Ordering::Acquire);
        let withdrawn = self.withdrawn_content.load(Ordering::Acquire);
        published
            .saturating_sub(assembled)
            .saturating_sub(withdrawn)
    }
    pub fn acknowledged(&self) -> u64 {
        self.acknowledged.load(Ordering::Acquire)
    }
    pub fn requested(&self) -> u64 {
        self.requested.load(Ordering::Acquire)
    }
    fn consumed_position(&self) -> Option<(u64, u64)> {
        // Bounded seqlock read. Render never waits for the worker; a racing
        // observation is incomplete readiness, not a fabricated source cursor.
        for _ in 0..3 {
            let seq = self.snapshot.load(Ordering::Acquire);
            if seq & 1 != 0 {
                continue;
            }
            let segment = self.segment.load(Ordering::Acquire);
            let position = self.position.load(Ordering::Acquire);
            std::sync::atomic::fence(Ordering::Acquire);
            if self.snapshot.load(Ordering::Acquire) == seq {
                return Some((segment, position));
            }
        }
        None
    }
}

enum Data {
    Vacant,
    F32(Box<[f32]>),
    F64(Box<[f64]>),
    I32(Box<[i32]>),
}
impl Data {
    fn holds(&self, rep: pcm::Representation) -> bool {
        matches!(
            (self, rep),
            (Self::F32(_), pcm::Representation::F32)
                | (Self::F64(_), pcm::Representation::F64)
                | (Self::I32(_), pcm::Representation::I32 { .. })
        )
    }
    fn new(rep: pcm::Representation, n: usize) -> Result<Self> {
        Ok(match rep {
            pcm::Representation::F32 => Self::F32(zeroed(n)?),
            pcm::Representation::F64 => Self::F64(zeroed(n)?),
            pcm::Representation::I32 { .. } => Self::I32(zeroed(n)?),
        })
    }
}
fn zeroed<T: Default + Copy>(n: usize) -> Result<Box<[T]>> {
    let mut data = Vec::new();
    data.try_reserve_exact(n)
        .map_err(|_| Error::Pcm(pcm::Error::Allocation))?;
    data.resize(n, T::default());
    Ok(data.into_boxed_slice())
}
/// Not constructible or cloneable outside this module. No Arc/token destructor
/// travels through render. Old slots return unchanged, including on errors.
struct Slot {
    data: Data,
    rep: pcm::Representation,
    meta: Option<pcm::BlockMeta>,
    policy: pcm::PrecisionPolicy,
    bypass: bool,
    incarnation: Option<worker::WorkerIncarnation>,
}
impl Slot {
    fn prepare_data(&mut self, rep: pcm::Representation, samples: usize) -> Result<()> {
        if !self.data.holds(rep) {
            // Release the old storage before allocating its replacement so the
            // two representations never occupy the same slot budget.
            self.data = Data::Vacant;
            self.data = Data::new(rep, samples)?;
        }
        // Integer slots reuse their storage when only the valid bit depth changes.
        self.rep = rep;
        Ok(())
    }

    /// Actual worker-issued binding for R's prepared/cutover authentication.
    fn worker_incarnation(&self) -> Option<worker::WorkerIncarnation> {
        self.incarnation
    }
    fn pack(
        &self,
        offset: usize,
        frames: usize,
        gain: pcm::Gain<f64>,
        encoding: pcm::Encoding,
        out: &mut [u8],
    ) -> Result<pcm::PackStats> {
        let m = self.meta.ok_or(Error::Invariant)?;
        let ch = m.layout.channels();
        if offset.checked_add(frames).is_none_or(|n| n > m.frames) {
            return Err(Error::Capacity);
        }
        let range = offset * ch..(offset + frames) * ch;
        macro_rules! view {
            ($s:expr) => {
                pcm::PcmView::new(pcm::Samples::Interleaved(&$s[range]), frames, m.layout)?
            };
        }
        let stats = match &self.data {
            Data::Vacant => return Err(Error::Invariant),
            Data::F32(s) => pcm::pack_float(
                view!(s),
                encoding,
                pcm::Gain::new(gain.scalar() as f32, gain.muted())?,
                m.active_channels,
                out,
            )?,
            Data::F64(s) => pcm::pack_float(view!(s), encoding, gain, m.active_channels, out)?,
            Data::I32(s) => {
                let pcm::Representation::I32 { valid_bits } = self.rep else {
                    return Err(Error::Invariant);
                };
                pcm::pack_integer(
                    view!(s),
                    pcm::IntegerPack {
                        valid_bits,
                        policy: self.policy,
                        encoding,
                        active_channels: m.active_channels,
                        allow_bypass: self.bypass,
                    },
                    gain,
                    out,
                )?
            }
        };
        Ok(stats)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub slot_frames: usize,
    pub buffer_frames: usize,
    /// Includes eight movable slots, eight worker publication scratch slots and
    /// one worker aggregation buffer, conservatively at F64/full-slot width.
    pub prepared_bytes: usize,
    pub prepared_frame_capacity: usize,
}

pub struct Writer {
    ready: Producer<Slot>,
    returned: Consumer<Slot>,
    held: Option<Slot>,
    ends: Producer<End>,
    consumed: Consumer<pcm::Identity>,
    control: Arc<Control>,
    pub limits: Limits,
    fence: Fence,
    tuple: Tuple,
    endpoint: EndpointKey,
    mode: Mode,
    preferences: Preferences,
    staged: [Option<Slot>; 2],
    authorizations: Option<Producer<SuccessorAuthorization>>,
    output_signal: Option<Arc<dyn crate::playback::session::Signal>>,
    incremental_plan: Option<crate::playback::session::transport_plan::TransportPlan>,
}
/// Copy render projection only. Rich Queue/source proofs remain on their
/// original non-render issuer until commit/discard/retirement disposition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuccessorAuthorization {
    pub serial: u64,
    pub predecessor: pcm::Identity,
    pub successor: pcm::Identity,
    pub policy: boundary::PolicyWord,
}
struct RenderCutoff {
    session: Arc<boundary::Session>,
    incoming: Consumer<SuccessorAuthorization>,
    authorization: Option<SuccessorAuthorization>,
    content: pcm::Identity,
    // Exact produced predecessor fact survives consumed-End removal.
    extent: Option<End>,
    terminal_policy: Option<boundary::PolicyWord>,
    committed_predecessor: Option<(pcm::Identity, boundary::PolicyWord)>,
    discarded: Option<u64>,
}
/// Metadata ownership only for the same eight movable PCM slots. A selective
/// scan preserves A FIFO order while returning B; no new PCM bank is allocated.
struct DeferredSlots {
    slots: [Option<Slot>; 8],
    head: usize,
    len: usize,
}
impl DeferredSlots {
    fn new() -> Self {
        Self {
            slots: [const { None }; 8],
            head: 0,
            len: 0,
        }
    }
    fn pop(&mut self) -> Option<Slot> {
        if self.len == 0 {
            return None;
        }
        let slot = self.slots[self.head].take();
        self.head = (self.head + 1) % 8;
        self.len -= 1;
        slot
    }
    fn push(&mut self, slot: Slot) -> core::result::Result<(), Slot> {
        if self.len == 8 {
            return Err(slot);
        }
        self.slots[(self.head + self.len) % 8] = Some(slot);
        self.len += 1;
        Ok(())
    }
}
type RenderSpan = (usize, usize, pcm::BlockMeta, usize);
struct WriteTransaction {
    frames: usize,
    filled: usize,
    spans: [Option<RenderSpan>; 8],
    count: usize,
    packed: u64,
    clipped: u64,
}
impl WriteTransaction {
    fn tail(&self, last: Option<pcm::Identity>, ordinal: u64) -> (Option<pcm::Identity>, u64) {
        self.spans[..self.count]
            .iter()
            .flatten()
            .last()
            .map_or((last, ordinal), |(_, n, m, o)| {
                (
                    Some(m.identity),
                    m.output_span.start + *o as u64 + *n as u64,
                )
            })
    }
}
/// Opaque exact recurrence identity used by the physical/content ledger.
/// Only the original render/worker join can construct its private payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanonicalStamp(CanonicalStampKind);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CanonicalStampKind {
    Processing(dsp::NativeCanonicalStamp),
    Dry {
        incarnation: Option<worker::WorkerIncarnation>,
        representation: pcm::Representation,
        policy: pcm::PrecisionPolicy,
        bypass: bool,
        gain: u64,
        muted: bool,
    },
}
struct PlannedTransaction {
    assembly: crate::playback::session::assembly::Assembly<
        crate::eq_contract::NativeTransactionExtent,
        CanonicalStamp,
    >,
    gain: pcm::Gain<f64>,
    packed: u64,
    clipped: u64,
}
fn assembly_error(error: crate::playback::session::assembly::AssemblyError) -> Error {
    use crate::playback::session::{assembly::AssemblyError as A, content_map::MapError as M};
    match error {
        A::InvalidInput(error) | A::Map(M::Invalid(error)) => Error::Pcm(error),
        A::Map(M::PhaseOverflow | M::OrdinalOverflow) => Error::HandoffPhaseLimit,
        A::Map(M::PresentationMismatch)
        | A::NoncontiguousSource
        | A::MapBasisChanged
        | A::SourceOrder
        | A::ForeignTransaction => Error::Stale,
        A::RetainedSegmentWindow => Error::HandoffCapacity,
        A::RegionCapacity => Error::LedgerFull,
        A::Layout => Error::IncompatibleTuple,
        A::State => Error::Invariant,
        A::ArithmeticOverflow | A::InvalidExtent | A::Quantum => Error::Capacity,
    }
}
struct Incremental {
    plan: crate::playback::session::transport_plan::TransportPlan,
    next_sequence: u64,
    transaction: Option<PlannedTransaction>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AssemblyTurn {
    Advanced,
    AwaitInput,
    AwaitControl,
    Ready,
}
pub struct Renderer {
    ready: Consumer<Slot>,
    returned: Producer<Slot>,
    current: Option<Slot>,
    deferred: DeferredSlots,
    discard_hold: Option<Slot>,
    offset: usize,
    ends: Consumer<End>,
    consumed: Producer<pcm::Identity>,
    control: Arc<Control>,
    fence: Fence,
    tuple: Tuple,
    mode: Mode,
    limits: Limits,
    staging: Box<[u8]>,
    timeline: Timeline<CanonicalStamp>,
    incremental: Option<Incremental>,
    terminal: Option<Error>,
    end: [Option<End>; 2],
    pub underruns: u64,
    pub packed_samples: u64,
    pub clipped_samples: u64,
    submissions: Submissions,
    last_content: Option<pcm::Identity>,
    last_ordinal: u64,
    terminal_end: Option<pcm::Identity>,
    gap: bool,
    boundary: Option<Boundary>,
    dsp: Option<dsp::Facade>,
    cutoff: Option<RenderCutoff>,
    // Exclusive cannot submit a short prefix. If drain CAS lost to a publisher,
    // retain the one existing staging transaction for the next normal service;
    // no A replay, second begin, extra PCM bank or render retry loop.
    pending_drain: Option<WriteTransaction>,
    decoder_signal: Option<Arc<dyn crate::playback::session::Signal>>,
    service_progress: Option<crate::playback::session::SignalProgress>,
    preparation_worker: Option<worker::WorkerIncarnation>,
    #[cfg(test)]
    before_pack_control: Option<Arc<dyn Fn(pcm::Identity) + Send + Sync>>,
    #[cfg(test)]
    boundary_drain_gate: Option<Arc<super::test_hooks::Gate>>,
    #[cfg(test)]
    dsp_slice_gate: Option<Arc<super::test_hooks::Gate>>,
    #[cfg(test)]
    dsp_second_slice_gate: Option<Arc<super::test_hooks::Gate>>,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct End {
    pub identity: pcm::Identity,
    pub output_end: u64,
    pub output_start: u64,
    pub source_end: u64,
    pub terminal: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boundary {
    pub from: pcm::Identity,
    pub to: pcm::Identity,
    /// Prepared/committed B alone is not a continuous submission observation.
    pub interruption: Option<Error>,
}

/// Construct once per joined output owner. A new configuration cannot replace
/// these endpoints until render quiescence, return, and original worker join.
pub fn transport(
    decision: &Decision,
    fence: Fence,
    slot_frames: usize,
    buffer_frames: usize,
) -> Result<(Writer, Renderer, Arc<Control>)> {
    transport_map(decision, fence, slot_frames, buffer_frames, Ok)
}
/// Setup-only conversion before returning the containing transport value.
/// The converter receives the same original Renderer, with no extra pool or
/// progress allocation. On refusal, all unescaped transport owners are dropped.
pub(crate) fn transport_map<R>(
    decision: &Decision,
    fence: Fence,
    slot_frames: usize,
    buffer_frames: usize,
    wrap: impl FnOnce(Renderer) -> Result<R>,
) -> Result<(Writer, R, Arc<Control>)> {
    let tuple = decision.wire.tuple();
    if decision.endpoint.generation != fence.device || slot_frames == 0 || buffer_frames == 0 {
        return Err(Error::Stale);
    }
    let pool = pcm::PoolPlan::new(
        tuple.layout(),
        tuple.rate(),
        [pcm::Representation::F64; 8],
        slot_frames,
    )?;
    let bytes = (pool.charged_bytes() / 8)
        .checked_mul(17)
        .ok_or(Error::Capacity)?;
    let frames = slot_frames.checked_mul(17).ok_or(Error::Capacity)?;
    if bytes > pcm::POOL_BYTES || frames > tuple.rate() as usize / 2 {
        return Err(Error::Capacity);
    }
    let staging = pcm::StagingPlan::new(
        buffer_frames,
        tuple.layout(),
        tuple.encoding(),
        pcm::Representation::F64,
    )?;
    let limits = Limits {
        slot_frames,
        buffer_frames,
        prepared_bytes: bytes,
        prepared_frame_capacity: frames,
    };
    #[cfg(feature="worker-stack-verification")]crate::playback::app_engine::stack_verification::observe(30);
    let (ready_tx, ready_rx) = RingBuffer::new(8);
    let (mut return_tx, return_rx) = RingBuffer::new(8);
    for _ in 0..8 {
        return_tx
            .push(Slot {
                // The decoder selects the actual representation before first
                // publication. Do not allocate a speculative F64 bank that a
                // narrower source immediately replaces, or a short source
                // leaves unused. Only populated slots can reach render.
                data: Data::Vacant,
                rep: pcm::Representation::F64,
                meta: None,
                policy: pcm::PrecisionPolicy::Adaptive,
                bypass: false,
                incarnation: None,
            })
            .map_err(|_| Error::Invariant)?;
    }
    let (end_tx, end_rx) = RingBuffer::new(2);
    let (consumed_tx, consumed_rx) = RingBuffer::new(2);
    let control = Arc::new(Control {
        requested: AtomicU64::new(fence.epoch),
        acknowledged: AtomicU64::new(0),
        canceled: AtomicBool::new(false),
        snapshot: AtomicU64::new(0),
        segment: AtomicU64::new(0),
        position: AtomicU64::new(0),
        underruns: AtomicU64::new(0),
        padding: AtomicU64::new(0),
        published_content: AtomicU64::new(0),
        assembled_content: AtomicU64::new(0),
        withdrawn_content: AtomicU64::new(0),
        assembly_missing: AtomicU64::new(0),
        cutover_waiting: AtomicU64::new(0),
        #[cfg(test)]
        diagnostic: std::sync::OnceLock::new(),
    });
    Ok((
        Writer {
            ready: ready_tx,
            returned: return_rx,
            held: None,
            ends: end_tx,
            consumed: consumed_rx,
            control: control.clone(),
            limits,
            fence,
            tuple,
            endpoint: decision.endpoint.clone(),
            mode: decision.mode,
            preferences: decision.requested,
            staged: [None, None],
            authorizations: None,
            output_signal: None,
            incremental_plan: None,
        },
        wrap(Renderer {
            ready: ready_rx,
            returned: return_tx,
            current: None,
            deferred: DeferredSlots::new(),
            discard_hold: None,
            offset: 0,
            ends: end_rx,
            consumed: consumed_tx,
            control: control.clone(),
            fence,
            tuple,
            mode: decision.mode,
            limits,
            staging: zeroed(staging.native_bytes)?,
            timeline: Timeline::new(tuple.rate()),
            incremental: None,
            terminal: None,
            end: [None; 2],
            underruns: 0,
            packed_samples: 0,
            clipped_samples: 0,
            submissions: Submissions::default(),
            last_content: None,
            last_ordinal: 0,
            terminal_end: None,
            gap: false,
            boundary: None,
            dsp: None,
            cutoff: None,
            pending_drain: None,
            decoder_signal: None,
            service_progress: None,
            preparation_worker: None,
            #[cfg(test)]
            before_pack_control: None,
            #[cfg(test)]
            boundary_drain_gate: None,
            #[cfg(test)]
            dsp_slice_gate: None,
            #[cfg(test)]
            dsp_second_slice_gate: None,
        })?,
        control,
    ))
}
impl Writer {
    /// Sole non-render issuer. Delivery is provisional; successful enqueue does
    /// not process/submit PCM. Publish gate eligibility only after this succeeds.
    pub fn authorize_successor(&mut self, value: SuccessorAuthorization) -> Result<()> {
        if !self.fence.accepts(value.predecessor)
            || !self.fence.accepts(value.successor)
            || value.serial == 0
            || value.successor.segment <= value.predecessor.segment
        {
            return Err(Error::Stale);
        }
        self.authorizations
            .as_mut()
            .ok_or(Error::Stale)?
            .push(value)
            .map_err(|_| Error::Busy)?;
        self.notify_output()
    }
    pub fn control(&self) -> &Arc<Control> {
        &self.control
    }
    pub fn queued_slots(&self) -> usize {
        8 - self.ready.slots()
    }
    fn check(&self) -> Result<()> {
        if self.control.requested() != self.fence.epoch {
            Err(Error::Canceled)
        } else {
            Ok(())
        }
    }
    fn take(&mut self) -> Result<bool> {
        self.check()?;
        if self.held.is_none() {
            self.held = self
                .staged
                .iter_mut()
                .find(|s| s.as_ref().is_some_and(|s| s.meta.is_none()))
                .and_then(Option::take)
                .or_else(|| self.returned.pop().ok());
            if let Some(slot) = &mut self.held {
                slot.meta = None;
            }
        }
        Ok(self.held.is_some())
    }
    fn discard_local(&mut self, identity: pcm::Identity) {
        for slot in self.held.iter_mut().chain(self.staged.iter_mut().flatten()) {
            if slot.meta.is_some_and(|m| m.identity == identity) {
                slot.meta = None;
            }
        }
    }
    /// Worker-only copy from the accepted borrowed prepared scratch. All
    /// decoder/matrix/SRC work and representation replacement happen here.
    /// Profile DSP remains on borrowed immutable slices at actual submission.
    fn publish(
        &mut self,
        block: &pcm::PreparedBlock,
        policy: pcm::PrecisionPolicy,
        offset: &mut usize,
        stage: bool,
        incarnation: worker::WorkerIncarnation,
    ) -> Result<usize> {
        let rep = block.representation();
        let meta = *block.metadata().ok_or(Error::Invariant)?;
        if incarnation.identity() != meta.identity || incarnation.supplied() != rep {
            return Err(Error::Stale);
        }
        if !self.take()? {
            return Ok(0);
        }
        let slot = self.held.as_mut().ok_or(Error::Invariant)?;
        let previous = slot.meta;
        let old = previous.map_or(0, |m| m.frames);
        let frames = (meta.frames - *offset).min(self.limits.slot_frames - old);
        let start = meta.output_span.start + *offset as u64;
        let source_start = timeline::source_floor(meta, start)?;
        let source_end = timeline::source_floor(meta, start + frames as u64)?;
        let mut piece = meta;
        piece.frames = frames;
        piece.output_span = pcm::FrameSpan {
            start,
            frames: frames as u64,
        };
        piece.presentation = pcm::FrameSpan {
            start: source_start,
            frames: source_end - source_start,
        };
        if let Some(prior) = previous
            && (prior.identity != piece.identity
                || prior.output_span.end()? != start
                || slot.rep != rep
                || slot.incarnation != Some(incarnation)
                || prior.source_frames_per_output_frame != piece.source_frames_per_output_frame
                || prior.output_phase != piece.output_phase)
        {
            return Err(Error::Invariant);
        }
        slot.prepare_data(rep, self.limits.slot_frames * self.tuple.layout().channels())?;
        let ch = meta.layout.channels();
        let output = old * ch..(old + frames) * ch;
        match (block.samples()?, &mut slot.data) {
            (pcm::PreparedView::F32(p), Data::F32(s)) => {
                p.copy_interleaved_range(*offset, frames, &mut s[output])?
            }
            (pcm::PreparedView::F64(p), Data::F64(s)) => {
                p.copy_interleaved_range(*offset, frames, &mut s[output])?
            }
            (pcm::PreparedView::I32 { pcm: p, .. }, Data::I32(s)) => {
                p.copy_interleaved_range(*offset, frames, &mut s[output])?
            }
            _ => return Err(Error::Invariant),
        }
        if let Some(mut combined) = previous {
            combined.frames += frames;
            combined.output_span.frames += frames as u64;
            combined.presentation.frames = source_end - combined.presentation.start;
            slot.meta = Some(combined);
        } else {
            slot.meta = Some(piece);
        }
        slot.incarnation = Some(incarnation);
        slot.bypass = matches!(rep, pcm::Representation::I32 { .. });
        slot.policy = policy;
        *offset += frames;
        if old + frames == self.limits.slot_frames {
            self.flush(stage)?;
        }
        Ok(frames)
    }
    pub(crate) fn install_incremental_plan(
        &mut self,
        plan: crate::playback::session::transport_plan::TransportPlan,
    ) -> Result<()> {
        if self.incremental_plan.is_some()
            || plan.slot_frames() != self.limits.slot_frames
            || plan.geometry().buffer_frames() != self.limits.buffer_frames
        {
            return Err(Error::Capacity);
        }
        self.incremental_plan = Some(plan);
        Ok(())
    }
    pub(crate) fn install_output_signal(
        &mut self,
        signal: Arc<dyn crate::playback::session::Signal>,
    ) -> Result<()> {
        if self.output_signal.is_some() {
            return Err(Error::Busy);
        }
        self.output_signal = Some(signal);
        Ok(())
    }
    fn notify_output(&self) -> Result<()> {
        self.output_signal
            .as_ref()
            .map_or(Ok(()), |signal| signal.wake())
    }
    fn push_ready_owned(&mut self, slot: Slot) -> std::result::Result<(), (Option<Slot>, Error)> {
        let frames = match slot.meta {
            Some(meta) => meta.frames as u64,
            None => return Err((Some(slot), Error::Invariant)),
        };
        let next = match self
            .control
            .published_content
            .load(Ordering::Acquire)
            .checked_add(frames)
        {
            Some(next) => next,
            None => return Err((Some(slot), Error::Capacity)),
        };
        if let Err(rtrb::PushError::Full(slot)) = self.ready.push(slot) {
            return Err((Some(slot), Error::Invariant));
        }
        self.control
            .published_content
            .store(next, Ordering::Release);
        self.notify_output().map_err(|error| (None, error))
    }
    fn publish_end(&mut self, end: End) -> Result<()> {
        self.ends.push(end).map_err(|_| Error::LedgerFull)?;
        // End is already owned by the receiver even if notification fails.
        self.notify_output()
    }
    fn release_staged(&mut self) -> Result<()> {
        for index in 0..self.staged.len() {
            if self.staged[index]
                .as_ref()
                .is_none_or(|slot| slot.meta.is_none())
            {
                continue;
            }
            let slot = self.staged[index].take().ok_or(Error::Invariant)?;
            if let Err((returned, error)) = self.push_ready_owned(slot) {
                self.staged[index] = returned;
                return Err(error);
            }
        }
        Ok(())
    }
    fn flush(&mut self, stage: bool) -> Result<()> {
        self.check()?;
        if self.held.as_ref().is_none_or(|s| s.meta.is_none()) {
            return Ok(());
        }
        // Sole producer + one held member of eight implies capacity. Preserve
        // ownership on a broken invariant, never drop a rejected slot in render.
        if stage {
            let place = self
                .staged
                .iter_mut()
                .find(|s| s.is_none())
                .ok_or(Error::HandoffCapacity)?;
            *place = self.held.take();
            return Ok(());
        }
        let slot = self.held.take().ok_or(Error::Invariant)?;
        if let Err((returned, error)) = self.push_ready_owned(slot) {
            self.held = returned;
            return Err(error);
        }
        Ok(())
    }
}

/// Native owner supplies clock ticks/frequency, never decoded/submitted position.
pub trait Device {
    /// Diagnostic attempted content only, after epoch admission and before EQ.
    /// No output receipt, PCM mutation or qualification can be supplied here.
    #[cfg(test)]
    fn test_pre_eq(
        &mut self,
        _meta: pcm::BlockMeta,
        _offset: usize,
        _frames: usize,
        _samples: pcm::PreparedView<'_>,
    ) {
    }
    fn clock(&mut self) -> Result<(u64, u64)>;
    fn write(&mut self, frames: usize, bytes: &[u8]) -> Result<()>;
    /// Must stop/reset queued native output; errors retain the owner and fence.
    fn halt(&mut self) -> Result<()>;
}
/// Cumulative accepted writes for one output owner, in output frames. Explicit
/// zero-fill is classified once at submission; clock gaps are not submissions.
/// Source PCM remains content even at zero gain. These are not consumed frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Submissions {
    pub content: u64,
    pub silence: u64,
    pub starvation: u64,
    pub padding: u64,
}
impl Renderer {
    /// Setup only, before the original output owner is released. Two inline
    /// Copy records bound active/pending metadata; no new PCM pool or render
    /// allocation. Registration with frontend/SQL owners is a separate proof.
    pub fn enable_boundary_cutoff(
        &mut self,
        writer: &mut Writer,
        gate: Arc<boundary::Gate>,
        policy: Arc<boundary::Policy>,
        predecessor: pcm::Identity,
    ) -> Result<()> {
        self.prepare_boundary_cutoff(
            writer,
            Arc::new(boundary::Session::with_policy(gate, policy)),
            predecessor,
        )
    }
    pub(crate) fn prepare_boundary_cutoff(
        &mut self,
        writer: &mut Writer,
        session: Arc<boundary::Session>,
        predecessor: pcm::Identity,
    ) -> Result<()> {
        if self.cutoff.is_some()
            || writer.authorizations.is_some()
            || self.submissions != Submissions::default()
            || !self.fence.accepts(predecessor)
        {
            return Err(Error::Stale);
        }
        // One pending ring record plus one installed authorization: two total.
        let (send, receive) = RingBuffer::new(1);
        writer.authorizations = Some(send);
        self.cutoff = Some(RenderCutoff {
            session,
            incoming: receive,
            authorization: None,
            content: predecessor,
            extent: None,
            terminal_policy: None,
            committed_predecessor: None,
            discarded: None,
        });
        Ok(())
    }
    fn cutoff(&self) -> Option<&RenderCutoff> {
        self.cutoff.as_ref().filter(|c| c.session.enabled())
    }
    fn cutoff_mut(&mut self) -> Option<&mut RenderCutoff> {
        self.cutoff.as_mut().filter(|c| c.session.enabled())
    }
    pub fn terminal_policy(&self) -> Option<boundary::PolicyWord> {
        self.cutoff().and_then(|c| c.terminal_policy)
    }
    fn take_ready_slot(&mut self) -> Option<Slot> {
        self.deferred.pop().or_else(|| self.ready.pop().ok())
    }
    fn defer_discard_slot(&mut self, slot: Slot) -> Result<()> {
        if let Err(slot) = self.deferred.push(slot) {
            // Impossible with the admitted eight owners; retain even a broken
            // ownership invariant for original non-render teardown.
            self.discard_hold = Some(slot);
            return Err(Error::Invariant);
        }
        Ok(())
    }
    fn return_discarded(&mut self, slot: Slot) -> std::result::Result<(), (Slot, Error)> {
        let frames = slot.meta.map_or(0, |meta| meta.frames as u64);
        let Some(next) = self
            .control
            .withdrawn_content
            .load(Ordering::Acquire)
            .checked_add(frames)
        else {
            return Err((slot, Error::Capacity));
        };
        if let Err(rtrb::PushError::Full(slot)) = self.returned.push(slot) {
            return Err((slot, Error::Invariant));
        }
        self.control
            .withdrawn_content
            .store(next, Ordering::Release);
        // Signal failure is recorded by the caller's terminal path only after
        // ownership transfer; there is no returned Slot available for replay.
        if let Some(signal) = self.decoder_signal.as_ref()
            && let Err(error) = signal.wake()
        {
            self.terminal = Some(error);
        }
        Ok(())
    }
    fn progress_discard(&mut self) -> Result<()> {
        let Some(c) = self.cutoff() else {
            return Ok(());
        };
        let source = c.session.requested_discard();
        if source == 0 || c.session.render_discarded(source) {
            return Ok(());
        }
        if c.content.source_generation == source {
            return Err(Error::Stale);
        }
        self.cutoff_mut().unwrap().discarded = Some(source);
        if self
            .cutoff()
            .unwrap()
            .authorization
            .is_some_and(|a| a.successor.source_generation == source)
        {
            self.cutoff_mut().unwrap().authorization = None;
        }
        let fence = self.fence;
        let matches = |slot: &Slot| {
            slot.meta.is_some_and(|m| {
                m.identity.source_generation == source && fence.accepts(m.identity)
            })
        };
        if self.current.as_ref().is_some_and(matches) {
            if self.offset != 0 {
                return Err(Error::Stale);
            }
            let slot = self.current.take().unwrap();
            if let Err((slot, error)) = self.return_discarded(slot) {
                self.current = Some(slot);
                return if error == Error::Invariant {
                    Ok(())
                } else {
                    Err(error)
                };
            }
        }
        let deferred = self.deferred.len;
        for _ in 0..deferred {
            let slot = self.deferred.pop().ok_or(Error::Invariant)?;
            if matches(&slot) {
                if let Err((slot, error)) = self.return_discarded(slot) {
                    self.defer_discard_slot(slot)?;
                    return if error == Error::Invariant {
                        Ok(())
                    } else {
                        Err(error)
                    };
                }
            } else {
                self.defer_discard_slot(slot)?;
            }
        }
        for _ in 0..8 {
            let Ok(slot) = self.ready.pop() else {
                break;
            };
            if matches(&slot) {
                if let Err((slot, error)) = self.return_discarded(slot) {
                    self.defer_discard_slot(slot)?;
                    return if error == Error::Invariant {
                        Ok(())
                    } else {
                        Err(error)
                    };
                }
            } else {
                self.defer_discard_slot(slot)?;
            }
        }
        for end in &mut self.end {
            if end.is_some_and(|e| e.identity.source_generation == source) {
                *end = None;
            }
        }
        if let Some(dsp) = &mut self.dsp
            && !dsp.discard_source_candidate(source)?
        {
            return Ok(());
        }
        if let Some(error) = self.terminal {
            return Err(error);
        }
        self.cutoff()
            .unwrap()
            .session
            .publish_render_discard(source);
        Ok(())
    }
    fn collect_authorizations(&mut self) {
        if let Some(c) = self.cutoff_mut() {
            for _ in 0..2 {
                let Ok(a) = c.incoming.pop() else {
                    break;
                };
                if a.predecessor == c.content
                    && c.discarded != Some(a.successor.source_generation)
                    && c.authorization.is_none_or(|old| a.serial > old.serial)
                {
                    c.authorization = Some(a);
                }
            }
        }
    }
    /// Called only after a fresh successful clock observation. It closes the
    /// exact version captured BEFORE the policy load; a racing publisher/control
    /// invalidates the attempt, without a render retry loop.
    fn close_terminal_policy(&mut self) {
        if !self.physical_terminal_consumed() {
            return;
        }
        if let Some(c) = self.cutoff_mut() {
            if c.terminal_policy.is_some() {
                return;
            }
            let expected = c.session.gate.snapshot();
            let Some(policy) = c.session.policy().map(boundary::Policy::load) else {
                return;
            };
            if c.session.gate.try_close_terminal(expected).is_ok() {
                c.terminal_policy = Some(policy);
                c.session.publish_terminal_policy(policy);
            }
        }
    }
    /// No candidate-specific DSP/source state, packing or offsets may precede
    /// this CAS. The accepted-write transaction remains a separate operation.
    fn admit_content(&mut self, identity: pcm::Identity) -> bool {
        let Some(c) = self.cutoff.as_mut().filter(|c| c.session.enabled()) else {
            return true;
        };
        if identity == c.content {
            return true;
        }
        #[cfg(test)]
        c.session.successor_commit_test_gate.pass();
        let Some(a) = c.authorization else {
            return false;
        };
        if a.predecessor != c.content
            || a.successor != identity
            || c.session.gate.try_commit(a.serial).is_err()
        {
            return false;
        }
        c.committed_predecessor = Some((a.predecessor, a.policy));
        c.content = identity;
        c.session
            .publish_committed_source(identity.source_generation);
        c.extent = self
            .end
            .iter()
            .flatten()
            .find(|e| e.identity == identity)
            .copied();
        c.authorization = None;
        true
    }
    fn policy_drain_covered(&self, identity: Option<pcm::Identity>, ordinal: u64) -> bool {
        self.cutoff().is_some_and(|c| {
            // After positive A→B commitment, content/extent may already be B.
            // Its End is not a permit to drain the old committed A→B boundary.
            matches!(
                c.session.gate.snapshot().state(),
                boundary::State::Ineligible
                    | boundary::State::Eligible
                    | boundary::State::PolicyPublishing
                    | boundary::State::PolicyDraining
                    | boundary::State::DrainingPublishing
                    | boundary::State::DrainingCanceled
            ) && c
                .extent
                .is_some_and(|e| Some(e.identity) == identity && e.output_end == ordinal)
        })
    }
    fn choose_policy_drain(&mut self, identity: Option<pcm::Identity>, ordinal: u64) -> Result<()> {
        if !self.policy_drain_covered(identity, ordinal) {
            return Err(Error::HandoffNotReady);
        }
        let c = self.cutoff().ok_or(Error::Invariant)?;
        let expected = c.session.gate.snapshot();
        if expected.policy_draining() {
            return Ok(());
        }
        #[cfg(test)]
        if let Some(hold) = &self.boundary_drain_gate {
            hold.pass();
        }
        match c.session.gate.try_policy_drain(expected) {
            Ok(_) => Ok(()),
            Err(actual) => match actual.state() {
                boundary::State::Ineligible
                | boundary::State::Eligible
                | boundary::State::PolicyPublishing => Err(Error::Busy),
                boundary::State::PolicyDraining | boundary::State::DrainingPublishing => Ok(()),
                boundary::State::Committed => Err(Error::HandoffNotReady),
                boundary::State::ClosedAtTerminal => Err(Error::Stale),
                boundary::State::Canceled
                | boundary::State::CommittedCanceled
                | boundary::State::DrainingCanceled => Err(Error::Canceled),
            },
        }
    }
    #[cfg(test)]
    pub(crate) fn diagnostic_resources(&self) -> (Limits, usize) {
        (self.limits, self.staging.len())
    }
    /// Called by the original output owner after native quiescence/close. The
    /// receiver still requires its existing positive original-owner join proof.
    pub(crate) fn retire_source_bindings(&mut self, cleanup_safe: bool) -> Result<()> {
        if let Some(dsp) = &mut self.dsp {
            dsp.retire_source_packets(cleanup_safe)?;
        }
        Ok(())
    }
    /// Non-render joined host only. A Busy terminal drain means one previously
    /// admitted control-side SPSC push is still in its tiny atomic publication
    /// section. Retain the original renderer until that actual push finishes.
    pub(crate) fn finish_source_retirement(&mut self, cleanup_safe: bool) -> Result<()> {
        loop {
            match self.retire_source_bindings(cleanup_safe) {
                Err(Error::Busy) => std::thread::yield_now(),
                result => return result,
            }
        }
    }
    /// Setup/decoder owner only, before Renderer moves to the output thread.
    /// Allocation failure refuses this feature without changing transport caps.
    pub fn reserve_dsp(&mut self, precision: pcm::Precision) -> Result<dsp::Port> {
        if self.dsp.is_some() || self.submissions.content != 0 {
            return Err(Error::Busy);
        }
        let (facade, port) = if self.incremental.is_some() {
            dsp::Facade::reserve_general(
                self.tuple,
                self.limits.buffer_frames,
                precision,
                self.staging.len(),
            )?
        } else {
            dsp::Facade::reserve(
                self.tuple,
                self.limits.buffer_frames,
                precision,
                self.staging.len(),
            )?
        };
        self.dsp = Some(facade);
        Ok(port)
    }
    pub fn dsp(&self) -> Option<&dsp::Facade> {
        self.dsp.as_ref()
    }
    pub(crate) fn prepare_initial_dsp(
        &mut self,
        setup: &dsp::InitialDspSetup,
        identity: pcm::Identity,
    ) -> Result<bool> {
        if self.submissions.content != 0 {
            return Err(Error::Invariant);
        }
        self.poll_control_turn()?;
        let general = self.incremental.is_some();
        let dsp = self.dsp.as_mut().ok_or(Error::HandoffNotReady)?;
        let prepared = if general {
            dsp.prepare_initial_processing(setup, identity, self.tuple, self.fence)
        } else {
            dsp.prepare_initial_dsp(setup, identity, self.tuple, self.fence)
        }?;
        if prepared {
            self.poll_control_turn()?;
        }
        Ok(prepared)
    }
    pub fn submissions(&self) -> Submissions {
        self.submissions
    }
    pub fn timeline(&self) -> &Timeline<CanonicalStamp> {
        &self.timeline
    }
    pub fn fault(&self) -> Option<Error> {
        self.terminal
    }
    pub fn boundary(&self) -> Option<Boundary> {
        self.boundary
    }
    /// Setup-only copy of the actual Current Ready worker, never a fabricated
    /// processing key or successful-write observation. R authenticates its bank.
    pub(crate) fn install_preparation_worker(
        &mut self,
        identity: pcm::Identity,
        worker: worker::WorkerIncarnation,
    ) -> Result<()> {
        if self.preparation_worker.is_some()
            || self.timeline.submitted() != 0
            || !self.fence.accepts(identity)
            || worker.identity() != identity
        {
            return Err(Error::Stale);
        }
        self.preparation_worker = Some(worker);
        Ok(())
    }
    /// Every output/control turn, including no-current-slot partial assembly.
    /// Return pre-adoption owners without requiring B PCM or a native write.
    pub(crate) fn poll_control_turn(&mut self) -> Result<()> {
        if let Some(error) = self.terminal {
            return Err(error);
        }
        if let Some(error) = self
            .cutoff
            .as_ref()
            .and_then(|cutoff| cutoff.session.activation_notification_error())
        {
            return Err(error);
        }
        if let Some(dsp) = self.dsp.as_mut() {
            dsp.poll_pre_adoption_control()?;
            if let Some(worker) = self.preparation_worker {
                let _ = dsp.publish_preparation_basis(worker)?;
            }
        }
        Ok(())
    }
    pub(crate) fn install_service_progress(
        &mut self,
        progress: crate::playback::session::SignalProgress,
    ) -> Result<()> {
        if self.service_progress.is_some() {
            return Err(Error::Busy);
        }
        self.service_progress = Some(progress);
        Ok(())
    }
    pub(crate) fn service_progress(&self) -> Option<&crate::playback::session::SignalProgress> {
        self.service_progress.as_ref()
    }
    pub(crate) fn install_decoder_signal(
        &mut self,
        signal: Arc<dyn crate::playback::session::Signal>,
    ) -> Result<()> {
        if self.decoder_signal.is_some() {
            return Err(Error::Busy);
        }
        self.decoder_signal = Some(signal);
        Ok(())
    }
    fn recycle(&mut self) -> Result<()> {
        if let Some(slot) = self.current.take()
            && let Err(rtrb::PushError::Full(slot)) = self.returned.push(slot)
        {
            self.current = Some(slot);
            return Err(Error::Invariant);
        }
        self.offset = 0;
        self.decoder_signal
            .as_ref()
            .map_or(Ok(()), |signal| signal.wake())
    }
    fn collect_ends(&mut self) -> Result<()> {
        for _ in 0..2 {
            let Ok(end) = self.ends.pop() else {
                break;
            };
            if !self.fence.accepts(end.identity) {
                continue;
            }
            if self
                .cutoff()
                .is_some_and(|c| c.discarded == Some(end.identity.source_generation))
            {
                continue;
            }
            if let Some(c) = self.cutoff_mut()
                && end.identity == c.content
            {
                if c.extent
                    .is_some_and(|old| old.output_end != end.output_end || old.source_end != end.source_end)
                {
                    return Err(Error::Invariant);
                }
                c.extent = Some(end);
            }
            if let Some(existing) = self
                .end
                .iter_mut()
                .flatten()
                .find(|e| e.identity == end.identity)
            {
                if existing.output_end != end.output_end || existing.source_end != end.source_end {
                    return Err(Error::Invariant);
                }
                existing.terminal |= end.terminal;
                continue;
            }
            // A reserved queue decision may conclude after this same source's
            // nonterminal End was consumed. Promote EOF without a duplicate ACK.
            let cursor = self.timeline.cursor();
            if end.terminal
                && self.cutoff().is_none_or(|c| c.content == end.identity)
                && cursor.identity == Some(end.identity)
                && cursor.output_frame >= end.output_end
                && cursor.ended
            {
                self.terminal_end = Some(end.identity);
                continue;
            }
            let place = self
                .end
                .iter_mut()
                .find(|e| e.is_none())
                .ok_or(Error::LedgerFull)?;
            *place = Some(end);
        }
        Ok(())
    }
    /// Verified extent can precede consumption, or follow submission of a full
    /// slot. Only exact coverage of the last submitted content permits silence;
    /// an unsubmitted final tail or a nonterminal predecessor still starves.
    fn terminal_submitted(&self) -> bool {
        self.cutoff().is_some_and(|c| {
            c.session.gate.snapshot().policy_draining()
                && c.extent.is_some_and(|e| {
                    Some(e.identity) == self.last_content && self.last_ordinal == e.output_end
                })
        }) || (self.terminal_end.is_some() && self.terminal_end == self.last_content)
            || self.end.iter().flatten().any(|e| {
                e.terminal
                    && self.cutoff().is_none_or(|c| c.content == e.identity)
                    && ((Some(e.identity) == self.last_content
                        && self.last_ordinal == e.output_end)
                        || (self.last_content.is_none() && e.output_end == 0))
            })
    }
    fn observe(&mut self, device: &mut impl Device, stopping: bool) -> Result<()> {
        // No terminal decision may survive an external device call. Classify
        // its result against End acquired AFTER that call, not a cached extent.
        // This bounded snapshot is the decision point; future EOF cannot undo a
        // genuine gap classified while EOF was still unknown.
        let (ticks, freq) = device.clock()?;
        let beyond_submission = self.timeline.observe(ticks, freq)?;
        self.collect_ends()?;
        if beyond_submission {
            self.gap = true;
            self.control.padding.fetch_add(1, Ordering::Release);
            if !self.terminal_submitted() && !stopping {
                self.underruns = self.underruns.saturating_add(1);
                return Err(Error::Underrun);
            }
        }
        let cursor = self.timeline.cursor();
        self.control.snapshot.fetch_add(1, Ordering::AcqRel);
        self.control
            .position
            .store(cursor.output_frame, Ordering::Release);
        self.control
            .segment
            .store(cursor.identity.map_or(0, |i| i.segment), Ordering::Release);
        self.control.snapshot.fetch_add(1, Ordering::Release);
        for e in &mut self.end {
            if let Some(end) = *e {
                if !self.fence.accepts(end.identity) {
                    *e = None;
                    continue;
                }
                if self
                    .cutoff
                    .as_ref()
                    .filter(|c| c.session.enabled())
                    .is_some_and(|c| end.identity.segment > c.content.segment)
                {
                    continue;
                }
                if self.timeline.reached(end.identity, end.output_end) {
                    if end.terminal {
                        self.terminal_end = Some(end.identity);
                    }
                    self.timeline.end(end.identity, end.source_end);
                    self.consumed
                        .push(end.identity)
                        .map_err(|_| Error::Invariant)?;
                    *e = None;
                    if let Some(signal) = self.decoder_signal.as_ref() {
                        signal.wake()?;
                    }
                }
            }
        }
        if let Some(c) = self.cutoff()
            && c.session.gate.snapshot().policy_draining()
            && let Some(e) = c.extent
            && (self.timeline.reached(e.identity, e.output_end)
                || (self.timeline.cursor().identity == Some(e.identity)
                    && self.timeline.cursor().ended
                    && self.timeline.cursor().output_frame >= e.output_end))
        {
            self.terminal_end = Some(e.identity);
        }
        Ok(())
    }
    /// A write is transactional for accounting. On any write/pack/clock fault,
    /// service becomes sticky and cannot replay already advanced slot offsets.
    pub fn service(
        &mut self,
        device: &mut impl Device,
        frames: usize,
        gain: pcm::Gain<f64>,
    ) -> Result<usize> {
        if self.incremental.is_some() {
            return Err(Error::Invariant);
        }
        if let Some(e) = self.terminal {
            return Err(e);
        }
        if self.control.requested() != self.fence.epoch {
            return Err(Error::Canceled);
        }
        let result = self
            .poll_control_turn()
            .and_then(|()| self.service_inner(device, frames, gain));
        if let Err(e) = result {
            self.terminal = Some(e);
            if let Some(dsp) = &mut self.dsp {
                dsp.abort(e);
            }
        }
        result
    }
    fn service_inner(
        &mut self,
        device: &mut impl Device,
        frames: usize,
        gain: pcm::Gain<f64>,
    ) -> Result<usize> {
        if frames == 0 || frames > self.limits.buffer_frames {
            return Err(Error::Capacity);
        }
        self.observe(device, false)?;
        self.collect_authorizations();
        self.progress_discard()?;
        if let Some(transaction) = self.pending_drain.take() {
            if transaction.frames != frames || self.mode != Mode::Exclusive {
                return Err(Error::Capacity);
            }
            let (identity, ordinal) = transaction.tail(self.last_content, self.last_ordinal);
            match self.choose_policy_drain(identity, ordinal) {
                Err(Error::Busy) => {
                    self.pending_drain = Some(transaction);
                    return Ok(0);
                }
                Err(e) => return Err(e),
                Ok(()) => return self.submit_transaction(device, transaction, true),
            }
        }
        let align = self.tuple.block_align() as usize;
        self.staging[..frames * align].fill(0);
        let mut spans = [None; 8];
        let mut count = 0;
        let mut filled = 0;
        // Inspect a first candidate BEFORE DSP begin: the Shared zero-prefix
        // drain path performs no write and must leave no staged DSP transaction.
        if self.cutoff().is_some() {
            if self.current.is_none() {
                self.current = self.take_ready_slot();
            }
            let first = self
                .current
                .as_ref()
                .map(|s| s.meta.ok_or(Error::Invariant))
                .transpose()?;
            if first.is_some_and(|meta| !self.fence.accepts(meta.identity)) {
                self.recycle()?;
                return Err(Error::Stale);
            }
            if let Some(identity) = first.map(|m| m.identity)
                && !self.admit_content(identity)
            {
                match self.choose_policy_drain(self.last_content, self.last_ordinal) {
                    Err(Error::Busy) => return Ok(0),
                    result => result?,
                }
                if self.mode == Mode::Shared {
                    return Ok(0);
                }
            }
            if self.current.is_none()
                && self.policy_drain_covered(self.last_content, self.last_ordinal)
            {
                match self.choose_policy_drain(self.last_content, self.last_ordinal) {
                    Err(Error::Busy) => return Ok(0),
                    result => result?,
                }
                if self.mode == Mode::Shared {
                    return Ok(0);
                }
            }
        }
        if let Some(dsp) = &mut self.dsp {
            dsp.begin()?;
        }
        let (mut packed, mut clipped) = (0u64, 0u64);
        let mut policy_drain = self
            .cutoff()
            .is_some_and(|c| c.session.gate.snapshot().policy_draining());
        let mut drain_raced = false;
        while filled < frames && count < 8 {
            if self.current.is_none() {
                self.current = self.take_ready_slot();
            }
            let meta = match self.current.as_ref() {
                None => break,
                Some(slot) => slot.meta.ok_or(Error::Invariant)?,
            };
            if !self.fence.accepts(meta.identity) {
                self.recycle()?;
                if self.cutoff().is_some() {
                    return Err(Error::Stale);
                }
                continue;
            }
            if policy_drain || !self.admit_content(meta.identity) {
                let (identity, ordinal) = spans[..count].iter().flatten().last().map_or(
                    (self.last_content, self.last_ordinal),
                    |(_, n, m, o): &(usize, usize, pcm::BlockMeta, usize)| {
                        (
                            Some(m.identity),
                            m.output_span.start + *o as u64 + *n as u64,
                        )
                    },
                );
                match self.choose_policy_drain(identity, ordinal) {
                    Err(Error::Busy) => drain_raced = true,
                    Err(e) => return Err(e),
                    Ok(()) => policy_drain = true,
                }
                break;
            }
            let slot = self.current.as_ref().ok_or(Error::Invariant)?;
            let n = (meta.frames - self.offset).min(frames - filled);
            #[cfg(test)]
            if let Data::F32(samples) = &slot.data {
                device.test_pre_eq(
                    meta,
                    self.offset,
                    n,
                    pcm::PreparedView::F32(pcm::PcmView::new(
                        pcm::Samples::Interleaved(&samples[..meta.frames * meta.layout.channels()]),
                        meta.frames,
                        meta.layout,
                    )?),
                );
            }
            #[cfg(test)]
            if let Data::F64(samples) = &slot.data {
                device.test_pre_eq(
                    meta,
                    self.offset,
                    n,
                    pcm::PreparedView::F64(pcm::PcmView::new(
                        pcm::Samples::Interleaved(&samples[..meta.frames * meta.layout.channels()]),
                        meta.frames,
                        meta.layout,
                    )?),
                );
            }
            let next_assembled = self
                .control
                .assembled_content
                .load(Ordering::Acquire)
                .checked_add(n as u64)
                .ok_or(Error::Capacity)?;
            let stats = if let Some(dsp) = &mut self.dsp
                && dsp.engaged()
            {
                dsp.pack(
                    slot,
                    self.offset,
                    n,
                    gain,
                    self.tuple.encoding(),
                    &mut self.staging[filled * align..(filled + n) * align],
                    self.fence,
                    self.timeline
                        .submitted()
                        .checked_add(filled as u64)
                        .ok_or(Error::Clock)?,
                )?
            } else {
                slot.pack(
                    self.offset,
                    n,
                    gain,
                    self.tuple.encoding(),
                    &mut self.staging[filled * align..(filled + n) * align],
                )?
            };
            self.control
                .assembled_content
                .store(next_assembled, Ordering::Release);
            packed = packed.saturating_add(stats.samples);
            clipped = clipped.saturating_add(stats.clipped);
            spans[count] = Some((filled, n, meta, self.offset));
            count += 1;
            filled += n;
            #[cfg(test)]
            if let Some(gate) = &self.dsp_slice_gate {
                gate.pass();
            }
            #[cfg(test)]
            if count == 2
                && let Some(gate) = &self.dsp_second_slice_gate
            {
                gate.pass();
            }
            self.offset += n;
            if self.offset == meta.frames {
                self.recycle()?;
            }
        }
        if filled < frames && self.cutoff().is_some() && !policy_drain && !drain_raced {
            let (identity, ordinal) = spans[..count].iter().flatten().last().map_or(
                (self.last_content, self.last_ordinal),
                |(_, n, m, o)| {
                    (
                        Some(m.identity),
                        m.output_span.start + *o as u64 + *n as u64,
                    )
                },
            );
            if self.policy_drain_covered(identity, ordinal) {
                match self.choose_policy_drain(identity, ordinal) {
                    Err(Error::Busy) => drain_raced = true,
                    Err(e) => return Err(e),
                    Ok(()) => policy_drain = true,
                }
            }
        }
        let transaction = WriteTransaction {
            frames,
            filled,
            spans,
            count,
            packed,
            clipped,
        };
        if drain_raced && self.mode == Mode::Exclusive {
            self.pending_drain = Some(transaction);
            return Ok(0);
        }
        self.submit_transaction(device, transaction, policy_drain || drain_raced)
    }
    fn submit_transaction(
        &mut self,
        device: &mut impl Device,
        transaction: WriteTransaction,
        short_drain: bool,
    ) -> Result<usize> {
        let WriteTransaction {
            frames,
            filled,
            spans,
            count,
            packed,
            clipped,
        } = transaction;
        let align = self.tuple.block_align() as usize;
        let submitted = if short_drain && self.mode == Mode::Shared {
            filled
        } else {
            frames
        };
        if submitted == 0 {
            return Ok(0);
        }
        // Reserve ledger before committing native output. Starvation padding is
        // physical time only and permanently disqualifies continuity at that join.
        self.timeline
            .admit(count + usize::from(filled < submitted))?;
        if self.control.requested() != self.fence.epoch {
            return Err(Error::Canceled);
        }
        if let Some(dsp) = &self.dsp {
            dsp.before_source_write()?;
        }
        device.write(submitted, &self.staging[..submitted * align])?;
        if let Some(dsp) = &mut self.dsp {
            dsp.commit(filled);
        }
        self.submissions.content = self.submissions.content.saturating_add(filled as u64);
        let silence = (submitted - filled) as u64;
        self.submissions.silence = self.submissions.silence.saturating_add(silence);
        self.packed_samples = self.packed_samples.saturating_add(packed);
        self.clipped_samples = self.clipped_samples.saturating_add(clipped);
        for (start, n, meta, offset) in spans.into_iter().flatten() {
            if let Some(from) = self.last_content
                && from != meta.identity
            {
                self.boundary = Some(Boundary {
                    from,
                    to: meta.identity,
                    interruption: self.gap.then_some(Error::HandoffNotReady),
                });
            }
            self.last_content = Some(meta.identity);
            self.last_ordinal = meta.output_span.start + offset as u64 + n as u64;
            self.gap = false;
            self.timeline
                .append(start as u64, n as u64, Some((meta, offset as u64)))?;
        }
        if filled < submitted {
            self.timeline
                .append(filled as u64, (submitted - filled) as u64, None)?;
        }
        self.timeline.commit(submitted as u64)?;
        // The native write can admit a worker End (including an already
        // submitted full final slot). Refresh AFTER success and account content
        // before classifying padding. Extent alone never advances consumption.
        let ends = self.collect_ends();
        if filled < submitted {
            self.control.padding.fetch_add(1, Ordering::Release);
            if ends.is_ok() && self.terminal_submitted() {
                self.submissions.padding = self.submissions.padding.saturating_add(silence);
            } else {
                self.submissions.starvation = self.submissions.starvation.saturating_add(silence);
                self.underruns += 1;
                self.control
                    .underruns
                    .store(self.underruns, Ordering::Release);
            }
            self.gap = true;
        }
        ends?;
        Ok(filled)
    }
    /// Shared may have no positive prefix left from which to create a native
    /// transaction. A verified End already consumed still needs its original
    /// versioned policy-drain cut. Duration/submission alone cannot perform it.
    fn resolve_consumed_idle_drain(&mut self) -> Result<bool> {
        if self.incremental.is_none()
            || self.assembly_active()
            || self.current.is_some()
            || self.deferred.len != 0
            || self.discard_hold.is_some()
            || !self.ready.is_empty()
            || self.control.queued_content_frames() != 0
        {
            return Ok(false);
        }
        let cursor = self.timeline.cursor();
        if !cursor.ended
            || cursor.identity != self.last_content
            || self.last_content.is_none()
            || cursor.output_frame != self.last_ordinal
        {
            return Ok(false);
        }
        if !self.policy_drain_covered(self.last_content, self.last_ordinal) {
            // Direct continuous Shared playback has no versioned policy drain.
            // Actual A consumption, verified End and empty software/native
            // content establish missed successor coverage; a future B cannot
            // repair that cut. This is neither a query timeout nor a stop ACK.
            if self.mode == Mode::Shared && self.cutoff().is_none()
                && !self.physical_terminal_consumed()
            {
                return Err(Error::HandoffNotReady);
            }
            return Ok(false);
        }
        match self.choose_policy_drain(self.last_content, self.last_ordinal) {
            Ok(()) => Ok(true),
            Err(Error::Busy) => Ok(false), // The original policy publisher still owns the cut.
            Err(error) => Err(error),
        }
    }
    /// Poll consumption without writing or inventing padding after final content.
    pub fn poll(&mut self, device: &mut impl Device) -> Result<Cursor> {
        if let Some(e) = self.terminal {
            return Err(e);
        }
        if let Err(e) = self
            .poll_control_turn()
            .and_then(|()| self.observe(device, false))
        {
            self.terminal = Some(e);
            if let Some(dsp) = &mut self.dsp {
                dsp.abort(e);
            }
            return Err(e);
        }
        self.collect_authorizations();
        self.progress_discard()?;
        if self
            .resolve_consumed_idle_drain()
            .map_err(|error| self.assembly_failure(error))?
        {
            // Acquire a fresh actual clock after the policy cut. This refreshes
            // terminal extent/control facts without another write or event wait.
            self.observe(device, false)
                .map_err(|error| self.assembly_failure(error))?;
        }
        self.close_terminal_policy();
        Ok(self.timeline.cursor())
    }
    pub fn terminal_consumed(&self) -> bool {
        self.physical_terminal_consumed()
            && self.cutoff().is_none_or(|c| c.terminal_policy.is_some())
    }
    fn physical_terminal_consumed(&self) -> bool {
        self.terminal_end
            .is_some_and(|id| self.timeline.cursor().identity == Some(id))
            && self.timeline.cursor().ended
    }
    /// Only after a successful final halt observation for a settings restart.
    /// A verified nonterminal End can exhaust the old output during halt,
    /// before the normal render loop establishes its physical drain.
    pub(super) fn settle_terminal_at_halt(&mut self) -> bool {
        let cursor = self.timeline.cursor();
        if cursor.ended
            && cursor.identity == self.last_content
            && cursor.output_frame == self.last_ordinal
            && self.policy_drain_covered(cursor.identity, cursor.output_frame)
        {
            self.terminal_end = cursor.identity;
        }
        self.close_terminal_policy();
        if self.terminal_policy().is_some() && self.terminal_consumed() {
            return true;
        }
        // A committed Next can have submitted content while the final clock
        // still ends exactly on its predecessor. Keep that decision's policy.
        if let Some(cutoff) = self.cutoff()
            && cutoff.session.gate.snapshot().committed()
            && let Some((predecessor, policy)) = cutoff.committed_predecessor
            && cursor.ended && cursor.identity == Some(predecessor)
        {
            cutoff.session.publish_settings_halt_policy(policy);
            return true;
        }
        false
    }
    pub fn quiesce(&mut self, device: &mut impl Device) -> Result<Cursor> {
        if self.control.requested() == self.fence.epoch {
            return Err(Error::Busy);
        }
        if let Some(incremental) = self.incremental.as_mut() {
            if let Some(transaction) = incremental.transaction.as_mut() {
                transaction.assembly.abort_unsubmitted();
            }
            self.timeline.cancel_submission();
            if let Some(dsp) = self.dsp.as_mut() {
                dsp.abort(Error::Canceled);
            }
        }
        // Snapshot after Stop so the last actually consumed cursor wins. If any
        // cleanup/clock operation fails there is no success ACK or pool reuse.
        device.halt()?;
        self.observe(device, true)?;
        self.recycle()?;
        if let Some(slot) = self.discard_hold.take() {
            self.current = Some(slot);
            self.recycle()?;
        }
        for _ in 0..8 {
            self.current = self.take_ready_slot();
            if self.current.is_none() {
                break;
            }
            self.recycle()?;
        }
        while self.ends.pop().is_ok() {}
        self.end = [None; 2];
        self.control.assembly_missing.store(0, Ordering::Release);
        if let Some(progress) = self.service_progress.as_ref() {
            progress.unsubscribe();
        }
        self.control
            .acknowledged
            .store(self.control.requested(), Ordering::Release);
        Ok(self.timeline.cursor())
    }
}

impl Renderer {
    /// Setup-only adoption of the real bounded transport geometry. The original
    /// eight slots/staging are reused; no second native transaction is allocated.
    pub(crate) fn enable_incremental(
        &mut self,
        plan: crate::playback::session::transport_plan::TransportPlan,
    ) -> Result<()> {
        if self.incremental.is_some()
            || self.timeline.submitted() != 0
            || self.current.is_some()
            || self.pending_drain.is_some()
        {
            return Err(Error::Busy);
        }
        let g = plan.geometry();
        if g.rate() != self.tuple.rate()
            || g.channels() != self.tuple.layout().channels()
            || g.native_width() != self.tuple.encoding().bytes()
            || g.buffer_frames() != self.limits.buffer_frames
            || plan.slot_frames() != self.limits.slot_frames
            || self.staging.len() < plan.charges().native_staging_bytes
        {
            return Err(Error::Capacity);
        }
        self.incremental = Some(Incremental {
            plan,
            next_sequence: 1,
            transaction: None,
        });
        Ok(())
    }
    pub(crate) fn incremental_enabled(&self) -> bool {
        self.incremental.is_some()
    }
    /// Opt-in, preallocated cfg(test) log only. No callback, stdout, lock,
    /// payload clone or heap request. Stops at the first native acceptance.
    #[cfg(test)]
    pub(crate) fn test_startup_trace(&self, point: u64, available: usize) {
        if self.timeline.submitted() != 0 || self.control.diagnostic.get().is_none() {
            return;
        }
        let txn = self
            .incremental
            .as_ref()
            .and_then(|i| i.transaction.as_ref());
        self.control.test_record_diagnostic([
            0,
            90,
            point,
            self.fence.epoch,
            available as u64,
            self.control.queued_content_frames(),
            txn.map_or(0, |t| t.assembly.filled() as u64),
            txn.map_or(0, |t| t.assembly.key().physical().frames),
            self.assembly_ready() as u64,
            self.current
                .as_ref()
                .and_then(|s| s.meta)
                .map_or(0, |m| m.frames as u64),
            self.offset as u64,
            self.control.cutover_waiting.load(Ordering::Acquire),
        ]);
        if let Some(dsp) = self.dsp.as_ref() {
            let d = dsp.startup_diagnostic();
            let worker = self.current.as_ref().and_then(Slot::worker_incarnation);
            let mut flags = d.poisoned as u64
                | ((d.initial_waiting as u64) << 1)
                | ((d.waiting as u64) << 2)
                | ((d.queued as u64) << 3)
                | ((d.source_wait as u64) << 4)
                | ((d.cutover_armed as u64) << 5)
                | ((worker.is_some() as u64) << 6);
            if let (Some(worker), Some((identity, _, representation, binding))) = (worker, d.active)
            {
                flags |= ((identity == worker.identity()) as u64) << 7;
                flags |= ((representation == worker.representation()) as u64) << 8;
                flags |= ((binding == worker.source_binding()) as u64) << 9;
            }
            let txn_flags = d
                .transaction
                .map_or(0, |(_, adoption, selected, ready, _)| {
                    1 | ((adoption as u64) << 1) | ((selected as u64) << 2) | ((ready as u64) << 3)
                });
            self.control.test_record_diagnostic([
                0,
                91,
                point,
                flags,
                d.latest_revision,
                d.active
                    .map_or(0, |(_, intent, _, _)| intent.stamp().revision.get()),
                d.desired.map_or(0, |intent| intent.stamp().revision.get()),
                txn_flags,
                d.transaction.map_or(0, |(_, _, _, _, next)| next),
                d.accepted_frames,
                d.staged_frames as u64,
                d.master_offset as u64,
            ]);
            self.control.test_record_diagnostic([
                0,
                93,
                point,
                d.transaction
                    .map_or(0, |(extent, _, _, _, _)| extent.id().sequence().get()),
                d.transaction
                    .map_or(0, |(extent, _, _, _, _)| extent.physical().start),
                d.transaction
                    .map_or(0, |(extent, _, _, _, _)| extent.physical().frames),
                d.processing_regions as u64,
                d.cutover_barrier as u64,
                worker.map_or(0, |worker| worker.identity().source_generation),
                d.active
                    .map_or(0, |(identity, _, _, _)| identity.source_generation),
                self.current
                    .as_ref()
                    .and_then(|s| s.meta)
                    .map_or(0, |m| m.output_span.start),
                self.timeline.submitted(),
            ]);
        }
    }
    pub(crate) fn assembly_ready(&self) -> bool {
        self.incremental
            .as_ref()
            .and_then(|i| i.transaction.as_ref())
            .is_some_and(|t| t.assembly.stage() == crate::playback::session::assembly::Stage::Ready)
    }
    pub(crate) fn assembly_content_frames(&self) -> usize {
        self.incremental
            .as_ref()
            .and_then(|i| i.transaction.as_ref())
            .map_or(0, |t| t.assembly.content_frames())
    }
    pub(crate) fn assembly_active(&self) -> bool {
        self.incremental
            .as_ref()
            .is_some_and(|i| i.transaction.is_some())
    }
    pub(crate) fn quantum(&self) -> usize {
        self.incremental
            .as_ref()
            .map_or(self.limits.slot_frames, |i| i.plan.slot_frames())
    }
    pub(crate) fn continuing_start_covered(&self) -> bool {
        (self.mode == Mode::Shared && self.timeline.submitted() > 0)
            || (self.assembly_ready()
                && self
                    .cutoff()
                    .is_some_and(|cutoff| cutoff.session.gate.snapshot().policy_draining()))
            || self.terminal_submitted()
            || (self.assembly_ready()
                && self.exact_terminal_tail(self.assembly_tail().0, self.assembly_tail().1))
            || (self.assembly_ready()
                && self.assembly_content_frames() == self.limits.buffer_frames
                && self.control.queued_content_frames() >= self.quantum() as u64)
    }
    pub(crate) fn resolve_startup_boundary(&mut self) -> Result<bool> {
        if !self.assembly_ready() || self.control.queued_content_frames() >= self.quantum() as u64 {
            return Ok(false);
        }
        let tail = self.assembly_tail();
        if self.policy_drain_covered(tail.0, tail.1) {
            match self.choose_policy_drain(tail.0, tail.1) {
                Ok(()) => Ok(true),
                Err(Error::Busy) => Ok(false),
                Err(e) => Err(e),
            }
        } else {
            Ok(false)
        }
    }
    pub(crate) fn exhausted_startup_window(&self) -> bool {
        self.end.iter().flatten().count() == 2
            && !self.end.iter().flatten().any(|end| end.terminal)
            && self.current.is_none()
            && self.control.queued_content_frames() == 0
    }
    fn assembly_failure(&mut self, error: Error) -> Error {
        self.terminal = Some(error);
        if let Some(t) = self
            .incremental
            .as_mut()
            .and_then(|i| i.transaction.as_mut())
        {
            t.assembly.abort_unsubmitted();
        }
        self.timeline.cancel_submission();
        if let Some(dsp) = self.dsp.as_mut() {
            dsp.abort(error);
        }
        self.control.assembly_missing.store(0, Ordering::Release);
        error
    }
    /// Reserve one complete native-write extent, all timeline cells and the R
    /// event/return ledger before any input offset or numerical state advances.
    pub(crate) fn begin_assembly(
        &mut self,
        available: usize,
        gain: pcm::Gain<f64>,
    ) -> Result<bool> {
        use crate::eq_contract::{NativeTransactionExtent, NativeTransactionId};
        use crate::playback::session::{assembly::Assembly, transport_plan::CANONICAL_REGIONS};
        if let Some(error) = self.terminal {
            return Err(error);
        }
        if self.control.requested() != self.fence.epoch {
            return Err(Error::Canceled);
        }
        self.poll_control_turn()?;
        let i = self.incremental.as_ref().ok_or(Error::Invariant)?;
        if i.transaction.is_some() {
            return Ok(true);
        }
        if self.control.cutover_waiting.load(Ordering::Acquire) != 0 {
            #[cfg(test)]
            self.test_startup_trace(16, available);
            return Ok(false);
        }
        let frames = if self.mode == Mode::Exclusive {
            self.limits.buffer_frames
        } else {
            // An actual positive queue prefix bounds Shared transactions; native
            // padding/decoded-ahead frames are not content readiness.
            available
                .min(i.plan.slot_frames())
                .min(usize::try_from(self.control.queued_content_frames()).unwrap_or(usize::MAX))
        };
        if frames == 0 {
            #[cfg(test)]
            self.test_startup_trace(15, available);
            return Ok(false);
        }
        let id = NativeTransactionId::new(
            std::num::NonZeroU64::new(self.fence.epoch).ok_or(Error::Stale)?,
            std::num::NonZeroU64::new(self.fence.device).ok_or(Error::Stale)?,
            std::num::NonZeroU64::new(i.next_sequence).ok_or(Error::Capacity)?,
        );
        let extent = NativeTransactionExtent::new(
            id,
            pcm::FrameSpan {
                start: self.timeline.submitted(),
                frames: frames as u64,
            },
        )
        .map_err(|_| Error::Capacity)?;
        let next = i.next_sequence.checked_add(1).ok_or(Error::Capacity)?;
        let max_samples = (frames as u64)
            .checked_mul(self.tuple.layout().channels() as u64)
            .ok_or(Error::Capacity)?;
        self.submissions
            .content
            .checked_add(frames as u64)
            .ok_or(Error::Capacity)?;
        self.submissions
            .silence
            .checked_add(frames as u64)
            .ok_or(Error::Capacity)?;
        self.submissions
            .padding
            .checked_add(frames as u64)
            .ok_or(Error::Capacity)?;
        self.packed_samples
            .checked_add(max_samples)
            .ok_or(Error::Capacity)?;
        self.clipped_samples
            .checked_add(max_samples)
            .ok_or(Error::Capacity)?;
        let assembly = Assembly::reserve(
            extent,
            extent.physical().start,
            frames,
            i.plan,
            self.tuple.layout(),
            self.tuple.encoding(),
        )
        .map_err(assembly_error)?;
        self.timeline.reserve_submission(
            id.sequence().get(),
            extent.physical(),
            CANONICAL_REGIONS,
        )?;
        self.control
            .assembly_missing
            .store(frames as u64, Ordering::Release);
        if let Some(dsp) = self.dsp.as_mut()
            && let Err(error) = dsp.begin_transaction(extent)
        {
            #[cfg(test)]
            self.test_startup_trace(
                if error == Error::Busy {
                    13
                } else if error == Error::Capacity {
                    14
                } else {
                    17
                },
                available,
            );
            self.control.assembly_missing.store(0, Ordering::Release);
            self.timeline.cancel_submission();
            if matches!(error, Error::Busy | Error::Capacity) {
                return Ok(false);
            }
            return Err(self.assembly_failure(error));
        }
        let i = self.incremental.as_mut().unwrap();
        i.next_sequence = next;
        i.transaction = Some(PlannedTransaction {
            assembly,
            gain,
            packed: 0,
            clipped: 0,
        });
        Ok(true)
    }
    fn assembly_tail(&self) -> (Option<pcm::Identity>, u64) {
        self.incremental
            .as_ref()
            .and_then(|i| i.transaction.as_ref())
            .and_then(|t| t.assembly.regions().filter_map(|r| r.metadata()).last())
            .map_or((self.last_content, self.last_ordinal), |m| {
                (Some(m.identity), m.output_span.start + m.output_span.frames)
            })
    }
    fn exact_terminal_tail(&self, identity: Option<pcm::Identity>, ordinal: u64) -> bool {
        self.end.iter().flatten().any(|end| {
            end.terminal
                && self.cutoff().is_none_or(|c| c.content == end.identity)
                && ((identity == Some(end.identity) && ordinal == end.output_end)
                    || (identity.is_none() && end.output_end == 0))
        }) || (self.terminal_end == identity && identity.is_some() && self.last_ordinal == ordinal)
    }
    /// Perform at most ceil(q/a) arithmetic slices. The sink reserves the exact
    /// recurrence region BEFORE R invokes the numerical executor. No device
    /// buffer or blocking wait is held while the retained transaction is partial.
    pub(crate) fn assemble_turn(&mut self, running_available: Option<usize>) -> Result<AssemblyTurn> {
        let native_buffer_empty = running_available == Some(self.limits.buffer_frames);
        let result = self.assemble_turn_inner(native_buffer_empty);
        result.map_err(|error| self.assembly_failure(error))
    }
    fn assemble_turn_inner(&mut self, native_buffer_empty: bool) -> Result<AssemblyTurn> {
        use crate::playback::session::assembly::{SilenceKind, Stage};
        if let Some(error) = self.terminal {
            return Err(error);
        }
        self.poll_control_turn()?;
        self.collect_ends()?;
        self.collect_authorizations();
        self.progress_discard()?;
        let plan = self.incremental.as_ref().ok_or(Error::Invariant)?.plan;
        if self.assembly_ready() {
            return Ok(AssemblyTurn::Ready);
        }
        if !self.assembly_active() {
            return Err(Error::Invariant);
        }
        for _ in 0..plan.slices_per_turn() {
            if self.control.requested() != self.fence.epoch {
                return Err(Error::Canceled);
            }
            if self.current.is_none() {
                self.current = self.take_ready_slot();
            }
            let tail = self.assembly_tail();
            let mut silence = None;
            if let Some(meta) = self.current.as_ref().and_then(|s| s.meta) {
                if !self.fence.accepts(meta.identity) {
                    return Err(Error::Stale);
                }
                let policy_can_commit = self.cutoff().is_none_or(|cutoff| {
                    cutoff.content == meta.identity
                        || cutoff.authorization.is_some_and(|a| {
                            a.successor == meta.identity
                                && a.predecessor == cutoff.content
                                && cutoff.session.gate.snapshot().state()
                                    == boundary::State::Eligible
                        })
                });
                let ready = if policy_can_commit {
                    #[cfg(test)]
                    self.test_startup_trace(20, 0);
                    let ready = if let Some(dsp) = self.dsp.as_mut() {
                        dsp.content_ready(
                            self.current.as_ref().ok_or(Error::Invariant)?,
                            self.fence,
                        )?
                    } else {
                        true
                    };
                    #[cfg(test)]
                    self.test_startup_trace(if ready { 21 } else { 22 }, 0);
                    // A queued successor can still lack its authenticated DSP
                    // state. Once native coverage runs out, submit a retained,
                    // verified predecessor tail through the existing policy drain.
                    if !ready
                        && (!native_buffer_empty || tail == (self.last_content, self.last_ordinal))
                    {
                        return Ok(AssemblyTurn::AwaitControl);
                    }
                    ready
                } else {
                    true
                };
                if !ready || !self.admit_content(meta.identity) {
                    if self.policy_drain_covered(tail.0, tail.1) {
                        match self.choose_policy_drain(tail.0, tail.1) {
                            Ok(()) => silence = Some(SilenceKind::PolicyBoundary),
                            Err(Error::Busy) => return Ok(AssemblyTurn::AwaitControl),
                            Err(e) => return Err(e),
                        }
                    } else {
                        return Ok(AssemblyTurn::AwaitControl);
                    }
                }
            } else if self.exact_terminal_tail(tail.0, tail.1) {
                silence = Some(SilenceKind::VerifiedTerminal);
            } else if self.policy_drain_covered(tail.0, tail.1) {
                match self.choose_policy_drain(tail.0, tail.1) {
                    Ok(()) => silence = Some(SilenceKind::PolicyBoundary),
                    Err(Error::Busy) => return Ok(AssemblyTurn::AwaitControl),
                    Err(e) => return Err(e),
                }
            } else {
                return Ok(AssemblyTurn::AwaitInput);
            }
            let transaction = self
                .incremental
                .as_mut()
                .unwrap()
                .transaction
                .as_mut()
                .ok_or(Error::Invariant)?;
            let extent = transaction.assembly.key();
            let remaining = transaction.assembly.remaining();
            if let Some(kind) = silence {
                let reservation = transaction
                    .assembly
                    .reserve_silence_slice(extent, kind, remaining.min(plan.arithmetic_frames()))
                    .map_err(assembly_error)?;
                self.staging[reservation.bytes()].fill(0);
                reservation.commit();
            } else {
                let slot = self.current.as_ref().ok_or(Error::Invariant)?;
                let meta = slot.meta.ok_or(Error::Invariant)?;
                if self.offset >= meta.frames {
                    return Err(Error::Invariant);
                }
                let frames = (meta.frames - self.offset)
                    .min(remaining)
                    .min(plan.arithmetic_frames());
                let next_offset = self.offset.checked_add(frames).ok_or(Error::Capacity)?;
                let next_assembled = self
                    .control
                    .assembled_content
                    .load(Ordering::Acquire)
                    .checked_add(frames as u64)
                    .ok_or(Error::Capacity)?;
                // Check all cumulative statistics before executing any numerical slice.
                let max_samples = frames
                    .checked_mul(meta.layout.channels())
                    .ok_or(Error::Capacity)? as u64;
                transaction
                    .packed
                    .checked_add(max_samples)
                    .ok_or(Error::Capacity)?;
                transaction
                    .clipped
                    .checked_add(max_samples)
                    .ok_or(Error::Capacity)?;
                let physical = extent
                    .physical()
                    .start
                    .checked_add(transaction.assembly.filled() as u64)
                    .ok_or(Error::Clock)?;
                #[cfg(test)]
                if let Some(hook) = self.before_pack_control.as_ref() {
                    hook(meta.identity);
                }
                let stats = if let Some(dsp) = self.dsp.as_mut().filter(|d| d.engaged()) {
                    let staging = &mut self.staging;
                    #[cfg(test)]
                    let control = &self.control;
                    let assembly = &mut transaction.assembly;
                    let requested_offset = self.offset;
                    let mut processed = 0usize;
                    let before_filled = assembly.filled();
                    let mut executor_started = false;
                    let mut sink = |slice: dsp::NativeSliceReservation,
                                    execute: &mut dsp::NativeSliceExecutor<'_>|
                     -> Result<pcm::PackStats> {
                        if slice.slot_offset
                            != requested_offset
                                .checked_add(processed)
                                .ok_or(Error::Capacity)?
                            || slice.frames == 0
                            || slice.frames
                                > frames.checked_sub(processed).ok_or(Error::Invariant)?
                            || slice.content.content_output()
                                != (pcm::FrameSpan {
                                    start: meta
                                        .output_span
                                        .start
                                        .checked_add(
                                            u64::try_from(slice.slot_offset)
                                                .map_err(|_| Error::Capacity)?,
                                        )
                                        .ok_or(Error::Clock)?,
                                    frames: slice.frames as u64,
                                })
                            || slice.content.transaction() != extent.id()
                            || slice.supplied != slot.rep
                            || slice.content.identity() != meta.identity
                            || slice.content.physical().start
                                != extent.physical().start + assembly.filled() as u64
                        {
                            return Err(Error::Stale);
                        }
                        let reservation = assembly
                            .reserve_content(
                                extent,
                                meta,
                                slice.slot_offset,
                                slice.frames,
                                slice.supplied,
                                CanonicalStamp(CanonicalStampKind::Processing(slice.stamp)),
                            )
                            .map_err(assembly_error)?;
                        executor_started = true;
                        #[cfg(test)]
                        if extent.physical().start == 0 {
                            control.test_record_diagnostic([
                                0,
                                92,
                                1,
                                extent.id().sequence().get(),
                                slice.slot_offset as u64,
                                slice.frames as u64,
                                processed as u64,
                                before_filled as u64,
                                0,
                                0,
                                0,
                                0,
                            ]);
                        }
                        let stats = execute(&mut staging[reservation.bytes()])?;
                        #[cfg(test)]
                        if extent.physical().start == 0 {
                            control.test_record_diagnostic([
                                0,
                                92,
                                2,
                                extent.id().sequence().get(),
                                slice.slot_offset as u64,
                                slice.frames as u64,
                                processed as u64,
                                before_filled as u64,
                                stats.samples,
                                stats.clipped,
                                0,
                                0,
                            ]);
                        }
                        reservation.commit();
                        processed += slice.frames;
                        Ok(stats)
                    };
                    #[cfg(test)]
                    control.test_record_diagnostic([
                        0,
                        94,
                        1,
                        extent.id().sequence().get(),
                        self.offset as u64,
                        frames as u64,
                        physical,
                        meta.output_span.start,
                        meta.frames as u64,
                        0,
                        0,
                        0,
                    ]);
                    let packed = dsp.pack_with_reservation(
                        slot,
                        self.offset,
                        frames,
                        transaction.gain,
                        self.tuple.encoding(),
                        self.fence,
                        physical,
                        &mut sink,
                    );
                    drop(sink);
                    #[cfg(test)]
                    control.test_record_diagnostic([
                        0,
                        94,
                        2,
                        extent.id().sequence().get(),
                        self.offset as u64,
                        frames as u64,
                        physical,
                        processed as u64,
                        before_filled as u64,
                        assembly.filled() as u64,
                        executor_started as u64,
                        packed.is_ok() as u64,
                    ]);
                    let stats = match packed {
                        Ok(stats) => stats,
                        Err(Error::HandoffNotReady)
                            if dsp.pack_waiting_for_source()
                                && !executor_started
                                && processed == 0
                                && assembly.filled() == before_filled =>
                        {
                            return Ok(AssemblyTurn::AwaitControl);
                        }
                        Err(error) => return Err(error),
                    };
                    if processed != frames {
                        return Err(Error::Invariant);
                    }
                    stats
                } else {
                    let stamp = CanonicalStamp(CanonicalStampKind::Dry {
                        incarnation: slot.incarnation,
                        representation: slot.rep,
                        policy: slot.policy,
                        bypass: slot.bypass,
                        gain: transaction.gain.scalar().to_bits(),
                        muted: transaction.gain.muted(),
                    });
                    let reservation = transaction
                        .assembly
                        .reserve_content(extent, meta, self.offset, frames, slot.rep, stamp)
                        .map_err(assembly_error)?;
                    let stats = slot.pack(
                        self.offset,
                        frames,
                        transaction.gain,
                        self.tuple.encoding(),
                        &mut self.staging[reservation.bytes()],
                    )?;
                    reservation.commit();
                    stats
                };
                transaction.packed += stats.samples;
                transaction.clipped += stats.clipped;
                self.control
                    .assembled_content
                    .store(next_assembled, Ordering::Release);
                self.offset = next_offset;
                if self.offset == meta.frames {
                    self.recycle()?;
                }
            }
            let missing = self
                .incremental
                .as_ref()
                .unwrap()
                .transaction
                .as_ref()
                .unwrap()
                .assembly
                .remaining() as u64;
            self.control
                .assembly_missing
                .store(missing, Ordering::Release);
            if missing == 0
                && let Some(signal) = self.decoder_signal.as_ref()
            {
                signal.wake()?;
            }
            if self
                .incremental
                .as_ref()
                .unwrap()
                .transaction
                .as_ref()
                .unwrap()
                .assembly
                .stage()
                == Stage::Ready
            {
                return Ok(AssemblyTurn::Ready);
            }
        }
        Ok(AssemblyTurn::Advanced)
    }
    /// One confirmed native write consumes a prechecked ledger token and R
    /// reservation exactly once. A later clock error cannot erase acceptance.
    pub(crate) fn submit_assembly(
        &mut self,
        device: &mut impl Device,
        available: usize,
    ) -> Result<usize> {
        let result = self.submit_assembly_inner(device, available);
        result.map_err(|error| self.assembly_failure(error))
    }
    fn submit_assembly_inner(
        &mut self,
        device: &mut impl Device,
        available: usize,
    ) -> Result<usize> {
        use timeline::SubmissionRegion;
        self.poll_control_turn()?;
        if !self.assembly_ready() {
            return Ok(0);
        }
        let transaction = self
            .incremental
            .as_mut()
            .unwrap()
            .transaction
            .as_mut()
            .unwrap();
        let extent = transaction.assembly.key();
        let frames = extent.physical().frames as usize;
        if available < frames {
            return Ok(0);
        }
        if self.mode == Mode::Exclusive && frames != self.limits.buffer_frames {
            return Err(Error::Capacity);
        }
        if self.control.requested() != self.fence.epoch {
            return Err(Error::Canceled);
        }
        let content = transaction.assembly.content_frames() as u64;
        let silence = frames as u64 - content;
        let next_content = self
            .submissions
            .content
            .checked_add(content)
            .ok_or(Error::Capacity)?;
        let next_silence = self
            .submissions
            .silence
            .checked_add(silence)
            .ok_or(Error::Capacity)?;
        let next_padding = self
            .submissions
            .padding
            .checked_add(silence)
            .ok_or(Error::Capacity)?;
        let next_packed = self
            .packed_samples
            .checked_add(transaction.packed)
            .ok_or(Error::Capacity)?;
        let next_clipped = self
            .clipped_samples
            .checked_add(transaction.clipped)
            .ok_or(Error::Capacity)?;
        let ledger = self.timeline.prepare_write(
            extent.id().sequence().get(),
            transaction
                .assembly
                .regions()
                .map(|region| SubmissionRegion {
                    physical: region.physical(),
                    content: region.metadata().map(|meta| (meta, 0)),
                    stamp: region.stamp(),
                }),
        )?;
        if let Some(dsp) = self.dsp.as_mut() {
            dsp.before_transaction_write(extent)?;
        }
        let flight = transaction
            .assembly
            .begin_native_write(extent)
            .map_err(|_| Error::Invariant)?;
        device.write(
            frames,
            &self.staging[..frames * self.tuple.block_align() as usize],
        )?;
        // From here local commit is infallible and precedes all later external calls.
        self.timeline.commit_prepared(ledger);
        if let Some(dsp) = self.dsp.as_mut() {
            dsp.commit_transaction(extent);
        }
        for meta in flight.regions().filter_map(|region| region.metadata()) {
            if let Some(from) = self.last_content
                && from != meta.identity
            {
                self.boundary = Some(Boundary {
                    from,
                    to: meta.identity,
                    interruption: self.gap.then_some(Error::HandoffNotReady),
                });
            }
            self.last_content = Some(meta.identity);
            self.last_ordinal = meta.output_span.start + meta.output_span.frames;
            self.gap = false;
        }
        flight.accept();
        self.submissions.content = next_content;
        self.submissions.silence = next_silence;
        self.submissions.padding = next_padding;
        self.packed_samples = next_packed;
        self.clipped_samples = next_clipped;
        if silence > 0 {
            self.control.padding.fetch_add(1, Ordering::Release);
            self.gap = true;
        }
        self.incremental.as_mut().unwrap().transaction = None;
        // End can arrive during the driver call. Refresh after acceptance only.
        self.collect_ends()?;
        Ok(frames)
    }
}

#[cfg(test)]
#[path = "../../dev/tests/playback_generalization_t_runtime.rs"]
mod incremental_runtime_controls;

#[cfg(test)]
#[path="../../dev/tests/transport_setup_owner.rs"]
mod setup_owner_controls;

#[cfg(feature="native-owner-hooks")]
impl Control {pub(crate) fn source_final_control(epoch:u64)->Arc<Self>{
        Arc::new(Self {
        requested: AtomicU64::new(epoch),
        acknowledged: AtomicU64::new(0),
        canceled: AtomicBool::new(false),
        snapshot: AtomicU64::new(0),
        segment: AtomicU64::new(0),
        position: AtomicU64::new(0),
        underruns: AtomicU64::new(0),
        padding: AtomicU64::new(0),
        published_content: AtomicU64::new(0),
        assembled_content: AtomicU64::new(0),
        withdrawn_content: AtomicU64::new(0),
        assembly_missing: AtomicU64::new(0),
        cutover_waiting: AtomicU64::new(0),
        #[cfg(test)]
        diagnostic: std::sync::OnceLock::new(),
        })
    }}
