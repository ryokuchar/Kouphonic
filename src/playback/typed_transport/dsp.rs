//! Bounded render owner. Numerical evolution and observations remain staged
//! until the original native owner accepts the complete frozen transaction.
use super::*;
use crate::eq_contract as contract;
use processing::eq::{CompiledDsp, DspError, DspState};
use std::sync::atomic::AtomicUsize;
macro_rules! output_apply {
    ($runtime:expr, $output:expr, $count:expr, $channels:expr, $frames:expr, $start:expr, $ty:ty, F32) => {
        output_apply!(@run $runtime, $output, $count, $channels, $frames, $start, apply_output_gain_ramp_f32);
    };
    ($runtime:expr, $output:expr, $count:expr, $channels:expr, $frames:expr, $start:expr, $ty:ty, F64) => {
        output_apply!(@run $runtime, $output, $count, $channels, $frames, $start, apply_output_gain_ramp_f64);
    };
    (@run $runtime:expr, $output:expr, $count:expr, $channels:expr, $frames:expr, $start:expr, $apply:ident) => {
        if let Some(command) = $runtime.command {
            $runtime.note($start, $frames)?;
            let total = command.plan.total_frames().get();
            if $runtime.offset < total {
                processing::eq::$apply(&command.plan, $runtime.offset, $channels,
                    &mut $output[..$count]).map_err(Error::Dsp)?;
                $runtime.offset += $frames as u32;
            } else {
                let actual = command.plan.target_at(total).map_err(Error::Dsp)?;
                let held=processing::eq::prepare_output_gain_ramp(command.plan.precision(),actual,actual,
                    std::num::NonZeroU32::new(processing::eq::MAX_HORIZON as u32).ok_or(Error::Invariant)?).map_err(Error::Dsp)?;
                let held = if $runtime.ordinary {
                    held.ordinary_reanchor_from(actual).map_err(Error::Dsp)?
                        .map(|(plan,_)|plan).ok_or(Error::HandoffNotReady)?
                } else { held };
                processing::eq::$apply(&held, 0, $channels, &mut $output[..$count]).map_err(Error::Dsp)?;
            }
        }
    };
}
#[path = "live_reservation.rs"]
mod live_reservation;
pub(crate) use live_reservation::{LiveCommit, LiveFence, LivePhase, LiveTicket};
#[path = "topology.rs"]
mod topology;
#[path = "transition.rs"]
mod transition;
pub use topology::{TopologyPhase, TopologyProgress};
pub use transition::{
    OrdinaryScalarCostWitness, OrdinaryScalarPlanInputs, SourceBasis, SourceExchangePacket,
    SourceExchangePermit, SourceExchangeReply, SourceExchangeRequest, SourcePairEntry,
    SourceProfileEntry, SourceReplyKind,
};
/// Original setup owner only; shares the existing captured facts, never another
/// raw payload. This context is released before the first real render service.
pub(crate) struct InitialDspSetup {
    pub intent: contract::ProcessingIntent,
    pub facts: Arc<crate::playback::session::source::DspFacts>,
    pub active_channels: u32,
}
#[path = "topology_pack.rs"]
mod topology_pack;

/// One bounded original-consumer subscription. Wake callback must only set
/// the application's existing level-triggered pending flag/wake; never block.
#[derive(Default)]
pub(crate) struct RenderProgress {
    sequence: AtomicU64,
    notification: AtomicU64,
    exhausted: AtomicBool,
    wake: std::sync::OnceLock<Arc<dyn Fn() + Send + Sync>>,
    service: std::sync::OnceLock<Arc<RenderProgress>>,
    cutover: std::sync::OnceLock<Arc<RenderProgress>>,
}
impl RenderProgress {
    pub(crate) fn snapshot(&self) -> u64 {
        self.sequence.load(Ordering::SeqCst)
    }
    pub(crate) fn is_exhausted(&self) -> bool {
        self.exhausted.load(Ordering::SeqCst)
    }
    fn any_exhausted(&self) -> bool {
        self.is_exhausted()
            || self.service.get().is_some_and(|p| p.is_exhausted())
            || self.cutover.get().is_some_and(|p| p.is_exhausted())
    }
    pub(crate) fn install_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) -> Result<()> {
        self.wake.set(wake).map_err(|_| Error::Busy)?;
        self.signal();
        Ok(())
    }
    pub(crate) fn subscribe(&self, observed: u64) -> bool {
        // One atomic generation/subscribed/pending state prevents a delayed
        // producer from publishing a stale pending bit into a new subscription.
        if self
            .notification
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |old| {
                old.checked_add(4).map(|next| (next & !3) | 1)
            })
            .is_err()
        {
            self.exhausted.store(true, Ordering::SeqCst);
        }
        let changed = self.snapshot() != observed || self.exhausted.load(Ordering::SeqCst);
        if changed {
            self.signal();
        }
        changed
    }
    pub(crate) fn acknowledge(&self, observed: u64) -> bool {
        // Clear then recheck in the SAME global order as producer increment,
        // subscription registration and pending publication. Release/Acquire on
        // independent atomics does not establish this store-buffer handshake.
        self.notification.fetch_and(!2, Ordering::SeqCst);
        let changed = self.snapshot() != observed || self.exhausted.load(Ordering::SeqCst);
        if changed {
            self.signal();
        }
        changed
    }
    pub(crate) fn unsubscribe(&self) {
        self.notification.fetch_and(!1, Ordering::SeqCst);
    }
    fn signal(&self) {
        let Some(wake) = self.wake.get() else {
            return;
        };
        let state = self.notification.load(Ordering::SeqCst);
        if state & 3 == 1
            && self
                .notification
                .compare_exchange(state, state | 2, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            wake();
        }
    }
    fn service_advance(&self) {
        if let Some(progress) = self.service.get() {
            progress.advance();
        }
    }
    fn cutover_advance(&self) {
        if let Some(progress) = self.cutover.get() {
            progress.advance();
        }
    }
    fn advance(&self) {
        if self
            .sequence
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_add(1))
            .is_err()
        {
            self.exhausted.store(true, Ordering::SeqCst);
        }
        self.signal();
    }
}

/// Dedicated general payload: dry/scalar owners construct no CompiledDsp,
/// certificate, cache entry or DspState. Full filters allocate state off render.
pub(crate) struct ProcessingPrepared {
    view: Arc<ProcessingPreparationView>,
    payload: ProcessingPayload,
    live: Option<live_reservation::ProcessingLiveRequest>,
    binding: ProcessingBinding,
    source_ramp: ProcessingSourceRamp,
    source_predecessor: Option<std::sync::Weak<ProcessingPreparationView>>,
}
pub(crate) struct ProcessingPreparationView {
    key: contract::ProcessingDescriptorKey,
    mode: contract::ProcessingMode,
    numerical: Option<Arc<CompiledDsp>>,
    scalar: Option<processing::eq::scalar::ScalarPlan>,
    permit: std::sync::OnceLock<Arc<AtomicUsize>>,
    progress: std::sync::OnceLock<Arc<RenderProgress>>,
}
impl ProcessingPreparationView {
    pub(crate) fn key(&self) -> &contract::ProcessingDescriptorKey {
        &self.key
    }
    pub(crate) fn mode(&self) -> contract::ProcessingMode {
        self.mode
    }
    pub(crate) fn numerical(&self) -> Option<&CompiledDsp> {
        self.numerical.as_deref()
    }
    pub(crate) fn scalar(&self) -> Option<processing::eq::scalar::ScalarPlan> {
        self.scalar
    }
}
impl Drop for ProcessingPreparationView {
    fn drop(&mut self) {
        if let Some(permit) = self.permit.get() {
            permit.fetch_sub(1, Ordering::AcqRel);
        }
        if let Some(progress) = self.progress.get() {
            progress.advance();
            progress.service_advance();
        }
    }
}
enum ProcessingSourceTarget {
    Dry,
    Scalar(processing::eq::scalar::ScalarTarget),
    Filtered(processing::eq::GainTarget),
}
enum ProcessingSourceRamp {
    None,
    Scalar {
        plan: processing::eq::scalar::ScalarRampPlan,
        offset: u32,
    },
    Filtered {
        plan: Box<processing::eq::GainRampPlan>,
        offset: u32,
    },
}
impl ProcessingSourceRamp {
    fn remaining(&self) -> usize {
        match self {
            Self::None => usize::MAX,
            Self::Scalar { plan, offset } => {
                if *offset < plan.total_frames().get() {
                    (plan.total_frames().get() - *offset) as usize
                } else {
                    usize::MAX
                }
            }
            Self::Filtered { plan, offset } => {
                if *offset < plan.total_frames().get() {
                    (plan.total_frames().get() - *offset) as usize
                } else {
                    usize::MAX
                }
            }
        }
    }
    fn recurrence(&self, physical: u64) -> Result<Option<(u64, u32)>> {
        match self {
            Self::Scalar { plan, offset } if *offset < plan.total_frames().get() => Ok(Some((
                physical
                    .checked_sub(*offset as u64)
                    .ok_or(Error::Invariant)?,
                plan.total_frames().get(),
            ))),
            Self::Filtered { plan, offset } if *offset < plan.total_frames().get() => Ok(Some((
                physical
                    .checked_sub(*offset as u64)
                    .ok_or(Error::Invariant)?,
                plan.total_frames().get(),
            ))),
            _ => Ok(None),
        }
    }
    fn pending(&self) -> bool {
        self.remaining() != usize::MAX
    }
    fn settle(&mut self) {
        match self {
            Self::None => (),
            Self::Scalar { plan, offset } => *offset = plan.total_frames().get(),
            Self::Filtered { plan, offset } => *offset = plan.total_frames().get(),
        }
    }
}
enum ProcessingPayload {
    Dry,
    Scalar(processing::eq::scalar::ScalarPlan),
    Filtered {
        compiled: Arc<CompiledDsp>,
        state: Box<DspState>,
    },
}
impl ProcessingPrepared {
    fn from_payload(
        key: contract::ProcessingDescriptorKey,
        payload: ProcessingPayload,
    ) -> Result<Box<Self>> {
        let mode = match &payload {
            ProcessingPayload::Dry => {
                if key.intent().bypassed() {
                    contract::ProcessingMode::Bypassed
                } else {
                    contract::ProcessingMode::ScalarOnly
                }
            }
            ProcessingPayload::Scalar(plan) => {
                if key.intent().bypassed()
                    || plan.rate() != key.dsp().rate
                    || plan.layout() != key.dsp().layout
                    || plan.precision() != key.dsp().precision
                {
                    return Err(Error::Stale);
                }
                contract::ProcessingMode::ScalarOnly
            }
            ProcessingPayload::Filtered { compiled, .. } => {
                if key.intent().bypassed()
                    || compiled.rate() != key.dsp().rate
                    || compiled.channels() != key.dsp().layout.channels()
                    || compiled.precision() != key.dsp().precision
                {
                    return Err(Error::Stale);
                }
                compiled
                    .filter_work(compiled.horizon().min(256))
                    .map_err(Error::Dsp)?;
                contract::ProcessingMode::Filtered
            }
        };
        let numerical = match &payload {
            ProcessingPayload::Filtered { compiled, .. } => Some(compiled.clone()),
            _ => None,
        };
        let scalar = match &payload {
            ProcessingPayload::Scalar(plan) => Some(*plan),
            _ => None,
        };
        let binding = ProcessingBinding {
            intent: key.intent(),
            representation: key.representation(),
            source_binding: key.source_binding(),
            mode,
        };
        Ok(Box::new(Self {
            view: Arc::new(ProcessingPreparationView {
                key,
                mode,
                numerical,
                scalar,
                permit: std::sync::OnceLock::new(),
                progress: std::sync::OnceLock::new(),
            }),
            payload,
            live: None,
            binding,
            source_ramp: ProcessingSourceRamp::None,
            source_predecessor: None,
        }))
    }
    pub(crate) fn bypassed(key: contract::ProcessingDescriptorKey) -> Result<Box<Self>> {
        if !key.intent().bypassed() {
            return Err(Error::Stale);
        }
        Self::from_payload(key, ProcessingPayload::Dry)
    }
    /// Source-independent enabled neutral dry owner: no scalar/filter carrier.
    /// The original setup still authenticates source/worker/fence before use.
    pub(crate) fn neutral(
        key: contract::ProcessingDescriptorKey,
        proof: contract::PassthroughIntent,
    ) -> Result<Box<Self>> {
        if key.intent().bypassed() || key.intent().stamp() != proof.stamp() {
            return Err(Error::Stale);
        }
        Self::from_payload(key, ProcessingPayload::Dry)
    }
    pub(crate) fn scalar(
        key: contract::ProcessingDescriptorKey,
        plan: processing::eq::scalar::ScalarPlan,
    ) -> Result<Box<Self>> {
        Self::from_payload(key, ProcessingPayload::Scalar(plan))
    }
    pub(crate) fn filtered(
        key: contract::ProcessingDescriptorKey,
        compiled: CompiledDsp,
    ) -> Result<Box<Self>> {
        let state = Box::new(DspState::new(&compiled));
        Self::from_payload(
            key,
            ProcessingPayload::Filtered {
                compiled: Arc::new(compiled),
                state,
            },
        )
    }
    /// Control/compiler-only B template preparation. Rendering uses only the
    /// actual held/ramping native target at B, never this stale static endpoint.
    pub(crate) fn prepare_source_from_view(
        &mut self,
        previous: &Arc<ProcessingPreparationView>,
    ) -> Result<()> {
        if self.view.permit.get().is_some() {
            return Err(Error::Busy);
        }
        if let Some(anchor) = &self.source_predecessor {
            return if anchor.as_ptr() == Arc::as_ptr(previous) {
                Ok(())
            } else {
                Err(Error::Stale)
            };
        }
        let total = transition::nominal_frames(self.view.key.dsp().rate)?;
        self.source_ramp = match &self.payload {
            ProcessingPayload::Scalar(plan) => ProcessingSourceRamp::Scalar {
                plan: processing::eq::scalar::ScalarRampPlan::new(*plan, plan.target(), total)
                    .map_err(Error::Dsp)?,
                offset: 0,
            },
            ProcessingPayload::Filtered { compiled, .. } => ProcessingSourceRamp::Filtered {
                plan: Box::new(
                    processing::eq::prepare_gain_ramp(
                        compiled,
                        &compiled.gain_target(),
                        &compiled.gain_target(),
                        total,
                    )
                    .map_err(Error::Dsp)?,
                ),
                offset: 0,
            },
            ProcessingPayload::Dry => ProcessingSourceRamp::None,
        };
        self.source_predecessor = Some(Arc::downgrade(previous));
        Ok(())
    }
    fn actual_source_target(&self) -> Result<ProcessingSourceTarget> {
        match &self.source_ramp {
            ProcessingSourceRamp::Scalar { plan, offset } => Ok(ProcessingSourceTarget::Scalar(
                plan.target_at(*offset).map_err(Error::Dsp)?,
            )),
            ProcessingSourceRamp::Filtered { plan, offset } => Ok(
                ProcessingSourceTarget::Filtered(plan.target_at(*offset).map_err(Error::Dsp)?),
            ),
            ProcessingSourceRamp::None => Ok(match &self.payload {
                ProcessingPayload::Dry => ProcessingSourceTarget::Dry,
                ProcessingPayload::Scalar(plan) => ProcessingSourceTarget::Scalar(plan.target()),
                ProcessingPayload::Filtered { compiled, .. } => {
                    ProcessingSourceTarget::Filtered(compiled.gain_target())
                }
            }),
        }
    }
    fn reanchor_source(&mut self, previous: &ProcessingPrepared) -> Result<()> {
        let actual = previous.actual_source_target()?;
        match &mut self.source_ramp {
            ProcessingSourceRamp::Scalar { plan, offset } => {
                let ProcessingPayload::Scalar(target) = &self.payload else {
                    return Err(Error::Invariant);
                };
                let projected = match actual {
                    ProcessingSourceTarget::Dry => target.unity_target(),
                    ProcessingSourceTarget::Scalar(actual) => target.project_source_gain(&actual),
                    ProcessingSourceTarget::Filtered(actual) => target.project_filter_gain(&actual),
                }
                .map_err(Error::Dsp)?;
                *plan = plan
                    .reanchor(projected, plan.total_frames())
                    .map_err(Error::Dsp)?;
                *offset = 0;
            }
            ProcessingSourceRamp::Filtered { plan, offset } => {
                let ProcessingPayload::Filtered { compiled, .. } = &self.payload else {
                    return Err(Error::Invariant);
                };
                let projected = match actual {
                    ProcessingSourceTarget::Dry => compiled.unity_gain_target(),
                    ProcessingSourceTarget::Scalar(actual) => compiled.project_scalar_gain(&actual),
                    ProcessingSourceTarget::Filtered(actual) => {
                        compiled.project_source_gain(&actual)
                    }
                }
                .map_err(Error::Dsp)?;
                **plan = plan
                    .reanchor_from_with_frames(&projected, plan.total_frames())
                    .map_err(Error::Dsp)?;
                *offset = 0;
            }
            ProcessingSourceRamp::None => (),
        }
        Ok(())
    }
    pub(crate) fn preparation_view(&self) -> Arc<ProcessingPreparationView> {
        self.view.clone()
    }
    fn active_channels(&self, actual: pcm::ChannelMask) -> pcm::ChannelMask {
        match &self.payload {
            ProcessingPayload::Dry => actual,
            ProcessingPayload::Scalar(plan) => plan.active_channels(),
            ProcessingPayload::Filtered { compiled, .. } => compiled.active_channels(),
        }
    }
    fn binding(&self) -> ProcessingBinding {
        self.binding
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MasterWriteReceipt {
    pub(crate) content: contract::ContentWriteSpan,
    pub(crate) incarnation: contract::MasterIncarnation,
}
pub(crate) struct ProcessingRetirementRequest {
    pub(crate) view: Arc<ProcessingPreparationView>,
    pub(crate) reason: contract::DspReason,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProcessingRetirementDisposition {
    ReturnedUnwritten,
    AlreadyInUse,
    NotRetained,
    OutputRetired,
}
pub(crate) struct ProcessingRetirementReply {
    pub(crate) request: ProcessingRetirementRequest,
    pub(crate) disposition: ProcessingRetirementDisposition,
}
pub(crate) struct ProcessingReturn {
    pub(crate) prepared: Box<ProcessingPrepared>,
    #[cfg_attr(not(test), allow(dead_code, reason = "Retained refusal diagnostics"))]
    pub(crate) reason: contract::DspReason,
}
/// One source replacement reservation: two prepared B banks for the running
/// fade, in the SAME six-owner descriptor ledger. It is not a new operation.
pub(crate) struct ProcessingSourceReservation {
    occupied: Arc<AtomicBool>,
    permits: Arc<AtomicUsize>,
    progress: Arc<RenderProgress>,
    unassigned: usize,
    release_occupied_on_drop: bool,
}
impl Drop for ProcessingSourceReservation {
    fn drop(&mut self) {
        if self.unassigned != 0 {
            self.permits.fetch_sub(self.unassigned, Ordering::AcqRel);
        }
        if self.release_occupied_on_drop {
            self.occupied.store(false, Ordering::Release);
        }
        self.progress.advance();
        self.progress.service_advance();
    }
}
pub(crate) struct ProcessingRunningOwner {
    pub(crate) view: Arc<ProcessingPreparationView>,
    pub(crate) identity: pcm::Identity,
    pub(crate) intent: contract::ProcessingIntent,
    pub(crate) representation: contract::RepresentationIncarnation,
    pub(crate) source_binding: contract::SourceBindingSerial,
    pub(crate) mode: contract::ProcessingMode,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProcessingPreparationEvidence {
    InitialPrepared(worker::WorkerIncarnation),
    Frozen {
        transaction: contract::NativeTransactionId,
        worker: worker::WorkerIncarnation,
    },
}
pub(crate) struct ProcessingPreparationBasis {
    pub(crate) sequence: std::num::NonZeroU64,
    pub(crate) evidence: ProcessingPreparationEvidence,
    pub(crate) owners: [Option<ProcessingRunningOwner>; 2],
    #[allow(dead_code, reason = "Original render phase is part of the diagnostic basis")]
    pub(crate) phase: TopologyPhase,
}
pub(crate) struct ProcessingRunningBasis {
    pub(crate) sequence: std::num::NonZeroU64,
    pub(crate) transaction: contract::NativeTransactionId,
    pub(crate) owners: [Option<ProcessingRunningOwner>; 2],
    #[allow(dead_code, reason = "Original render phase is part of the diagnostic basis")]
    pub(crate) phase: TopologyPhase,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct ProcessingBasisFingerprint {
    owners: [Option<(
        usize,
        pcm::Identity,
        contract::ProcessingIntent,
        contract::RepresentationIncarnation,
        contract::SourceBindingSerial,
        contract::ProcessingMode,
    )>; 2],
    phase: TopologyPhase,
}
struct ProcessingSourceEntry {
    owner: contract::DescriptorOwner,
    predecessor: std::sync::Weak<ProcessingPreparationView>,
    replacement: Option<Box<ProcessingPrepared>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProcessingSourceDisposition {
    Prepared,
    NativeAccepted(contract::ContentWriteSpan),
    Rejected(contract::DspReason),
    Interrupted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProcessingSourceCancelResult {
    Requested,
    AlreadyRequested,
    Adopted,
    Returned,
}
struct ProcessingSourceCancelState {
    phase: AtomicUsize,
    progress: Arc<RenderProgress>,
    occupied: Arc<AtomicBool>,
}
impl Drop for ProcessingSourceCancelState {
    fn drop(&mut self) {
        self.occupied.store(false, Ordering::Release);
        self.progress.advance();
        self.progress.service_advance();
    }
}
#[derive(Clone)]
pub(crate) struct ProcessingSourceCancellation(Arc<ProcessingSourceCancelState>);
impl ProcessingSourceCancellation {
    /// Request only. Actual original packet return remains the ownership ACK.
    pub(crate) fn cancel(&self) -> ProcessingSourceCancelResult {
        match self
            .0
            .phase
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => {
                self.0.progress.service_advance();
                ProcessingSourceCancelResult::Requested
            }
            Err(1) => ProcessingSourceCancelResult::AlreadyRequested,
            Err(2) => ProcessingSourceCancelResult::Adopted,
            Err(3) => ProcessingSourceCancelResult::Returned,
            Err(_) => unreachable!("private finite source cancellation state"),
        }
    }
}
pub(crate) struct ProcessingSourceReplacement {
    disposition: ProcessingSourceDisposition,
    staged_span: Option<contract::ContentWriteSpan>,
    entries: [Option<ProcessingSourceEntry>; 2],
    conversion: Arc<processing::ConversionFacts>,
    worker: worker::WorkerIncarnation,
    source: pcm::Identity,
    representation: contract::RepresentationIncarnation,
    binding: contract::SourceBindingSerial,
    // Last field: release source-lane reservation only after actual entry/facts
    // destruction on the original control owner, including canceled preparation.
    reservation: ProcessingSourceReservation,
    // Last release: a retained original ticket remains charged and blocks a
    // second packet until the actual control owner drops its final clone.
    cancellation: ProcessingSourceCancellation,
}
impl ProcessingSourceReplacement {
    pub(crate) const INLINE_BYTES: usize = std::mem::size_of::<Self>();
    pub(crate) fn cancellation_ticket(&self) -> ProcessingSourceCancellation {
        self.cancellation.clone()
    }
    pub(crate) fn disposition(&self) -> ProcessingSourceDisposition {
        self.disposition
    }
    /// Control-only original Box evidence. Adopted banks left these entries;
    /// unused replacements remain here until explicitly taken by this owner.
    pub(crate) fn take_unused(&mut self) -> [Option<Box<ProcessingPrepared>>; 2] {
        std::array::from_fn(|index| {
            self.entries[index]
                .as_mut()
                .and_then(|entry| entry.replacement.take())
        })
    }
    pub(crate) fn prepare(
        mut reservation: ProcessingSourceReservation,
        conversion: Arc<processing::ConversionFacts>,
        worker: worker::WorkerIncarnation,
        replacements: [Option<(Arc<ProcessingPreparationView>, Box<ProcessingPrepared>)>; 2],
    ) -> Result<Box<Self>> {
        let first = replacements.iter().flatten().next().ok_or(Error::Stale)?;
        let source = first.0.key.dsp().identity;
        let target = first.1.view.key.dsp();
        let config = conversion.config();
        let representation = first.1.view.key.representation();
        let binding = first.1.view.key.source_binding();
        if !worker.matches(*conversion)
            || worker.representation() != representation
            || worker.source_binding() != binding
            || config.identity != target.identity
            || config.output_rate != target.rate
            || config.output_layout != target.layout
            || conversion.selected_precision() != target.precision
            || source == target.identity
            || source.output_epoch != target.identity.output_epoch
            || source.device_generation != target.identity.device_generation
            || source.session != target.identity.session
            || source.settings_revision != target.identity.settings_revision
        {
            return Err(Error::Stale);
        }
        let mut owners: [Option<contract::DescriptorOwner>; 2] = [None; 2];
        for (index, (old, next)) in replacements.iter().flatten().enumerate() {
            let key = next.view.key.dsp();
            let owner = contract::DescriptorOwner::from_key(old.key.dsp());
            if owners.contains(&Some(owner))
                || old.key.dsp().identity != source
                || next.view.permit.get().is_some()
                || next.live.is_some()
                || old.key.intent() != next.view.key.intent()
                || old.key.dsp().rate != key.rate
                || old.key.dsp().layout != key.layout
                || key.identity != target.identity
                || key.source != target.source
                || key.metadata_revision != target.metadata_revision
                || key.header_policy != target.header_policy
                || key.precision != target.precision
                || next.view.key.representation() != representation
                || next.view.key.source_binding() != binding
                || binding <= old.key.source_binding()
                || next.active_channels(conversion.active_channels())
                    != conversion.active_channels()
                || matches!(&next.payload,ProcessingPayload::Filtered{compiled,..}if compiled.eq_channels()!=conversion.eq_channels())
            {
                return Err(Error::Stale);
            }
            owners[index] = Some(owner);
        }
        let mut entries = [const { None }; 2];
        for (index, (old, mut next)) in replacements.into_iter().flatten().enumerate() {
            next.prepare_source_from_view(&old)?;
            // The reservation owned these two cells BEFORE compiler allocations.
            if next.view.permit.set(reservation.permits.clone()).is_err() {
                return Err(Error::Invariant);
            }
            reservation.unassigned -= 1;
            let _ = next.view.progress.set(reservation.progress.clone());
            entries[index] = Some(ProcessingSourceEntry {
                owner: contract::DescriptorOwner::from_key(old.key.dsp()),
                predecessor: Arc::downgrade(&old),
                replacement: Some(next),
            });
        }
        let cancellation = ProcessingSourceCancellation(Arc::new(ProcessingSourceCancelState {
            phase: AtomicUsize::new(0),
            progress: reservation.progress.clone(),
            occupied: reservation.occupied.clone(),
        }));
        reservation.release_occupied_on_drop = false;
        Ok(Box::new(Self {
            cancellation,
            disposition: ProcessingSourceDisposition::Prepared,
            staged_span: None,
            entries,
            conversion,
            worker,
            source,
            representation,
            binding,
            reservation,
        }))
    }
    fn target(&self) -> pcm::Identity {
        self.conversion.config().identity
    }
    fn entry_for(&self, view: &Arc<ProcessingPreparationView>) -> Option<usize> {
        self.entries.iter().position(|entry| {
            entry
                .as_ref()
                .is_some_and(|entry| entry.predecessor.as_ptr() == Arc::as_ptr(view))
        })
    }
}
#[derive(Clone, Copy)]
struct ProcessingFade {
    phase: TopologyPhase,
    offset: u32,
    total: u32,
    curve: processing::eq::OutputGainRampPlan,
    rise: processing::eq::OutputGainRampPlan,
    from: contract::ProcessingMode,
    to: contract::ProcessingMode,
    original: contract::DescriptorOwner,
}
/// Sole original-worker cutover endpoints, moved out of Application Port at
/// setup. No second publishing path remains. All methods are nonblocking.
pub(crate) struct WorkerCutoverLane {
    send: Producer<Arc<contract::RepresentationCutover>>,
    returns: Consumer<Arc<contract::RepresentationCutover>>,
    barrier: Arc<AtomicUsize>,
    armed: Arc<AtomicBool>,
    quota: Arc<transition::SourceQuota>,
    progress: Arc<RenderProgress>,
}
pub(crate) struct WorkerCutoverPermit<'a> {
    lane: &'a mut WorkerCutoverLane,
}
impl WorkerCutoverLane {
    /// Acquire BEFORE applying the retained actual FloatBridge. State2 excludes
    /// R transaction reservation; state1 excludes worker apply/publication.
    pub(crate) fn try_begin(&mut self) -> Result<WorkerCutoverPermit<'_>> {
        if self.quota.closed.load(Ordering::Acquire) {
            return Err(Error::Canceled);
        }
        if self.send.slots() == 0 {
            return Err(Error::Busy);
        }
        // Called only after the original worker has completed its old pending
        // block/flush. Yield the next transaction boundary to this real waiter.
        self.armed.store(true, Ordering::Release);
        self.barrier
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Error::Busy)?;
        if self.quota.closed.load(Ordering::Acquire) {
            self.barrier.store(0, Ordering::Release);
            return Err(Error::Canceled);
        }
        self.armed.store(false, Ordering::Release);
        Ok(WorkerCutoverPermit { lane: self })
    }
    pub(crate) fn progress(&self) -> &Arc<RenderProgress> {
        self.progress.cutover.get().expect("setup cutover progress")
    }
    pub(crate) fn ready(&self) -> bool {
        !self.quota.closed.load(Ordering::Acquire)
            && self.barrier.load(Ordering::Acquire) == 0
            && self.send.slots() > 0
    }
    pub(crate) fn disarm(&self) {
        self.armed.store(false, Ordering::Release);
        self.progress.service_advance();
    }
    pub(crate) fn take_return(&mut self) -> Option<Arc<contract::RepresentationCutover>> {
        let value = self.returns.pop().ok();
        if value.is_some() {
            self.progress.advance();
        }
        value
    }
}
impl Drop for WorkerCutoverLane {
    fn drop(&mut self) {
        self.armed.store(false, Ordering::Release);
        self.progress.service_advance();
    }
}
impl WorkerCutoverPermit<'_> {
    /// After actual worker apply, publish W before releasing this permit and
    /// before any new-typed slot. Full after the pre-reserve is an invariant
    /// failure: the caller retains the Arc and must not publish new PCM.
    pub(crate) fn publish(
        self,
        cutover: Arc<contract::RepresentationCutover>,
    ) -> std::result::Result<(), Arc<contract::RepresentationCutover>> {
        self.lane.send.push(cutover).map_err(|e| match e {
            rtrb::PushError::Full(owner) => owner,
        })
    }
}
impl Drop for WorkerCutoverPermit<'_> {
    fn drop(&mut self) {
        self.lane.barrier.store(0, Ordering::Release);
        self.lane.progress.advance();
        self.lane.progress.service_advance();
    }
}
/// Compact render reply: resolve its full immutable key OFF render. Cloning a
/// canonical DspKey on render would allocate its source object-key Vec.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub token: contract::OperationToken,
    pub revision: contract::DspRevision,
    pub identity: pcm::Identity,
    pub state: contract::DspState,
    pub span: Option<contract::AcceptedOutputSpan>,
    pub reason: Option<contract::DspReason>,
}
impl Receipt {
    pub fn owner(&self) -> contract::DescriptorOwner {
        contract::DescriptorOwner {
            token: self.token,
            intent: self.revision,
        }
    }
}
pub struct Reply {
    pub receipt: Receipt,
    /// Actual ownership return. Drop/release certificates on the control owner.
    /// If this descriptor first packed in the same successful native write,
    /// its Applied event precedes this return in FIFO order.
    pub retired: Option<Box<Prepared>>,
}
pub struct Prepared {
    live: Option<live_reservation::LiveRequest>,
    #[cfg(test)]
    normal_proof: Option<select_probe::ControlProof>,
    pub key: contract::DspKey,
    compiled: Arc<CompiledDsp>,
    preparation: Arc<PreparationView>,
    state: DspState,
    readiness: contract::SuccessorDspReadiness,
    permit: Option<Arc<AtomicUsize>>,
    transition: Option<Box<transition::Plan>>,
    alternate_transition: Option<Box<transition::Plan>>,
    selected_alternate: bool,
    ordinary_guard: bool,
    general_guard: bool,
    scalar: Option<processing::eq::scalar::ScalarPlan>,
    source_identity: Option<pcm::Identity>,
    source_binding: Option<contract::SourceBindingSerial>,
    source_gain: Option<transition::SourceGain>,
    processing: Option<ProcessingBinding>,
}
/// Immutable control-only preparation view. Shares the same descriptor/certs,
/// never mutable IIR state, PCM, source-capture payload or a render lease.
pub struct PreparationView {
    key: contract::DspKey,
    compiled: Arc<CompiledDsp>,
    permit: std::sync::OnceLock<Arc<AtomicUsize>>,
    progress: std::sync::OnceLock<Arc<RenderProgress>>,
}
impl PreparationView {
    pub fn key(&self) -> &contract::DspKey {
        &self.key
    }
    /// Compiler/control-only numerical borrow. No descriptor/certificate clone,
    /// mutable IIR state or new permit is created for B scalar preparation.
    pub fn numerical(&self) -> &CompiledDsp {
        &self.compiled
    }
}
impl Drop for PreparationView {
    fn drop(&mut self) {
        if let Some(permits) = self.permit.get() {
            permits.fetch_sub(1, Ordering::AcqRel);
            if let Some(progress) = self.progress.get() {
                progress.advance();
            }
        }
    }
}
impl Prepared {
    /// Compiler/setup owner only. This is NOT numerical M2 or live acceptance.
    pub fn new(
        key: contract::DspKey,
        compiled: CompiledDsp,
        readiness: contract::SuccessorDspReadiness,
    ) -> Result<Box<Self>> {
        if key.rate != compiled.rate()
            || key.precision != compiled.precision()
            || key.layout.channels() != compiled.channels()
            || key.identity.output_epoch == 0
            || key.identity.device_generation == 0
            || key.identity.stream != key.source.stream.stream_id
            || key.identity.spec_revision != key.source.stream.spec_revision
        {
            return Err(Error::Stale);
        }
        let compiled = Arc::new(compiled);
        let state = DspState::new(&compiled);
        let preparation = Arc::new(PreparationView {
            key: key.clone(),
            compiled: compiled.clone(),
            permit: std::sync::OnceLock::new(),
            progress: std::sync::OnceLock::new(),
        });
        Ok(Box::new(Self {
            live: None,
            #[cfg(test)]
            normal_proof: None,
            key,
            compiled,
            preparation,
            state,
            readiness,
            permit: None,
            transition: None,
            alternate_transition: None,
            selected_alternate: false,
            ordinary_guard: false,
            general_guard: false,
            scalar: None,
            source_identity: None,
            source_binding: None,
            source_gain: None,
            processing: None,
        }))
    }
    /// Bind the complete admitted intent before any render ownership transfer.
    /// Bypass is admitted only for a genuinely neutral numerical descriptor.
    #[cfg(test)]
    pub(crate) fn bind_processing(
        &mut self,
        intent: contract::ProcessingIntent,
        representation: contract::RepresentationIncarnation,
        source_binding: contract::SourceBindingSerial,
    ) -> Result<()> {
        if self.permit.is_some()
            || self.processing.is_some()
            || (intent.stamp().revision != self.key.dsp_revision
                || intent.stamp().document != self.key.document_revision
                || intent.stamp().profile != self.key.profile_id
                || intent.stamp().profile_revision != self.key.profile_revision
                || intent.stamp().target != self.readiness.target)
        {
            return Err(Error::Stale);
        }
        let mode = if intent.bypassed() {
            if !self.compiled.exact_flat_unity() {
                return Err(Error::HandoffNotReady);
            }
            contract::ProcessingMode::Bypassed
        } else if self.compiled.coefficient_view().len() == 0 || self.compiled.eq_channels() == 0 {
            contract::ProcessingMode::ScalarOnly
        } else {
            contract::ProcessingMode::Filtered
        };
        self.processing = Some(ProcessingBinding {
            intent,
            representation,
            source_binding,
            mode,
        });
        Ok(())
    }
    /// Bind P's dedicated scalar arithmetic. The neutral carrier is retained
    /// solely for the current descriptor/transition ABI and fully charged; no
    /// filter or carrier gain executes on this path. A owns fallback proof.
    #[cfg(test)]
    pub(crate) fn bind_scalar(
        &mut self,
        plan: processing::eq::scalar::ScalarPlan,
        intent: contract::ProcessingIntent,
        representation: contract::RepresentationIncarnation,
        source_binding: contract::SourceBindingSerial,
    ) -> Result<()> {
        if intent.bypassed()
            || !self.compiled.exact_flat_unity()
            || plan.rate() != self.key.rate
            || plan.layout() != self.key.layout
            || plan.precision() != self.key.precision
            || plan.active_channels() != self.compiled.active_channels()
            || plan.input_basis() != self.compiled.input_basis()
        {
            return Err(Error::Stale);
        }
        self.bind_processing(intent, representation, source_binding)?;
        self.processing.as_mut().unwrap().mode = contract::ProcessingMode::ScalarOnly;
        self.scalar = Some(plan);
        Ok(())
    }
    /// General numerical/layout screen for A's independently joined current
    /// source/output/resource plan. This is no scheduling/performance permit.
    #[cfg(test)]
    pub(crate) fn require_general_render(&mut self) -> Result<()> {
        if self.permit.is_some() || self.processing.is_none() || self.key != self.preparation.key {
            return Err(Error::Stale);
        }
        self.compiled
            .filter_work(self.compiled.horizon().min(256))
            .map_err(Error::Dsp)?;
        self.general_guard = true;
        Ok(())
    }
    /// Control-prepared zero/reset replacement. Each bank runs independently;
    /// render never evaluates both banks for one output frame on this route.
    #[cfg(test)]
    pub(crate) fn prepare_fade_swap_from_view(&mut self, previous: &PreparationView) -> Result<()> {
        if self.permit.is_some()
            || self.transition.is_some()
            || previous.key.rate != self.key.rate
            || previous.key.layout != self.key.layout
            || previous.key.precision != self.key.precision
        {
            return Err(Error::Stale);
        }
        let numerical = processing::eq::FadeSwapPlan::new(previous.numerical(), &self.compiled)
            .map_err(Error::Dsp)?;
        self.transition = Some(Box::new(transition::Plan {
            predecessor: previous.key.clone(),
            shape: transition::Shape::FadeSwap(numerical),
        }));
        Ok(())
    }
    /// Control/compiler owner only, before submission. The caller must charge
    /// its retained predecessor; this call never clones certificates or state.
    /// A stale predecessor is refused at the actual physical submission seam.
    pub fn prepare_transition_from(&mut self, previous: &Prepared) -> Result<()> {
        if self.permit.is_some() || self.transition.is_some() {
            return Err(Error::Busy);
        }
        self.transition = Some(transition::Plan::prepare(&previous.preparation, self)?);
        Ok(())
    }
    /// Existing compiler/control owner only. At most the actual two running
    /// views and one pending view may be retained; no completed-job history.
    /// Share this Arc in the existing <=4 operation records, drop only there.
    pub fn preparation_view(&self) -> Arc<PreparationView> {
        self.preparation.clone()
    }
    /// Prepare against up to two possible actual predecessors without another
    /// bank/certificate/state owner. Selection uses exact actual key on render.
    pub fn prepare_transition_from_view(&mut self, previous: &PreparationView) -> Result<()> {
        if self.permit.is_some() {
            return Err(Error::Busy);
        }
        if self
            .transition
            .as_ref()
            .is_some_and(|p| p.predecessor == previous.key)
            || self
                .alternate_transition
                .as_ref()
                .is_some_and(|p| p.predecessor == previous.key)
        {
            return Err(Error::Stale);
        }
        if self.transition.is_none() {
            self.transition = Some(transition::Plan::prepare(previous, self)?);
        } else if self.alternate_transition.is_none() {
            self.alternate_transition = Some(transition::Plan::prepare(previous, self)?);
        } else {
            return Err(Error::Capacity);
        }
        Ok(())
    }
    fn selected_transition(&self) -> Option<&transition::Plan> {
        if self.selected_alternate {
            self.alternate_transition.as_deref()
        } else {
            self.transition.as_deref()
        }
    }
    fn bind_predecessor(&mut self, key: &contract::DspKey) -> bool {
        if self
            .transition
            .as_ref()
            .is_some_and(|p| &p.predecessor == key)
        {
            self.selected_alternate = false;
            true
        } else if self
            .alternate_transition
            .as_ref()
            .is_some_and(|p| &p.predecessor == key)
        {
            self.selected_alternate = true;
            true
        } else {
            false
        }
    }
    fn receipt(&self, state: contract::DspState, reason: Option<contract::DspReason>) -> Receipt {
        Receipt {
            token: self.key.token,
            revision: self.key.dsp_revision,
            identity: self.key.identity,
            state,
            span: None,
            reason,
        }
    }
}
/// Dedicated SPSC lane, independent from transport commands/cursor replies.
/// One queued candidate; caller retains/coalesces an unsent candidate on Busy.
pub struct Port {
    live: Option<(contract::DspKey, LiveTicket)>,
    #[cfg(test)]
    probe: Option<select_probe::ProducerTrace>,
    send: Producer<Box<Prepared>>,
    replies: Consumer<Reply>,
    processing_replies: Consumer<contract::ProcessingWriteObservation>,
    processing_prepare: Producer<Box<ProcessingPrepared>>,
    processing_returns: Consumer<ProcessingReturn>,
    processing_basis: Consumer<ProcessingRunningBasis>,
    processing_preparation_basis: Consumer<ProcessingPreparationBasis>,
    processing_retirement_send: Producer<ProcessingRetirementRequest>,
    processing_retirement_replies: Consumer<ProcessingRetirementReply>,
    processing_source_send: Producer<Box<ProcessingSourceReplacement>>,
    processing_source_returns: Consumer<Box<ProcessingSourceReplacement>>,
    processing_source_occupied: Arc<AtomicBool>,
    master_replies: Consumer<MasterWriteReceipt>,
    cutover_send: Option<Producer<Arc<contract::RepresentationCutover>>>,
    cutover_returns: Option<Consumer<Arc<contract::RepresentationCutover>>>,
    cutover_barrier: Arc<AtomicUsize>,
    cutover_armed: Arc<AtomicBool>,
    latest: Arc<AtomicU64>,
    permits: Arc<AtomicUsize>,
    output_send: Producer<OutputMessage>,
    output_replies: Consumer<OutputReceipt>,
    output_revision: u64,
    output_precision: pcm::Precision,
    source_send: Producer<Box<SourceExchangePacket>>,
    source_replies: Consumer<SourceExchangeReply>,
    source_retired: Consumer<SourceExchangeReply>,
    source_basis: Consumer<SourceBasis>,
    intent_send: Producer<transition::IntentControl>,
    source_quota: Arc<transition::SourceQuota>,
    last_intent: Option<contract::IntentStamp>,
    last_processing: Option<contract::ProcessingIntent>,
    progress: Arc<RenderProgress>,
    installed_output: Option<InstalledOutputSetup>,
    legacy_capable: bool,
}
/// Actual setup-owner installation metadata. Requested and P-rounded native
/// targets are distinct; this is not a native acceptance/consumption receipt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InstalledOutputSetup {
    pub intent: contract::OutputSetupIntent,
    pub output_epoch: std::num::NonZeroU64,
    pub rate: u32,
    pub precision: pcm::Precision,
    pub native_target: f64,
}
/// Control-prepared final output scalar. Revision is volume intent, independent
/// of DSP operation tokens. One unsent command may be coalesced by its owner.
#[derive(Clone, Copy, Debug)]
pub struct OutputCommand {
    pub revision: std::num::NonZeroU64,
    pub output_epoch: std::num::NonZeroU64,
    pub plan: processing::eq::OutputGainRampPlan,
}
#[derive(Clone, Copy)]
struct OutputMessage {
    command: OutputCommand,
    desired_target: Option<f64>,
}
impl std::ops::Deref for OutputMessage {
    type Target = OutputCommand;
    fn deref(&self) -> &OutputCommand {
        &self.command
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputReceipt {
    pub revision: std::num::NonZeroU64,
    pub span: contract::AcceptedOutputSpan,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputProgress {
    pub staged_revision: Option<std::num::NonZeroU64>,
    pub staged_frames: u32,
    pub accepted_revision: Option<std::num::NonZeroU64>,
    pub accepted_frames: u32,
}
struct OutputRuntime {
    receive: Consumer<OutputMessage>,
    replies: Producer<OutputReceipt>,
    command: Option<OutputCommand>,
    offset: u32,
    accepted_offset: u32,
    accepted_revision: Option<std::num::NonZeroU64>,
    applied: bool,
    staged: Option<OutputReceipt>,
    precision: pcm::Precision,
    unplanned_actual: Option<f64>,
    ordinary: bool,
    incarnation: Option<contract::MasterIncarnation>,
    desired_target: Option<f64>,
}
impl OutputRuntime {
    fn observe_legacy(&mut self, gain: pcm::Gain<f64>) {
        if self.command.is_none() {
            // Match the native final-pack scalar conversion, including a
            // legitimate f32 zero. This is not gain design or interpolation.
            self.unplanned_actual = Some(if gain.muted() {
                0.0
            } else {
                match self.precision {
                    pcm::Precision::F32 => f64::from(gain.scalar() as f32),
                    pcm::Precision::F64 => gain.scalar(),
                }
            });
        }
    }
    fn select(&mut self, epoch: u64, quota: &transition::SourceQuota) -> Result<()> {
        self.ordinary = quota.ordinary.load(Ordering::Acquire)
            || self
                .command
                .is_some_and(|command| command.plan.ordinary_cost_class().is_some());
        // Reserve the sole completion slot before changing the current command.
        if self.replies.slots() == 0
            || self.staged.is_some()
            || quota.output_cost_refusal.load(Ordering::Acquire) != 0
        {
            return Ok(());
        }
        if let Ok(message) = self.receive.pop() {
            let mut next = message.command;
            let desired_target = message.desired_target.unwrap_or(
                next.plan
                    .target_at(next.plan.total_frames().get())
                    .map_err(Error::Dsp)?,
            );
            if next.output_epoch.get() != epoch
                || next.plan.precision() != self.precision
                || self
                    .command
                    .is_some_and(|old| next.revision <= old.revision)
            {
                return Err(Error::Stale);
            }
            let actual = if let Some(old) = self.command {
                Some(old.plan.target_at(self.offset).map_err(Error::Dsp)?)
            } else {
                self.unplanned_actual
            };
            let normal_output =
                quota.ordinary.load(Ordering::Acquire) || next.plan.ordinary_cost_class().is_some();
            if normal_output {
                let qualified = if let Some(actual) = actual {
                    next.plan
                        .ordinary_reanchor_from(actual)
                        .map_err(Error::Dsp)?
                        .map(|(plan, _)| plan)
                } else {
                    next.plan.ordinary_cost_class().map(|_| next.plan)
                };
                let Some(plan) = qualified else {
                    // Fixed Copy payload, no owner/state/offset mutation. Keep
                    // the old audible curve and report this exact refusal.
                    quota
                        .output_cost_refusal
                        .store(next.revision.get(), Ordering::Release);
                    return Ok(());
                };
                next.plan = plan;
            } else if let Some(actual) = actual {
                next.plan = next.plan.reanchor_from(actual).map_err(Error::Dsp)?;
            }
            self.command = Some(next);
            self.desired_target = Some(desired_target);
            self.incarnation = None;
            self.ordinary = normal_output;
            self.offset = 0;
            self.applied = false;
        }
        Ok(())
    }
    fn limit(&self) -> usize {
        self.command.map_or(usize::MAX, |c| {
            if self.offset < c.plan.total_frames().get() {
                (c.plan.total_frames().get() - self.offset) as usize
            } else {
                usize::MAX
            }
        })
    }
    fn held_unity(&self) -> Result<bool> {
        let Some(command) = self.command else {
            return Ok(false);
        };
        let total = command.plan.total_frames().get();
        Ok(self.offset == total && command.plan.target_at(total).map_err(Error::Dsp)? == 1.0)
    }
    fn note(&mut self, physical_start: u64, frames: usize) -> Result<()> {
        if let Some(c) = self.command {
            // Receipt requires real new-only content after the output ramp.
            if self.offset == c.plan.total_frames().get()
                && !self.applied
                && self.staged.is_none()
                && frames > 0
            {
                let span = pcm::FrameSpan {
                    start: physical_start,
                    frames: frames as u64,
                };
                span.end()?;
                self.staged = Some(OutputReceipt {
                    revision: c.revision,
                    span: contract::AcceptedOutputSpan {
                        output_epoch: c.output_epoch,
                        span,
                    },
                });
            }
        }
        Ok(())
    }
}
impl Port {
    pub(crate) fn install_initial_processing_intent(
        &mut self,
        intent: contract::ProcessingIntent,
    ) -> Result<()> {
        self.desire_processing(intent)?;
        self.source_quota
            .initial_waiting
            .store(true, Ordering::Release);
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn install_initial_dsp_intent(
        &mut self,
        intent: contract::IntentStamp,
    ) -> Result<()> {
        self.desire_intent(intent)?;
        self.source_quota
            .initial_waiting
            .store(true, Ordering::Release);
        Ok(())
    }
    pub fn installed_output_setup(&self) -> Option<InstalledOutputSetup> {
        self.installed_output
    }
    pub(crate) fn install_initial_output(
        &mut self,
        intent: contract::OutputSetupIntent,
        output_epoch: std::num::NonZeroU64,
        rate: u32,
    ) -> Result<()> {
        intent.validate().map_err(|_| Error::Stale)?;
        if self.output_revision != 0 || self.installed_output.is_some() {
            return Err(Error::Busy);
        }
        let total = transition::nominal_frames(rate)?;
        let plan = processing::eq::prepare_output_gain_ramp(
            self.output_precision,
            0.0,
            intent.target,
            total,
        )
        .map_err(Error::Dsp)?;
        let native_target = plan.target_at(total.get()).map_err(Error::Dsp)?;
        self.submit_output_desire(
            OutputCommand {
                revision: intent.revision,
                output_epoch,
                plan,
            },
            intent.target,
        )
        .map_err(|_| Error::Busy)?;
        self.installed_output = Some(InstalledOutputSetup {
            intent,
            output_epoch,
            rate,
            precision: self.output_precision,
            native_target,
        });
        Ok(())
    }
    /// Advance the accepted intent fence even if its full Copy publication is
    /// Busy. The caller retries the same/latest stamp; no stale B can pass the
    /// independent atomic revision fence while metadata publication catches up.
    /// Publish the complete admitted intent through the original bounded lane.
    /// A winning commit remains retained if this publication reports Busy.
    pub(crate) fn desire_processing(&mut self, intent: contract::ProcessingIntent) -> Result<()> {
        self.desire(intent.stamp().revision)?;
        if self.last_processing == Some(intent) {
            return Ok(());
        }
        self.intent_send
            .push(transition::IntentControl::Processing(intent))
            .map_err(|_| Error::Busy)?;
        self.last_processing = Some(intent);
        self.last_intent = Some(intent.stamp());
        self.progress.service_advance();
        Ok(())
    }
    pub(crate) fn submit_processing(
        &mut self,
        prepared: Box<ProcessingPrepared>,
    ) -> std::result::Result<(), Box<ProcessingPrepared>> {
        let quota = self.source_quota.clone();
        let Ok(_publication) = quota.begin_publication() else {
            return Err(prepared);
        };
        if quota.closed.load(Ordering::Acquire)
            || self.processing_prepare.slots() == 0
            || self.permits.load(Ordering::Acquire) >= MAX_PROCESSING_OWNERS
            || prepared.view.permit.get().is_some()
            || if let Some(request) = &prepared.live {
                !request
                    .permits_prospective_enqueue(self.last_processing, prepared.view.key.intent())
            } else {
                self.last_processing != Some(prepared.view.key.intent())
            }
        {
            return Err(prepared);
        }
        if let Some(request) = &prepared.live {
            self.live = Some((prepared.view.key.dsp().clone(), request.ticket.clone()));
        } else {
            self.invalidate_live();
        }
        self.permits.fetch_add(1, Ordering::AcqRel);
        if prepared.view.permit.set(self.permits.clone()).is_err() {
            self.permits.fetch_sub(1, Ordering::AcqRel);
            return Err(prepared);
        }
        let _ = prepared.view.progress.set(self.progress.clone());
        self.processing_prepare
            .push(prepared)
            .map_err(|e| match e {
                rtrb::PushError::Full(v) => v,
            })?;
        self.progress.service_advance();
        Ok(())
    }
    /// Call before allocating B's compiler payloads. Two cells are reserved
    /// in the shared six-owner ledger until real preparation/return completes.
    pub(crate) fn reserve_processing_source(&self) -> Result<ProcessingSourceReservation> {
        if self.source_quota.closed.load(Ordering::Acquire) {
            return Err(Error::Canceled);
        }
        self.processing_source_occupied
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Error::Busy)?;
        if self
            .permits
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                n.checked_add(2).filter(|n| *n <= MAX_PROCESSING_OWNERS)
            })
            .is_err()
        {
            self.processing_source_occupied
                .store(false, Ordering::Release);
            return Err(Error::Busy);
        }
        Ok(ProcessingSourceReservation {
            occupied: self.processing_source_occupied.clone(),
            permits: self.permits.clone(),
            progress: self.progress.clone(),
            unassigned: 2,
            release_occupied_on_drop: true,
        })
    }
    pub(crate) fn submit_processing_source(
        &mut self,
        packet: Box<ProcessingSourceReplacement>,
    ) -> std::result::Result<(), Box<ProcessingSourceReplacement>> {
        let quota = self.source_quota.clone();
        let Ok(_publication) = quota.begin_publication() else {
            return Err(packet);
        };
        if quota.closed.load(Ordering::Acquire)
            || !Arc::ptr_eq(
                &packet.reservation.occupied,
                &self.processing_source_occupied,
            )
        {
            return Err(packet);
        }
        self.processing_source_send
            .push(packet)
            .map_err(|e| match e {
                rtrb::PushError::Full(packet) => packet,
            })?;
        self.progress.service_advance();
        Ok(())
    }
    /// Original bridge/source/operation owner requests terminal/superseded
    /// withdrawal. Queueing is never the descriptor-return ACK.
    pub(crate) fn retire_unwritten_processing(
        &mut self,
        view: Arc<ProcessingPreparationView>,
        reason: contract::DspReason,
    ) -> std::result::Result<(), ProcessingRetirementRequest> {
        let request = ProcessingRetirementRequest { view, reason };
        let quota = self.source_quota.clone();
        let Ok(_publication) = quota.begin_publication() else {
            return Err(request);
        };
        if quota.closed.load(Ordering::Acquire)
            || request
                .view
                .permit
                .get()
                .is_none_or(|permit| !Arc::ptr_eq(permit, &self.permits))
        {
            return Err(request);
        }
        self.processing_retirement_send
            .push(request)
            .map_err(|e| match e {
                rtrb::PushError::Full(request) => request,
            })?;
        self.progress.service_advance();
        Ok(())
    }
    pub(crate) fn take_processing_retirement(&mut self) -> Option<ProcessingRetirementReply> {
        let value = self.processing_retirement_replies.pop().ok();
        if value.is_some() {
            self.progress.advance();
            self.progress.service_advance();
        }
        value
    }
    pub(crate) fn take_preparation_basis(&mut self) -> Option<ProcessingPreparationBasis> {
        let value = self.processing_preparation_basis.pop().ok();
        if value.is_some() {
            self.progress.advance();
            self.progress.service_advance();
        }
        value
    }
    pub(crate) fn take_processing_basis(&mut self) -> Option<ProcessingRunningBasis> {
        let value = self.processing_basis.pop().ok();
        if value.is_some() {
            self.progress.advance();
            self.progress.service_advance();
        }
        value
    }
    pub(crate) fn take_processing_source_return(
        &mut self,
    ) -> Option<Box<ProcessingSourceReplacement>> {
        let value = self.processing_source_returns.pop().ok();
        if value.is_some() {
            self.progress.advance();
            self.progress.service_advance();
        }
        value
    }
    pub(crate) fn take_master_reply(&mut self) -> Option<MasterWriteReceipt> {
        let value = self.master_replies.pop().ok();
        if let Some(receipt) = value {
            self.output_precision = receipt.incarnation.precision();
            self.progress.advance();
            self.progress.service_advance();
        }
        value
    }
    pub(crate) fn take_processing_return(&mut self) -> Option<ProcessingReturn> {
        let value = self.processing_returns.pop().ok();
        if value.is_some() {
            self.progress.advance();
            self.progress.service_advance();
        }
        value
    }
    pub(crate) fn take_worker_cutover_lane(&mut self) -> Result<WorkerCutoverLane> {
        let send = self.cutover_send.take().ok_or(Error::Busy)?;
        let returns = self
            .cutover_returns
            .take()
            .expect("paired sole cutover endpoints");
        Ok(WorkerCutoverLane {
            send,
            returns,
            barrier: self.cutover_barrier.clone(),
            armed: self.cutover_armed.clone(),
            quota: self.source_quota.clone(),
            progress: self.progress.clone(),
        })
    }
    pub(crate) fn progress(&self) -> &Arc<RenderProgress> {
        &self.progress
    }
    /// Independent output-owner subscription; never replaces Application wake.
    pub(crate) fn service_progress(&self) -> &Arc<RenderProgress> {
        self.progress.service.get().expect("setup service progress")
    }
    /// Borrow the three original session progress allocations for last-owner
    /// resource witnesses, in Application/service/cutover order. No clone,
    /// subscription, cutover capability or retirement authority is created.
    pub(crate) fn resource_progress_owners(&self) -> [&Arc<RenderProgress>; 3] {
        [
            &self.progress,
            self.service_progress(),
            self.progress.cutover.get().expect("setup cutover progress"),
        ]
    }
    pub fn desire_intent(&mut self, intent: contract::IntentStamp) -> Result<()> {
        self.desire(intent.revision)?;
        if self.last_intent == Some(intent) {
            return Ok(());
        }
        if self
            .last_intent
            .is_some_and(|old| old.revision == intent.revision && old != intent)
        {
            return Err(Error::Stale);
        }
        self.intent_send
            .push(transition::IntentControl::Desire(intent))
            .map_err(|_| Error::Busy)?;
        self.last_intent = Some(intent);
        Ok(())
    }
    /// Explicit compiler/setup refusal; Busy retains the caller's unsent refusal.
    /// A stale or already completed initial barrier cannot be released by this.
    pub fn reject_initial_dsp(
        &mut self,
        revision: contract::DspRevision,
        reason: contract::DspReason,
    ) -> Result<()> {
        if !self.source_quota.initial_waiting.load(Ordering::Acquire)
            || self.latest.load(Ordering::Acquire) != revision.get()
        {
            return Err(Error::Stale);
        }
        self.intent_send
            .push(transition::IntentControl::RejectInitial(revision, reason))
            .map_err(|_| Error::Busy)?;
        self.progress.service_advance();
        Ok(())
    }
    pub fn take_source_basis(&mut self) -> Option<SourceBasis> {
        self.source_basis.pop().ok()
    }
    /// Acquire before building: one active packet plus one pending-or-returned
    /// packet, including compiler/control ownership. No Prepared permit is added.
    pub fn reserve_source_exchange(&self) -> Result<SourceExchangePermit> {
        if !self.legacy_capable {
            return Err(Error::HandoffNotReady);
        }
        transition::SourceQuota::reserve(&self.source_quota)
    }
    pub fn submit_source_exchange(
        &mut self,
        packet: Box<SourceExchangePacket>,
    ) -> std::result::Result<(), Box<SourceExchangePacket>> {
        self.invalidate_live();
        if !self.legacy_capable
            || !packet.belongs_to(&self.source_quota)
            || {
                let rejected = self.source_quota.rejected_source.load(Ordering::Acquire);
                rejected != 0 && packet.next_identity().source_generation == rejected
            }
            || self.source_send.slots() == 0
            || self.source_quota.closed.load(Ordering::Acquire)
            || (self.source_quota.ordinary.load(Ordering::Acquire)
                && packet.ordinary_scalar_cost_class().is_err())
        {
            return Err(packet);
        }
        let Ok(_publication) = self.source_quota.begin_publication() else {
            return Err(packet);
        };
        let rejected = self.source_quota.rejected_source.load(Ordering::Acquire);
        if rejected != 0 && packet.next_identity().source_generation == rejected {
            return Err(packet);
        }
        // Recheck after acquiring the fence shared with first guarded adoption.
        if self.source_quota.ordinary.load(Ordering::Acquire)
            && packet.ordinary_scalar_cost_class().is_err()
        {
            return Err(packet);
        }
        self.source_send.push(packet).map_err(|e| match e {
            rtrb::PushError::Full(v) => v,
        })
    }
    pub fn take_source_exchange_reply(&mut self) -> Option<SourceExchangeReply> {
        let value = self
            .source_replies
            .pop()
            .ok()
            .or_else(|| self.source_retired.pop().ok());
        if value.is_some() {
            self.progress.advance();
            self.progress.service_advance();
        }
        value
    }
    /// Output-only publication authenticated by the actual setup owner. No
    /// profile/descriptor/source admission or native-write receipt is granted.
    pub(crate) fn submit_master_output(
        &mut self,
        setup: InstalledOutputSetup,
        command: OutputCommand,
    ) -> std::result::Result<(), OutputCommand> {
        let valid_cost = command.plan.ordinary_cost_class().is_some_and(|cost| {
            cost.kind() == processing::eq::OrdinaryCostKind::NativeOutputNormalOrMuteV1
                && cost.precision() == setup.precision
                && cost.revision() == processing::eq::ORDINARY_COST_POLICY
                && cost.numerical_policy() == processing::eq::NUMERICAL_POLICY
                && cost.ramp_policy() == processing::eq::RAMP_POLICY
        });
        if self.installed_output != Some(setup)
            || command.output_epoch != setup.output_epoch
            || command.plan.precision() != setup.precision
            || transition::nominal_frames(setup.rate).ok() != Some(command.plan.total_frames())
            || !command
                .plan
                .target_at(command.plan.total_frames().get())
                .is_ok_and(|target| (0.0..=1.0).contains(&target))
            || !valid_cost
            || self.source_quota.closed.load(Ordering::Acquire)
            || self.output_send.slots() == 0
        {
            return Err(command);
        }
        self.submit_output(command)
    }

    pub fn submit_output(
        &mut self,
        command: OutputCommand,
    ) -> std::result::Result<(), OutputCommand> {
        self.submit_output_message(command, None)
    }
    pub(crate) fn submit_output_desire(
        &mut self,
        command: OutputCommand,
        desired_target: f64,
    ) -> std::result::Result<(), OutputCommand> {
        if !desired_target.is_finite() || !(0.0..=1.0).contains(&desired_target) {
            return Err(command);
        }
        let check = processing::eq::prepare_output_gain_ramp(
            command.plan.precision(),
            0.0,
            desired_target,
            std::num::NonZeroU32::MIN,
        );
        if !check.is_ok_and(|p| {
            p.target_at(1).ok()
                == command
                    .plan
                    .target_at(command.plan.total_frames().get())
                    .ok()
        }) {
            return Err(command);
        }
        self.submit_output_message(command, Some(desired_target))
    }
    fn submit_output_message(
        &mut self,
        command: OutputCommand,
        desired_target: Option<f64>,
    ) -> std::result::Result<(), OutputCommand> {
        self.invalidate_live();
        let Ok(_publication) = self.source_quota.begin_publication() else {
            return Err(command);
        };
        if command.revision.get() <= self.output_revision
            || self.source_quota.closed.load(Ordering::Acquire)
            || command.plan.precision() != self.output_precision
            || (self.source_quota.ordinary.load(Ordering::Acquire)
                && (command.plan.ordinary_cost_class().is_none()
                    || self
                        .source_quota
                        .output_cost_refusal
                        .load(Ordering::Acquire)
                        != 0))
        {
            return Err(command);
        }
        self.output_send
            .push(OutputMessage {
                command,
                desired_target,
            })
            .map_err(|e| match e {
                rtrb::PushError::Full(v) => v.command,
            })?;
        self.output_revision = command.revision.get();
        self.progress.service_advance();
        Ok(())
    }
    pub fn take_output_reply(&mut self) -> Option<OutputReceipt> {
        let value = self.output_replies.pop().ok();
        if value.is_some() {
            self.progress.advance();
            self.progress.service_advance();
        }
        value
    }
    /// Refusal of a numerically valid actual output reanchor outside the
    /// qualified cost class. No native span/Applied/completion is fabricated.
    /// I must observe this alongside output completions before another update.
    pub fn take_output_cost_refusal(&mut self) -> Option<std::num::NonZeroU64> {
        std::num::NonZeroU64::new(
            self.source_quota
                .output_cost_refusal
                .swap(0, Ordering::AcqRel),
        )
    }
    pub fn ordinary_scalar_guard_active(&self) -> bool {
        self.source_quota.ordinary.load(Ordering::Acquire)
    }
    /// Publish desired revision before compiler work; stale inaudible candidates
    /// cannot become active after a newer accepted intent. Never changes epochs.
    pub fn desire(&self, revision: contract::DspRevision) -> Result<()> {
        if self.latest.load(Ordering::Acquire) != revision.get() {
            self.invalidate_live_desire(revision);
        }
        self.latest
            .try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                (revision.get() >= old).then_some(revision.get())
            })
            .map(|_| ())
            .map_err(|_| Error::Stale)
    }
    /// Successful push is irrevocable. This lane needs no wake to own the work;
    /// the existing finite output wait observes it at the next service boundary.
    pub fn submit(
        &mut self,
        mut prepared: Box<Prepared>,
    ) -> std::result::Result<(), Box<Prepared>> {
        let quota = self.source_quota.clone();
        let Ok(_publication) = quota.begin_publication() else {
            return Err(prepared);
        };
        if !self.legacy_capable
            || self.send.slots() == 0
            || quota.closed.load(Ordering::Acquire)
            || {
                let rejected = quota.rejected_source.load(Ordering::Acquire);
                rejected != 0 && prepared.effective_identity().source_generation == rejected
            }
            || prepared.permit.is_some()
            || self.permits.load(Ordering::Acquire) >= 3
            || (self.source_quota.ordinary.load(Ordering::Acquire) && !prepared.ordinary_guard)
            || (prepared.ordinary_guard && prepared.ordinary_class().is_err())
        {
            return Err(prepared);
        }
        if let Some(request) = &prepared.live {
            self.live = Some((prepared.key.clone(), request.ticket.clone()));
        } else {
            self.invalidate_live();
        }
        self.permits.fetch_add(1, Ordering::AcqRel);
        if prepared
            .preparation
            .permit
            .set(self.permits.clone())
            .is_err()
        {
            self.permits.fetch_sub(1, Ordering::AcqRel);
            return Err(prepared);
        }
        let _ = prepared.preparation.progress.set(self.progress.clone());
        prepared.permit = Some(self.permits.clone());
        self.send.push(prepared).map_err(|e| match e {
            rtrb::PushError::Full(v) => v,
        })?;
        self.progress.service_advance();
        Ok(())
    }
    /// Actual successful content writes only; padding and aborted assemblies
    /// never enter this lane. Draining is progress for the next transaction.
    pub fn take_processing_reply(&mut self) -> Option<contract::ProcessingWriteObservation> {
        let value = self.processing_replies.pop().ok();
        if value.is_some() {
            self.progress.advance();
            self.progress.service_advance();
        }
        value
    }
    pub fn take_reply(&mut self) -> Option<Reply> {
        let reply = self.replies.pop().ok()?;
        self.progress.advance();
        self.progress.service_advance();
        #[cfg(test)]
        self.probe_taken(reply.receipt, reply.retired.is_some());
        Some(reply)
    }
    /// Includes submitted descriptors whose immutable view is still retained by
    /// the control owner after actual Box retirement. No unbounded view history.
    pub fn preparation_owners(&self) -> usize {
        self.permits.load(Ordering::Acquire)
    }
}
enum Scratch {
    F32 {
        input: Box<[f32]>,
        output: Box<[f32]>,
        old_output: Box<[f32]>,
        new_output: Box<[f32]>,
        history: Box<[f32]>,
    },
    F64 {
        input: Box<[f64]>,
        output: Box<[f64]>,
        old_output: Box<[f64]>,
        new_output: Box<[f64]>,
        history: Box<[f64]>,
    },
}
/// Frozen schedule bound: four acceptance families per canonical region plus
/// one source event, four possible descriptor returns and four terminal replies.
/// Reservations include retained unflushed cells; arithmetic slice count adds no
/// adoption/event budget. Ownership returns follow their successful receipts.
struct Staged {
    reply: Reply,
    adoption: Option<u64>,
}
const MAX_PROCESSING_REGIONS: usize = 9;
const MAX_PROCESSING_OWNERS: usize = 6;
const MAX_PROCESSING_RETURNS: usize = 4;
const MAX_STAGED: usize = 4 * MAX_PROCESSING_REGIONS + 1 + 4 + 4;
const REPLY_CELLS: usize = MAX_STAGED + 1;
#[derive(Clone, Copy)]
struct ProcessingBinding {
    intent: contract::ProcessingIntent,
    representation: contract::RepresentationIncarnation,
    source_binding: contract::SourceBindingSerial,
    mode: contract::ProcessingMode,
}
/// Immutable arithmetic recurrence identity for T's canonical region ledger.
/// Equal phase labels alone are insufficient; origin, total and owners match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::playback::typed_transport) struct NativeRegionStamp {
    pub processing_owner: contract::DescriptorOwner,
    pub predecessor: Option<contract::DescriptorOwner>,
    pub phase: contract::ProcessingSpanPhase,
    pub processing_origin: Option<(u64, u32)>,
    pub source_origin: Option<(u64, u32)>,
    pub master_revision: Option<std::num::NonZeroU64>,
    pub master_incarnation: Option<contract::MasterIncarnationId>,
    pub master_origin: Option<(u64, u32)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::playback::typed_transport) struct NativeRegion {
    pub observation: contract::ProcessingWriteObservation,
    pub recurrence: NativeRegionStamp,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::playback::typed_transport) enum NativeCanonicalStamp {
    Processing(NativeProcessingStamp),
    Dry {
        incarnation: Option<worker::WorkerIncarnation>,
        supplied: pcm::Representation,
        policy: pcm::PrecisionPolicy,
        bypass: bool,
        gain: u64,
        muted: bool,
        master_revision: Option<std::num::NonZeroU64>,
        master_incarnation: Option<contract::MasterIncarnationId>,
        master_origin: Option<(u64, u32)>,
    },
}
impl NativeCanonicalStamp {
    #[cfg(test)]
    pub(in crate::playback::typed_transport) fn processing(
        &self,
    ) -> Option<&NativeProcessingStamp> {
        match self {
            Self::Processing(stamp) => Some(stamp),
            Self::Dry { .. } => None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::playback::typed_transport) struct NativeProcessingStamp {
    pub intent: contract::ProcessingIntent,
    pub representation: contract::RepresentationIncarnation,
    pub source_binding: contract::SourceBindingSerial,
    pub precision: pcm::Precision,
    pub recurrence: NativeRegionStamp,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::playback::typed_transport) struct NativeSliceReservation {
    pub content: contract::ContentWriteSpan,
    pub slot_offset: usize,
    pub frames: usize,
    pub supplied: pcm::Representation,
    pub stamp: NativeCanonicalStamp,
}
pub(in crate::playback::typed_transport) type NativeSliceExecutor<'a> =
    dyn FnMut(&mut [u8]) -> Result<pcm::PackStats> + 'a;
pub(in crate::playback::typed_transport) type NativeSliceSink<'a> =
    dyn FnMut(NativeSliceReservation, &mut NativeSliceExecutor<'_>) -> Result<pcm::PackStats> + 'a;
#[derive(Clone, Copy, PartialEq, Eq)]
struct ProcessingAcceptanceStamp {
    identity: pcm::Identity,
    intent: contract::ProcessingIntent,
    representation: contract::RepresentationIncarnation,
    source_binding: contract::SourceBindingSerial,
    recurrence: NativeRegionStamp,
}
impl ProcessingAcceptanceStamp {
    fn new(
        observation: contract::ProcessingWriteObservation,
        recurrence: NativeRegionStamp,
    ) -> Self {
        Self {
            identity: observation.content().identity(),
            intent: observation.intent(),
            representation: observation.representation(),
            source_binding: observation.source_binding(),
            recurrence,
        }
    }
}
struct NativeRenderTransaction {
    extent: contract::NativeTransactionExtent,
    next_physical: u64,
    selected: bool,
    source_request: Option<SourceExchangeRequest>,
    latest_revision: u64,
    ready: bool,
    accepted_total: u64,
    /// Full reservation permits new owners/commands. An admitted general bank
    /// may keep producing unchanged audio while the control consumer drains.
    adoption: bool,
    source_transition: Option<(pcm::Identity, pcm::Identity)>,
}

/// Staged DSP evolution is deliberately separate from successful native writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransitionProgress {
    pub revision: contract::DspRevision,
    pub staged_frames: u32,
    pub accepted_frames: u32,
}

fn stage_event(staged: &mut [Option<Staged>; MAX_STAGED], len: &mut usize, event: Staged) {
    debug_assert!(*len < MAX_STAGED);
    staged[*len] = Some(event);
    *len += 1;
}
pub struct Facade {
    legacy_capable: bool,
    progress: Arc<RenderProgress>,
    cutover_receive: Consumer<Arc<contract::RepresentationCutover>>,
    cutover_returns: Producer<Arc<contract::RepresentationCutover>>,
    cutover: Option<Arc<contract::RepresentationCutover>>,
    cutover_crossed: bool,
    cutover_barrier: Arc<AtomicUsize>,
    cutover_armed: Arc<AtomicBool>,
    transaction: Option<NativeRenderTransaction>,
    pack_incarnation: Option<worker::WorkerIncarnation>,
    last_transaction: Option<contract::NativeTransactionId>,
    poisoned: bool,
    processing_send: Producer<contract::ProcessingWriteObservation>,
    processing_receive: Consumer<Box<ProcessingPrepared>>,
    processing_return_send: Producer<ProcessingReturn>,
    processing_basis_send: Producer<ProcessingRunningBasis>,
    processing_basis_last: Option<ProcessingBasisFingerprint>,
    processing_basis_sequence: u64,
    processing_basis_transaction: Option<contract::NativeTransactionId>,
    processing_preparation_send: Producer<ProcessingPreparationBasis>,
    processing_preparation_last:
        Option<(ProcessingBasisFingerprint, ProcessingPreparationEvidence)>,
    processing_preparation_sequence: u64,
    processing_preparation_worker: Option<worker::WorkerIncarnation>,
    source_wait: bool,
    processing_retirement_receive: Consumer<ProcessingRetirementRequest>,
    processing_retirement_send: Producer<ProcessingRetirementReply>,
    processing_retirement_held: Option<ProcessingRetirementRequest>,
    processing_last_receipt: Option<ProcessingAcceptanceStamp>,
    master_last_receipt: Option<contract::MasterIncarnation>,
    processing_source_receive: Consumer<Box<ProcessingSourceReplacement>>,
    processing_source_return_send: Producer<Box<ProcessingSourceReplacement>>,
    processing_source: Option<Box<ProcessingSourceReplacement>>,
    processing_source_staged: bool,
    master_send: Producer<MasterWriteReceipt>,
    master_staged: [Option<MasterWriteReceipt>; MAX_PROCESSING_REGIONS],
    master_serial: u64,
    processing_active: Option<Box<ProcessingPrepared>>,
    processing_waiting: Option<Box<ProcessingPrepared>>,
    processing_next: Option<Box<ProcessingPrepared>>,
    processing_retired: [Option<ProcessingReturn>; MAX_PROCESSING_RETURNS],
    processing_retired_len: usize,
    processing_fade: Option<ProcessingFade>,
    processing_staged: [Option<contract::ProcessingWriteObservation>; MAX_PROCESSING_REGIONS],
    processing_len: usize,
    native_regions: [Option<NativeRegion>; MAX_PROCESSING_REGIONS],
    live_buffer_frames: usize,
    live_tuple: Tuple,
    #[cfg(test)]
    probe: Option<select_probe::ProducerTrace>,
    #[cfg(test)]
    probe_frame: u64,
    #[cfg(test)]
    probe_frames: usize,
    #[cfg(test)]
    probe_room: std::cell::Cell<Option<(usize, usize, usize)>>,
    #[cfg(test)]
    source_commit_gate: Option<Arc<crate::playback::test_hooks::Gate>>,
    receive: Consumer<Box<Prepared>>,
    replies: Producer<Reply>,
    latest: Arc<AtomicU64>,
    active: Option<Box<Prepared>>,
    waiting: Option<Box<Prepared>>,
    cleanup_return: Option<Reply>,
    second: Option<Box<Prepared>>,
    topology: topology::Runtime,
    scratch: Scratch,
    alternate_scratch: Scratch,
    window_frames: usize,
    history_cursor: usize,
    history_frames: usize,
    history_total: u64,
    staged: [Option<Staged>; MAX_STAGED],
    staged_len: usize,
    staged_accepted: bool,
    adoption: u64,
    applied: bool,
    accepted_frames: u64,
    charged_bytes: usize,
    baseline_submitted: bool,
    staged_frames: usize,
    ramping: bool,
    ramp_offset: u32,
    accepted_ramp_frames: u32,
    gain_pending: bool,
    gain_curve: Option<processing::eq::GainRampPlan>,
    output: OutputRuntime,
    sources: transition::SourceRuntime,
}
/// Requested allocator layouts for the pinned rtrb 0.3.2 construction. Each
/// non-ZST queue owns one Vec payload and one Arc<RingBuffer<T>> allocation;
/// producer/consumer fields retain these originals and are not extra backends.
#[derive(Clone, Copy, Debug, serde::Serialize)]
struct RingAllocation {
    lane: &'static str,
    payload_type: &'static str,
    capacity: usize,
    payload_bytes: usize,
    payload_alignment: usize,
    backend_bytes: usize,
    backend_alignment: usize,
}
fn ring_allocation<T>(lane: &'static str, capacity: usize) -> Result<RingAllocation> {
    let payload = std::alloc::Layout::array::<T>(capacity).map_err(|_| Error::Capacity)?;
    // std ArcInner is repr(C): strong, weak, data. Layout::extend accounts for
    // rtrb's cache-line alignment before data, and pad_to_align its final size.
    // The focused allocator control checks this against the original Arc new.
    let (backend, _) = std::alloc::Layout::new::<[AtomicUsize; 2]>()
        .extend(std::alloc::Layout::new::<RingBuffer<T>>())
        .map_err(|_| Error::Capacity)?;
    let backend = backend.pad_to_align();
    Ok(RingAllocation {
        lane,
        payload_type: std::any::type_name::<T>(),
        capacity,
        payload_bytes: payload.size(),
        payload_alignment: payload.align(),
        backend_bytes: backend.size(),
        backend_alignment: backend.align(),
    })
}
// One catalog also drives the exact allocator control. These are the 21
// constructions in reserve_for, including intentionally retained legacy lanes.
macro_rules! render_ring_catalog {
    ($emit:ident) => {
        $emit! {
            ("legacy_prepare", Box<Prepared>, 1),
            ("legacy_reply", Reply, REPLY_CELLS),
            ("processing_write", contract::ProcessingWriteObservation, MAX_PROCESSING_REGIONS + 1),
            ("processing_prepare", Box<ProcessingPrepared>, 1),
            ("processing_return", ProcessingReturn, MAX_PROCESSING_RETURNS),
            ("running_basis", ProcessingRunningBasis, 1),
            ("preparation_basis", ProcessingPreparationBasis, 1),
            ("retirement_request", ProcessingRetirementRequest, 1),
            ("retirement_reply", ProcessingRetirementReply, 1),
            ("source_prepare", Box<ProcessingSourceReplacement>, 1),
            ("source_return", Box<ProcessingSourceReplacement>, 1),
            ("master_write", MasterWriteReceipt, MAX_PROCESSING_REGIONS + 1),
            ("cutover", Arc<contract::RepresentationCutover>, 1),
            ("cutover_return", Arc<contract::RepresentationCutover>, 1),
            ("output_command", OutputMessage, 1),
            ("output_reply", OutputReceipt, 1),
            ("legacy_source", Box<SourceExchangePacket>, 1),
            ("legacy_source_reply", SourceExchangeReply, 1),
            ("legacy_source_retired", SourceExchangeReply, 1),
            ("legacy_source_basis", SourceBasis, 1),
            ("intent", transition::IntentControl, 1)
        }
    };
}
fn render_ring_allocations() -> Result<[RingAllocation; 21]> {
    macro_rules! rows {
        ($(($name:literal, $ty:ty, $capacity:expr)),* $(,)?) => {
            Ok([$(ring_allocation::<$ty>($name, $capacity)?),*])
        };
    }
    render_ring_catalog!(rows)
}
fn render_ring_bytes() -> Result<(usize, usize)> {
    render_ring_allocations()?
        .iter()
        .try_fold((0usize, 0usize), |(payload, backend), ring| {
            Ok((
                payload
                    .checked_add(ring.payload_bytes)
                    .ok_or(Error::Capacity)?,
                backend
                    .checked_add(ring.backend_bytes)
                    .ok_or(Error::Capacity)?,
            ))
        })
}
// Payloads previously charged inside the compatibility owner allowance. Keep
// its packet owners, held replies/bases/control and quota; move only these
// actual queue slots to the typed catalog above.
const LEGACY_RING_PAYLOAD_CREDIT: usize = 2 * std::mem::size_of::<SourceExchangeReply>()
    + std::mem::size_of::<SourceBasis>()
    + std::mem::size_of::<transition::IntentControl>();

/// Original output-owner diagnostic only; bounded Copy values contain no
/// payload owner, mutation, grant or native-write/retirement authority.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct StartupRenderDiagnostic {
    pub(crate) poisoned: bool,
    pub(crate) initial_waiting: bool,
    pub(crate) preparation_worker: Option<worker::WorkerIncarnation>,
    pub(crate) latest_revision: u64,
    pub(crate) desired: Option<contract::ProcessingIntent>,
    pub(crate) active: Option<(
        pcm::Identity,
        contract::ProcessingIntent,
        contract::RepresentationIncarnation,
        contract::SourceBindingSerial,
    )>,
    pub(crate) waiting: bool,
    pub(crate) queued: bool,
    pub(crate) transaction: Option<(contract::NativeTransactionExtent, bool, bool, bool, u64)>,
    pub(crate) accepted_frames: u64,
    pub(crate) staged_frames: usize,
    pub(crate) processing_regions: usize,
    pub(crate) source_wait: bool,
    pub(crate) cutover_barrier: usize,
    pub(crate) cutover_armed: bool,
    pub(crate) master_offset: u32,
}

struct RequestedReservationTerms {
    window_frames: usize,
    samples: usize,
    history: usize,
    compiler_setup_bytes: usize,
    ring_payload_bytes: usize,
    ring_backend_bytes: usize,
    descriptor_owner_bytes: usize,
    charged_bytes: usize,
}

impl Facade {
    /// Call only from the existing original output owner, for a bounded test
    /// observation at its actual wait predicate. No Arc or channel is consumed.
    #[cfg(test)]
    pub(crate) fn startup_diagnostic(&self) -> StartupRenderDiagnostic {
        StartupRenderDiagnostic {
            poisoned: self.poisoned,
            initial_waiting: self.sources.quota.initial_waiting.load(Ordering::Acquire),
            preparation_worker: self.processing_preparation_worker,
            latest_revision: self.latest.load(Ordering::Acquire),
            desired: self.sources.desired_processing,
            active: self.processing_active.as_ref().map(|bank| {
                (
                    bank.view.key.dsp().identity,
                    bank.binding.intent,
                    bank.binding.representation,
                    bank.binding.source_binding,
                )
            }),
            waiting: self.processing_waiting.is_some(),
            queued: !self.processing_receive.is_empty(),
            transaction: self.transaction.as_ref().map(|txn| {
                (
                    txn.extent,
                    txn.adoption,
                    txn.selected,
                    txn.ready,
                    txn.next_physical,
                )
            }),
            accepted_frames: self.accepted_frames,
            staged_frames: self.staged_frames,
            processing_regions: self.processing_len,
            source_wait: self.source_wait,
            cutover_barrier: self.cutover_barrier.load(Ordering::Acquire),
            cutover_armed: self.cutover_armed.load(Ordering::Acquire),
            master_offset: self.output.offset,
        }
    }
    #[allow(clippy::too_many_arguments)] // Same immutable physical slice contract.
    fn pack_output_only(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
        encoding: pcm::Encoding,
        out: &mut [u8],
        physical_start: u64,
    ) -> Result<pcm::PackStats> {
        let meta = slot.meta.ok_or(Error::Invariant)?;
        let channels = meta.layout.channels();
        if self.output.held_unity()? && slot.bypass && matches!(slot.data, Data::I32(_)) {
            self.output.note(physical_start, frames)?;
            let stats = slot.pack(offset, frames, pcm::Gain::new(1.0, false)?, encoding, out)?;
            self.staged_frames += frames;
            return Ok(stats);
        }
        let mut done = 0;
        let mut stats = pcm::PackStats::default();
        while done < frames {
            let n = (frames - done)
                .min(self.window_frames)
                .min(self.output.limit());
            let count = n * channels;
            let range = (offset + done) * channels..(offset + done + n) * channels;
            let dest = &mut out[done * channels * encoding.bytes()..][..count * encoding.bytes()];
            macro_rules! pack {
                ($input:expr, $output:expr, $ty:ty, $variant:ident) => {{
                    match &slot.data {
                        Data::$variant(v) => $output[..count].copy_from_slice(&v[range.clone()]),
                        Data::I32(v) => {
                            let pcm::Representation::I32 { valid_bits } = slot.rep else {
                                return Err(Error::Invariant);
                            };
                            pcm::integer_to_float(
                                pcm::PcmView::new(
                                    pcm::Samples::Interleaved(&v[range.clone()]),
                                    n,
                                    meta.layout,
                                )?,
                                valid_bits,
                                slot.policy,
                                &mut $input[..count],
                            )?;
                            $output[..count].copy_from_slice(&$input[..count]);
                        }
                        _ => return Err(Error::Dsp(DspError::Precision)),
                    }
                    output_apply!(
                        self.output,
                        $output,
                        count,
                        channels,
                        n,
                        physical_start + done as u64,
                        $ty,
                        $variant
                    );
                    pcm::pack_float(
                        pcm::PcmView::new(
                            pcm::Samples::Interleaved(&$output[..count]),
                            n,
                            meta.layout,
                        )?,
                        encoding,
                        pcm::Gain::new(1.0 as $ty, false)?,
                        meta.active_channels,
                        dest,
                    )?
                }};
            }
            let part = match &mut self.scratch {
                Scratch::F32 { input, output, .. } => pack!(input, output, f32, F32),
                Scratch::F64 { input, output, .. } => pack!(input, output, f64, F64),
            };
            stats.samples += part.samples;
            stats.clipped += part.clipped;
            done += n;
        }
        self.staged_frames += frames;
        Ok(stats)
    }
    // Single source for constructor arithmetic and diagnostic reporting. No
    // allocation, owner creation or admission-policy change occurs here.
    fn requested_reservation_terms(
        tuple: Tuple,
        frames: usize,
        precision: pcm::Precision,
        native_bytes: usize,
    ) -> Result<RequestedReservationTerms> {
        Self::requested_reservation_terms_for(tuple, frames, precision, native_bytes, true)
    }
    fn requested_reservation_terms_for(
        tuple: Tuple,
        frames: usize,
        precision: pcm::Precision,
        native_bytes: usize,
        legacy_history: bool,
    ) -> Result<RequestedReservationTerms> {
        let window_frames = frames.min(256).min(processing::eq::MAX_HORIZON);
        let history_frames = if legacy_history {
            (tuple.rate() as usize * 32 / 1000).min(4096)
        } else {
            0
        };
        let channels = tuple.layout().channels();
        let samples = window_frames.checked_mul(channels).ok_or(Error::Capacity)?;
        // Actual scratch is four reusable arithmetic windows per precision,
        // independent of the full native transaction extent. T separately owns
        // and charges the complete native/prepared staging allocations.
        let history = history_frames
            .checked_mul(channels)
            .ok_or(Error::Capacity)?;
        // Both native typed scratch incarnations coexist through a successor
        // or worker cutover. All five arrays are charged at their actual widths.
        let _initial_precision = precision;
        let width = 4 + 8;
        let compiler_setup_bytes =
            processing::eq::DspCompiler::cache_bytes_for_retained_banks(MAX_PROCESSING_OWNERS)
                .map_err(Error::Dsp)?;
        let legacy_owner_bytes = std::mem::size_of::<Prepared>()
            + std::mem::size_of::<PreparationView>()
            + std::mem::size_of::<CompiledDsp>()
            + 2 * std::mem::size_of::<transition::Plan>()
            + 2 * std::mem::size_of::<contract::DspKey>()
            + 8 * contract::MAX_OBJECT_KEY_BYTES
            + 64;
        let general_owner_bytes = std::mem::size_of::<ProcessingPrepared>()
            + std::mem::size_of::<ProcessingPreparationView>()
            + std::mem::size_of::<DspState>()
            + std::mem::size_of::<CompiledDsp>()
            + processing::eq::GainRampPlan::BYTES
            + contract::MAX_OBJECT_KEY_BYTES
            + 128;
        // The immutable general route refuses legacy owners at ingress and
        // packing. Its six physical cells therefore reserve general owners;
        // compatibility construction still reserves the larger possible owner.
        let descriptor_owner_bytes = if legacy_history {
            legacy_owner_bytes.max(general_owner_bytes)
        } else {
            general_owner_bytes
        };
        let (ring_payload_bytes, ring_backend_bytes) = render_ring_bytes()?;
        let charged_bytes = (samples.checked_mul(4).ok_or(Error::Capacity)? + history)
            .checked_mul(width)
            .and_then(|n| n.checked_add(native_bytes))
            .and_then(|n| n.checked_add(MAX_PROCESSING_OWNERS * descriptor_owner_bytes))
            .and_then(|n| n.checked_add(ring_payload_bytes))
            .and_then(|n| n.checked_add(ring_backend_bytes))
            .and_then(|n| n.checked_add(compiler_setup_bytes))
            .and_then(|n| {
                n.checked_add(
                    transition::SourceRuntime::RESERVATION_BYTES - LEGACY_RING_PAYLOAD_CREDIT,
                )
            })
            .and_then(|n| {
                n.checked_add(
                    std::mem::size_of::<LiveFence>()
                        + 64
                        + std::mem::size_of::<live_reservation::LiveRequest>()
                        + 64
                        + std::mem::size_of::<contract::DspKey>()
                        + contract::MAX_OBJECT_KEY_BYTES
                        + std::mem::size_of::<Self>()
                        + 128
                        + std::mem::size_of::<ProcessingSourceCancelState>()
                        + 2 * std::mem::size_of::<usize>()
                        + 128
                        + std::mem::size_of::<ProcessingSourceReplacement>()
                        + processing::ConversionFacts::BYTES
                        + 128
                        + std::mem::size_of::<AtomicBool>()
                        + std::mem::size_of::<AtomicUsize>()
                        + 64
                        + std::mem::size_of::<WorkerCutoverLane>()
                        + 64
                        + 3 * std::mem::size_of::<RenderProgress>()
                        + 3 * 64
                        + std::mem::size_of::<AtomicBool>()
                        + 64
                        + 2 * std::mem::size_of::<Arc<contract::RepresentationCutover>>()
                        + std::mem::size_of::<contract::RepresentationCutover>()
                        + std::mem::size_of::<processing::ConversionFacts>()
                        + 128
                        + 128
                        + processing::eq::GainRampPlan::SCRATCH_BYTES
                        + processing::eq::DspState::STATE_BYTES,
                )
            })
            .ok_or(Error::Capacity)?;
        if frames == 0 || charged_bytes > 1024 * 1024 {
            return Err(Error::Capacity);
        }
        Ok(RequestedReservationTerms {
            window_frames,
            samples,
            history,
            compiler_setup_bytes,
            ring_payload_bytes,
            ring_backend_bytes,
            descriptor_owner_bytes,
            charged_bytes,
        })
    }

    /// Setup-only, actual root layouts. No ring construction or native work.
    #[cfg(test)]
    pub(crate) fn requested_channel_resource_accounting() -> Result<serde_json::Value> {
        let (payload, backend) = render_ring_bytes()?;
        Ok(serde_json::json!({
            "dependency":"rtrb 0.3.2", "rings":render_ring_allocations()?,
            "ring_count":21, "payload_bytes":payload, "backend_bytes":backend,
            "total_bytes":payload.checked_add(backend).ok_or(Error::Capacity)?,
            "allocation_calls":42, "legacy_payload_credit_bytes":LEGACY_RING_PAYLOAD_CREDIT,
            "meaning":"Requested allocator layouts, including retained compatibility queues; separate from endpoint, allocator metadata and residency. Handles retain original backend owners."
        }))
    }

    /// Requested-byte terms only; does not allocate lanes, load audio or admit EQ.
    pub fn requested_resource_accounting(
        tuple: Tuple,
        frames: usize,
        precision: pcm::Precision,
        native_bytes: usize,
    ) -> Result<serde_json::Value> {
        let terms = Self::requested_reservation_terms(tuple, frames, precision, native_bytes)?;
        Ok(serde_json::json!({
            "layout_graph":if cfg!(test) {"test"} else {"normal"},
            "rate":tuple.rate(),"channels":tuple.layout().channels(),
            "buffer_frames":frames,"precision":format!("{precision:?}"),
            "native_staging_bytes":native_bytes,"window_frames":terms.window_frames,
            "window_samples":terms.samples,"history_samples":terms.history,
            "compiler_retained_banks":MAX_PROCESSING_OWNERS,"compiler_setup_bytes":terms.compiler_setup_bytes,"ring_payload_bytes":terms.ring_payload_bytes,"ring_backend_bytes":terms.ring_backend_bytes,"descriptor_owner_bytes_each":terms.descriptor_owner_bytes,"charged_bytes":terms.charged_bytes,"constructor_ceiling_bytes":1024*1024,
            "prepared_layout_bytes":std::mem::size_of::<Prepared>(),
            "preparation_view_layout_bytes":std::mem::size_of::<PreparationView>(),
            "facade_layout_bytes":std::mem::size_of::<Self>(),"port_layout_bytes":std::mem::size_of::<Port>(),
            "live_request_layout_bytes":std::mem::size_of::<live_reservation::LiveRequest>(),
            "live_ticket_layout_bytes":std::mem::size_of::<LiveTicket>(),
            "live_fence_payload_bytes":std::mem::size_of::<LiveFence>(),
            "live_fence_allowance_bytes":std::mem::size_of::<LiveFence>()+64,
            "meaning":"Same conservative arithmetic as Facade construction; I/R LiveFence allowances overlap one shared allocation. No residency or positive admission claim."
        }))
    }

    pub(crate) fn requested_general_resource_accounting(
        tuple: Tuple,
        frames: usize,
        precision: pcm::Precision,
        native_bytes: usize,
    ) -> Result<serde_json::Value> {
        let terms =
            Self::requested_reservation_terms_for(tuple, frames, precision, native_bytes, false)?;
        Ok(
            serde_json::json!({"purpose":"independent processing; no legacy replay", "rate":tuple.rate(),"channels":tuple.layout().channels(),"buffer_frames":frames,
            "compiler_retained_banks":MAX_PROCESSING_OWNERS,"compiler_setup_bytes":terms.compiler_setup_bytes,"ring_payload_bytes":terms.ring_payload_bytes,"ring_backend_bytes":terms.ring_backend_bytes,"descriptor_owner_bytes_each":terms.descriptor_owner_bytes,"charged_bytes":terms.charged_bytes,"constructor_ceiling_bytes":1024*1024,"window_frames":terms.window_frames,"window_samples":terms.samples,"history_samples":terms.history,
            "native_staging_bytes":native_bytes,"maximum_descriptor_cells":MAX_PROCESSING_OWNERS,"independent_return_cells":MAX_PROCESSING_RETURNS,"source_packet_bytes":ProcessingSourceReplacement::INLINE_BYTES,
            "facts_bytes":processing::ConversionFacts::BYTES,"prepared_bytes":std::mem::size_of::<ProcessingPrepared>(),"view_bytes":std::mem::size_of::<ProcessingPreparationView>(),"facade_bytes":std::mem::size_of::<Self>()}),
        )
    }
    #[cfg(test)]
    pub(crate) fn resource_control_constructor_charge(
        tuple: Tuple,
        frames: usize,
        precision: pcm::Precision,
        native_bytes: usize,
    ) -> Result<usize> {
        let (facade, port) = Self::reserve(tuple, frames, precision, native_bytes)?;
        let charge = facade.charged_bytes();
        drop(port);
        drop(facade);
        Ok(charge)
    }

    /// Setup-only reservation. Includes six physical descriptor owners, the
    /// retained return lanes, compiler cache, lane backends, typed scratch and
    /// existing native staging against the unchanged 1 MiB staging ceiling.
    /// Full worker/compiler/graph aggregate and service budgets remain unadmitted.
    pub(super) fn reserve(
        tuple: Tuple,
        frames: usize,
        precision: pcm::Precision,
        native_bytes: usize,
    ) -> Result<(Self, Port)> {
        Self::reserve_for(tuple, frames, precision, native_bytes, true)
    }
    /// Dedicated independent payload setup. No topology replay is possible and
    /// no raw history allocation is retained; all typed scratch/returns remain.
    pub(in crate::playback::typed_transport) fn reserve_general(
        tuple: Tuple,
        frames: usize,
        precision: pcm::Precision,
        native_bytes: usize,
    ) -> Result<(Self, Port)> {
        Self::reserve_for(tuple, frames, precision, native_bytes, false)
    }
    fn reserve_for(
        tuple: Tuple,
        frames: usize,
        precision: pcm::Precision,
        native_bytes: usize,
        legacy_capable: bool,
    ) -> Result<(Self, Port)> {
        let RequestedReservationTerms {
            window_frames,
            samples,
            history,
            charged_bytes,
            ..
        } = Self::requested_reservation_terms_for(
            tuple,
            frames,
            precision,
            native_bytes,
            legacy_capable,
        )?;
        let scratch = match precision {
            pcm::Precision::F32 => Scratch::F32 {
                input: zeroed(samples)?,
                output: zeroed(samples)?,
                old_output: zeroed(samples)?,
                new_output: zeroed(samples)?,
                history: zeroed(history)?,
            },
            pcm::Precision::F64 => Scratch::F64 {
                input: zeroed(samples)?,
                output: zeroed(samples)?,
                old_output: zeroed(samples)?,
                new_output: zeroed(samples)?,
                history: zeroed(history)?,
            },
        };
        let alternate_scratch = match precision {
            pcm::Precision::F64 => Scratch::F32 {
                input: zeroed(samples)?,
                output: zeroed(samples)?,
                old_output: zeroed(samples)?,
                new_output: zeroed(samples)?,
                history: zeroed(history)?,
            },
            pcm::Precision::F32 => Scratch::F64 {
                input: zeroed(samples)?,
                output: zeroed(samples)?,
                old_output: zeroed(samples)?,
                new_output: zeroed(samples)?,
                history: zeroed(history)?,
            },
        };
        let (send, receive) = RingBuffer::new(1);
        let (replies, reply_receive) = RingBuffer::new(REPLY_CELLS);
        let (processing_send, processing_replies) = RingBuffer::new(MAX_PROCESSING_REGIONS + 1);
        let (processing_prepare, processing_receive) = RingBuffer::new(1);
        let (processing_return_send, processing_returns) = RingBuffer::new(MAX_PROCESSING_RETURNS);
        let (processing_basis_send, processing_basis) = RingBuffer::new(1);
        let (processing_preparation_send, processing_preparation_basis) = RingBuffer::new(1);
        let (processing_retirement_prepare, processing_retirement_receive) = RingBuffer::new(1);
        let (processing_retirement_send, processing_retirement_replies) = RingBuffer::new(1);
        let (processing_source_send, processing_source_receive) = RingBuffer::new(1);
        let (processing_source_return_send, processing_source_returns) = RingBuffer::new(1);
        let processing_source_occupied = Arc::new(AtomicBool::new(false));
        let (master_send, master_replies) = RingBuffer::new(MAX_PROCESSING_REGIONS + 1);
        let (cutover_send, cutover_receive) = RingBuffer::new(1);
        let (cutover_return_send, cutover_returns) = RingBuffer::new(1);
        let cutover_barrier = Arc::new(AtomicUsize::new(0));
        let cutover_armed = Arc::new(AtomicBool::new(false));
        let (output_send, output_receive) = RingBuffer::new(1);
        let (output_replies, output_reply_receive) = RingBuffer::new(1);
        let (source_send, source_receive) = RingBuffer::new(1);
        let (source_reply_send, source_replies) = RingBuffer::new(1);
        let (source_retire_send, source_retired) = RingBuffer::new(1);
        let (source_basis_send, source_basis) = RingBuffer::new(1);
        let (intent_send, intent_receive) = RingBuffer::new(1);
        let source_quota = Arc::new(transition::SourceQuota::new());
        let latest = Arc::new(AtomicU64::new(0));
        let progress = Arc::new(RenderProgress::default());
        let _ = progress.service.set(Arc::new(RenderProgress::default()));
        let _ = progress.cutover.set(Arc::new(RenderProgress::default()));
        let permits = Arc::new(AtomicUsize::new(0));
        Ok((
            Self {
                legacy_capable,
                progress: progress.clone(),
                cutover_receive,
                cutover_returns: cutover_return_send,
                cutover: None,
                cutover_crossed: false,
                cutover_barrier: cutover_barrier.clone(),
                cutover_armed: cutover_armed.clone(),
                transaction: None,
                pack_incarnation: None,
                last_transaction: None,
                poisoned: false,
                processing_send,
                processing_receive,
                processing_return_send,
                processing_basis_send,
                processing_basis_last: None,
                processing_basis_sequence: 0,
                processing_basis_transaction: None,
                processing_preparation_send,
                processing_preparation_last: None,
                processing_preparation_sequence: 0,
                processing_preparation_worker: None,
                source_wait: false,
                processing_retirement_receive,
                processing_retirement_send,
                processing_retirement_held: None,
                processing_last_receipt: None,
                master_last_receipt: None,
                processing_source_receive,
                processing_source_return_send,
                processing_source: None,
                processing_source_staged: false,
                master_send,
                master_staged: [None; MAX_PROCESSING_REGIONS],
                master_serial: 0,
                processing_active: None,
                processing_waiting: None,
                processing_next: None,
                processing_retired: [const { None }; MAX_PROCESSING_RETURNS],
                processing_retired_len: 0,
                processing_fade: None,
                processing_staged: [None; MAX_PROCESSING_REGIONS],
                processing_len: 0,
                native_regions: [None; MAX_PROCESSING_REGIONS],
                live_buffer_frames: frames,
                live_tuple: tuple,
                #[cfg(test)]
                probe: None,
                #[cfg(test)]
                probe_frame: 0,
                #[cfg(test)]
                probe_frames: 0,
                #[cfg(test)]
                probe_room: std::cell::Cell::new(None),
                #[cfg(test)]
                source_commit_gate: None,
                receive,
                replies,
                latest: latest.clone(),
                active: None,
                waiting: None,
                cleanup_return: None,
                second: None,
                topology: topology::Runtime::default(),
                scratch,
                alternate_scratch,
                window_frames,
                history_cursor: 0,
                history_frames: 0,
                history_total: 0,
                staged: [const { None }; MAX_STAGED],
                staged_len: 0,
                staged_accepted: false,
                adoption: 0,
                applied: false,
                accepted_frames: 0,
                charged_bytes,
                baseline_submitted: false,
                staged_frames: 0,
                ramping: false,
                ramp_offset: 0,
                accepted_ramp_frames: 0,
                gain_pending: false,
                gain_curve: None,
                output: OutputRuntime {
                    receive: output_receive,
                    replies: output_replies,
                    command: None,
                    offset: 0,
                    accepted_offset: 0,
                    accepted_revision: None,
                    applied: false,
                    staged: None,
                    precision,
                    unplanned_actual: None,
                    ordinary: false,
                    incarnation: None,
                    desired_target: None,
                },
                sources: transition::SourceRuntime::new(
                    source_receive,
                    source_reply_send,
                    source_retire_send,
                    source_basis_send,
                    intent_receive,
                    source_quota.clone(),
                ),
            },
            Port {
                live: None,
                #[cfg(test)]
                probe: None,
                send,
                replies: reply_receive,
                processing_replies,
                processing_prepare,
                processing_returns,
                processing_basis,
                processing_preparation_basis,
                processing_retirement_send: processing_retirement_prepare,
                processing_retirement_replies,
                processing_source_send,
                processing_source_returns,
                processing_source_occupied,
                master_replies,
                cutover_send: Some(cutover_send),
                cutover_returns: Some(cutover_returns),
                cutover_barrier,
                cutover_armed,
                latest,
                permits,
                output_send,
                output_replies: output_reply_receive,
                output_revision: 0,
                output_precision: precision,
                source_send,
                source_replies,
                source_retired,
                source_basis,
                intent_send,
                source_quota,
                last_intent: None,
                last_processing: None,
                progress: progress.clone(),
                installed_output: None,
                legacy_capable,
            },
        ))
    }
    pub fn charged_bytes(&self) -> usize {
        self.charged_bytes
    }
    pub fn accepted_frames(&self) -> u64 {
        self.accepted_frames
    }
    pub fn output_progress(&self) -> OutputProgress {
        OutputProgress {
            staged_revision: self.output.command.map(|c| c.revision),
            staged_frames: self.output.offset,
            accepted_revision: self.output.accepted_revision,
            accepted_frames: self.output.accepted_offset,
        }
    }
    pub fn transition_progress(&self) -> Option<TransitionProgress> {
        self.active.as_ref().map(|p| TransitionProgress {
            revision: p.key.dsp_revision,
            staged_frames: self.ramp_offset,
            accepted_frames: self.accepted_ramp_frames,
        })
    }
    pub fn topology_progress(&self) -> (TopologyProgress, TopologyProgress) {
        (self.topology.staged, self.topology.accepted)
    }
    fn retire(
        &mut self,
        value: Box<Prepared>,
        state: contract::DspState,
        reason: contract::DspReason,
    ) {
        self.stage(Staged {
            reply: Reply {
                receipt: value.receipt(state, Some(reason)),
                retired: Some(value),
            },
            adoption: None,
        });
    }
    fn room(&self, events: usize) -> bool {
        #[cfg(test)]
        {
            self.probe_room.set(None);
            if self.staged_len + events > MAX_STAGED {
                return false;
            }
            let free = self.replies.slots();
            self.probe_room.set(Some((free, self.staged_len, events)));
            free > self.staged_len + events
        }
        #[cfg(not(test))]
        {
            self.staged_len + events <= MAX_STAGED
                && self.replies.slots() > self.staged_len + events
        }
    }
    fn stage(&mut self, event: Staged) {
        // Every caller checks room before advancing/adopting. The reply ring has
        // only this producer; its consumer can only increase the reserved room.
        debug_assert!(self.room(1));
        #[cfg(test)]
        self.probe_record(
            "receipt_stage",
            "NotNativeAccepted",
            1,
            Some(event.reply.receipt),
            event.reply.retired.is_some(),
        );
        stage_event(&mut self.staged, &mut self.staged_len, event);
    }
    fn active_matches(&self, meta: pcm::BlockMeta) -> Result<()> {
        if self
            .active
            .as_ref()
            .is_some_and(|p| p.effective_identity() == meta.identity)
        {
            Ok(())
        } else {
            Err(Error::HandoffNotReady)
        }
    }
    /// Original output owner: reserve once for the complete actual native
    /// extent, before processing or recycling any input. No native buffer held.
    pub(in crate::playback::typed_transport) fn begin_transaction(
        &mut self,
        extent: contract::NativeTransactionExtent,
    ) -> Result<()> {
        if self.poisoned || self.transaction.is_some() {
            return Err(Error::Invariant);
        }
        if extent.physical().frames > self.live_buffer_frames as u64
            || extent.id().output_epoch().get() == 0
            || self.last_transaction.is_some_and(|last| {
                last.output_epoch() != extent.id().output_epoch()
                    || last.device_generation() != extent.id().device_generation()
                    || last.sequence() >= extent.id().sequence()
            })
        {
            return Err(Error::Stale);
        }
        if self.staged_len != 0 || self.processing_len != 0 {
            return Err(Error::Invariant);
        }
        // Already accepted returns are independent of this transaction. Flush
        // only to the original consumer; retain every occupied cell otherwise.
        self.flush_processing_returns();
        let adoption = self.replies.slots() >= REPLY_CELLS
            && self.processing_send.slots() >= MAX_PROCESSING_REGIONS
            && (self.output.replies.slots() > 0 || self.output.applied)
            && self.output.staged.is_none()
            && self.sources.replies.slots() > 0
            && self.sources.held_reply.is_none()
            && self.processing_return_send.slots() >= MAX_PROCESSING_RETURNS
            && self.processing_source_return_send.slots() > 0
            && self.processing_retired_len == 0
            && self.master_send.slots() >= MAX_PROCESSING_REGIONS;
        // Legacy overlap has its original per-write receipt contract. General
        // mode/status emits only exact immutable-state changes, so its ongoing
        // trajectory retains the remaining reservation made at initial adoption.
        if !adoption && self.processing_active.is_none() {
            return Err(Error::Capacity);
        }
        if self.cutover_armed.load(Ordering::Acquire) {
            return Err(Error::Busy);
        }
        self.cutover_barrier
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Error::Busy)?;
        let result = self.begin_transaction_locked(extent, adoption);
        if result.is_err() {
            self.cutover_barrier.store(0, Ordering::Release);
        }
        result
    }
    fn begin_transaction_locked(
        &mut self,
        extent: contract::NativeTransactionExtent,
        adoption: bool,
    ) -> Result<()> {
        self.poll_pre_adoption_control()?;
        self.publish_processing_basis();
        self.begin()?;
        if adoption && self.cutover.is_none() && self.cutover_returns.slots() > 0 {
            self.cutover = self.cutover_receive.pop().ok();
        }
        if adoption && self.waiting.is_none() {
            self.waiting = self.receive.pop().ok();
        }
        if adoption && self.processing_waiting.is_none() {
            self.processing_waiting = self.processing_receive.pop().ok();
        }
        if adoption && self.processing_source.is_none() {
            self.processing_source = self.processing_source_receive.pop().ok();
        }
        if adoption {
            self.output
                .select(extent.id().output_epoch().get(), &self.sources.quota)?;
        }
        // Snapshot the sole source candidate while reserving; a later producer
        // publication cannot become eligible because another slice ran.
        let source_request = self
            .sources
            .candidate
            .as_ref()
            .map(|p| p.request())
            .or_else(|| self.sources.receive.peek().ok().map(|p| p.request()));
        let accepted_total = self
            .accepted_frames
            .checked_add(extent.physical().frames)
            .ok_or(Error::Capacity)?;
        self.last_transaction = Some(extent.id());
        self.transaction = Some(NativeRenderTransaction {
            extent,
            next_physical: extent.physical().start,
            selected: false,
            source_request,
            latest_revision: self.current_revision(),
            ready: false,
            accepted_total,
            adoption,
            source_transition: None,
        });
        Ok(())
    }
    fn append_transaction_slice(
        &mut self,
        meta: pcm::BlockMeta,
        physical_start: u64,
        frames: usize,
    ) -> Result<bool> {
        if self.poisoned {
            return Err(Error::Invariant);
        }
        let Some(txn) = self.transaction.as_mut() else {
            return Ok(true);
        };
        let end = physical_start
            .checked_add(frames as u64)
            .ok_or(Error::Capacity)?;
        if txn.ready
            || frames == 0
            || !txn.extent.id().matches(meta.identity)
            || physical_start != txn.next_physical
            || end > txn.extent.physical().end()?
        {
            return Err(Error::Stale);
        }
        // Coordinates advance only after this whole requested pack succeeds.
        // A reservation refusal before execute leaves the exact append retryable.
        let select = !txn.selected;
        txn.selected = true;
        Ok(select)
    }
    pub(in crate::playback::typed_transport) fn before_transaction_write(
        &mut self,
        extent: contract::NativeTransactionExtent,
    ) -> Result<()> {
        let txn = self.transaction.as_ref().ok_or(Error::Invariant)?;
        if self.poisoned
            || txn.extent != extent
            || txn.ready
            || self.staged_frames as u64 > extent.physical().frames
        {
            return Err(Error::Invariant);
        }
        self.before_source_write()?;
        if self.processing_source_staged {
            let packet = self.processing_source.as_ref().ok_or(Error::Invariant)?;
            if self.processing_source_return_send.slots() == 0
                || self.processing_active.as_ref().is_none_or(|bank| {
                    bank.view.key.dsp().identity != packet.target()
                        || bank.view.key.representation() != packet.representation
                        || bank.view.key.source_binding() != packet.binding
                })
                || self.processing_next.as_ref().is_some_and(|bank| {
                    bank.view.key.dsp().identity != packet.target()
                        || bank.view.key.representation() != packet.representation
                        || bank.view.key.source_binding() != packet.binding
                })
            {
                return Err(Error::HandoffNotReady);
            }
        }
        // Every remaining frame is T-owned classified silence, not content.
        // All local counter arithmetic and capacity checks precede native Write.
        self.accepted_frames
            .checked_add(self.staged_frames as u64)
            .ok_or(Error::Capacity)?;
        self.transaction.as_mut().unwrap().ready = true;
        Ok(())
    }
    /// Infallible local acceptance after one confirmed successful native write.
    /// T must never call this on error or uncertain native completion.
    pub(in crate::playback::typed_transport) fn commit_transaction(
        &mut self,
        extent: contract::NativeTransactionExtent,
    ) {
        let txn = self
            .transaction
            .take()
            .expect("reserved native transaction");
        assert!(txn.extent == extent && txn.ready && !self.poisoned);
        debug_assert!(self.accepted_frames <= txn.accepted_total);
        self.commit(extent.physical().frames as usize);
        let general = self.processing_active.is_some();
        for index in 0..self.processing_len {
            if let Some(receipt) = self.master_staged[index].take()
                && (!general || self.master_last_receipt != Some(receipt.incarnation))
            {
                assert!(self.master_send.push(receipt).is_ok());
                if general {
                    self.master_last_receipt = Some(receipt.incarnation);
                }
            }
            let observation = self.processing_staged[index]
                .take()
                .expect("reserved processing observation");
            let key = ProcessingAcceptanceStamp::new(
                observation,
                self.native_regions[index].unwrap().recurrence,
            );
            if !general || self.processing_last_receipt != Some(key) {
                assert!(self.processing_send.push(observation).is_ok());
                if general {
                    self.processing_last_receipt = Some(key);
                }
            }
        }
        self.processing_len = 0;
        self.native_regions.fill(None);
        self.flush_processing_returns();
        if self.processing_source_staged {
            let mut packet = self
                .processing_source
                .take()
                .expect("reserved B replacement owner");
            packet.disposition = ProcessingSourceDisposition::NativeAccepted(
                packet.staged_span.expect("accepted B content span"),
            );
            packet.cancellation.0.phase.store(3, Ordering::Release);
            assert!(self.processing_source_return_send.push(packet).is_ok());
            self.processing_source_staged = false;
        }
        if self.cutover_crossed {
            let owner = self.cutover.take().expect("staged worker cutover");
            assert!(self.cutover_returns.push(owner).is_ok());
            self.cutover_crossed = false;
        }
        self.processing_basis_transaction = Some(extent.id());
        self.publish_processing_basis();
        self.cutover_barrier.store(0, Ordering::Release);
        self.progress.cutover_advance();
        self.progress.advance();
    }
    fn poll_processing_retirement(&mut self, terminal: bool) -> Result<()> {
        if self.processing_retirement_held.is_none() {
            self.processing_retirement_held = self.processing_retirement_receive.pop().ok();
        }
        let Some(request) = self.processing_retirement_held.as_ref() else {
            return Ok(());
        };
        if self.processing_retirement_send.slots() == 0 || self.processing_return_send.slots() == 0
        {
            return Ok(());
        }
        let pointer = Arc::as_ptr(&request.view);
        if !terminal
            && self.transaction.is_some()
            && self
                .processing_next
                .as_ref()
                .is_some_and(|bank| Arc::as_ptr(&bank.view) == pointer)
        {
            // A newly requested reversal cannot mutate the current frozen leg.
            // The original request remains held until the next boundary.
            return Ok(());
        }
        let reason = request.reason;
        let disposition = if terminal {
            ProcessingRetirementDisposition::OutputRetired
        } else if self
            .processing_active
            .as_ref()
            .is_some_and(|bank| Arc::as_ptr(&bank.view) == pointer)
        {
            ProcessingRetirementDisposition::AlreadyInUse
        } else {
            let owner = if self
                .processing_waiting
                .as_ref()
                .is_some_and(|bank| Arc::as_ptr(&bank.view) == pointer)
            {
                self.processing_waiting.take()
            } else if self
                .processing_receive
                .peek()
                .ok()
                .is_some_and(|bank| Arc::as_ptr(&bank.view) == pointer)
            {
                self.processing_receive.pop().ok()
            } else if self
                .processing_next
                .as_ref()
                .is_some_and(|bank| Arc::as_ptr(&bank.view) == pointer)
                && self
                    .processing_fade
                    .as_ref()
                    .is_some_and(|fade| fade.phase == TopologyPhase::FadeOut)
            {
                let fade = self.processing_fade.as_mut().unwrap();
                let actual = fade.curve.target_at(fade.offset).map_err(Error::Dsp)?;
                fade.curve = processing::eq::prepare_output_gain_ramp(
                    fade.curve.precision(),
                    actual,
                    1.0,
                    transition::nominal_frames(self.live_tuple.rate())?,
                )
                .map_err(Error::Dsp)?;
                fade.phase = TopologyPhase::FadeIn;
                fade.offset = 0;
                fade.total = fade.curve.total_frames().get();
                fade.to = fade.from;
                self.processing_next.take()
            } else {
                None
            };
            if let Some(owner) = owner {
                if let Some(live) = &owner.live {
                    live.ticket.invalidate();
                }
                assert!(
                    self.processing_return_send
                        .push(ProcessingReturn {
                            prepared: owner,
                            reason
                        })
                        .is_ok()
                );
                ProcessingRetirementDisposition::ReturnedUnwritten
            } else {
                ProcessingRetirementDisposition::NotRetained
            }
        };
        let request = self.processing_retirement_held.take().unwrap();
        assert!(
            self.processing_retirement_send
                .push(ProcessingRetirementReply {
                    request,
                    disposition
                })
                .is_ok()
        );
        self.progress.advance();
        Ok(())
    }
    /// Call on every original output service/control turn, including a partial
    /// transaction waiting for future B. No B Slot, native write or stop needed.
    pub(in crate::playback::typed_transport) fn poll_pre_adoption_control(&mut self) -> Result<()> {
        if self.progress.any_exhausted() {
            return Err(Error::Capacity);
        }
        self.poll_processing_retirement(false)?;
        if !self.processing_source_staged && self.processing_source_return_send.slots() > 0 {
            if self.processing_source.is_none() {
                self.processing_source = self.processing_source_receive.pop().ok();
            }
            if self
                .processing_source
                .as_ref()
                .is_some_and(|packet| packet.cancellation.0.phase.load(Ordering::Acquire) == 1)
            {
                let mut packet = self.processing_source.take().unwrap();
                packet.disposition =
                    ProcessingSourceDisposition::Rejected(contract::DspReason::Stale);
                packet.cancellation.0.phase.store(3, Ordering::Release);
                assert!(self.processing_source_return_send.push(packet).is_ok());
                self.progress.advance();
            }
        }
        if let Some(worker) = self.processing_preparation_worker {
            let _ = self.publish_preparation_basis(worker)?;
        }
        Ok(())
    }
    /// True only for a rechecked source-readiness/cancellation race before any
    /// numerical executor. T retains the partial transaction and retries on the
    /// real child progress producer; numerical/legacy-plan errors are not waits.
    pub(in crate::playback::typed_transport) fn pack_waiting_for_source(&self) -> bool {
        self.source_wait && !self.poisoned
    }
    /// Publish PREPARATION authority only, authenticated by an actually issued
    /// Worker record and actually selected original render banks. It grants no
    /// native acceptance, content span, Applied result or compiler currency.
    pub(in crate::playback::typed_transport) fn publish_preparation_basis(
        &mut self,
        worker: worker::WorkerIncarnation,
    ) -> Result<bool> {
        if self.poisoned {
            return Err(Error::Canceled);
        }
        let banks = [
            self.processing_active.as_ref(),
            self.processing_next.as_ref(),
        ];
        if banks[0].is_none() {
            // This record comes from T's actual issued Ready owner (or an
            // actual Slot), never the prospective descriptor. Retain initial
            // representation authority without inventing a running basis.
            self.processing_preparation_worker = Some(worker);
            return Ok(false);
        }
        if banks.into_iter().flatten().any(|bank| {
            let binding = bank.binding();
            bank.view.key.dsp().identity != worker.identity()
                || binding.representation != worker.representation()
                || binding.source_binding != worker.source_binding()
        }) {
            return Ok(false);
        }
        self.processing_preparation_worker = Some(worker);
        if self.processing_preparation_send.slots() == 0 {
            return Ok(false);
        }
        let phase = self
            .processing_fade
            .as_ref()
            .map_or(TopologyPhase::Idle, |fade| fade.phase);
        let fingerprint = ProcessingBasisFingerprint {
            owners: banks.map(|bank| {
                bank.map(|bank| {
                    let binding = bank.binding();
                    (
                        Arc::as_ptr(&bank.view) as usize,
                        bank.view.key.dsp().identity,
                        binding.intent,
                        binding.representation,
                        binding.source_binding,
                        binding.mode,
                    )
                })
            }),
            phase,
        };
        let evidence = if let Some(txn) = self.transaction.as_ref() {
            ProcessingPreparationEvidence::Frozen {
                transaction: txn.extent.id(),
                worker,
            }
        } else {
            ProcessingPreparationEvidence::InitialPrepared(worker)
        };
        if self
            .processing_preparation_last
            .is_some_and(|(previous, _)| previous == fingerprint)
        {
            return Ok(false);
        }
        let sequence = self
            .processing_preparation_sequence
            .checked_add(1)
            .and_then(std::num::NonZeroU64::new)
            .ok_or(Error::Capacity)?;
        let owners = banks.map(|bank| {
            bank.map(|bank| {
                let binding = bank.binding();
                ProcessingRunningOwner {
                    view: bank.view.clone(),
                    identity: bank.view.key.dsp().identity,
                    intent: binding.intent,
                    representation: binding.representation,
                    source_binding: binding.source_binding,
                    mode: binding.mode,
                }
            })
        });
        assert!(
            self.processing_preparation_send
                .push(ProcessingPreparationBasis {
                    sequence,
                    evidence,
                    owners,
                    phase
                })
                .is_ok()
        );
        self.processing_preparation_sequence = sequence.get();
        self.processing_preparation_last = Some((fingerprint, evidence));
        self.progress.advance();
        Ok(true)
    }
    fn publish_processing_basis(&mut self) {
        let Some(transaction) = self.processing_basis_transaction else {
            return;
        };
        if self.processing_active.is_none() || self.processing_basis_send.slots() == 0 {
            return;
        }
        let phase = self
            .processing_fade
            .as_ref()
            .map_or(TopologyPhase::Idle, |fade| fade.phase);
        let banks = [
            self.processing_active.as_ref(),
            self.processing_next.as_ref(),
        ];
        let fingerprint = ProcessingBasisFingerprint {
            owners: banks.map(|bank| {
                bank.map(|bank| {
                    let binding = bank.binding();
                    (
                        Arc::as_ptr(&bank.view) as usize,
                        bank.view.key.dsp().identity,
                        binding.intent,
                        binding.representation,
                        binding.source_binding,
                        binding.mode,
                    )
                })
            }),
            phase,
        };
        if self.processing_basis_last == Some(fingerprint) {
            return;
        }
        let Some(next) = self
            .processing_basis_sequence
            .checked_add(1)
            .and_then(std::num::NonZeroU64::new)
        else {
            self.sources.basis_fault = Some(Error::Capacity);
            return;
        };
        let owners = banks.map(|bank| {
            bank.map(|bank| {
                let binding = bank.binding();
                ProcessingRunningOwner {
                    view: bank.view.clone(),
                    identity: bank.view.key.dsp().identity,
                    intent: binding.intent,
                    representation: binding.representation,
                    source_binding: binding.source_binding,
                    mode: binding.mode,
                }
            })
        });
        let basis = ProcessingRunningBasis {
            sequence: next,
            transaction,
            owners,
            phase,
        };
        // Sole producer checked capacity; the consumer only releases cells.
        // On an impossible Full the active banks still hold every Arc, so no
        // final numerical allocation can be destroyed on this render path.
        if self.processing_basis_send.push(basis).is_ok() {
            self.processing_basis_sequence = next.get();
            self.processing_basis_last = Some(fingerprint);
        }
    }
    fn retire_processing(
        &mut self,
        prepared: Box<ProcessingPrepared>,
        reason: contract::DspReason,
    ) {
        assert!(self.processing_retired_len < self.processing_retired.len());
        self.processing_retired[self.processing_retired_len] =
            Some(ProcessingReturn { prepared, reason });
        self.processing_retired_len += 1;
    }
    fn flush_processing_returns(&mut self) {
        let mut retained = 0;
        let mut blocked = false;
        for index in 0..self.processing_retired_len {
            if let Some(value) = self.processing_retired[index].take() {
                let value = if blocked {
                    Some(value)
                } else {
                    match self.processing_return_send.push(value) {
                        Ok(()) => None,
                        Err(rtrb::PushError::Full(value)) => {
                            blocked = true;
                            Some(value)
                        }
                    }
                };
                if let Some(value) = value {
                    self.processing_retired[retained] = Some(value);
                    retained += 1;
                }
            }
        }
        self.processing_retired_len = retained;
    }
    fn authenticate_processing_binding(
        &self,
        binding: ProcessingBinding,
        identity: pcm::Identity,
    ) -> bool {
        self.pack_incarnation.is_some_and(|worker| {
            worker.identity() == identity
                && worker.representation() == binding.representation
                && worker.source_binding() == binding.source_binding
        })
    }
    fn preserve_processing_history(old: &mut ProcessingPrepared, next: &mut ProcessingPrepared) {
        if let (
            ProcessingPayload::Filtered {
                compiled: a,
                state: old,
            },
            ProcessingPayload::Filtered {
                compiled: b,
                state: new,
            },
        ) = (&mut old.payload, &mut next.payload)
            && a.state_compatible(b)
        {
            std::mem::swap(old, new);
        }
    }
    /// Replace every bank that is actually running at B's first content, even
    /// when the one frozen processing fade is in progress. All new owners were
    /// built off render and reserved in the same descriptor ledger.
    fn select_processing_source(
        &mut self,
        meta: pcm::BlockMeta,
        representation: pcm::Representation,
        fence: Fence,
        physical: u64,
    ) -> Result<bool> {
        let Some(active) = self.processing_active.as_ref() else {
            return Ok(false);
        };
        if active.view.key.dsp().identity == meta.identity {
            return Ok(false);
        }
        let Some(packet) = self.processing_source.as_ref() else {
            return Ok(false);
        };
        if !self.transaction_adoption() {
            return Ok(false);
        }
        if self.processing_source_staged
            || packet.target() != meta.identity
            || packet.source != active.view.key.dsp().identity
            || !fence.accepts(meta.identity)
            || packet.conversion.config().output_rate != meta.rate
            || packet.conversion.config().output_layout != meta.layout
            || packet.conversion.active_channels() != meta.active_channels
            || packet.conversion.representation() != representation
            || self.pack_incarnation != Some(packet.worker)
        {
            return Err(Error::HandoffNotReady);
        }
        let active_index = packet
            .entry_for(&active.view)
            .ok_or(Error::HandoffNotReady)?;
        let next_index = self
            .processing_next
            .as_ref()
            .map(|next| packet.entry_for(&next.view).ok_or(Error::HandoffNotReady))
            .transpose()?;
        if next_index == Some(active_index) {
            return Err(Error::Invariant);
        }
        let new_active = packet.entries[active_index]
            .as_ref()
            .and_then(|e| e.replacement.as_ref())
            .ok_or(Error::HandoffNotReady)?;
        let new_next = next_index
            .map(|index| {
                packet.entries[index]
                    .as_ref()
                    .and_then(|e| e.replacement.as_ref())
                    .ok_or(Error::HandoffNotReady)
            })
            .transpose()?;
        let precision = packet.conversion.selected_precision();
        if matches!(representation, pcm::Representation::I32 { .. })
            && [Some(new_active), new_next]
                .into_iter()
                .flatten()
                .any(|bank| !matches!(bank.payload, ProcessingPayload::Dry))
        {
            return Err(Error::HandoffNotReady);
        }
        let mut projected_fade = self.processing_fade;
        if let Some(fade) = projected_fade.as_mut() {
            if fade.offset >= fade.total {
                return Err(Error::Invariant);
            }
            fade.from = packet
                .entries
                .iter()
                .flatten()
                .find(|entry| entry.owner == fade.original)
                .and_then(|entry| entry.replacement.as_ref())
                .map_or(new_active.view.mode, |bank| bank.view.mode);
            fade.to = new_next.unwrap_or(new_active).view.mode;
            if fade.curve.precision() != precision {
                let actual = fade.curve.target_at(fade.offset).map_err(Error::Dsp)?;
                let target = fade.curve.target_at(fade.total).map_err(Error::Dsp)?;
                let remaining =
                    std::num::NonZeroU32::new(fade.total - fade.offset).ok_or(Error::Invariant)?;
                fade.curve =
                    processing::eq::prepare_output_gain_ramp(precision, actual, target, remaining)
                        .map_err(Error::Dsp)?;
                fade.rise = processing::eq::prepare_output_gain_ramp(
                    precision,
                    0.0,
                    1.0,
                    fade.rise.total_frames(),
                )
                .map_err(Error::Dsp)?;
                fade.total = remaining.get();
                fade.offset = 0;
            }
        }
        // Projection is fallible, ownership replacement below is not. No old
        // accepted state is reused after a failed pack/write; abort is terminal.
        let binding = packet.binding;
        let representation = packet.representation;
        let master_id = contract::MasterIncarnationId::new(
            std::num::NonZeroU64::new(self.master_serial.checked_add(1).ok_or(Error::Capacity)?)
                .ok_or(Error::Stale)?,
        );
        match packet.cancellation.0.phase.compare_exchange(
            0,
            2,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => (),
            Err(1) => {
                self.poll_pre_adoption_control()?;
                self.source_wait = true;
                return Err(Error::HandoffNotReady);
            }
            Err(_) => return Err(Error::Invariant),
        }
        if let Some(txn) = self.transaction.as_mut() {
            if txn.source_transition.is_some() {
                return Err(Error::HandoffPhaseLimit);
            }
            txn.source_transition = Some((packet.source, meta.identity));
        }
        self.project_master(
            meta.identity,
            representation,
            binding,
            precision,
            physical,
            master_id,
        )?;
        let packet = self.processing_source.as_mut().unwrap();
        packet.entries[active_index]
            .as_mut()
            .unwrap()
            .replacement
            .as_mut()
            .unwrap()
            .reanchor_source(self.processing_active.as_ref().unwrap())?;
        if let Some(index) = next_index {
            packet.entries[index]
                .as_mut()
                .unwrap()
                .replacement
                .as_mut()
                .unwrap()
                .reanchor_source(self.processing_next.as_ref().unwrap())?;
        }
        let mut new_active = packet.entries[active_index]
            .as_mut()
            .unwrap()
            .replacement
            .take()
            .unwrap();
        Self::preserve_processing_history(
            self.processing_active.as_mut().unwrap(),
            &mut new_active,
        );
        let old_active = self.processing_active.replace(new_active).unwrap();
        let old_next = if let Some(index) = next_index {
            let mut new_next = packet.entries[index]
                .as_mut()
                .unwrap()
                .replacement
                .take()
                .unwrap();
            new_next.source_ramp.settle();
            Self::preserve_processing_history(
                self.processing_next.as_mut().unwrap(),
                &mut new_next,
            );
            self.processing_next.replace(new_next)
        } else {
            None
        };
        self.processing_fade = projected_fade;
        self.switch_scratch_precision(precision)?;
        self.retire_processing(old_active, contract::DspReason::Stale);
        if let Some(old) = old_next {
            self.retire_processing(old, contract::DspReason::Stale);
        }
        // An unsent A candidate is not a B admission. Preserve its original
        // owner/operation return; A can reprepare the explicit desire against B.
        if self
            .processing_waiting
            .as_ref()
            .is_some_and(|bank| bank.view.key.dsp().identity != meta.identity)
        {
            let waiting = self.processing_waiting.take().unwrap();
            if let Some(request) = &waiting.live {
                request.ticket.invalidate();
            }
            self.retire_processing(waiting, contract::DspReason::Stale);
        }
        self.processing_source_staged = true;
        Ok(true)
    }
    fn select_processing(
        &mut self,
        meta: pcm::BlockMeta,
        fence: Fence,
        physical: u64,
    ) -> Result<()> {
        if self.active.is_some() || self.second.is_some() {
            return Err(Error::HandoffNotReady);
        }
        let revision = self.current_revision();
        if self.processing_fade.is_some() {
            let _ = self.select_processing_live(meta, fence)?;
        }
        // Retarget only between frozen native transactions. Before zero,
        // restore the healthy old bank from its actual attenuation immediately.
        if let Some(fade) = self.processing_fade.as_mut() {
            if fade.phase == TopologyPhase::FadeOut
                && self
                    .processing_next
                    .as_ref()
                    .is_some_and(|p| p.view.key.dsp().dsp_revision.get() != revision)
            {
                let actual = fade.curve.target_at(fade.offset).map_err(Error::Dsp)?;
                let restore = processing::eq::prepare_output_gain_ramp(
                    fade.curve.precision(),
                    actual,
                    1.0,
                    transition::nominal_frames(meta.rate)?,
                )
                .map_err(Error::Dsp)?;
                fade.curve = restore;
                fade.offset = 0;
                fade.phase = TopologyPhase::FadeIn;
                fade.to = fade.from;
                let old = self.processing_next.take().ok_or(Error::Invariant)?;
                self.retire_processing(old, contract::DspReason::Stale);
            }
            return Ok(());
        }
        if !self.transaction_adoption() {
            return Ok(());
        }
        if self.select_processing_live(meta, fence)? {
            return Ok(());
        }
        let Some(candidate) = self.processing_waiting.as_ref() else {
            return Ok(());
        };
        let key = candidate.view.key.dsp();
        if key.dsp_revision.get() < revision
            && self
                .processing_active
                .as_ref()
                .is_some_and(|a| a.view.key.dsp().identity == meta.identity)
        {
            let stale = self.processing_waiting.take().ok_or(Error::Invariant)?;
            self.retire_processing(stale, contract::DspReason::Stale);
            return Ok(());
        }
        if key.identity != meta.identity {
            return Ok(());
        }
        if !fence.accepts(key.identity)
            || key.rate != meta.rate
            || key.layout != meta.layout
            || candidate.active_channels(meta.active_channels) != meta.active_channels
        {
            return Err(Error::Stale);
        }
        if self.sources.desired_processing != Some(candidate.view.key.intent())
            || key.dsp_revision.get() != self.current_revision()
        {
            return if self
                .processing_active
                .as_ref()
                .is_some_and(|a| a.view.key.dsp().identity == meta.identity)
            {
                Ok(())
            } else {
                Err(Error::HandoffNotReady)
            };
        }
        let mut next = self.processing_waiting.take().ok_or(Error::Invariant)?;
        let Some(active) = self.processing_active.as_ref() else {
            if self.baseline_submitted && !matches!(next.payload, ProcessingPayload::Dry) {
                // The output already accepted content without this initial
                // bank. Return the late plan without interrupting the stream.
                self.retire_processing(next, contract::DspReason::PrimingUnqualified);
                return Ok(());
            }
            self.switch_scratch_precision(next.view.key.dsp().precision)?;
            self.processing_active = Some(next);
            return Ok(());
        };
        if active.view.key.dsp().identity != meta.identity {
            if let Some(txn) = self.transaction.as_mut() {
                if txn.source_transition.is_some() {
                    self.processing_waiting = Some(next);
                    return Err(Error::HandoffPhaseLimit);
                }
                txn.source_transition = Some((active.view.key.dsp().identity, meta.identity));
            }
            if let Err(error) = next.reanchor_source(active) {
                self.processing_waiting = Some(next);
                return Err(error);
            }
            // Reuse history only under P's exact rounded section/precision/
            // layout/mask/internal-scale equality. A source change alone does
            // not reset a compatible filter; inserted/changed planes are fresh.
            if let (
                ProcessingPayload::Filtered { compiled: old, .. },
                ProcessingPayload::Filtered { compiled: new, .. },
            ) = (&active.payload, &next.payload)
                && old.state_compatible(new)
            {
                let ProcessingPayload::Filtered { state: old, .. } =
                    &mut self.processing_active.as_mut().unwrap().payload
                else {
                    unreachable!()
                };
                let ProcessingPayload::Filtered { state: new, .. } = &mut next.payload else {
                    unreachable!()
                };
                std::mem::swap(old, new);
            }
            // Preserve one output wire and project the actual master at B.
            let precision = next.view.key.dsp().precision;
            let serial = next.view.key.source_binding();
            let incarnation = contract::MasterIncarnationId::new(
                std::num::NonZeroU64::new(
                    self.master_serial.checked_add(1).ok_or(Error::Capacity)?,
                )
                .ok_or(Error::Stale)?,
            );
            self.project_master(
                meta.identity,
                next.view.key.representation(),
                serial,
                precision,
                physical,
                incarnation,
            )?;
            self.switch_scratch_precision(precision)?;
            let old = self
                .processing_active
                .replace(next)
                .ok_or(Error::Invariant)?;
            self.retire_processing(old, contract::DspReason::Stale);
            return Ok(());
        }
        if active.view.key == next.view.key {
            self.retire_processing(next, contract::DspReason::Stale);
            return Ok(());
        }
        let total = transition::nominal_frames(meta.rate)?;
        let out = processing::eq::prepare_output_gain_ramp(
            active.view.key.dsp().precision,
            1.0,
            0.0,
            total,
        )
        .map_err(Error::Dsp)?;
        let rise = processing::eq::prepare_output_gain_ramp(
            next.view.key.dsp().precision,
            0.0,
            1.0,
            total,
        )
        .map_err(Error::Dsp)?;
        self.processing_fade = Some(ProcessingFade {
            phase: TopologyPhase::FadeOut,
            offset: 0,
            total: total.get(),
            curve: out,
            rise,
            from: active.view.mode,
            to: next.view.mode,
            original: contract::DescriptorOwner::from_key(active.view.key.dsp()),
        });
        self.processing_next = Some(next);
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn pack_processing(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
        gain: pcm::Gain<f64>,
        encoding: pcm::Encoding,
        physical: u64,
        reserve: &mut NativeSliceSink<'_>,
    ) -> Result<pcm::PackStats> {
        let meta = slot.meta.ok_or(Error::Invariant)?;
        let channels = meta.layout.channels();
        let mut done = 0;
        let mut stats = pcm::PackStats::default();
        while done < frames {
            let active = self
                .processing_active
                .as_ref()
                .ok_or(Error::HandoffNotReady)?;
            if active.view.key.dsp().identity != meta.identity {
                return Err(Error::HandoffNotReady);
            }
            let binding = self.processing_next.as_ref().unwrap_or(active).binding();
            if !self.authenticate_processing_binding(binding, meta.identity)
                || !self.authenticate_processing_binding(active.binding(), meta.identity)
            {
                return Err(Error::HandoffNotReady);
            }
            if self.output.command.is_some() && self.output.incarnation.is_none() {
                let key = active.view.key.dsp();
                let current = active.binding();
                let precision = key.precision;
                let id = contract::MasterIncarnationId::new(
                    std::num::NonZeroU64::new(
                        self.master_serial.checked_add(1).ok_or(Error::Capacity)?,
                    )
                    .ok_or(Error::Stale)?,
                );
                self.project_master(
                    meta.identity,
                    current.representation,
                    current.source_binding,
                    precision,
                    physical + done as u64,
                    id,
                )?;
            }
            let active = self.processing_active.as_ref().ok_or(Error::Invariant)?;
            let mut n = (frames - done)
                .min(self.window_frames)
                .min(256)
                .min(active.source_ramp.remaining())
                .min(self.output.limit());
            if let ProcessingPayload::Filtered { compiled, .. } = &active.payload {
                n = n.min(compiled.horizon());
            }
            let mut recurrence = NativeRegionStamp {
                processing_owner: contract::DescriptorOwner::from_key(
                    self.processing_next
                        .as_ref()
                        .unwrap_or(active)
                        .view
                        .key
                        .dsp(),
                ),
                predecessor: None,
                phase: contract::ProcessingSpanPhase::SettledNewOnly(active.view.mode),
                processing_origin: None,
                source_origin: active.source_ramp.recurrence(physical + done as u64)?,
                master_revision: self.output.command.map(|c| c.revision),
                master_incarnation: self.output.incarnation.map(|m| m.id()),
                master_origin: None,
            };
            let at = physical.checked_add(done as u64).ok_or(Error::Capacity)?;
            if let Some(command) = self
                .output
                .command
                .filter(|c| self.output.offset < c.plan.total_frames().get())
            {
                recurrence.master_origin = Some((
                    at.checked_sub(self.output.offset as u64)
                        .ok_or(Error::Invariant)?,
                    command.plan.total_frames().get(),
                ));
            }
            if active.source_ramp.pending() {
                recurrence.phase = contract::ProcessingSpanPhase::Transitioning {
                    from: active.view.mode,
                    to: active.view.mode,
                };
            }
            let attenuation = if let Some(fade) = &self.processing_fade {
                n = n.min((fade.total - fade.offset) as usize);
                recurrence.phase = contract::ProcessingSpanPhase::Transitioning {
                    from: fade.from,
                    to: fade.to,
                };
                recurrence.predecessor = Some(fade.original);
                recurrence.processing_origin = Some((
                    at.checked_sub(fade.offset as u64).ok_or(Error::Invariant)?,
                    fade.total,
                ));
                Some((fade.curve, fade.offset))
            } else {
                None
            };
            // Dry I32 remains exact where master/transition permits it. No
            // normalization/filter/certificate/state exists on this route.
            let dry = matches!(active.payload, ProcessingPayload::Dry);
            if !dry && matches!(slot.rep, pcm::Representation::I32 { .. }) {
                return Err(Error::HandoffNotReady);
            }
            let count = n * channels;
            let range = (offset + done) * channels..(offset + done + n) * channels;
            let txn = self.transaction.as_ref().ok_or(Error::Invariant)?;
            let content = contract::ContentWriteSpan::new(
                txn.extent,
                meta.identity,
                pcm::FrameSpan {
                    start: at,
                    frames: n as u64,
                },
                pcm::FrameSpan {
                    start: meta
                        .output_span
                        .start
                        .checked_add((offset + done) as u64)
                        .ok_or(Error::Capacity)?,
                    frames: n as u64,
                },
            )
            .map_err(|_| Error::Stale)?;
            // Validate all immutable receipt data before giving T the same stamp.
            let observation = contract::ProcessingWriteObservation::new(
                content,
                binding.intent,
                binding.representation,
                binding.source_binding,
                recurrence.phase,
            )
            .map_err(|_| Error::Stale)?;
            self.reserve_general_receipts(observation, recurrence)?;
            let plan = NativeSliceReservation {
                content,
                slot_offset: offset + done,
                frames: n,
                supplied: slot.rep,
                stamp: NativeCanonicalStamp::Processing(NativeProcessingStamp {
                    intent: binding.intent,
                    representation: binding.representation,
                    source_binding: binding.source_binding,
                    precision: active.view.key.dsp().precision,
                    recurrence,
                }),
            };
            let mut invoked = false;
            let mut execute = |dest: &mut [u8]| -> Result<pcm::PackStats> {
                if invoked || dest.len() != count * encoding.bytes() {
                    return Err(Error::Invariant);
                }
                invoked = true;
                macro_rules! run {
                    ($input:expr,$output:expr,$ty:ty,$variant:ident,$process:ident,$ramp:ident,$attenuate:ident) => {{
                        let raw: &[$ty] = match &slot.data {
                            Data::$variant(v) => &v[range.clone()],
                            Data::I32(v) => {
                                let pcm::Representation::I32 { valid_bits } = slot.rep else {
                                    return Err(Error::Invariant);
                                };
                                pcm::integer_to_float(
                                    pcm::PcmView::new(
                                        pcm::Samples::Interleaved(&v[range.clone()]),
                                        n,
                                        meta.layout,
                                    )?,
                                    valid_bits,
                                    slot.policy,
                                    &mut $input[..count],
                                )?;
                                &$input[..count]
                            }
                            _ => return Err(Error::Dsp(DspError::Precision)),
                        };
                        let bank = self.processing_active.as_mut().unwrap();
                        match (&mut bank.payload, &mut bank.source_ramp) {
                            (ProcessingPayload::Dry, _) => {
                                if raw.iter().any(|v| !v.is_finite()) {
                                    return Err(Error::Dsp(DspError::NonFiniteInput));
                                }
                                $output[..count].copy_from_slice(raw);
                            }
                            (
                                ProcessingPayload::Scalar(_),
                                ProcessingSourceRamp::Scalar { plan, offset },
                            ) if *offset < plan.total_frames().get() => {
                                plan.$process(*offset, raw, &mut $output[..count])
                                    .map_err(Error::Dsp)?;
                                *offset += n as u32;
                            }
                            (ProcessingPayload::Scalar(plan), _) => {
                                plan.$process(raw, &mut $output[..count])
                                    .map_err(Error::Dsp)?;
                            }
                            (
                                ProcessingPayload::Filtered { compiled, state },
                                ProcessingSourceRamp::Filtered { plan, offset },
                            ) if *offset < plan.total_frames().get() => {
                                state
                                    .$ramp(compiled, plan, *offset, raw, &mut $output[..count])
                                    .map_err(Error::Dsp)?;
                                *offset += n as u32;
                            }
                            (ProcessingPayload::Filtered { compiled, state }, _) => {
                                state
                                    .$process(compiled, raw, &mut $output[..count])
                                    .map_err(Error::Dsp)?;
                            }
                        }
                        if let Some((curve, offset)) = attenuation {
                            processing::eq::$attenuate(
                                &curve,
                                offset,
                                channels,
                                &mut $output[..count],
                            )
                            .map_err(Error::Dsp)?;
                        }
                        output_apply!(self.output, $output, count, channels, n, at, $ty, $variant);
                        let final_gain = if self.output.command.is_some() {
                            pcm::Gain::new(1.0, false)?
                        } else {
                            gain
                        };
                        pcm::pack_float(
                            pcm::PcmView::new(
                                pcm::Samples::Interleaved(&$output[..count]),
                                n,
                                meta.layout,
                            )?,
                            encoding,
                            pcm::Gain::new(final_gain.scalar() as $ty, final_gain.muted())?,
                            meta.active_channels,
                            dest,
                        )?
                    }};
                }
                let part = if dry
                    && attenuation.is_none()
                    && (self.output.command.is_none() && gain.unity()
                        || self.output.held_unity()?)
                    && slot.bypass
                    && matches!(slot.rep, pcm::Representation::I32 { .. })
                {
                    self.output.note(at, n)?;
                    slot.pack(
                        offset + done,
                        n,
                        pcm::Gain::new(1.0, false)?,
                        encoding,
                        dest,
                    )?
                } else {
                    match &mut self.scratch {
                        Scratch::F32 { input, output, .. } => run!(
                            input,
                            output,
                            f32,
                            F32,
                            process_f32,
                            process_gain_ramp_f32,
                            apply_output_gain_ramp_f32
                        ),
                        Scratch::F64 { input, output, .. } => run!(
                            input,
                            output,
                            f64,
                            F64,
                            process_f64,
                            process_gain_ramp_f64,
                            apply_output_gain_ramp_f64
                        ),
                    }
                };
                Ok(part)
            };
            let part = reserve(plan, &mut execute)?;
            drop(execute);
            if !invoked {
                return Err(Error::Invariant);
            }
            self.note_processing(meta, offset + done, at, n, recurrence, binding)?;
            if let Some(fade) = self.processing_fade.as_mut() {
                fade.offset += n as u32;
                if fade.offset == fade.total {
                    if fade.phase == TopologyPhase::FadeOut {
                        fade.phase = TopologyPhase::FadeIn;
                        fade.offset = 0;
                        fade.curve = fade.rise;
                        fade.total = fade.rise.total_frames().get();
                        let mut next = self.processing_next.take().ok_or(Error::Invariant)?;
                        next.source_ramp.settle();
                        let precision = next.view.key.dsp().precision;
                        let old = self
                            .processing_active
                            .replace(next)
                            .ok_or(Error::Invariant)?;
                        self.retire_processing(old, contract::DspReason::Stale);
                        self.switch_scratch_precision(precision)?;
                    } else {
                        self.processing_fade = None;
                    }
                }
            }
            stats.samples += part.samples;
            stats.clipped += part.clipped;
            done += n;
        }
        self.staged_frames = self
            .staged_frames
            .checked_add(frames)
            .ok_or(Error::Capacity)?;
        Ok(stats)
    }
    fn switch_scratch_precision(&mut self, precision: pcm::Precision) -> Result<()> {
        let current = match self.scratch {
            Scratch::F32 { .. } => pcm::Precision::F32,
            Scratch::F64 { .. } => pcm::Precision::F64,
        };
        if current != precision {
            std::mem::swap(&mut self.scratch, &mut self.alternate_scratch);
            self.history_cursor = 0;
            self.history_frames = 0;
            self.history_total = 0;
        }
        Ok(())
    }
    /// Original T/R source boundary only. Native-lattice reanchor retains the
    /// same master desire/revision and remaining physical duration across B.
    #[cfg(test)]
    pub(in crate::playback::typed_transport) fn rebind_master(
        &mut self,
        identity: pcm::Identity,
        representation: contract::RepresentationIncarnation,
        source_binding: contract::SourceBindingSerial,
        precision: pcm::Precision,
        physical_start: u64,
        id: contract::MasterIncarnationId,
    ) -> Result<Option<contract::MasterIncarnation>> {
        let txn = self.transaction.as_ref().ok_or(Error::Invariant)?;
        if txn.ready || txn.next_physical != physical_start || !txn.extent.id().matches(identity) {
            return Err(Error::Stale);
        }
        self.project_master(
            identity,
            representation,
            source_binding,
            precision,
            physical_start,
            id,
        )
    }
    fn project_master(
        &mut self,
        identity: pcm::Identity,
        representation: contract::RepresentationIncarnation,
        source_binding: contract::SourceBindingSerial,
        precision: pcm::Precision,
        physical_start: u64,
        id: contract::MasterIncarnationId,
    ) -> Result<Option<contract::MasterIncarnation>> {
        let Some(mut command) = self.output.command else {
            return Ok(None);
        };
        if id.get() <= self.master_serial {
            return Err(Error::Stale);
        }
        let total = command.plan.total_frames().get();
        let offset = self.output.offset.min(total);
        let actual = command.plan.target_at(offset).map_err(Error::Dsp)?;
        let target = self
            .output
            .desired_target
            .unwrap_or(command.plan.target_at(total).map_err(Error::Dsp)?);
        let remaining = total - offset;
        let frames = std::num::NonZeroU32::new(remaining).unwrap_or(std::num::NonZeroU32::MIN);
        command.plan = processing::eq::prepare_output_gain_ramp(precision, actual, target, frames)
            .map_err(Error::Dsp)?;
        let incarnation =
            contract::MasterIncarnation::from_render_facts(contract::MasterIncarnationFacts {
                id,
                identity,
                representation,
                source_binding,
                command_revision: command.revision,
                precision,
                actual_anchor: command.plan.target_at(0).map_err(Error::Dsp)?,
                target: command.plan.target_at(frames.get()).map_err(Error::Dsp)?,
                remaining_output_frames: remaining,
                boundary_output_ordinal: physical_start,
            })
            .map_err(|_| Error::Stale)?;
        self.master_serial = id.get();
        self.output.command = Some(command);
        self.output.precision = precision;
        self.output.offset = if remaining == 0 { frames.get() } else { 0 };
        // Rebinding the SAME desire does not reopen its global completion.
        // Per-binding native acceptance is tracked by MasterWriteReceipt.
        self.output.incarnation = Some(incarnation);
        self.switch_scratch_precision(precision)?;
        Ok(Some(incarnation))
    }
    fn transaction_adoption(&self) -> bool {
        self.transaction.as_ref().is_none_or(|txn| txn.adoption)
    }
    /// Count exact changed status events before numerical execution. Repeated
    /// writes of one immutable recurrence are timeline coverage, not a fresh
    /// Application mode/master admission. Never merge their transaction spans.
    fn reserve_general_receipts(
        &self,
        observation: contract::ProcessingWriteObservation,
        recurrence: NativeRegionStamp,
    ) -> Result<()> {
        let mut previous = self.processing_last_receipt;
        let mut master = self.master_last_receipt;
        let mut modes = 0;
        let mut masters = 0;
        for index in 0..self.processing_len {
            let key = ProcessingAcceptanceStamp::new(
                self.processing_staged[index].ok_or(Error::Invariant)?,
                self.native_regions[index]
                    .ok_or(Error::Invariant)?
                    .recurrence,
            );
            if previous != Some(key) {
                modes += 1;
                previous = Some(key);
            }
            if let Some(receipt) = self.master_staged[index]
                && master != Some(receipt.incarnation)
            {
                masters += 1;
                master = Some(receipt.incarnation);
            }
        }
        let next = ProcessingAcceptanceStamp::new(observation, recurrence);
        if previous != Some(next) {
            modes += 1;
        }
        if let Some(current) = self.output.incarnation
            && master != Some(current)
        {
            masters += 1;
        }
        if modes > self.processing_send.slots() || masters > self.master_send.slots() {
            return Err(Error::Capacity);
        }
        Ok(())
    }
    fn current_revision(&self) -> u64 {
        self.transaction.as_ref().map_or_else(
            || self.latest.load(Ordering::Acquire),
            |txn| txn.latest_revision,
        )
    }
    #[cfg(test)]
    pub(in crate::playback::typed_transport) fn native_regions(&self) -> &[Option<NativeRegion>] {
        &self.native_regions[..self.processing_len]
    }
    fn processing_snapshot(
        &self,
        physical: u64,
    ) -> Result<Option<(ProcessingBinding, NativeRegionStamp)>> {
        let Some(active) = self.active.as_ref() else {
            return Ok(None);
        };
        let Some(from) = active.processing else {
            return Ok(None);
        };
        let next = self
            .second
            .as_ref()
            .or_else(|| self.gain_pending.then_some(self.waiting.as_ref()).flatten());
        let transitioning = self.ramping
            || self.gain_pending
            || self.topology.processing()
            || self.topology.recovering()
            || active.source_pending();
        let to = next.and_then(|p| p.processing).unwrap_or(from);
        let owner = next.unwrap_or(active);
        let phase = if transitioning {
            contract::ProcessingSpanPhase::Transitioning {
                from: self.topology.fade_from.unwrap_or(from.mode),
                to: to.mode,
            }
        } else {
            contract::ProcessingSpanPhase::SettledNewOnly(from.mode)
        };
        let origin = |offset: u32, total: u32| -> Result<(u64, u32)> {
            Ok((
                physical
                    .checked_sub(u64::from(offset))
                    .ok_or(Error::Invariant)?,
                total,
            ))
        };
        let processing_origin = if self.topology.processing() {
            Some(origin(self.topology.offset, self.topology.total)?)
        } else if self.ramping || self.gain_pending {
            let total = self
                .gain_curve
                .as_ref()
                .or_else(|| {
                    owner.selected_transition().and_then(|p| {
                        if let transition::Shape::Gain(curve) = &p.shape {
                            Some(curve)
                        } else {
                            None
                        }
                    })
                })
                .ok_or(Error::Invariant)?
                .total_frames()
                .get();
            Some(origin(
                if self.gain_pending {
                    0
                } else {
                    self.ramp_offset
                },
                total,
            )?)
        } else if self.topology.recovering() {
            Some(origin(
                self.topology.recovery_offset,
                self.topology
                    .recovery
                    .as_ref()
                    .unwrap()
                    .total_frames()
                    .get(),
            )?)
        } else {
            None
        };
        let source_origin = active
            .source_gain
            .as_ref()
            .filter(|g| g.pending())
            .map(|g| origin(g.offset, g.curve.total_frames().get()))
            .transpose()?;
        let master_origin = self
            .output
            .command
            .filter(|c| self.output.offset < c.plan.total_frames().get())
            .map(|c| origin(self.output.offset, c.plan.total_frames().get()))
            .transpose()?;
        Ok(Some((
            to,
            NativeRegionStamp {
                processing_owner: contract::DescriptorOwner::from_key(&owner.key),
                predecessor: next.map(|_| contract::DescriptorOwner::from_key(&active.key)),
                phase,
                processing_origin,
                source_origin,
                master_revision: self.output.command.map(|c| c.revision),
                master_incarnation: self.output.incarnation.map(|m| m.id()),
                master_origin,
            },
        )))
    }
    fn note_processing(
        &mut self,
        meta: pcm::BlockMeta,
        slot_offset: usize,
        physical_start: u64,
        frames: usize,
        recurrence: NativeRegionStamp,
        binding: ProcessingBinding,
    ) -> Result<()> {
        let Some(txn) = self.transaction.as_ref() else {
            return Ok(());
        };
        if !self.authenticate_processing_binding(binding, meta.identity) {
            return Err(Error::Stale);
        }
        let physical = pcm::FrameSpan {
            start: physical_start,
            frames: frames as u64,
        };
        let content_output = pcm::FrameSpan {
            start: meta
                .output_span
                .start
                .checked_add(slot_offset as u64)
                .ok_or(Error::Capacity)?,
            frames: frames as u64,
        };
        let content =
            contract::ContentWriteSpan::new(txn.extent, meta.identity, physical, content_output)
                .map_err(|_| Error::Stale)?;
        if self.processing_source_staged
            && let Some(packet) = self
                .processing_source
                .as_mut()
                .filter(|packet| packet.target() == meta.identity)
        {
            packet.staged_span = Some(if let Some(old) = packet.staged_span {
                let a = old.physical();
                let b = old.content_output();
                if a.end()? != physical.start || b.end()? != content_output.start {
                    return Err(Error::Invariant);
                }
                contract::ContentWriteSpan::new(
                    txn.extent,
                    meta.identity,
                    pcm::FrameSpan {
                        start: a.start,
                        frames: a.frames + physical.frames,
                    },
                    pcm::FrameSpan {
                        start: b.start,
                        frames: b.frames + content_output.frames,
                    },
                )
                .map_err(|_| Error::Stale)?
            } else {
                content
            });
        }
        let observation = contract::ProcessingWriteObservation::new(
            content,
            binding.intent,
            binding.representation,
            binding.source_binding,
            recurrence.phase,
        )
        .map_err(|_| Error::Stale)?;
        if let Some(old) = self
            .processing_len
            .checked_sub(1)
            .and_then(|i| self.processing_staged[i])
        {
            let a = old.content();
            // T retains the exact rational map. This lane coalesces only the
            // output content observation, whose recurrence is identity slope.
            if old.intent() == observation.intent()
                && old.representation() == observation.representation()
                && old.source_binding() == observation.source_binding()
                && old.phase() == recurrence.phase
                && self.native_regions[self.processing_len - 1]
                    .is_some_and(|r| r.recurrence == recurrence)
                && a.identity() == meta.identity
                && a.physical().end()? == physical.start
                && a.content_output().end()? == content_output.start
            {
                let merged = contract::ContentWriteSpan::new(
                    txn.extent,
                    meta.identity,
                    pcm::FrameSpan {
                        start: a.physical().start,
                        frames: a.physical().frames + physical.frames,
                    },
                    pcm::FrameSpan {
                        start: a.content_output().start,
                        frames: a.content_output().frames + content_output.frames,
                    },
                )
                .map_err(|_| Error::Stale)?;
                self.processing_staged[self.processing_len - 1] = Some(
                    contract::ProcessingWriteObservation::new(
                        merged,
                        binding.intent,
                        binding.representation,
                        binding.source_binding,
                        recurrence.phase,
                    )
                    .map_err(|_| Error::Stale)?,
                );
                self.native_regions[self.processing_len - 1] = Some(NativeRegion {
                    observation: self.processing_staged[self.processing_len - 1].unwrap(),
                    recurrence,
                });
                if let Some(receipt) = self.master_staged[self.processing_len - 1].as_mut() {
                    receipt.content = merged;
                }
                return Ok(());
            }
        }
        if self.processing_len == MAX_PROCESSING_REGIONS {
            return Err(Error::Capacity);
        }
        self.processing_staged[self.processing_len] = Some(observation);
        self.native_regions[self.processing_len] = Some(NativeRegion {
            observation,
            recurrence,
        });
        self.master_staged[self.processing_len] = self
            .output
            .incarnation
            .filter(|m| {
                m.identity() == meta.identity
                    && m.representation() == binding.representation
                    && m.source_binding() == binding.source_binding
            })
            .map(|incarnation| MasterWriteReceipt {
                content,
                incarnation,
            });
        self.processing_len += 1;
        Ok(())
    }
    pub(super) fn begin(&mut self) -> Result<()> {
        if self.staged_len != 0 {
            return Err(Error::Invariant);
        }
        self.staged_frames = 0;
        self.staged_accepted = false;
        self.poll_source_basis()?;
        Ok(())
    }
    /// Stage adoption only at a physical PCM boundary, using a prepared exact
    /// predecessor plan. Unprepared audible changes are refused.
    fn select(&mut self, meta: pcm::BlockMeta, fence: Fence) -> Result<()> {
        if !self.legacy_capable {
            if self.active.is_some()
                || self.second.is_some()
                || self.waiting.is_some()
                || !self.receive.is_empty()
            {
                return Err(Error::Invariant);
            }
            return Ok(());
        }
        #[cfg(test)]
        {
            self.probe_room.set(None);
            self.probe_record("select", "Enter", 0, None, false);
        }
        if self.select_live(meta, fence)? {
            return self.active_matches(meta);
        }
        self.gain_pending = false;
        if self.topology.staged.phase == TopologyPhase::FadeOut {
            let next = self.second.as_ref().ok_or(Error::Invariant)?;
            if next.key.dsp_revision.get() != self.current_revision() {
                if !self.room(1) {
                    return self.active_matches(meta);
                }
                let curve = self.topology.attenuation.as_ref().ok_or(Error::Invariant)?;
                let actual = curve.target_at(self.topology.offset).map_err(Error::Dsp)?;
                let restore = processing::eq::prepare_output_gain_ramp(
                    curve.precision(),
                    actual,
                    1.0,
                    transition::nominal_frames(meta.rate)?,
                )
                .map_err(Error::Dsp)?;
                let next = self.second.take().ok_or(Error::Invariant)?;
                self.retire(
                    next,
                    contract::DspState::Superseded,
                    contract::DspReason::Stale,
                );
                self.topology.attenuation = Some(restore);
                self.topology.staged.phase = TopologyPhase::FadeIn;
                self.topology.offset = 0;
            }
            return self.active_matches(meta);
        }
        if self.topology.staged.phase == TopologyPhase::FadeIn {
            return self.active_matches(meta);
        }
        if self.topology.processing() {
            let candidate = self.second.as_ref().ok_or(Error::Invariant)?;
            let obsolete = candidate.key.dsp_revision.get() != self.current_revision();
            if obsolete && self.topology.staged.phase == TopologyPhase::Priming {
                self.topology.suppressed = true;
                if !self.room(1) {
                    #[cfg(test)]
                    self.probe_record("select_return", "Room1ObsoletePriming", 1, None, false);
                    return self.active_matches(meta);
                }
                let old = self.second.take().ok_or(Error::Invariant)?;
                self.retire(
                    old,
                    contract::DspState::Superseded,
                    contract::DspReason::Stale,
                );
                self.topology.clear();
            } else if obsolete
                && (self.topology.staged.phase == TopologyPhase::Guard
                    || (self.topology.staged.phase == TopologyPhase::Fade
                        && self.topology.offset == 0))
            {
                self.start_guard_recovery(
                    contract::DspState::Superseded,
                    contract::DspReason::Stale,
                )?;
            } else {
                #[cfg(test)]
                self.probe_record("select_return", "AudibleTopologyMustFinish", 0, None, false);
                return self.active_matches(meta);
            }
        }
        if self.topology.staged.phase == TopologyPhase::Done {
            if !self.applied {
                #[cfg(test)]
                self.probe_record("select_return", "PriorAppliedPending", 0, None, false);
                return self.active_matches(meta);
            }
            self.topology.clear();
        }
        // Do not spend the reserved future Applied receipt on queued candidate
        // rejection while an audible gain ramp is running or awaiting its first
        // successful new-only write. No candidate is rendered during this wait.
        if self.ramping || (!self.applied && self.ramp_offset > 0) {
            #[cfg(test)]
            self.probe_record("select_return", "RampOrAppliedPending", 0, None, false);
            return self.active_matches(meta);
        }
        if !self.room(1) {
            #[cfg(test)]
            self.probe_record("select_return", "Room1", 1, None, false);
            return self.active_matches(meta);
        }
        if self.waiting.is_none() {
            if self.transaction.is_some() {
                return Ok(());
            }
            self.waiting = self.receive.pop().ok();
        }
        if let Some(waiting) = self.waiting.as_mut()
            && self.sources.decorate(waiting).is_err()
        {
            #[cfg(test)]
            self.probe_record("select_return", "SourceDecorationNotReady", 0, None, false);
            // An unknown owner stays pending until an exact refreshed
            // source packet covers it; do not execute its old-source gain.
            return self.active_matches(meta);
        }
        if self
            .waiting
            .as_ref()
            .is_some_and(|p| !fence.accepts(p.effective_identity()))
        {
            #[cfg(test)]
            self.probe_record("select_reject", "StaleFence", 0, None, false);
            let value = self.waiting.take().unwrap();
            self.retire(
                value,
                contract::DspState::Rejected,
                contract::DspReason::Stale,
            );
        }
        if self
            .waiting
            .as_ref()
            .is_some_and(|p| p.key.dsp_revision.get() != self.current_revision())
        {
            #[cfg(test)]
            self.probe_record("select_reject", "StaleLatest", 0, None, false);
            let value = self.waiting.take().unwrap();
            self.retire(
                value,
                contract::DspState::Superseded,
                contract::DspReason::Stale,
            );
        }
        if self
            .waiting
            .as_ref()
            .is_some_and(|p| p.effective_identity() == meta.identity)
        {
            // Reserve the new Applied and (if present) old ownership return
            // together BEFORE adoption. Keep a third same-source request pending
            // until another write; never process a new source using an old seal.
            if !self.room(1 + usize::from(self.active.is_some())) {
                #[cfg(test)]
                self.probe_record(
                    "select_return",
                    "RoomAdoption",
                    1 + usize::from(self.active.is_some()),
                    None,
                    false,
                );
                return self.active_matches(meta);
            }
            #[cfg(test)]
            self.probe_record(
                "select_candidate",
                "ReservationSatisfied",
                1 + usize::from(self.active.is_some()),
                None,
                false,
            );
            let mut candidate = self.waiting.take().unwrap();
            let valid = fence.accepts(candidate.effective_identity())
                && candidate.processing.is_none_or(|p| {
                    self.sources.desired_processing == Some(p.intent)
                        && self.authenticate_processing_binding(p, meta.identity)
                })
                && candidate.key.rate == meta.rate
                && candidate.key.layout == meta.layout
                && candidate.compiled.active_channels() == meta.active_channels
                && candidate.key.source == candidate.readiness.source
                && candidate.key.identity == candidate.readiness.identity
                && candidate.key.metadata_revision == candidate.readiness.metadata_revision
                && candidate.key.header_policy == candidate.readiness.header_policy
                && candidate.key.dsp_revision == candidate.readiness.latest_desired_revision
                && candidate.compiled.eq_channels() == candidate.readiness.eq_channels
                && (candidate.transition.is_some()
                    || candidate
                        .readiness
                        .running
                        .as_slice()
                        .contains(&candidate.key));
            let predecessor_valid = if candidate.transition.is_some() {
                self.active.as_ref().is_some_and(|old| {
                    candidate.readiness.running.as_slice().contains(&old.key)
                        && candidate.bind_predecessor(&old.key)
                })
            } else {
                true
            };
            let was_ordinary = self.sources.quota.ordinary.load(Ordering::Acquire);
            let ordinary = candidate.ordinary_guard || was_ordinary;
            let ordinary_quota = candidate.ordinary_guard.then(|| self.sources.quota.clone());
            let _ordinary_publication =
                if valid && predecessor_valid && candidate.ordinary_guard && !was_ordinary {
                    match ordinary_quota.as_ref().unwrap().begin_publication() {
                        Ok(guard) => Some(guard),
                        Err(_) => {
                            self.waiting = Some(candidate);
                            #[cfg(test)]
                            self.probe_record(
                                "select_return",
                                "OrdinaryPublicationBusy",
                                0,
                                None,
                                false,
                            );
                            return self.active_matches(meta);
                        }
                    }
                } else {
                    None
                };
            if valid
                && predecessor_valid
                && ordinary
                && (!candidate.ordinary_guard || self.ordinary_eligibility(&candidate).is_err())
            {
                #[cfg(test)]
                self.probe_record("select_reject", "OrdinaryCostUnqualified", 0, None, false);
                self.retire(
                    candidate,
                    contract::DspState::Rejected,
                    contract::DspReason::PrimingUnqualified,
                );
                return self.active_matches(meta);
            }
            let static_compatible = self.active.as_ref().is_none_or(|a| {
                a.compiled.state_compatible(&candidate.compiled)
                    && match (&a.source_gain, &candidate.source_gain) {
                        (Some(a), Some(b)) => !a.pending() && a.hold == b.hold,
                        (None, None) => {
                            a.compiled.scales() == candidate.compiled.scales()
                                && a.compiled.gain().effective_db
                                    == candidate.compiled.gain().effective_db
                        }
                        _ => false,
                    }
            });
            // Once content was submitted without DSP, initial activation also
            // requires the unimplemented ramp-in contract.
            let next_adoption = self.adoption.checked_add(1);
            let gain_prepared = predecessor_valid
                && candidate.selected_transition().is_some_and(|plan| {
                    matches!(plan.shape, transition::Shape::Gain(_))
                        && self
                            .active
                            .as_ref()
                            .is_some_and(|old| old.compiled.state_compatible(&candidate.compiled))
                });
            if valid
                && gain_prepared
                && (!static_compatible || self.topology.recovering())
                && next_adoption.is_some()
            {
                // The first actual input window must pass P's retained-state
                // ramp check before either owner/state is changed. Keep the
                // candidate inaudible and preserve last-good on rejection.
                self.gain_curve = if let Some(source) = &candidate.source_gain {
                    Some(transition::reanchor(
                        &source.normal,
                        &self.actual_source_placement(false)?,
                        ordinary,
                    )?)
                } else if let Some(recovery) = &self.topology.recovery {
                    let actual = recovery
                        .target_at(self.topology.recovery_offset)
                        .map_err(Error::Dsp)?;
                    let Some(transition::Plan {
                        shape: transition::Shape::Gain(template),
                        ..
                    }) = candidate.selected_transition()
                    else {
                        return Err(Error::Invariant);
                    };
                    Some(transition::reanchor(template, &actual, ordinary)?)
                } else {
                    None
                };
                if candidate.ordinary_guard && !was_ordinary {
                    self.sources.quota.ordinary.store(true, Ordering::Release);
                }
                self.waiting = Some(candidate);
                self.gain_pending = true;
                #[cfg(test)]
                self.probe_record("select_adopt", "GainPending", 2, None, false);
                return Ok(());
            }
            if valid
                && predecessor_valid
                && candidate.general_guard
                && next_adoption.is_some()
                && let Some(transition::Plan {
                    shape: transition::Shape::FadeSwap(plan),
                    ..
                }) = candidate.selected_transition()
            {
                let fade = *plan;
                let from_mode = self
                    .active
                    .as_ref()
                    .and_then(|p| p.processing)
                    .map(|p| p.mode);
                self.topology
                    .begin_fade_swap(candidate.key.dsp_revision, fade, from_mode);
                self.second = Some(candidate);
                return Ok(());
            }
            let topology_prepared = predecessor_valid
                && candidate
                    .selected_transition()
                    .is_some_and(|plan| matches!(plan.shape, transition::Shape::TwoBank { .. }));
            if valid
                && topology_prepared
                && next_adoption.is_some()
                && self
                    .active
                    .as_ref()
                    .is_some_and(|old| old.effective_identity() == meta.identity)
            {
                let refusal = transition::live_transition_refusal(
                    &self.active.as_ref().ok_or(Error::Invariant)?.compiled,
                    &candidate.compiled,
                );
                #[cfg(test)]
                let refusal = refusal.filter(|_| !live_probe::enabled());
                if let Some(reason) = refusal {
                    #[cfg(test)]
                    self.probe_record("select_reject", "LiveTopologyUnqualified", 0, None, false);
                    self.retire(candidate, contract::DspState::Rejected, reason);
                    return self.active_matches(meta);
                }
                self.bind_second_source(&mut candidate)?;
                if candidate.ordinary_guard && !was_ordinary {
                    self.sources.quota.ordinary.store(true, Ordering::Release);
                }
                let total = transition::nominal_frames(candidate.key.rate)?.get();
                self.topology.begin(
                    candidate.key.dsp_revision,
                    self.history_total
                        .checked_sub(self.history_frames as u64)
                        .ok_or(Error::Invariant)?,
                    total,
                );
                self.second = Some(candidate);
                #[cfg(test)]
                self.probe_record("select_adopt", "TwoBankPriming", 2, None, false);
                return Ok(());
            }
            if !valid
                || !predecessor_valid
                || !static_compatible
                || self.topology.recovering()
                || (self.active.is_none() && self.baseline_submitted)
                || next_adoption.is_none()
            {
                #[cfg(test)]
                self.probe_record(
                    "select_reject",
                    if !valid {
                        "InvalidCandidate"
                    } else if !predecessor_valid {
                        "InvalidPredecessor"
                    } else if self.topology.recovering() {
                        "RecoveryFence"
                    } else if next_adoption.is_none() {
                        "AdoptionExhausted"
                    } else {
                        "StaticOrBaselineFence"
                    },
                    0,
                    None,
                    false,
                );
                self.retire(
                    candidate,
                    contract::DspState::Rejected,
                    if next_adoption.is_none() {
                        contract::DspReason::ResourceLimit
                    } else if valid && predecessor_valid {
                        contract::DspReason::PrimingUnqualified
                    } else {
                        contract::DspReason::Stale
                    },
                );
            } else if let Some(next_adoption) = next_adoption {
                let mut candidate = candidate;
                if let Some(mut old) = self.active.take() {
                    std::mem::swap(&mut candidate.state, &mut old.state);
                    self.retire(
                        old,
                        contract::DspState::Superseded,
                        contract::DspReason::Stale,
                    );
                }
                if candidate.ordinary_guard && !was_ordinary {
                    self.sources.quota.ordinary.store(true, Ordering::Release);
                }
                self.active = Some(candidate);
                #[cfg(test)]
                self.probe_record("select_adopt", "StaticCompatible", 2, None, false);
                self.adoption = next_adoption;
                self.applied = false;
                self.ramp_offset = 0;
                self.accepted_ramp_frames = 0;
            }
        }
        let Some(active) = self.active.as_ref() else {
            #[cfg(test)]
            self.probe_record("select_return", "NoActive", 0, None, false);
            return Ok(());
        };
        if active.effective_identity() != meta.identity {
            return Err(Error::HandoffNotReady);
        }
        #[cfg(test)]
        self.probe_record(
            "select_return",
            if self
                .waiting
                .as_ref()
                .is_some_and(|p| p.effective_identity() != meta.identity)
            {
                "WaitingDifferentSource"
            } else {
                "ActiveOnlyOrCompletedSelection"
            },
            0,
            None,
            false,
        );
        Ok(())
    }
    pub(super) fn engaged(&self) -> bool {
        // A reserved facade observes legacy final gain even before its first
        // descriptor/output command. Late output activation needs the actual
        // preceding scalar, not a guessed template start. Empty lanes still use
        // the unchanged direct slot pack; no profile history is invented.
        true
    }
    #[allow(clippy::too_many_arguments)] // Explicit physical slice/tuple/owner fences.
    pub(super) fn pack(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
        gain: pcm::Gain<f64>,
        encoding: pcm::Encoding,
        out: &mut [u8],
        fence: Fence,
        physical_start: u64,
    ) -> Result<pcm::PackStats> {
        self.pack_inner(
            slot,
            offset,
            frames,
            gain,
            encoding,
            out,
            fence,
            physical_start,
            None,
        )
    }
    fn cutover_continuation_ready(
        &mut self,
        meta: pcm::BlockMeta,
        worker: worker::WorkerIncarnation,
    ) -> Result<bool> {
        let Some(active) = self.processing_active.as_ref() else {
            return Ok(false);
        };
        if !matches!(active.payload, ProcessingPayload::Dry)
            || self.processing_fade.is_some()
            || self.processing_next.is_some()
        {
            return Ok(false);
        }
        if self.cutover.is_none() && self.cutover_returns.slots() > 0 {
            self.cutover = self.cutover_receive.pop().ok();
        }
        let Some(cut) = self.cutover.as_ref() else {
            return Ok(false);
        };
        let current = active.binding();
        if cut.identity() != meta.identity
            || cut.old_incarnation() != current.representation
            || cut.new_incarnation() != worker.representation()
            || worker.source_binding() != current.source_binding
            || cut.new_representation() != worker.supplied()
            || cut.conversion().selected_precision() != active.view.key.dsp().precision
            || cut.conversion().active_channels() != meta.active_channels
            || cut.conversion().config().output_rate != meta.rate
            || cut.conversion().config().output_layout != meta.layout
        {
            return Err(Error::Stale);
        }
        let Some(desired) = self.sources.desired_processing else {
            return Ok(false);
        };
        if desired.stamp().revision < cut.intent().stamp().revision
            || desired.stamp().revision == cut.intent().stamp().revision && desired != cut.intent()
        {
            return Ok(false);
        }
        let mut previous = self.processing_last_receipt;
        let mut modes = 0;
        let mut master = self.master_last_receipt;
        let mut masters = 0;
        for i in 0..self.processing_len {
            let key = ProcessingAcceptanceStamp::new(
                self.processing_staged[i].ok_or(Error::Invariant)?,
                self.native_regions[i].ok_or(Error::Invariant)?.recurrence,
            );
            if previous != Some(key) {
                modes += 1;
                previous = Some(key);
            }
            if let Some(receipt) = self.master_staged[i]
                && master != Some(receipt.incarnation)
            {
                masters += 1;
                master = Some(receipt.incarnation);
            }
        }
        // W plus at most the existing master-ramp completion; no new wet plan,
        // user command or source boundary is admitted by this continuation.
        let needed = 1 + usize::from(
            self.output
                .command
                .is_some_and(|c| self.output.offset < c.plan.total_frames().get()),
        );
        let needed_master = usize::from(self.output.command.is_some());
        Ok(self.cutover_returns.slots() > 0
            && modes + needed <= self.processing_send.slots()
            && masters + needed_master <= self.master_send.slots())
    }
    fn direct_processing_source_ready(
        &self,
        meta: pcm::BlockMeta,
        worker: worker::WorkerIncarnation,
    ) -> Result<bool> {
        let Some(active) = self.processing_active.as_ref() else {
            return Ok(false);
        };
        let Some(next) = self.processing_waiting.as_ref() else {
            return Ok(false);
        };
        if self.processing_fade.is_some()
            || self.processing_next.is_some()
            || next.live.is_some()
            || !self.transaction_adoption()
            || next.view.key.dsp().identity != meta.identity
            || next.binding.intent != active.binding.intent
            || self.sources.desired_processing != Some(next.binding.intent)
            || next.binding.representation != worker.representation()
            || next.binding.source_binding != worker.source_binding()
            || worker.source_binding() <= active.binding.source_binding
            || next.view.key.dsp().rate != meta.rate
            || next.view.key.dsp().layout != meta.layout
            || next.active_channels(meta.active_channels) != meta.active_channels
        {
            return Ok(false);
        }
        if let Some(previous) = next.source_predecessor.as_ref() {
            return Ok(previous.as_ptr() == Arc::as_ptr(&active.view));
        }
        // No source template is required only when the actual host scale already
        // equals B's target. This uses P native projection, never dB equality.
        let old = active.actual_source_target()?;
        Ok(match &next.payload {
            ProcessingPayload::Dry => matches!(old, ProcessingSourceTarget::Dry),
            ProcessingPayload::Scalar(plan) => {
                let target = match old {
                    ProcessingSourceTarget::Dry => plan.unity_target(),
                    ProcessingSourceTarget::Scalar(old) => plan.project_source_gain(&old),
                    ProcessingSourceTarget::Filtered(old) => plan.project_filter_gain(&old),
                }
                .map_err(Error::Dsp)?;
                target == plan.target()
            }
            ProcessingPayload::Filtered { compiled, .. } => {
                let target = match old {
                    ProcessingSourceTarget::Dry => compiled.unity_gain_target(),
                    ProcessingSourceTarget::Scalar(old) => compiled.project_scalar_gain(&old),
                    ProcessingSourceTarget::Filtered(old) => compiled.project_source_gain(&old),
                }
                .map_err(Error::Dsp)?;
                target == compiled.gain_target()
            }
        })
    }
    /// Nonadvancing original-owner readiness. The transaction reserved one B
    /// continuation at begin; its actual worker/facts packet may arrive after A
    /// was staged. No new intent/processing/master command is selected here.
    pub(in crate::playback::typed_transport) fn content_ready(
        &mut self,
        slot: &Slot,
        fence: Fence,
    ) -> Result<bool> {
        self.poll_pre_adoption_control()?;
        let meta = slot.meta.ok_or(Error::Invariant)?;
        if !fence.accepts(meta.identity) {
            return Err(Error::Stale);
        }
        let Some(active) = self.processing_active.as_ref() else {
            return Ok(true);
        };
        let worker = slot.worker_incarnation().ok_or(Error::Stale)?;
        if worker.identity() != meta.identity || worker.supplied() != slot.rep {
            return Err(Error::Stale);
        }
        if active.view.key.dsp().identity == meta.identity {
            if active.binding.representation == worker.representation()
                && active.binding.source_binding == worker.source_binding()
            {
                return Ok(true);
            }
            return self.cutover_continuation_ready(meta, worker);
        }
        if self
            .transaction
            .as_ref()
            .is_some_and(|txn| txn.source_transition.is_some())
        {
            return Err(Error::HandoffPhaseLimit);
        }
        if !self.transaction_adoption() || self.processing_source_staged {
            return Ok(false);
        }
        if self.direct_processing_source_ready(meta, worker)? {
            return Ok(true);
        }
        if self.processing_source_return_send.slots() == 0 {
            return Ok(false);
        }
        if self.processing_source.is_none() {
            self.processing_source = self.processing_source_receive.pop().ok();
        }
        let Some(packet) = self.processing_source.as_ref() else {
            return Ok(false);
        };
        let running_matches = packet.source == active.view.key.dsp().identity
            && packet.entry_for(&active.view).is_some()
            && self
                .processing_next
                .as_ref()
                .is_none_or(|next| packet.entry_for(&next.view).is_some());
        if !running_matches {
            let mut packet = self.processing_source.take().unwrap();
            packet.disposition = ProcessingSourceDisposition::Rejected(contract::DspReason::Stale);
            packet.cancellation.0.phase.store(3, Ordering::Release);
            assert!(self.processing_source_return_send.push(packet).is_ok());
            self.progress.advance();
            return Ok(false);
        }
        Ok(packet.target() == meta.identity
            && packet.worker == worker
            && packet.conversion.config().output_rate == meta.rate
            && packet.conversion.config().output_layout == meta.layout
            && packet.conversion.active_channels() == meta.active_channels
            && packet.conversion.representation() == slot.rep)
    }
    /// T reserves exact map/timeline/stamp capacity, invokes execute on its
    /// staging bytes once, then commits that AppendReservation on success.
    /// A full ledger returns before execute, so no numerical state advances.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::playback::typed_transport) fn pack_with_reservation(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
        gain: pcm::Gain<f64>,
        encoding: pcm::Encoding,
        fence: Fence,
        physical_start: u64,
        reserve: &mut NativeSliceSink<'_>,
    ) -> Result<pcm::PackStats> {
        // The configured/incremental API is closed to legacy numerical banks.
        // Their separate compatibility service never issues canonical schedules.
        if self.active.is_some() || self.second.is_some() {
            return Err(Error::Invariant);
        }
        self.pack_inner(
            slot,
            offset,
            frames,
            gain,
            encoding,
            &mut [],
            fence,
            physical_start,
            Some(reserve),
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn pack_inner(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
        gain: pcm::Gain<f64>,
        encoding: pcm::Encoding,
        out: &mut [u8],
        fence: Fence,
        physical_start: u64,
        reserve: Option<&mut NativeSliceSink<'_>>,
    ) -> Result<pcm::PackStats> {
        self.source_wait = false;
        let result = self.pack_inner_reserved(
            slot,
            offset,
            frames,
            gain,
            encoding,
            out,
            fence,
            physical_start,
            reserve,
        );
        if result.is_ok() {
            if let Some(txn) = self.transaction.as_mut() {
                debug_assert_eq!(txn.next_physical, physical_start);
                txn.next_physical = physical_start
                    .checked_add(frames as u64)
                    .expect("validated append end");
            }
            if let Some(worker) = self.pack_incarnation {
                let _ = self.publish_preparation_basis(worker)?;
            }
        }
        result
    }
    #[allow(clippy::too_many_arguments)]
    fn pack_inner_reserved(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
        gain: pcm::Gain<f64>,
        encoding: pcm::Encoding,
        out: &mut [u8],
        fence: Fence,
        physical_start: u64,
        mut reserve: Option<&mut NativeSliceSink<'_>>,
    ) -> Result<pcm::PackStats> {
        let meta = slot.meta.ok_or(Error::Invariant)?;
        if !self.content_ready(slot, fence)? {
            self.source_wait = true;
            return Err(Error::HandoffNotReady);
        }
        self.pack_incarnation = slot.worker_incarnation();
        if self.pack_incarnation.is_some_and(|worker| {
            worker.identity() != meta.identity || worker.supplied() != slot.rep
        }) {
            return Err(Error::Stale);
        }
        let mut select = self.append_transaction_slice(meta, physical_start, frames)?;
        if let Some(cut) = self
            .cutover
            .as_ref()
            .filter(|c| c.identity() == meta.identity)
        {
            let start = meta
                .output_span
                .start
                .checked_add(offset as u64)
                .ok_or(Error::Capacity)?;
            let end = start.checked_add(frames as u64).ok_or(Error::Capacity)?;
            if !self.cutover_crossed && start < cut.output_ordinal() {
                if end > cut.output_ordinal() || slot.rep != cut.old_representation() {
                    return Err(Error::Stale);
                }
                select = false;
                if let Some(txn) = self.transaction.as_mut() {
                    txn.selected = false;
                }
            } else if !self.cutover_crossed {
                let active = self
                    .processing_active
                    .as_ref()
                    .ok_or(Error::HandoffNotReady)?;
                if !matches!(active.payload, ProcessingPayload::Dry)
                    || self.processing_fade.is_some()
                    || self.processing_next.is_some()
                {
                    return Err(Error::Stale);
                }
                let binding = active.binding();
                let precision = cut.conversion().selected_precision();
                let desired = self
                    .sources
                    .desired_processing
                    .ok_or(Error::HandoffNotReady)?;
                if start != cut.output_ordinal()
                    || slot.rep != cut.new_representation()
                    || binding.representation != cut.old_incarnation()
                    || desired.stamp().revision < cut.intent().stamp().revision
                    || desired.stamp().revision == cut.intent().stamp().revision
                        && desired != cut.intent()
                    || active.view.key.dsp().identity != meta.identity
                {
                    return Err(Error::Stale);
                }
                let actual = self.pack_incarnation.ok_or(Error::HandoffNotReady)?;
                if actual.representation() != cut.new_incarnation()
                    || actual.source_binding() != binding.source_binding
                    || actual.identity() != meta.identity
                    || actual.supplied() != slot.rep
                {
                    return Err(Error::Stale);
                }
                if let Some(active) = self.processing_active.as_mut() {
                    if active.binding.source_binding != actual.source_binding() {
                        return Err(Error::Stale);
                    }
                    active.binding.representation = actual.representation();
                }
                self.switch_scratch_precision(precision)?;
                self.cutover_crossed = true;
                select = self.transaction_adoption();
                if let Some(txn) = self.transaction.as_mut() {
                    txn.selected = true;
                }
            } else if slot.rep != cut.new_representation() {
                return Err(Error::Stale);
            }
        }
        if let Some(candidate) = self.processing_waiting.as_ref()
            && candidate.view.key.dsp().identity == meta.identity
            && !self.authenticate_processing_binding(candidate.binding(), meta.identity)
        {
            select = false;
        }
        self.sources.note_identity(meta.identity);
        if select && self.transaction.is_none() {
            self.output
                .select(meta.identity.output_epoch, &self.sources.quota)?;
        }
        if self.processing_active.is_some()
            || self.processing_waiting.is_some()
            || self.processing_next.is_some()
        {
            // Select a superseding reverse leg before projecting that one
            // frozen transition onto B; an already obsolete bank cannot swap
            // merely because B happens to be the transaction's first content.
            if select && self.processing_fade.is_some() {
                self.select_processing(meta, fence, physical_start)?;
            }
            let rebound = self.select_processing_source(meta, slot.rep, fence, physical_start)?;
            if !select && !rebound {
                let _ = self.select_processing_live(meta, fence)?;
            }
            if !rebound
                && (select
                    || self
                        .processing_active
                        .as_ref()
                        .is_some_and(|a| a.view.key.dsp().identity != meta.identity))
            {
                self.select_processing(meta, fence, physical_start)?;
            }
        }
        if self.processing_active.is_some() || self.processing_next.is_some() {
            if let Some(reserve) = reserve.as_mut() {
                return self.pack_processing(
                    slot,
                    offset,
                    frames,
                    gain,
                    encoding,
                    physical_start,
                    *reserve,
                );
            }
            let mut written: usize = 0;
            let mut direct = |plan: NativeSliceReservation,
                              execute: &mut NativeSliceExecutor<'_>| {
                let bytes = plan
                    .frames
                    .checked_mul(meta.layout.channels())
                    .and_then(|n| n.checked_mul(encoding.bytes()))
                    .ok_or(Error::Capacity)?;
                let end = written.checked_add(bytes).ok_or(Error::Capacity)?;
                let dest = out.get_mut(written..end).ok_or(Error::Capacity)?;
                let result = execute(dest);
                if result.is_ok() {
                    written = end;
                }
                result
            };
            return self.pack_processing(
                slot,
                offset,
                frames,
                gain,
                encoding,
                physical_start,
                &mut direct,
            );
        }
        self.select_source(meta)?;
        #[cfg(test)]
        {
            self.probe_frame = physical_start;
            self.probe_frames = frames;
        }
        if select {
            self.select(meta, fence)?;
        }
        if let Some(sink) = reserve.as_mut() {
            if self.active.is_some() || self.second.is_some() {
                return Err(Error::Invariant);
            }
            return self.pack_legacy_reserved(
                slot,
                offset,
                frames,
                gain,
                encoding,
                physical_start,
                *sink,
            );
        }
        self.pack_legacy_body(slot, offset, frames, gain, encoding, out, physical_start)
    }
    #[allow(clippy::too_many_arguments)]
    fn pack_legacy_body(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
        gain: pcm::Gain<f64>,
        encoding: pcm::Encoding,
        out: &mut [u8],
        physical_start: u64,
    ) -> Result<pcm::PackStats> {
        let meta = slot.meta.ok_or(Error::Invariant)?;
        self.note_source_span(meta, physical_start, frames)?;
        // Select first: an arriving plan anchors from the preceding slice.
        // Observe only after selection and before every possible pack route.
        self.output.observe_legacy(gain);
        if self.active.is_none() {
            if self.output.command.is_some() {
                return self.pack_output_only(slot, offset, frames, encoding, out, physical_start);
            }
            let stats = slot.pack(offset, frames, gain, encoding, out)?;
            self.staged_frames = self
                .staged_frames
                .checked_add(frames)
                .ok_or(Error::Capacity)?;
            return Ok(stats);
        }
        if matches!(
            self.topology.staged.phase,
            TopologyPhase::FadeOut | TopologyPhase::FadeIn
        ) {
            return self.pack_fade_swap(slot, offset, frames, gain, encoding, out, physical_start);
        }
        if self.topology.processing() || (self.topology.recovering() && !self.gain_pending) {
            return self.pack_topology(slot, offset, frames, gain, encoding, out, physical_start);
        }
        let channels = meta.layout.channels();
        let mut stats = pcm::PackStats::default();
        let mut done = 0;
        let mut new_only_start = if self.ramping
            || self.gain_pending
            || self.active.as_ref().unwrap().source_pending()
        {
            None
        } else {
            Some(0)
        };
        let bypass_gain = if self.output.command.is_some() {
            pcm::Gain::new(1.0, false)?
        } else {
            gain
        };
        // Original I32 bypass is retained only at the exact existing eligibility
        // boundary; no filter/ramp/tail exists for exact_flat_unity in this stage.
        if !self.ramping
            && !self.gain_pending
            && self.active.as_ref().unwrap().source_unity()
            && self.active.as_ref().unwrap().scalar.is_none()
            && (self.output.command.is_none() || self.output.held_unity()?)
            && self.active.as_ref().unwrap().compiled.exact_flat_unity()
            && bypass_gain.unity()
            && slot.bypass
            && matches!(slot.data, Data::I32(_))
        {
            self.record_bypass_history(slot, offset, frames)?;
            self.output.note(physical_start, frames)?;
            stats = slot.pack(offset, frames, bypass_gain, encoding, out)?;
            if let Some((binding, phase)) = self.processing_snapshot(physical_start)? {
                self.note_processing(meta, offset, physical_start, frames, phase, binding)?;
            }
            done = frames;
        }
        while done < frames {
            let active = self.active.as_ref().ok_or(Error::Invariant)?;
            let mut n = (frames - done)
                .min(self.window_frames)
                .min(self.output.limit())
                .min(active.source_limit())
                .min(active.compiled.horizon());
            if !self.ramping && self.topology.recovering() {
                let recovery = self.topology.recovery.as_ref().ok_or(Error::Invariant)?;
                n = n.min((recovery.total_frames().get() - self.topology.recovery_offset) as usize);
            }
            if self.ramping || self.gain_pending {
                let owner = if self.gain_pending {
                    self.waiting.as_ref().ok_or(Error::Invariant)?
                } else {
                    active
                };
                let Some(transition::Plan {
                    shape: transition::Shape::Gain(plan),
                    ..
                }) = owner.selected_transition()
                else {
                    return Err(Error::Invariant);
                };
                let offset = if self.gain_pending {
                    0
                } else {
                    self.ramp_offset
                };
                let plan = self.gain_curve.as_ref().unwrap_or(plan);
                n = n
                    .min(owner.compiled.horizon())
                    .min((plan.total_frames().get() - offset) as usize);
            }
            if !self.ramping && !self.gain_pending && !active.source_pending() {
                new_only_start.get_or_insert(done);
            }
            let processing = self.processing_snapshot(physical_start + done as u64)?;
            let range = (offset + done) * channels..(offset + done + n) * channels;
            let bytes = n * channels * encoding.bytes();
            let dest = &mut out[done * channels * encoding.bytes()..][..bytes];
            macro_rules! process {
                ($input:expr, $output:expr, $history:expr, $ty:ty, $method:ident, $check:ident, $ramp:ident, $source:ident, $float:ident) => {{
                    let count = n * channels;
                    let borrowed: &[$ty] = match &slot.data {
                        Data::$float(v) => &v[range.clone()],
                        Data::I32(v) => {
                            let pcm::Representation::I32 { valid_bits } = slot.rep else {
                                return Err(Error::Invariant);
                            };
                            pcm::integer_to_float(
                                pcm::PcmView::new(
                                    pcm::Samples::Interleaved(&v[range.clone()]),
                                    n,
                                    meta.layout,
                                )?,
                                valid_bits,
                                slot.policy,
                                &mut $input[..count],
                            )?;
                            &$input[..count]
                        }
                        _ => return Err(Error::Dsp(DspError::Precision)),
                    };
                    if self.gain_pending {
                        let next = self.waiting.as_ref().ok_or(Error::Invariant)?;
                        let Some(transition::Plan {
                            shape: transition::Shape::Gain(plan),
                            ..
                        }) = next.selected_transition()
                        else {
                            return Err(Error::Invariant);
                        };
                        let plan = self.gain_curve.as_ref().unwrap_or(plan);
                        let check = self.active.as_ref().ok_or(Error::Invariant)?.state.$check(
                            &next.compiled,
                            plan,
                            0,
                            borrowed,
                        );
                        let mut candidate = self.waiting.take().ok_or(Error::Invariant)?;
                        let (retired, state, reason) = if check.is_ok() {
                            let mut old = self.active.take().ok_or(Error::Invariant)?;
                            std::mem::swap(&mut old.state, &mut candidate.state);
                            self.active = Some(candidate);
                            self.adoption = self.adoption.checked_add(1).ok_or(Error::Capacity)?;
                            self.applied = false;
                            self.ramping = true;
                            self.ramp_offset = 0;
                            self.accepted_ramp_frames = 0;
                            self.topology.recovery = None;
                            self.topology.recovery_offset = 0;
                            (
                                old,
                                contract::DspState::Superseded,
                                contract::DspReason::Stale,
                            )
                        } else {
                            // P checked on a copy; last-good history is intact.
                            (
                                candidate,
                                contract::DspState::Rejected,
                                contract::DspReason::NumericalFault,
                            )
                        };
                        stage_event(
                            &mut self.staged,
                            &mut self.staged_len,
                            Staged {
                                reply: Reply {
                                    receipt: retired.receipt(state, Some(reason)),
                                    retired: Some(retired),
                                },
                                adoption: None,
                            },
                        );
                        self.gain_pending = false;
                        if !self.ramping {
                            new_only_start.get_or_insert(done);
                        }
                    }
                    let active = self.active.as_mut().ok_or(Error::Invariant)?;
                    if active.effective_identity() != meta.identity {
                        return Err(Error::HandoffNotReady);
                    }
                    if let Some(scalar) = &active.scalar {
                        scalar
                            .$method(borrowed, &mut $output[..count])
                            .map_err(Error::Dsp)?;
                    } else if self.ramping {
                        let Some(transition::Plan {
                            shape: transition::Shape::Gain(plan),
                            ..
                        }) = (if active.selected_alternate {
                            active.alternate_transition.as_deref()
                        } else {
                            active.transition.as_deref()
                        })
                        else {
                            return Err(Error::Invariant);
                        };
                        let plan = self.gain_curve.as_ref().unwrap_or(plan);
                        active
                            .state
                            .$ramp(
                                &active.compiled,
                                plan,
                                self.ramp_offset,
                                borrowed,
                                &mut $output[..count],
                            )
                            .map_err(Error::Dsp)?;
                        self.ramp_offset += n as u32;
                        self.ramping = self.ramp_offset < plan.total_frames().get();
                    } else {
                        if let Some(result) = transition::$source(
                            &mut active.source_gain,
                            &active.compiled,
                            &mut active.state,
                            borrowed,
                            &mut $output[..count],
                        ) {
                            result.map_err(Error::Dsp)?;
                            if self.topology.recovering() {
                                self.topology.recovery_offset += n as u32;
                                self.topology.staged.recovery_frames += n as u32;
                            }
                        } else if self.topology.recovering() {
                            active
                                .state
                                .$ramp(
                                    &active.compiled,
                                    self.topology.recovery.as_ref().unwrap(),
                                    self.topology.recovery_offset,
                                    borrowed,
                                    &mut $output[..count],
                                )
                                .map_err(Error::Dsp)?;
                            self.topology.recovery_offset += n as u32;
                            self.topology.staged.recovery_frames += n as u32;
                        } else {
                            active
                                .state
                                .$method(&active.compiled, borrowed, &mut $output[..count])
                                .map_err(Error::Dsp)?;
                        }
                    }
                    output_apply!(
                        self.output,
                        $output,
                        count,
                        channels,
                        n,
                        physical_start + done as u64,
                        $ty,
                        $float
                    );
                    let final_gain = if self.output.command.is_some() {
                        pcm::Gain::new(1.0, false)?
                    } else {
                        gain
                    };
                    let s = pcm::pack_float(
                        pcm::PcmView::new(
                            pcm::Samples::Interleaved(&$output[..count]),
                            n,
                            meta.layout,
                        )?,
                        encoding,
                        pcm::Gain::new(final_gain.scalar() as $ty, final_gain.muted())?,
                        meta.active_channels,
                        dest,
                    )?;
                    // Typed pre-profile history. No PCM mutation, normalization
                    // round trip, or output tail padding. Topology replays this
                    // same bounded raw history on the second bank only.
                    for row in borrowed.chunks_exact(channels) {
                        let start = self.history_cursor * channels;
                        $history[start..start + channels].copy_from_slice(row);
                        self.history_cursor =
                            (self.history_cursor + 1) % ($history.len() / channels);
                        self.history_frames =
                            (self.history_frames + 1).min($history.len() / channels);
                    }
                    self.history_total = self
                        .history_total
                        .checked_add(n as u64)
                        .ok_or(Error::Capacity)?;
                    s
                }};
            }
            let part = match &mut self.scratch {
                Scratch::F32 {
                    input,
                    output,
                    history,
                    ..
                } => process!(
                    input,
                    output,
                    history,
                    f32,
                    process_f32,
                    check_gain_ramp_f32,
                    process_gain_ramp_f32,
                    source_f32,
                    F32
                ),
                Scratch::F64 {
                    input,
                    output,
                    history,
                    ..
                } => process!(
                    input,
                    output,
                    history,
                    f64,
                    process_f64,
                    check_gain_ramp_f64,
                    process_gain_ramp_f64,
                    source_f64,
                    F64
                ),
            };
            if let Some((binding, phase)) = processing {
                self.note_processing(
                    meta,
                    offset + done,
                    physical_start + done as u64,
                    n,
                    phase,
                    binding,
                )?;
            }
            stats.samples += part.samples;
            stats.clipped += part.clipped;
            done += n;
        }
        let span = pcm::FrameSpan {
            start: physical_start
                .checked_add(new_only_start.unwrap_or(frames) as u64)
                .ok_or(Error::Clock)?,
            frames: (frames - new_only_start.unwrap_or(frames)) as u64,
        };
        span.end()?;
        let epoch = std::num::NonZeroU64::new(meta.identity.output_epoch).ok_or(Error::Stale)?;
        // Retain the first physical new-only slice for EACH adoption in this
        // write. Cumulative accepted_frames is a separate post-write counter.
        let already_staged = self.staged[..self.staged_len]
            .iter()
            .flatten()
            .any(|event| event.adoption == Some(self.adoption));
        if span.frames > 0 && !self.applied && !already_staged {
            let mut receipt = self
                .active
                .as_ref()
                .ok_or(Error::Invariant)?
                .receipt(contract::DspState::Applied, None);
            receipt.span = Some(contract::AcceptedOutputSpan {
                output_epoch: epoch,
                span,
            });
            receipt.identity = meta.identity;
            self.stage(Staged {
                reply: Reply {
                    receipt,
                    retired: None,
                },
                adoption: Some(self.adoption),
            });
        }
        self.staged_frames += frames;
        Ok(stats)
    }
    #[allow(clippy::too_many_arguments)]
    fn pack_legacy_reserved(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
        gain: pcm::Gain<f64>,
        encoding: pcm::Encoding,
        physical: u64,
        sink: &mut NativeSliceSink<'_>,
    ) -> Result<pcm::PackStats> {
        let meta = slot.meta.ok_or(Error::Invariant)?;
        let mut done = 0;
        let mut stats = pcm::PackStats::default();
        while done < frames {
            // Legacy topology replay can change its output phase during its
            // priming algorithm; its independent general replacement route is
            // selected for production. Do not invent a prepack recurrence here.
            if self.topology.processing() || self.topology.recovering() {
                return Err(Error::HandoffNotReady);
            }
            let mut n = (frames - done)
                .min(self.window_frames)
                .min(256)
                .min(self.output.limit());
            if let Some(active) = self.active.as_ref() {
                n = n.min(active.compiled.horizon()).min(active.source_limit());
            }
            if self.ramping || self.gain_pending {
                let owner = if self.gain_pending {
                    self.waiting.as_ref()
                } else {
                    self.active.as_ref()
                }
                .ok_or(Error::Invariant)?;
                let curve = self
                    .gain_curve
                    .as_ref()
                    .or_else(|| {
                        owner.selected_transition().and_then(|p| {
                            if let transition::Shape::Gain(curve) = &p.shape {
                                Some(curve)
                            } else {
                                None
                            }
                        })
                    })
                    .ok_or(Error::Invariant)?;
                n = n.min(
                    (curve.total_frames().get()
                        - if self.gain_pending {
                            0
                        } else {
                            self.ramp_offset
                        }) as usize,
                );
            }
            let at = physical.checked_add(done as u64).ok_or(Error::Capacity)?;
            let txn = self.transaction.as_ref().ok_or(Error::Invariant)?;
            let content = contract::ContentWriteSpan::new(
                txn.extent,
                meta.identity,
                pcm::FrameSpan {
                    start: at,
                    frames: n as u64,
                },
                pcm::FrameSpan {
                    start: meta
                        .output_span
                        .start
                        .checked_add((offset + done) as u64)
                        .ok_or(Error::Capacity)?,
                    frames: n as u64,
                },
            )
            .map_err(|_| Error::Stale)?;
            let stamp = if let Some((binding, recurrence)) = self.processing_snapshot(at)? {
                NativeCanonicalStamp::Processing(NativeProcessingStamp {
                    intent: binding.intent,
                    representation: binding.representation,
                    source_binding: binding.source_binding,
                    precision: match self.scratch {
                        Scratch::F32 { .. } => pcm::Precision::F32,
                        Scratch::F64 { .. } => pcm::Precision::F64,
                    },
                    recurrence,
                })
            } else {
                if self.active.is_some() {
                    return Err(Error::HandoffNotReady);
                }
                let master_origin = self
                    .output
                    .command
                    .filter(|c| self.output.offset < c.plan.total_frames().get())
                    .map(|c| -> Result<(u64, u32)> {
                        Ok((
                            at.checked_sub(self.output.offset as u64)
                                .ok_or(Error::Invariant)?,
                            c.plan.total_frames().get(),
                        ))
                    })
                    .transpose()?;
                NativeCanonicalStamp::Dry {
                    incarnation: slot.worker_incarnation(),
                    supplied: slot.rep,
                    policy: slot.policy,
                    bypass: slot.bypass,
                    gain: gain.scalar().to_bits(),
                    muted: gain.muted(),
                    master_revision: self.output.command.map(|c| c.revision),
                    master_incarnation: self.output.incarnation.map(|m| m.id()),
                    master_origin,
                }
            };
            let plan = NativeSliceReservation {
                content,
                slot_offset: offset + done,
                frames: n,
                supplied: slot.rep,
                stamp,
            };
            let mut invoked = false;
            let mut execute = |dest: &mut [u8]| {
                if invoked || dest.len() != n * meta.layout.channels() * encoding.bytes() {
                    return Err(Error::Invariant);
                }
                invoked = true;
                self.pack_legacy_body(slot, offset + done, n, gain, encoding, dest, at)
            };
            let part = sink(plan, &mut execute)?;
            if !invoked {
                return Err(Error::Invariant);
            }
            stats.samples += part.samples;
            stats.clipped += part.clipped;
            done += n;
        }
        Ok(stats)
    }
    pub(super) fn commit(&mut self, frames: usize) {
        #[cfg(test)]
        {
            self.probe_frame = self.accepted_frames;
            self.probe_frames = frames;
            self.probe_record("native_commit", "SuccessfulWrite", 0, None, false);
        }
        if self.staged_frames > 0 {
            self.output.accepted_offset = self.output.offset;
            self.output.accepted_revision = self.output.command.map(|c| c.revision);
        }
        if let Some(receipt) = self.output.staged.take() {
            match self.output.replies.push(receipt) {
                Ok(()) => self.output.applied = true,
                Err(rtrb::PushError::Full(value)) => self.output.staged = Some(value),
            }
        }
        self.baseline_submitted |= frames > 0;
        self.topology.accepted = self.topology.staged;
        self.accepted_ramp_frames = self.ramp_offset;
        self.accepted_frames = self
            .accepted_frames
            .checked_add(self.staged_frames as u64)
            .expect("prevalidated native acceptance counter");
        self.staged_accepted = true;
        // Cross-lane publication order: a dependent effective-source Applied
        // must never precede the actual native-confirmed binding transfer.
        // I drains source replies again after acquiring each DSP publication.
        self.commit_source_observation();
        #[cfg(test)]
        if let Some(gate) = &self.source_commit_gate {
            gate.pass();
        }
        self.flush_staged();
    }
    fn flush_staged(&mut self) -> bool {
        for index in 0..self.staged_len {
            let Some(event) = self.staged[index].take() else {
                continue;
            };
            if !self.staged_accepted && event.adoption.is_some() {
                continue;
            }
            let names_active = self.staged_accepted && event.adoption == Some(self.adoption);
            // Capacity was reserved before any state/adoption advance. No other
            // producer can consume it. An impossible Full still retains actual
            // ownership/receipt rather than freeing or misreporting on render.
            #[cfg(test)]
            self.probe_record(
                "reply_enqueue_begin",
                "CapacityReserved",
                0,
                Some(event.reply.receipt),
                event.reply.retired.is_some(),
            );
            #[cfg(test)]
            let probe_receipt = event.reply.receipt;
            #[cfg(test)]
            let probe_returned = event.reply.retired.is_some();
            if let Err(rtrb::PushError::Full(reply)) = self.replies.push(event.reply) {
                self.staged[index] = Some(Staged {
                    reply,
                    adoption: event.adoption,
                });
                return false;
            }
            #[cfg(test)]
            self.probe_record(
                "reply_enqueue",
                if self.staged_accepted {
                    "AfterSuccessfulWrite"
                } else {
                    "NonAdoptionControlFlush"
                },
                0,
                Some(probe_receipt),
                probe_returned,
            );
            if names_active {
                self.applied = true;
            }
        }
        self.staged_len = 0;
        self.staged_accepted = false;
        true
    }
    pub(super) fn abort(&mut self, error: Error) {
        self.poisoned = true;
        self.sources.quota.closed.store(true, Ordering::Release);
        self.transaction = None;
        self.cutover_barrier.store(0, Ordering::Release);
        self.progress.cutover_advance();
        self.progress.service_advance();
        self.progress.advance();
        self.processing_staged.fill(None);
        self.master_staged.fill(None);
        self.native_regions.fill(None);
        self.processing_len = 0;
        self.revoke_live_owner();
        self.output.staged = None;
        self.flush_processing_returns();
        // Unsubmitted Applied events have no owner payload and are suppressed.
        // Return all staged descriptor ownership off render, in original order.
        if !self.flush_staged() {
            return;
        }
        if let Some(active) = &self.active {
            let receipt = active.receipt(
                contract::DspState::Interrupted,
                Some(if matches!(error, Error::Dsp(_) | Error::Pcm(_)) {
                    contract::DspReason::NumericalFault
                } else {
                    contract::DspReason::OutputRetired
                }),
            );
            let _ = self.replies.push(Reply {
                receipt,
                retired: None,
            });
        }
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/render_dsp.rs"]
mod tests;

/// Lexical original-thread escape for explicit unqualified resource probes.
/// It is absent from production and never supplies an admission receipt.
#[cfg(test)]
pub(super) mod live_probe {
    use std::{cell::Cell, marker::PhantomData, rc::Rc};
    thread_local! { static DEPTH: Cell<usize> = const { Cell::new(0) }; }
    pub fn enabled() -> bool {
        DEPTH.get() != 0
    }
    pub struct Scope(PhantomData<Rc<()>>);
    impl Scope {
        pub fn enter() -> Self {
            DEPTH.set(DEPTH.get().checked_add(1).unwrap());
            Self(PhantomData)
        }
    }
    impl Drop for Scope {
        fn drop(&mut self) {
            DEPTH.set(DEPTH.get().checked_sub(1).unwrap());
        }
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/eq_select_probe.rs"]
pub(crate) mod select_probe;
