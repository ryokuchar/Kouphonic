//! Control-prepared transition ownership. Numerical interpolation remains in P.
use super::*;
use processing::eq::{
    GainRampPlan, GainTarget, MixPlan, prepare_gain_ramp, prepare_mix, transition_guard_targets,
};
use std::num::NonZeroU32;

pub(super) struct SourceGain {
    pub(super) normal: GainRampPlan,
    pub(super) curve: GainRampPlan,
    pub(super) hold: GainTarget,
    pub(super) offset: u32,
}
impl SourceGain {
    pub(super) fn held(normal: GainRampPlan, hold: GainTarget) -> Self {
        Self {
            offset: normal.total_frames().get(),
            curve: normal.clone(),
            normal,
            hold,
        }
    }
    fn bridge(
        normal: GainRampPlan,
        template: &GainRampPlan,
        actual: &GainTarget,
        ordinary: bool,
    ) -> Result<Self> {
        let hold = template
            .target_at(template.total_frames().get())
            .map_err(Error::Dsp)?;
        if &hold == actual {
            return Ok(Self::held(normal, hold));
        }
        Ok(Self {
            normal,
            curve: reanchor(template, actual, ordinary)?,
            hold,
            offset: 0,
        })
    }
    pub(super) fn pending(&self) -> bool {
        self.offset < self.curve.total_frames().get()
    }
    pub(super) fn frame_limit(&self) -> usize {
        if self.pending() {
            (self.curve.total_frames().get() - self.offset) as usize
        } else {
            usize::MAX
        }
    }
    pub(super) fn actual(&self) -> Result<GainTarget> {
        if self.pending() {
            self.curve.target_at(self.offset).map_err(Error::Dsp)
        } else {
            Ok(self.hold.clone())
        }
    }
    pub(super) fn retarget(&mut self, template: &GainRampPlan, ordinary: bool) -> Result<()> {
        let actual = self.actual()?;
        let hold = template
            .target_at(template.total_frames().get())
            .map_err(Error::Dsp)?;
        self.curve = reanchor(template, &actual, ordinary)?;
        self.offset = if hold == actual {
            self.curve.total_frames().get()
        } else {
            0
        };
        self.hold = hold;
        Ok(())
    }
}
macro_rules! source_process {
    ($name:ident, $ty:ty, $ramp:ident, $hold:ident) => {
        pub(super) fn $name(
            source: &mut Option<SourceGain>,
            compiled: &CompiledDsp,
            state: &mut processing::eq::DspState,
            input: &[$ty],
            output: &mut [$ty],
        ) -> Option<processing::eq::DspResult<processing::eq::StateBounds>> {
            let source = source.as_mut()?;
            let ramping = source.pending();
            let result = if ramping {
                state.$ramp(compiled, &source.curve, source.offset, input, output)
            } else {
                state.$hold(compiled, &source.hold, input, output)
            };
            if result.is_ok() && ramping {
                source.offset += (input.len() / compiled.channels()) as u32;
            }
            Some(result)
        }
    };
}
source_process!(
    source_f32,
    f32,
    process_gain_ramp_f32,
    process_gain_target_f32
);
source_process!(
    source_f64,
    f64,
    process_gain_ramp_f64,
    process_gain_target_f64
);
impl Prepared {
    pub(super) fn effective_identity(&self) -> pcm::Identity {
        self.source_identity.unwrap_or(self.key.identity)
    }
    pub(super) fn source_limit(&self) -> usize {
        self.source_gain
            .as_ref()
            .map_or(usize::MAX, SourceGain::frame_limit)
    }
    pub(super) fn source_pending(&self) -> bool {
        self.source_gain.as_ref().is_some_and(SourceGain::pending)
    }
    pub(super) fn source_unity(&self) -> bool {
        self.source_gain
            .as_ref()
            .is_none_or(|s| !s.pending() && s.hold == self.compiled.gain_target())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceBasis {
    pub sequence: std::num::NonZeroU64,
    pub output_epoch: std::num::NonZeroU64,
    pub source: pcm::Identity,
    pub binding: Option<contract::SourceBindingSerial>,
    pub running: [Option<contract::DescriptorOwner>; 2],
    pub pending: Option<contract::DescriptorOwner>,
    pub latest: contract::IntentStamp,
}
impl SourceBasis {
    fn owners(self) -> [Option<contract::DescriptorOwner>; 3] {
        [self.running[0], self.running[1], self.pending]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceExchangeRequest {
    pub token: contract::OperationToken,
    pub job: contract::CompileJobId,
    pub serial: contract::SourceBindingSerial,
}
pub(super) struct SourceQuota {
    count: AtomicUsize,
    active: AtomicBool,
    pub(super) closed: AtomicBool,
    publication: AtomicUsize,
    pub(super) initial_waiting: AtomicBool,
    pub(super) ordinary: AtomicBool,
    pub(super) output_cost_refusal: AtomicU64,
    pub(super) rejected_source: AtomicU64,
}
pub(super) struct SourcePublication<'a>(&'a AtomicUsize);
impl Drop for SourcePublication<'_> {
    fn drop(&mut self) {
        self.0.fetch_and(!1, Ordering::Release);
    }
}
impl SourceQuota {
    pub(super) fn begin_publication(&self) -> Result<SourcePublication<'_>> {
        self.publication
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| SourcePublication(&self.publication))
            .map_err(|_| Error::Canceled)
    }
    pub(super) fn new() -> Self {
        Self {
            count: AtomicUsize::new(0),
            active: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            publication: AtomicUsize::new(0),
            initial_waiting: AtomicBool::new(false),
            ordinary: AtomicBool::new(false),
            output_cost_refusal: AtomicU64::new(0),
            rejected_source: AtomicU64::new(0),
        }
    }
    pub(super) fn reserve(quota: &Arc<Self>) -> Result<SourceExchangePermit> {
        if quota.closed.load(Ordering::Acquire) {
            return Err(Error::Canceled);
        }
        let cap = if quota.active.load(Ordering::Acquire) {
            2
        } else {
            1
        };
        quota
            .count
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < cap).then_some(n + 1)
            })
            .map_err(|_| Error::Busy)?;
        Ok(SourceExchangePermit {
            quota: quota.clone(),
        })
    }
}
/// Packet-only ownership budget, independent of Prepared/view permits. Acquire
/// on control before numerical build; return/drop only on a joined control owner.
pub struct SourceExchangePermit {
    quota: Arc<SourceQuota>,
}
impl Drop for SourceExchangePermit {
    fn drop(&mut self) {
        self.quota.count.fetch_sub(1, Ordering::AcqRel);
    }
}
pub struct SourceExchangePacket {
    permit: SourceExchangePermit,
    request: SourceExchangeRequest,
    basis: SourceBasis,
    entries: [Option<SourceProfileEntry>; 3],
    pairs: [Option<SourcePairEntry>; 3],
}
impl SourceExchangePacket {
    pub fn ordinary_scalar_cost_class(&self) -> CostResult<processing::eq::OrdinaryCostWitness> {
        let mut witness = None;
        for entry in self.entries.iter().flatten() {
            witness = Some(entry.ordinary_class()?);
        }
        for pair in self.pairs.iter().flatten() {
            pair.ordinary_class()?;
        }
        witness.ok_or(contract::DspReason::PrimingUnqualified)
    }
    /// Complete immutable bounded input set for control-side P cost
    /// certification. No latest-only selection, numerical owner or permit
    /// clone is created. These borrows alone do not establish eligibility.
    pub fn ordinary_entries(&self) -> &[Option<SourceProfileEntry>; 3] {
        &self.entries
    }
    pub fn ordinary_pairs(&self) -> &[Option<SourcePairEntry>; 3] {
        &self.pairs
    }
    pub fn prepare(
        permit: SourceExchangePermit,
        request: SourceExchangeRequest,
        basis: SourceBasis,
        entries: [Option<SourceProfileEntry>; 3],
        pairs: [Option<SourcePairEntry>; 3],
    ) -> Result<Box<Self>> {
        let first = entries
            .iter()
            .flatten()
            .next()
            .ok_or(Error::HandoffNotReady)?;
        let expected = basis.owners();
        if basis.running[0].is_none()
            || basis.source.output_epoch != basis.output_epoch.get()
            || first.next.identity.output_epoch != basis.output_epoch.get()
            || first.next.identity.session != basis.source.session
            || first.next.identity.device_generation != basis.source.device_generation
            || first.next.identity.settings_revision != basis.source.settings_revision
            || basis.binding.is_some_and(|old| request.serial <= old)
        {
            return Err(Error::HandoffNotReady);
        }
        let mut latest = false;
        let mut owners: [Option<contract::DescriptorOwner>; 3] = [None; 3];
        for (i, e) in entries.iter().flatten().enumerate() {
            let owner = contract::DescriptorOwner::from_key(&e.anchor);
            if !expected.contains(&Some(owner))
                || owners.contains(&Some(owner))
                || e.next.identity != first.next.identity
                || e.next.source != first.next.source
                || e.next.metadata_revision != first.next.metadata_revision
                || e.next.header_policy != first.next.header_policy
                || e.next.rate != first.next.rate
                || e.next.layout != first.next.layout
                || e.next.precision != first.next.precision
                || e.active != first.active
                || e.eq != first.eq
                || e.basis != first.basis
            {
                return Err(Error::HandoffNotReady);
            }
            owners[i] = Some(owner);
            if owner.intent == basis.latest.revision {
                latest = e.anchor.document_revision == basis.latest.document
                    && e.anchor.profile_id == basis.latest.profile
                    && e.anchor.profile_revision == basis.latest.profile_revision
                    && e.selection.target == basis.latest.target;
            }
        }
        if !latest
            || expected
                .iter()
                .flatten()
                .any(|o| !owners.contains(&Some(*o)))
        {
            return Err(Error::HandoffNotReady);
        }
        let mut seen: [Option<[contract::DescriptorOwner; 2]>; 3] = [None; 3];
        for (i, p) in pairs.iter().flatten().enumerate() {
            let pair = [
                contract::DescriptorOwner::from_key(&p.anchors[0]),
                contract::DescriptorOwner::from_key(&p.anchors[1]),
            ];
            if pair[0] == pair[1]
                || pair.iter().any(|o| !owners.contains(&Some(*o)))
                || seen
                    .iter()
                    .flatten()
                    .any(|old| old.contains(&pair[0]) && old.contains(&pair[1]))
            {
                return Err(Error::HandoffNotReady);
            }
            for (index, owner) in pair.iter().enumerate() {
                let e = entries
                    .iter()
                    .flatten()
                    .find(|e| contract::DescriptorOwner::from_key(&e.anchor) == *owner)
                    .ok_or(Error::HandoffNotReady)?;
                if p.anchors[index] != e.anchor
                    || p.restore[index]
                        .target_at(p.restore[index].total_frames().get())
                        .map_err(Error::Dsp)?
                        != e.target
                {
                    return Err(Error::HandoffNotReady);
                }
            }
            seen[i] = Some(pair);
        }
        for i in 0..3 {
            for j in i + 1..3 {
                if let (Some(a), Some(b)) = (owners[i], owners[j])
                    && !seen
                        .iter()
                        .flatten()
                        .any(|p| p.contains(&a) && p.contains(&b))
                {
                    return Err(Error::HandoffNotReady);
                }
            }
        }
        Ok(Box::new(Self {
            permit,
            request,
            basis,
            entries,
            pairs,
        }))
    }
    pub fn request(&self) -> SourceExchangeRequest {
        self.request
    }
    pub fn basis(&self) -> SourceBasis {
        self.basis
    }
    pub fn entry(&self, owner: contract::DescriptorOwner) -> Option<&SourceProfileEntry> {
        self.entries
            .iter()
            .flatten()
            .find(|e| contract::DescriptorOwner::from_key(&e.anchor) == owner)
    }
    pub fn next_identity(&self) -> pcm::Identity {
        self.entries.iter().flatten().next().unwrap().next.identity
    }
    pub(super) fn belongs_to(&self, quota: &Arc<SourceQuota>) -> bool {
        Arc::ptr_eq(&self.permit.quota, quota)
    }
    fn pair(
        &self,
        a: contract::DescriptorOwner,
        b: contract::DescriptorOwner,
    ) -> Option<(&SourcePairEntry, usize, usize)> {
        self.pairs.iter().flatten().find_map(|p| {
            let i = p
                .anchors
                .iter()
                .position(|k| contract::DescriptorOwner::from_key(k) == a)?;
            let j = p
                .anchors
                .iter()
                .position(|k| contract::DescriptorOwner::from_key(k) == b)?;
            (i != j).then_some((p, i, j))
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceReplyKind {
    Rejected(contract::DspReason),
    Superseded,
    Committed {
        serial: contract::SourceBindingSerial,
        span: contract::AcceptedOutputSpan,
        owners: [Option<contract::DescriptorOwner>; 3],
    },
    /// Ownership returned after quiescence; I still requires the original epoch
    /// join/release/source proof before releasing final lifecycle tokens.
    Retired {
        output_epoch: std::num::NonZeroU64,
        cleanup_safe: bool,
    },
}
pub struct SourceExchangeReply {
    request: SourceExchangeRequest,
    kind: SourceReplyKind,
    returned: [Option<Box<SourceExchangePacket>>; 2],
}
impl SourceExchangeReply {
    pub fn request(&self) -> SourceExchangeRequest {
        self.request
    }
    pub fn kind(&self) -> SourceReplyKind {
        self.kind
    }
    pub fn take_returned(&mut self, index: usize) -> Option<Box<SourceExchangePacket>> {
        self.returned.get_mut(index).and_then(Option::take)
    }
    pub fn returned_count(&self) -> usize {
        self.returned.iter().flatten().count()
    }
}
pub(super) enum IntentControl {
    Desire(contract::IntentStamp),
    Processing(contract::ProcessingIntent),
    RejectInitial(contract::DspRevision, contract::DspReason),
}
pub(super) struct SourceRuntime {
    pub(super) receive: Consumer<Box<SourceExchangePacket>>,
    pub(super) replies: Producer<SourceExchangeReply>,
    retired: Producer<SourceExchangeReply>,
    pub(super) held_reply: Option<SourceExchangeReply>,
    basis_send: Producer<SourceBasis>,
    intent_receive: Consumer<IntentControl>,
    pub(super) quota: Arc<SourceQuota>,
    desired: Option<contract::IntentStamp>,
    pub(super) desired_processing: Option<contract::ProcessingIntent>,
    initial_refusal: Option<(contract::DspRevision, contract::DspReason)>,
    last_basis: Option<SourceBasis>,
    dirty_basis: bool,
    accepted_identity: Option<pcm::Identity>,
    staged_identity: Option<pcm::Identity>,
    active: Option<Box<SourceExchangePacket>>,
    pub(super) candidate: Option<Box<SourceExchangePacket>>,
    staged: bool,
    staged_span: Option<contract::AcceptedOutputSpan>,
    staged_owners: [Option<contract::DescriptorOwner>; 3],
    pub(super) basis_fault: Option<Error>,
    retirement_sent: bool,
}
impl SourceRuntime {
    pub(super) fn note_identity(&mut self, identity: pcm::Identity) {
        self.staged_identity = Some(identity);
    }
    pub(super) const RESERVATION_BYTES: usize = 2
        * (std::mem::size_of::<SourceExchangePacket>() + 18 * contract::MAX_OBJECT_KEY_BYTES + 512)
        + 2 * std::mem::size_of::<SourceExchangeReply>()
        + std::mem::size_of::<SourceExchangeReply>()
        + 3 * std::mem::size_of::<SourceBasis>()
        + std::mem::size_of::<Self>()
        + 2 * std::mem::size_of::<IntentControl>()
        + std::mem::size_of::<SourceQuota>()
        + std::mem::size_of::<Option<InitialDspSetup>>()
        + 256;
    pub(super) fn new(
        receive: Consumer<Box<SourceExchangePacket>>,
        replies: Producer<SourceExchangeReply>,
        retired: Producer<SourceExchangeReply>,
        basis_send: Producer<SourceBasis>,
        intent_receive: Consumer<IntentControl>,
        quota: Arc<SourceQuota>,
    ) -> Self {
        Self {
            receive,
            replies,
            retired,
            held_reply: None,
            basis_send,
            intent_receive,
            quota,
            desired: None,
            desired_processing: None,
            initial_refusal: None,
            last_basis: None,
            dirty_basis: false,
            accepted_identity: None,
            staged_identity: None,
            active: None,
            candidate: None,
            staged: false,
            staged_span: None,
            staged_owners: [None; 3],
            basis_fault: None,
            retirement_sent: false,
        }
    }
    pub(super) fn current(&self) -> Option<&SourceExchangePacket> {
        if self.staged {
            self.candidate.as_deref()
        } else {
            self.active.as_deref()
        }
    }
    pub(super) fn decorate(&self, bank: &mut Prepared) -> Result<()> {
        let Some(packet) = self.current() else {
            return Ok(());
        };
        if bank.source_binding == Some(packet.request.serial) {
            return Ok(());
        }
        let entry = packet
            .entry(contract::DescriptorOwner::from_key(&bank.key))
            .ok_or(Error::HandoffNotReady)?;
        if entry.anchor != bank.key
            || !entry.target.state_compatible(&bank.compiled)
            || entry.horizon != bank.compiled.horizon()
        {
            return Err(Error::HandoffNotReady);
        }
        bank.source_identity = Some(packet.next_identity());
        bank.source_binding = Some(packet.request.serial);
        bank.source_gain = Some(SourceGain::held(entry.normal.clone(), entry.target.clone()));
        Ok(())
    }
}
impl Facade {
    /// Original output owner only. Return uncommitted B through the existing
    /// receipt lanes without touching A's active bank, basis or pending write.
    pub(in crate::playback::typed_transport) fn discard_source_candidate(
        &mut self,
        source: u64,
    ) -> Result<bool> {
        if source == 0 {
            return Err(Error::Stale);
        }
        self.sources
            .quota
            .rejected_source
            .store(source, Ordering::Release);
        if self.sources.quota.publication.load(Ordering::Acquire) & 1 != 0 {
            return Ok(false);
        }
        if self
            .sources
            .accepted_identity
            .is_some_and(|i| i.source_generation == source)
            || self
                .sources
                .staged_identity
                .is_some_and(|i| i.source_generation == source)
            || self
                .active
                .as_ref()
                .is_some_and(|p| p.effective_identity().source_generation == source)
            || self
                .second
                .as_ref()
                .is_some_and(|p| p.effective_identity().source_generation == source)
        {
            return Err(Error::Stale);
        }
        if let Some(reply) = self.cleanup_return.take()
            && let Err(rtrb::PushError::Full(reply)) = self.replies.push(reply)
        {
            self.cleanup_return = Some(reply);
            return Ok(false);
        }
        for _ in 0..2 {
            let waiting = self
                .waiting
                .as_ref()
                .is_some_and(|p| p.effective_identity().source_generation == source);
            let queued = self
                .receive
                .peek()
                .ok()
                .is_some_and(|p| p.effective_identity().source_generation == source);
            if !waiting && !queued {
                break;
            }
            if !self.room(1) {
                return Ok(false);
            }
            let prepared = if waiting {
                self.waiting.take().unwrap()
            } else {
                self.receive.pop().map_err(|_| Error::Invariant)?
            };
            if let Some(live) = &prepared.live {
                live.ticket.invalidate();
            }
            let reply = Reply {
                receipt: prepared.receipt(
                    contract::DspState::Superseded,
                    Some(contract::DspReason::Stale),
                ),
                retired: Some(prepared),
            };
            if let Err(rtrb::PushError::Full(reply)) = self.replies.push(reply) {
                self.cleanup_return = Some(reply);
                return Ok(false);
            }
        }
        if let Some(reply) = self.sources.held_reply.take()
            && let Err(rtrb::PushError::Full(reply)) = self.sources.replies.push(reply)
        {
            self.sources.held_reply = Some(reply);
            return Ok(false);
        }
        if self.sources.candidate.is_none()
            && self
                .sources
                .receive
                .peek()
                .ok()
                .is_some_and(|p| p.next_identity().source_generation == source)
        {
            self.sources.candidate = self.sources.receive.pop().ok();
        }
        if self
            .sources
            .candidate
            .as_ref()
            .is_some_and(|p| p.next_identity().source_generation == source)
        {
            if self.sources.staged || self.sources.replies.slots() == 0 {
                return Ok(false);
            }
            let packet = self.sources.candidate.take().unwrap();
            let reply = SourceExchangeReply {
                request: packet.request,
                kind: SourceReplyKind::Superseded,
                returned: [Some(packet), None],
            };
            if let Err(rtrb::PushError::Full(reply)) = self.sources.replies.push(reply) {
                self.sources.held_reply = Some(reply);
                return Ok(false);
            }
        }
        Ok(!self
            .sources
            .receive
            .peek()
            .ok()
            .is_some_and(|p| p.next_identity().source_generation == source))
    }
    fn poll_intent_control(&mut self) {
        match self.sources.intent_receive.pop() {
            Ok(IntentControl::Processing(intent)) => {
                self.sources.desired = Some(intent.stamp());
                self.sources.desired_processing = Some(intent);
                self.sources.initial_refusal = None;
                self.progress.advance();
            }
            Ok(IntentControl::Desire(intent)) => {
                self.sources.desired_processing = None;
                self.sources.desired = Some(intent);
                self.sources.initial_refusal = None;
            }
            Ok(IntentControl::RejectInitial(revision, reason)) => {
                self.sources.initial_refusal = Some((revision, reason));
            }
            Err(_) => (),
        }
    }
    /// Dedicated dry/scalar/filter pre-Start route. The original setup owner
    /// provides actual source/metadata/header facts and initialized tuple.
    /// Adoption prepares state only; no receipt is accepted before native write.
    pub(in crate::playback::typed_transport) fn prepare_initial_processing(
        &mut self,
        setup: &InitialDspSetup,
        identity: pcm::Identity,
        tuple: Tuple,
        fence: Fence,
    ) -> Result<bool> {
        if self.baseline_submitted
            || self.accepted_frames != 0
            || self.processing_active.is_some()
            || self.active.is_some()
            || self.poisoned
        {
            return Err(Error::Invariant);
        }
        if self.progress.any_exhausted() {
            return Err(Error::Capacity);
        }
        self.poll_intent_control();
        if let Some(desired) = self.sources.desired_processing
            && self.latest.load(Ordering::Acquire) == desired.stamp().revision.get()
            && let Some((rejected, reason)) = self.sources.initial_refusal
            && rejected == desired.stamp().revision
        {
            self.source_quota_initial_done();
            return Err(Error::InitialDspRejected(reason));
        }
        if self.processing_waiting.is_none() {
            self.processing_waiting = self.processing_receive.pop().ok();
        }
        if self.processing_waiting.as_ref().is_some_and(|candidate| {
            self.sources.desired_processing.is_some_and(|desired| {
                candidate.view.key.intent().stamp().revision < desired.stamp().revision
            })
        }) {
            if self.processing_return_send.slots() == 0 {
                return Ok(false);
            }
            let obsolete = self.processing_waiting.take().unwrap();
            assert!(
                self.processing_return_send
                    .push(ProcessingReturn {
                        prepared: obsolete,
                        reason: contract::DspReason::Stale
                    })
                    .is_ok()
            );
            self.progress.advance();
            self.processing_waiting = self.processing_receive.pop().ok();
        }
        let Some(candidate) = self.processing_waiting.as_ref() else {
            return Ok(false);
        };
        let intent = candidate.view.key.intent();
        let key = candidate.view.key.dsp();
        if self.sources.desired_processing != Some(intent)
            || self.latest.load(Ordering::Acquire) != intent.stamp().revision.get()
        {
            return Ok(false);
        }
        let captured = &setup
            .facts
            .loudness
            .as_ref()
            .ok_or(Error::HandoffNotReady)?
            .captured;
        if key.identity != identity
            || !fence.accepts(identity)
            || key.source != captured.source
            || key.metadata_revision != captured.metadata_revision
            || key.header_policy != setup.facts.expected_runtime_policy
            || key.rate != tuple.rate()
            || key.layout != tuple.layout()
            || candidate.active_channels(setup.active_channels) != setup.active_channels
            || intent.stamp().revision < setup.intent.stamp().revision
            || (intent.stamp().revision == setup.intent.stamp().revision && intent != setup.intent)
        {
            return Err(Error::Stale);
        }
        let Some(worker) = self.processing_preparation_worker else {
            return Ok(false);
        };
        // Ready describes the already constructed original pipeline. A future
        // bridge candidate cannot authorize its own representation before W or
        // make old queued I32 content eligible for floating processing.
        if worker.identity() != identity
            || worker.representation() != candidate.binding.representation
            || worker.source_binding() != candidate.binding.source_binding
        {
            return Ok(false);
        }
        let payload_matches = match worker.supplied() {
            pcm::Representation::I32 { .. } => matches!(candidate.payload, ProcessingPayload::Dry),
            pcm::Representation::F32 => key.precision == pcm::Precision::F32,
            pcm::Representation::F64 => key.precision == pcm::Precision::F64,
        };
        if !payload_matches {
            return Err(Error::Stale);
        }
        let precision = key.precision;
        self.switch_scratch_precision(precision)?;
        self.processing_active = self.processing_waiting.take();
        self.source_quota_initial_done();
        Ok(true)
    }
    fn source_quota_initial_done(&self) {
        self.sources
            .quota
            .initial_waiting
            .store(false, Ordering::Release);
    }
    /// Pre-Start output setup, never a render service. Adoption linearizes the
    /// initial barrier; subsequent intents use the ordinary live transition path.
    /// Returning stale owners uses the existing bounded receipt lane.
    pub(in crate::playback::typed_transport) fn prepare_initial_dsp(
        &mut self,
        setup: &InitialDspSetup,
        identity: pcm::Identity,
        tuple: Tuple,
        fence: Fence,
    ) -> Result<bool> {
        if !self.legacy_capable
            || self.baseline_submitted
            || self.accepted_frames != 0
            || self.active.is_some()
        {
            return Err(Error::Invariant);
        }
        self.poll_intent_control();
        let desired = self.sources.desired.unwrap_or(setup.intent.stamp());
        let revision = self.latest.load(Ordering::Acquire);
        if desired.revision.get() != revision {
            return Ok(false); // Atomic desired fence can precede full metadata.
        }
        if let Some((rejected, reason)) = self.sources.initial_refusal
            && rejected == desired.revision
        {
            self.sources
                .quota
                .initial_waiting
                .store(false, Ordering::Release);
            return Err(Error::InitialDspRejected(reason));
        }
        if !self.room(1) {
            return Ok(false);
        }
        if self.waiting.is_none() {
            self.waiting = self.receive.pop().ok();
        }
        let Some(candidate) = self.waiting.as_ref() else {
            return Ok(false);
        };
        let key = &candidate.key;
        let facts = &setup.facts;
        let captured = &facts
            .loudness
            .as_ref()
            .ok_or(Error::HandoffNotReady)?
            .captured;
        let precision = match self.scratch {
            Scratch::F32 { .. } => pcm::Precision::F32,
            Scratch::F64 { .. } => pcm::Precision::F64,
        };
        let current = key.dsp_revision == desired.revision;
        let valid = current
            && candidate
                .processing
                .is_none_or(|p| self.sources.desired_processing == Some(p.intent))
            && key.document_revision == desired.document
            && key.profile_id == desired.profile
            && key.profile_revision == desired.profile_revision
            && candidate.readiness.target == desired.target
            && key.identity == identity
            && fence.accepts(identity)
            && key.source == captured.source
            && key.metadata_revision == captured.metadata_revision
            && key.header_policy == facts.expected_runtime_policy
            && key.rate == tuple.rate()
            && key.layout == tuple.layout()
            && key.precision == precision
            && candidate.compiled.rate() == tuple.rate()
            && candidate.compiled.precision() == precision
            && candidate.compiled.active_channels() == setup.active_channels
            && key.source == candidate.readiness.source
            && key.identity == candidate.readiness.identity
            && key.metadata_revision == candidate.readiness.metadata_revision
            && key.header_policy == candidate.readiness.header_policy
            && key.dsp_revision == candidate.readiness.latest_desired_revision
            && candidate.compiled.eq_channels() == candidate.readiness.eq_channels;
        let ordinary_quota = candidate.ordinary_guard.then(|| self.sources.quota.clone());
        let _ordinary_publication = if valid
            && candidate.ordinary_guard
            && !self.sources.quota.ordinary.load(Ordering::Acquire)
        {
            match ordinary_quota.as_ref().unwrap().begin_publication() {
                Ok(guard) => Some(guard),
                Err(_) => return Ok(false),
            }
        } else {
            None
        };
        let cost_refused =
            candidate.ordinary_guard && self.ordinary_eligibility(candidate).is_err();
        if !valid || cost_refused {
            let candidate = self.waiting.take().ok_or(Error::Invariant)?;
            self.retire(
                candidate,
                if current {
                    contract::DspState::Rejected
                } else {
                    contract::DspState::Superseded
                },
                if cost_refused {
                    contract::DspReason::PrimingUnqualified
                } else {
                    contract::DspReason::Stale
                },
            );
            if !self.flush_staged() {
                return Err(Error::Invariant);
            }
            if current {
                self.sources
                    .quota
                    .initial_waiting
                    .store(false, Ordering::Release);
                return Err(Error::InitialDspRejected(if cost_refused {
                    contract::DspReason::PrimingUnqualified
                } else {
                    contract::DspReason::Stale
                }));
            }
            return Ok(false);
        }
        // No real baseline/state has run. A replacement's retained predecessor
        // template is inapplicable here; adopt its P-created fresh zero state.
        // Keep the plan owned by Prepared rather than dropping it on render.
        let ordinary = candidate.ordinary_guard;
        self.active = self.waiting.take();
        if ordinary {
            self.sources.quota.ordinary.store(true, Ordering::Release);
        }
        self.adoption = self.adoption.checked_add(1).ok_or(Error::Capacity)?;
        self.applied = false;
        self.sources
            .quota
            .initial_waiting
            .store(false, Ordering::Release);
        Ok(true)
    }
    pub(super) fn bind_second_source(&self, second: &mut Prepared) -> Result<()> {
        let Some(packet) = self.sources.current() else {
            return Ok(());
        };
        let active = self.active.as_ref().ok_or(Error::Invariant)?;
        let (pair, _, bi) = packet
            .pair(
                contract::DescriptorOwner::from_key(&active.key),
                contract::DescriptorOwner::from_key(&second.key),
            )
            .ok_or(Error::HandoffNotReady)?;
        let source = second.source_gain.as_ref().ok_or(Error::Invariant)?;
        second.source_gain = Some(SourceGain::held(
            source.normal.clone(),
            pair.guard_target(bi).ok_or(Error::Invariant)?.clone(),
        ));
        Ok(())
    }
    pub(super) fn source_guard(&mut self) -> Result<bool> {
        let Some(packet) = self.sources.current() else {
            return Ok(false);
        };
        let active = self.active.as_ref().ok_or(Error::Invariant)?;
        let second = self.second.as_ref().ok_or(Error::Invariant)?;
        let (pair, ai, bi) = packet
            .pair(
                contract::DescriptorOwner::from_key(&active.key),
                contract::DescriptorOwner::from_key(&second.key),
            )
            .ok_or(Error::HandoffNotReady)?;
        let down = pair.down[ai].clone();
        let new_guard = pair.guard_target(bi).ok_or(Error::Invariant)?.clone();
        let actual = self.actual_source_placement(false)?;
        let ordinary = self.sources.quota.ordinary.load(Ordering::Acquire);
        let curve = reanchor(&down, &actual, ordinary)?;
        let active = self.active.as_mut().ok_or(Error::Invariant)?;
        active
            .source_gain
            .as_mut()
            .ok_or(Error::Invariant)?
            .retarget(&down, ordinary)?;
        let second = self.second.as_mut().ok_or(Error::Invariant)?;
        let gain = second.source_gain.as_ref().ok_or(Error::Invariant)?;
        second.source_gain = Some(SourceGain::held(gain.normal.clone(), new_guard));
        self.topology.guard_curve = Some(curve);
        Ok(true)
    }
    pub(super) fn source_restore_second(&mut self) -> Result<()> {
        let ordinary = self.sources.quota.ordinary.load(Ordering::Acquire);
        if let Some(source) = self.second.as_mut().and_then(|p| p.source_gain.as_mut()) {
            source.retarget(&source.normal.clone(), ordinary)?;
        }
        Ok(())
    }
    fn source_owner_keys(&self) -> Result<[Option<&Prepared>; 3]> {
        let queued = if self.transaction.is_some() {
            None
        } else {
            self.receive.peek().ok().map(|p| &**p)
        };
        if self.waiting.is_some() && queued.is_some() {
            return Err(Error::HandoffNotReady);
        }
        Ok([
            self.active.as_deref(),
            self.second.as_deref(),
            self.waiting.as_deref().or(queued),
        ])
    }
    fn validate_source_packet(
        &self,
        packet: &SourceExchangePacket,
        meta: pcm::BlockMeta,
    ) -> Result<()> {
        let first = packet
            .entries
            .iter()
            .flatten()
            .next()
            .ok_or(Error::HandoffNotReady)?;
        if self.sources.desired != Some(packet.basis.latest)
            || self.current_revision() != packet.basis.latest.revision.get()
            || self.sources.accepted_identity != Some(packet.basis.source)
            || self.sources.active.as_ref().map(|p| p.request.serial) != packet.basis.binding
            || self
                .sources
                .last_basis
                .is_none_or(|b| b.sequence < packet.basis.sequence)
            || first.next.identity != meta.identity
            || first.next.rate != meta.rate
            || first.next.layout != meta.layout
            || first.active != meta.active_channels
            || self.sources.quota.closed.load(Ordering::Acquire)
        {
            return Err(Error::HandoffNotReady);
        }
        let banks = self.source_owner_keys()?;
        if self.sources.quota.ordinary.load(Ordering::Acquire) {
            packet
                .ordinary_scalar_cost_class()
                .map_err(|_| Error::HandoffNotReady)?;
            for bank in banks.iter().flatten() {
                bank.ordinary_class().map_err(|_| Error::HandoffNotReady)?;
            }
        }
        if banks[0].is_none() {
            return Err(Error::HandoffNotReady);
        }
        for bank in banks.into_iter().flatten() {
            let entry = packet
                .entry(contract::DescriptorOwner::from_key(&bank.key))
                .ok_or(Error::HandoffNotReady)?;
            if entry.anchor != bank.key
                || !entry.target.state_compatible(&bank.compiled)
                || entry.horizon != bank.compiled.horizon()
            {
                return Err(Error::HandoffNotReady);
            }
        }
        Ok(())
    }
    pub(super) fn actual_source_placement(&self, second: bool) -> Result<GainTarget> {
        let bank = if second {
            self.second.as_ref()
        } else {
            self.active.as_ref()
        }
        .ok_or(Error::Invariant)?;
        if !second && self.ramping {
            let Some(Plan {
                shape: Shape::Gain(template),
                ..
            }) = bank.selected_transition()
            else {
                return Err(Error::Invariant);
            };
            return self
                .gain_curve
                .as_ref()
                .unwrap_or(template)
                .target_at(self.ramp_offset)
                .map_err(Error::Dsp);
        }
        if let Some(source) = &bank.source_gain {
            return source.actual();
        }
        if self.topology.processing() {
            let candidate = self.second.as_ref().ok_or(Error::Invariant)?;
            let Shape::TwoBank {
                old_guard,
                new_guard,
                restore,
                ..
            } = &candidate
                .selected_transition()
                .ok_or(Error::Invariant)?
                .shape
            else {
                return Err(Error::Invariant);
            };
            return match (second, self.topology.staged.phase) {
                (false, TopologyPhase::Guard) => self
                    .topology
                    .guard_curve
                    .as_ref()
                    .ok_or(Error::Invariant)?
                    .target_at(self.topology.offset)
                    .map_err(Error::Dsp),
                (false, TopologyPhase::Fade | TopologyPhase::Restore) => Ok(old_guard.clone()),
                (true, TopologyPhase::Restore) => {
                    restore.target_at(self.topology.offset).map_err(Error::Dsp)
                }
                (true, _) => Ok(new_guard.clone()),
                _ => Ok(bank.compiled.gain_target()),
            };
        }
        if !second && self.topology.recovering() {
            return self
                .topology
                .recovery
                .as_ref()
                .ok_or(Error::Invariant)?
                .target_at(self.topology.recovery_offset)
                .map_err(Error::Dsp);
        }
        Ok(bank.compiled.gain_target())
    }
    fn source_bridge(
        &self,
        second: bool,
        normal: GainRampPlan,
        template: &GainRampPlan,
    ) -> Result<SourceGain> {
        let bank = if second {
            self.second.as_ref()
        } else {
            self.active.as_ref()
        }
        .ok_or(Error::Invariant)?;
        let mut gain = SourceGain::bridge(
            normal,
            template,
            &self.actual_source_placement(second)?,
            self.sources.quota.ordinary.load(Ordering::Acquire),
        )?;
        let curve = if !second && self.ramping {
            let Some(Plan {
                shape: Shape::Gain(plan),
                ..
            }) = bank.selected_transition()
            else {
                return Err(Error::Invariant);
            };
            Some((self.gain_curve.as_ref().unwrap_or(plan), self.ramp_offset))
        } else if let Some(source) = bank.source_gain.as_ref().filter(|s| s.pending()) {
            Some((&source.curve, source.offset))
        } else if !second && self.topology.staged.phase == TopologyPhase::Guard {
            Some((
                self.topology.guard_curve.as_ref().ok_or(Error::Invariant)?,
                self.topology.offset,
            ))
        } else if second && self.topology.staged.phase == TopologyPhase::Restore {
            let Some(Plan {
                shape: Shape::TwoBank { restore, .. },
                ..
            }) = bank.selected_transition()
            else {
                return Err(Error::Invariant);
            };
            Some((restore, self.topology.offset))
        } else if !second && self.topology.recovering() {
            Some((
                self.topology.recovery.as_ref().ok_or(Error::Invariant)?,
                self.topology.recovery_offset,
            ))
        } else {
            None
        };
        if let Some((curve, offset)) = curve
            && curve
                .target_at(curve.total_frames().get())
                .map_err(Error::Dsp)?
                == gain.hold
        {
            // Identical B placement preserves the exact ongoing arithmetic,
            // including its global ramp offset and native operation order.
            gain.curve = curve.clone();
            gain.offset = offset;
        }
        Ok(gain)
    }
    pub(super) fn select_source(&mut self, meta: pcm::BlockMeta) -> Result<()> {
        if self.sources.staged {
            return Ok(());
        }
        if self.sources.candidate.is_none() && self.sources.replies.slots() > 0 {
            let eligible = self.transaction.as_ref().is_none_or(|txn| {
                self.sources
                    .receive
                    .peek()
                    .ok()
                    .is_some_and(|p| Some(p.request()) == txn.source_request)
            });
            if eligible {
                self.sources.candidate = self.sources.receive.pop().ok();
            }
        }
        let Some(packet) = self.sources.candidate.as_ref() else {
            return Ok(());
        };
        let latest = self.transaction.as_ref().map_or_else(
            || self.latest.load(Ordering::Acquire),
            |txn| txn.latest_revision,
        );
        let stale = latest != packet.basis.latest.revision.get()
            || self.sources.accepted_identity != Some(packet.basis.source)
            || self.sources.active.as_ref().map(|p| p.request.serial) != packet.basis.binding;
        if stale && self.sources.replies.slots() > 0 {
            let packet = self.sources.candidate.take().ok_or(Error::Invariant)?;
            let request = packet.request;
            if let Err(rtrb::PushError::Full(reply)) =
                self.sources.replies.push(SourceExchangeReply {
                    request,
                    kind: SourceReplyKind::Superseded,
                    returned: [Some(packet), None],
                })
            {
                self.sources.held_reply = Some(reply);
                return Err(Error::Invariant);
            }
            return Ok(());
        }
        if packet.next_identity() != meta.identity {
            return Ok(());
        }
        if self.sources.replies.slots() == 0 || !self.room(1) {
            return Err(Error::HandoffNotReady);
        }
        if let Err(error) = self.validate_source_packet(packet, meta) {
            let packet = self.sources.candidate.take().ok_or(Error::Invariant)?;
            let reply = SourceExchangeReply {
                request: packet.request,
                kind: SourceReplyKind::Rejected(contract::DspReason::Stale),
                returned: [Some(packet), None],
            };
            if let Err(rtrb::PushError::Full(reply)) = self.sources.replies.push(reply) {
                self.sources.held_reply = Some(reply);
            }
            return Err(error);
        }
        let banks = self.source_owner_keys()?;
        let owners = banks.map(|b| b.map(|p| contract::DescriptorOwner::from_key(&p.key)));
        let old = self.active.as_ref().ok_or(Error::Invariant)?;
        let a = packet
            .entry(contract::DescriptorOwner::from_key(&old.key))
            .ok_or(Error::HandoffNotReady)?;
        let phase = self.topology.staged.phase;
        let (mut a_gain, b_gain) = if let Some(second) = self.second.as_ref() {
            let owner = contract::DescriptorOwner::from_key(&second.key);
            let b = packet.entry(owner).ok_or(Error::HandoffNotReady)?;
            let (pair, ai, bi) = packet
                .pair(contract::DescriptorOwner::from_key(&old.key), owner)
                .ok_or(Error::HandoffNotReady)?;
            let a_template = if matches!(
                phase,
                TopologyPhase::Guard | TopologyPhase::Fade | TopologyPhase::Restore
            ) {
                &pair.down[ai]
            } else {
                &a.normal
            };
            let a_gain = self.source_bridge(false, a.normal.clone(), a_template)?;
            let b_gain = if matches!(phase, TopologyPhase::Priming | TopologyPhase::Guard) {
                SourceGain::held(
                    b.normal.clone(),
                    pair.guard_target(bi).ok_or(Error::Invariant)?.clone(),
                )
            } else {
                let template = if phase == TopologyPhase::Fade {
                    &pair.down[bi]
                } else {
                    &b.normal
                };
                self.source_bridge(true, b.normal.clone(), template)?
            };
            (a_gain, Some(b_gain))
        } else {
            (
                self.source_bridge(false, a.normal.clone(), &a.normal)?,
                None,
            )
        };
        let next_adoption = self.adoption.checked_add(1).ok_or(Error::Capacity)?;
        let identity = packet.next_identity();
        let serial = packet.request.serial;
        if self.ramping {
            // Continue the audible owner with P's new-source endpoint from its
            // actual previous placement. No coefficient/state/owner reset.
            self.gain_curve = Some(a_gain.curve.clone());
            self.ramp_offset = a_gain.offset;
            self.ramping = a_gain.pending();
            a_gain = SourceGain::held(a_gain.normal, a_gain.hold);
        }
        let active = self.active.as_mut().ok_or(Error::Invariant)?;
        active.source_gain = Some(a_gain);
        active.source_identity = Some(identity);
        active.source_binding = Some(serial);
        if let (Some(second), Some(gain)) = (self.second.as_mut(), b_gain) {
            second.source_gain = Some(gain);
            second.source_identity = Some(identity);
            second.source_binding = Some(serial);
        }
        self.sources.staged = true;
        self.sources.staged_owners = owners;
        self.adoption = next_adoption;
        self.applied = false;
        Ok(())
    }
    pub(super) fn note_source_span(
        &mut self,
        meta: pcm::BlockMeta,
        start: u64,
        frames: usize,
    ) -> Result<()> {
        if !self.sources.staged || frames == 0 {
            return Ok(());
        }
        let packet = self.sources.candidate.as_ref().ok_or(Error::Invariant)?;
        if packet.next_identity() != meta.identity {
            return Err(Error::HandoffNotReady);
        }
        let mut span = pcm::FrameSpan {
            start,
            frames: frames as u64,
        };
        span.end()?;
        if let Some(old) = self.sources.staged_span {
            if old.span.end()? != start {
                return Err(Error::Invariant);
            }
            span.start = old.span.start;
            span.frames = old
                .span
                .frames
                .checked_add(frames as u64)
                .ok_or(Error::Capacity)?;
        }
        self.sources.staged_span = Some(contract::AcceptedOutputSpan {
            output_epoch: packet.basis.output_epoch,
            span,
        });
        Ok(())
    }
    /// Last bounded decision before the single native write. Refuse a new intent
    /// or unknown owner without retrying already advanced/recycled PCM.
    pub(in crate::playback::typed_transport) fn before_source_write(&self) -> Result<()> {
        if !self.sources.staged {
            return Ok(());
        }
        let packet = self.sources.candidate.as_ref().ok_or(Error::Invariant)?;
        let latest = self.transaction.as_ref().map_or_else(
            || self.latest.load(Ordering::Acquire),
            |txn| txn.latest_revision,
        );
        if latest != packet.basis.latest.revision.get()
            || self.sources.replies.slots() == 0
            || self.sources.staged_span.is_none()
            || self.source_owner_keys()?.into_iter().flatten().any(|p| {
                packet
                    .entry(contract::DescriptorOwner::from_key(&p.key))
                    .is_none()
            })
        {
            return Err(Error::HandoffNotReady);
        }
        Ok(())
    }
    pub(in crate::playback::typed_transport) fn retire_source_packets(
        &mut self,
        cleanup_safe: bool,
    ) -> Result<()> {
        self.revoke_live_owner();
        self.sources.quota.closed.store(true, Ordering::Release);
        self.progress.advance();
        self.sources
            .quota
            .initial_waiting
            .store(false, Ordering::Release);
        // Close is linearized against the control producer's one nonblocking
        // push. A racing producer finishes off render; no late Box can appear
        // after a claimed terminal drain. The joined host finishes Busy below.
        if self.sources.quota.publication.fetch_or(2, Ordering::AcqRel) & 1 != 0 {
            return Err(Error::Busy);
        }
        self.poll_processing_retirement(true)?;
        if self.processing_retirement_held.is_some()
            || !self.processing_retirement_receive.is_empty()
        {
            return Err(Error::Busy);
        }
        self.flush_processing_returns();
        if self.processing_retired_len != 0 {
            return Err(Error::Busy);
        }
        for index in 0..4 {
            let present = match index {
                0 => self.processing_active.is_some(),
                1 => self.processing_next.is_some(),
                2 => self.processing_waiting.is_some(),
                _ => !self.processing_receive.is_empty(),
            };
            if !present {
                continue;
            }
            if self.processing_return_send.slots() == 0 {
                return Err(Error::Busy);
            }
            let owner = match index {
                0 => self.processing_active.take(),
                1 => self.processing_next.take(),
                2 => self.processing_waiting.take(),
                _ => self.processing_receive.pop().ok(),
            }
            .ok_or(Error::Invariant)?;
            if let Err(rtrb::PushError::Full(value)) =
                self.processing_return_send.push(ProcessingReturn {
                    prepared: owner,
                    reason: contract::DspReason::OutputRetired,
                })
            {
                self.processing_waiting = Some(value.prepared);
                return Err(Error::Invariant);
            }
        }
        if self.processing_source.is_none() {
            self.processing_source = self.processing_source_receive.pop().ok();
        }
        if self.processing_source.is_some() {
            if self.processing_source_return_send.slots() == 0 {
                return Err(Error::Busy);
            }
            let mut owner = self.processing_source.take().unwrap();
            owner.disposition = ProcessingSourceDisposition::Interrupted;
            owner.cancellation.0.phase.store(3, Ordering::Release);
            owner.staged_span = None;
            if let Err(rtrb::PushError::Full(owner)) =
                self.processing_source_return_send.push(owner)
            {
                self.processing_source = Some(owner);
                return Err(Error::Invariant);
            }
            self.processing_source_staged = false;
        }
        self.processing_fade = None;
        if self.cutover.is_some() || !self.cutover_receive.is_empty() {
            if self.cutover_returns.slots() == 0 {
                return Err(Error::Busy);
            }
            let owner = self
                .cutover
                .take()
                .or_else(|| self.cutover_receive.pop().ok())
                .ok_or(Error::Invariant)?;
            if let Err(rtrb::PushError::Full(owner)) = self.cutover_returns.push(owner) {
                self.cutover = Some(owner);
                return Err(Error::Invariant);
            }
            self.cutover_crossed = false;
        }
        if self.sources.retirement_sent {
            return Ok(());
        }
        if self.sources.retired.slots() == 0 {
            return Err(Error::Invariant);
        }
        if self.sources.candidate.is_none() {
            self.sources.candidate = self.sources.receive.pop().ok();
        }
        let request = self
            .sources
            .candidate
            .as_ref()
            .or(self.sources.active.as_ref())
            .or_else(|| {
                self.sources
                    .held_reply
                    .as_ref()
                    .and_then(|r| r.returned.iter().flatten().next())
            })
            .map(|p| p.request);
        let epoch = self
            .sources
            .candidate
            .as_ref()
            .or(self.sources.active.as_ref())
            .or_else(|| {
                self.sources
                    .held_reply
                    .as_ref()
                    .and_then(|r| r.returned.iter().flatten().next())
            })
            .map(|p| p.basis.output_epoch);
        if let (Some(request), Some(output_epoch)) = (request, epoch) {
            let mut returned = [self.sources.active.take(), self.sources.candidate.take()];
            if let Some(mut held) = self.sources.held_reply.take() {
                for item in &mut held.returned {
                    if item.is_some() {
                        if let Some(slot) = returned.iter_mut().find(|p| p.is_none()) {
                            *slot = item.take();
                        } else {
                            self.sources.active = returned[0].take();
                            self.sources.candidate = returned[1].take();
                            self.sources.held_reply = Some(held);
                            return Err(Error::Invariant);
                        }
                    }
                }
            }
            if let Err(rtrb::PushError::Full(reply)) =
                self.sources.retired.push(SourceExchangeReply {
                    request,
                    kind: SourceReplyKind::Retired {
                        output_epoch,
                        cleanup_safe,
                    },
                    returned,
                })
            {
                self.sources.held_reply = Some(reply);
                return Err(Error::Invariant);
            }
        }
        self.sources.quota.active.store(false, Ordering::Release);
        self.sources.retirement_sent = true;
        Ok(())
    }
    pub(super) fn poll_source_basis(&mut self) -> Result<()> {
        if let Some(error) = self.sources.basis_fault {
            return Err(error);
        }
        self.poll_intent_control();
        let Some(latest) = self.sources.desired else {
            return Ok(());
        };
        if latest.revision.get() != self.latest.load(Ordering::Acquire) {
            return Ok(());
        }
        let Some(source) = self.sources.accepted_identity else {
            return Ok(());
        };
        let Some(epoch) = std::num::NonZeroU64::new(source.output_epoch) else {
            return Err(Error::Stale);
        };
        let pending = self
            .waiting
            .as_deref()
            .or_else(|| self.receive.peek().ok().map(|p| &**p));
        let mut basis = SourceBasis {
            sequence: self
                .sources
                .last_basis
                .map_or(std::num::NonZeroU64::MIN, |b| b.sequence),
            output_epoch: epoch,
            source,
            binding: self.sources.active.as_ref().map(|p| p.request.serial),
            running: [
                self.active
                    .as_ref()
                    .map(|p| contract::DescriptorOwner::from_key(&p.key)),
                self.second
                    .as_ref()
                    .map(|p| contract::DescriptorOwner::from_key(&p.key)),
            ],
            pending: pending.map(|p| contract::DescriptorOwner::from_key(&p.key)),
            latest,
        };
        if self.sources.last_basis != Some(basis) {
            let seq = self
                .sources
                .last_basis
                .map_or(Some(1), |b| b.sequence.get().checked_add(1))
                .ok_or(Error::Capacity)?;
            basis.sequence = std::num::NonZeroU64::new(seq).ok_or(Error::Capacity)?;
            self.sources.last_basis = Some(basis);
            self.sources.dirty_basis = true;
        }
        if self.sources.dirty_basis && self.sources.basis_send.slots() > 0 {
            self.sources
                .basis_send
                .push(self.sources.last_basis.ok_or(Error::Invariant)?)
                .map_err(|_| Error::Invariant)?;
            self.sources.dirty_basis = false;
        }
        Ok(())
    }
    pub(super) fn commit_source_observation(&mut self) {
        if self.sources.staged {
            // All capacity and identity decisions precede native Write. Only
            // its success transfers this exact Box to the epoch-owned slot.
            if self.sources.candidate.is_some() && self.sources.staged_span.is_some() {
                let packet = self.sources.candidate.take().unwrap();
                let span = self.sources.staged_span.take().unwrap();
                let request = packet.request;
                let old = self.sources.active.replace(packet);
                let reply = SourceExchangeReply {
                    request,
                    kind: SourceReplyKind::Committed {
                        serial: request.serial,
                        span,
                        owners: self.sources.staged_owners,
                    },
                    returned: [old, None],
                };
                if let Err(rtrb::PushError::Full(reply)) = self.sources.replies.push(reply) {
                    // Impossible with this sole producer's pre-write reserve;
                    // retain actual ownership in reserved terminal storage.
                    self.sources.held_reply = Some(reply);
                    self.sources.basis_fault = Some(Error::Invariant);
                }
                self.sources.quota.active.store(true, Ordering::Release);
            } else {
                self.sources.basis_fault = Some(Error::Invariant);
            }
            self.sources.staged = false;
        }
        if let Some(identity) = self.sources.staged_identity.take() {
            self.sources.accepted_identity = Some(identity);
        }
        if let Err(error) = self.poll_source_basis() {
            // The native write already succeeded. Preserve its real counters/
            // receipts and refuse the next service rather than losing evidence.
            self.sources.basis_fault = Some(error);
            self.sources.quota.closed.store(true, Ordering::Release);
        }
    }
}

/// Exactly nominal 20 ms at the admitted rate, at least one real input frame.
/// Integer duration arithmetic is control-side and introduces no tail frames.
pub fn nominal_frames(rate: u32) -> Result<NonZeroU32> {
    let frames = rate.checked_mul(20).ok_or(Error::Capacity)?.div_ceil(1000);
    NonZeroU32::new(frames.max(1)).ok_or(Error::Capacity)
}

// The whole Plan already has one control-owned Box. Keep its fixed largest
// layout charged rather than adding separately allocated field owners.
#[expect(
    clippy::large_enum_variant,
    reason = "Fixed inline plans are already boxed once and explicitly charged"
)]
pub(super) enum Shape {
    Gain(GainRampPlan),
    #[cfg_attr(not(test), allow(dead_code, reason = "The numerical fade control constructs this plan in verification"))]
    FadeSwap(processing::eq::FadeSwapPlan),
    /// Fixed two-bank guard/fade/restoration and old-bank recovery templates.
    /// Numerical execution is P-owned; the product live gate remains closed.
    TwoBank {
        guard_down: GainRampPlan,
        old_guard: GainTarget,
        new_guard: GainTarget,
        mix: MixPlan,
        restore: GainRampPlan,
        old_restore: GainRampPlan,
    },
}

/// Immutable preparation, allocated/retired only on the control owner. The exact
/// predecessor key is an admission fence, not inferred from latest desired.
pub(super) struct Plan {
    pub(super) predecessor: contract::DspKey,
    pub(super) shape: Shape,
}

/// Exact retained control-side inputs, not a numerical/work certificate or
/// runtime admission token. P must certify every listed object and closure.
/// Borrows never expose mutable IIR state, PCM or another ownership lease.
#[derive(Clone, Copy)]
pub enum OrdinaryScalarPlanInputs<'a> {
    Gain {
        predecessor: &'a PreparationView,
        successor: &'a PreparationView,
        curve: &'a GainRampPlan,
    },
    TwoBank {
        predecessor: &'a PreparationView,
        successor: &'a PreparationView,
        guard_down: &'a GainRampPlan,
        old_guard: &'a GainTarget,
        new_guard: &'a GainTarget,
        mix: &'a MixPlan,
        restore: &'a GainRampPlan,
        old_restore: &'a GainRampPlan,
    },
}

/// Control-side selected-plan facts only. I must bind the full immutable
/// source/intent/tuple roles and independent budget/native witnesses.
#[derive(Clone, Copy, Debug)]
pub struct OrdinaryScalarCostWitness {
    predecessor: contract::DescriptorOwner,
    successor: contract::DescriptorOwner,
    numerical: processing::eq::OrdinaryCostWitness,
    two_bank: bool,
}
impl OrdinaryScalarCostWitness {
    pub fn predecessor(&self) -> contract::DescriptorOwner {
        self.predecessor
    }
    pub fn successor(&self) -> contract::DescriptorOwner {
        self.successor
    }
    pub fn numerical(&self) -> processing::eq::OrdinaryCostWitness {
        self.numerical
    }
    pub fn two_bank(&self) -> bool {
        self.two_bank
    }
}
type CostResult<T> = std::result::Result<T, contract::DspReason>;
fn cost<T>(witness: Option<T>) -> CostResult<T> {
    witness.ok_or(contract::DspReason::PrimingUnqualified)
}
pub(super) fn reanchor(
    template: &GainRampPlan,
    actual: &GainTarget,
    ordinary: bool,
) -> Result<GainRampPlan> {
    if ordinary {
        template
            .ordinary_reanchor_from(actual)
            .map_err(Error::Dsp)?
            .map(|(plan, _)| plan)
            .ok_or(Error::HandoffNotReady)
    } else {
        template.reanchor_from(actual).map_err(Error::Dsp)
    }
}
fn ordinary_bank(bank: &CompiledDsp) -> CostResult<processing::eq::OrdinaryCostWitness> {
    if bank.rate() != 48000
        || bank.channels() != 2
        || bank.active_channels() != 3
        || bank.eq_channels() != 3
        || bank.horizon() < 256
        || bank.horizon() > processing::eq::MAX_HORIZON
    {
        return Err(contract::DspReason::PrimingUnqualified);
    }
    cost(bank.ordinary_scalar_cost_class())
}
impl Plan {
    pub(super) fn ordinary_class(&self) -> CostResult<()> {
        match &self.shape {
            Shape::Gain(curve) => {
                cost(curve.ordinary_scalar_cost_class())?;
            }
            Shape::FadeSwap(_) => return Err(contract::DspReason::PrimingUnqualified),
            Shape::TwoBank {
                guard_down,
                old_guard,
                new_guard,
                mix,
                restore,
                old_restore,
            } => {
                for curve in [guard_down, restore, old_restore] {
                    cost(curve.ordinary_scalar_cost_class())?;
                }
                for target in [old_guard, new_guard] {
                    cost(target.ordinary_scalar_cost_class())?;
                }
                let _ = mix.ordinary_cost_class();
            }
        }
        Ok(())
    }
}
impl Plan {
    pub(super) fn prepare(previous: &PreparationView, next: &Prepared) -> Result<Box<Self>> {
        if previous.key.rate != next.key.rate
            || previous.key.layout != next.key.layout
            || previous.key.precision != next.key.precision
        {
            return Err(Error::Stale);
        }
        let total = nominal_frames(next.key.rate)?;
        let from = previous.compiled.gain_target();
        let to = next.compiled.gain_target();
        let shape = if previous.compiled.state_compatible(&next.compiled) {
            Shape::Gain(prepare_gain_ramp(&next.compiled, &from, &to, total).map_err(Error::Dsp)?)
        } else {
            let guard =
                transition_guard_targets(&previous.compiled, &next.compiled).map_err(Error::Dsp)?;
            Shape::TwoBank {
                guard_down: prepare_gain_ramp(&previous.compiled, &from, &guard.old, total)
                    .map_err(Error::Dsp)?,
                restore: prepare_gain_ramp(&next.compiled, &guard.new, &to, total)
                    .map_err(Error::Dsp)?,
                old_restore: prepare_gain_ramp(&previous.compiled, &guard.old, &from, total)
                    .map_err(Error::Dsp)?,
                old_guard: guard.old,
                new_guard: guard.new,
                mix: prepare_mix(next.key.precision, total).map_err(Error::Dsp)?,
            }
        };
        Ok(Box::new(Self {
            predecessor: previous.key.clone(),
            shape,
        }))
    }
}

/// Conservative live topology applicability, not service-time qualification.
/// See render-lifecycle/live-applicability-r1/PROPOSAL.md for the bound evidence.
pub(super) fn live_transition_refusal(
    previous: &CompiledDsp,
    next: &CompiledDsp,
) -> Option<contract::DspReason> {
    if previous.state_compatible(next) {
        return None;
    }
    let deferred = |bank: &CompiledDsp| {
        let work = u64::from(bank.rate())
            .checked_mul(u64::from(bank.eq_channels().count_ones()))
            .and_then(|n| n.checked_mul(bank.coefficient_view().len() as u64));
        work.is_none_or(|n| match bank.precision() {
            pcm::Precision::F32 => n > 43_008_000,
            pcm::Precision::F64 => n >= 43_008_000,
        })
    };
    (deferred(previous) || deferred(next)).then_some(contract::DspReason::PrimingUnqualified)
}

impl Prepared {
    /// This queries only the exact full-key retained plan. It does not enable
    /// any gate or replace I's all-owner/actual-source authentication.
    pub fn ordinary_scalar_cost_from_view(
        &self,
        previous: &PreparationView,
    ) -> CostResult<OrdinaryScalarCostWitness> {
        let inputs = self.ordinary_scalar_inputs_from_view(previous)?;
        ordinary_bank(previous.numerical())?;
        let numerical = ordinary_bank(&self.compiled)?;
        let compatible = match inputs {
            OrdinaryScalarPlanInputs::Gain { curve, .. } => {
                cost(curve.ordinary_scalar_cost_class())?;
                curve.state_compatible(previous.numerical())
                    && curve.state_compatible(&self.compiled)
            }
            OrdinaryScalarPlanInputs::TwoBank {
                guard_down,
                old_guard,
                new_guard,
                mix,
                restore,
                old_restore,
                ..
            } => {
                for curve in [guard_down, restore, old_restore] {
                    cost(curve.ordinary_scalar_cost_class())?;
                }
                for target in [old_guard, new_guard] {
                    cost(target.ordinary_scalar_cost_class())?;
                }
                let _ = mix.ordinary_cost_class();
                guard_down.state_compatible(previous.numerical())
                    && old_restore.state_compatible(previous.numerical())
                    && restore.state_compatible(&self.compiled)
                    && old_guard.state_compatible(previous.numerical())
                    && new_guard.state_compatible(&self.compiled)
                    && mix.precision() == self.compiled.precision()
            }
        };
        if !compatible {
            return Err(contract::DspReason::Stale);
        }
        Ok(OrdinaryScalarCostWitness {
            predecessor: contract::DescriptorOwner::from_key(previous.key()),
            successor: contract::DescriptorOwner::from_key(&self.key),
            numerical,
            two_bank: matches!(inputs, OrdinaryScalarPlanInputs::TwoBank { .. }),
        })
    }
    pub(super) fn ordinary_class(&self) -> CostResult<()> {
        if self.key != self.preparation.key
            || !Arc::ptr_eq(&self.compiled, &self.preparation.compiled)
        {
            return Err(contract::DspReason::Stale);
        }
        ordinary_bank(&self.compiled)?;
        for plan in [
            self.transition.as_deref(),
            self.alternate_transition.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            plan.ordinary_class()?;
        }
        if let Some(source) = &self.source_gain {
            cost(source.normal.ordinary_scalar_cost_class())?;
            cost(source.curve.ordinary_scalar_cost_class())?;
            cost(source.hold.ordinary_scalar_cost_class())?;
        }
        Ok(())
    }
    /// I calls this only after its authenticated factory accepts all required
    /// witnesses. This annotation enables R's last-boundary class guard; it is
    /// not a runtime token, a native budget witness or a global gate switch.
    pub fn require_ordinary_scalar_cost(&mut self) -> CostResult<()> {
        if self.permit.is_some() || self.key != self.preparation.key {
            return Err(contract::DspReason::Stale);
        }
        self.ordinary_class()?;
        self.ordinary_guard = true;
        Ok(())
    }
    /// Match the full immutable predecessor key against the actual retained
    /// primary/alternate plan before submission. Never infer selection from
    /// selected_alternate, desired revision, tuple or profile alone. I still
    /// authenticates source/capture/roles; P supplies whole-plan classification.
    pub fn ordinary_scalar_inputs_from_view<'a>(
        &'a self,
        previous: &'a PreparationView,
    ) -> std::result::Result<OrdinaryScalarPlanInputs<'a>, contract::DspReason> {
        if self.permit.is_some()
            || self.key != self.preparation.key
            || !Arc::ptr_eq(&self.compiled, &self.preparation.compiled)
        {
            return Err(contract::DspReason::Stale);
        }
        let plan = self
            .transition
            .as_deref()
            .into_iter()
            .chain(self.alternate_transition.as_deref())
            .find(|plan| plan.predecessor == previous.key)
            .ok_or(contract::DspReason::Stale)?;
        Ok(match &plan.shape {
            Shape::FadeSwap(_) => return Err(contract::DspReason::PrimingUnqualified),
            Shape::Gain(curve) => OrdinaryScalarPlanInputs::Gain {
                predecessor: previous,
                successor: &self.preparation,
                curve,
            },
            Shape::TwoBank {
                guard_down,
                old_guard,
                new_guard,
                mix,
                restore,
                old_restore,
            } => OrdinaryScalarPlanInputs::TwoBank {
                predecessor: previous,
                successor: &self.preparation,
                guard_down,
                old_guard,
                new_guard,
                mix,
                restore,
                old_restore,
            },
        })
    }
    /// Control-only advisory check against one possible predecessor. None is
    /// absence of this fence, never numerical/native/resource admission. Render
    /// repeats the check with its actual active bank before any two-bank work.
    pub fn live_transition_refusal_from_view(
        &self,
        previous: &PreparationView,
    ) -> Option<contract::DspReason> {
        live_transition_refusal(previous.numerical(), &self.compiled)
    }
}

impl Facade {
    /// Fixed metadata inspection only. P caches interior class facts; no
    /// section/frame scan, design, gain recomputation or ownership change.
    pub(super) fn ordinary_eligibility(&self, candidate: &Prepared) -> CostResult<()> {
        if self.window_frames != 256 {
            return Err(contract::DspReason::PrimingUnqualified);
        }
        let queued = self.receive.peek().ok().map(|p| &**p);
        for bank in [
            self.active.as_deref(),
            self.second.as_deref(),
            self.waiting.as_deref(),
            queued,
            Some(candidate),
        ]
        .into_iter()
        .flatten()
        {
            bank.ordinary_class()?;
        }
        for curve in [
            &self.gain_curve,
            &self.topology.guard_curve,
            &self.topology.recovery,
        ]
        .into_iter()
        .flatten()
        {
            cost(curve.ordinary_scalar_cost_class())?;
        }
        let queued_source = self.sources.receive.peek().ok().map(|p| &**p);
        for packet in [
            self.sources.active.as_deref(),
            self.sources.candidate.as_deref(),
            queued_source,
        ]
        .into_iter()
        .flatten()
        {
            packet.ordinary_scalar_cost_class()?;
        }
        let pending = self.output.receive.peek().ok();
        if self.output.command.is_none() && pending.is_none() {
            return Err(contract::DspReason::PrimingUnqualified);
        }
        if let Some(command) = self.output.command {
            cost(command.plan.ordinary_cost_class())?;
        }
        if let Some(command) = pending {
            cost(command.plan.ordinary_cost_class())?;
        }
        Ok(())
    }
}

/// B scalar facts only. Holds no numerical descriptor, certificate, view, state,
/// source capture or permit. Construct/drop on the existing compiler/control owner.
#[derive(Debug)]
pub struct SourceProfileEntry {
    anchor: contract::DspKey,
    next: contract::DspKey,
    selection: contract::GainSelection,
    basis: processing::eq::InputBasis,
    gain: processing::eq::GainResolution,
    suppression: bool,
    active: u32,
    eq: u32,
    horizon: usize,
    target: GainTarget,
    normal: GainRampPlan,
}
impl SourceProfileEntry {
    fn ordinary_class(&self) -> CostResult<processing::eq::OrdinaryCostWitness> {
        if self.next.rate != 48000
            || self.next.layout.mask() != 3
            || self.active != 3
            || self.eq != 3
            || self.horizon < 256
            || self.horizon > processing::eq::MAX_HORIZON
        {
            return Err(contract::DspReason::PrimingUnqualified);
        }
        let witness = cost(self.target.ordinary_scalar_cost_class())?;
        cost(self.normal.ordinary_scalar_cost_class())?;
        Ok(witness)
    }
    pub fn prepare(
        anchor: &PreparationView,
        next_source_key: contract::DspKey,
        selection: contract::GainSelection,
        readiness: contract::SuccessorDspReadiness,
        b: &CompiledDsp,
    ) -> Result<Self> {
        let old = anchor.key();
        let next = &next_source_key;
        if next.token != old.token
            || next.document_revision != old.document_revision
            || next.profile_id != old.profile_id
            || next.profile_revision != old.profile_revision
            || next.dsp_revision != old.dsp_revision
            || next.rate != old.rate
            || next.layout != old.layout
            || next.precision != old.precision
            || next.identity.session != old.identity.session
            || next.identity.output_epoch != old.identity.output_epoch
            || next.identity.device_generation != old.identity.device_generation
            || next.identity.settings_revision != old.identity.settings_revision
            || next.identity.source == 0
            || next.identity.source_generation == 0
            || next.identity.segment == 0
            || next.identity.output_epoch == 0
            || next.identity.stream != next.source.stream.stream_id
            || next.identity.spec_revision != next.source.stream.spec_revision
            || next.source != readiness.source
            || next.identity != readiness.identity
            || next.metadata_revision != readiness.metadata_revision
            || next.header_policy != readiness.header_policy
            || selection.target != readiness.target
            || !selection.requested_db.is_finite()
            || selection.requested_db.to_bits() != b.gain().requested_db.to_bits()
            || b.rate() != next.rate
            || b.precision() != next.precision
            || b.channels() != next.layout.channels()
            || b.eq_channels() != readiness.eq_channels
            || !anchor.numerical().state_compatible(b)
            || anchor.numerical().horizon() != b.horizon()
        {
            return Err(Error::HandoffNotReady);
        }
        let target = b.gain_target();
        let normal = prepare_gain_ramp(b, &target, &target, nominal_frames(next.rate)?)
            .map_err(Error::Dsp)?;
        Ok(Self {
            anchor: old.clone(),
            next: next_source_key,
            selection,
            basis: b.input_basis(),
            gain: b.gain(),
            suppression: b.suppression_enabled(),
            active: b.active_channels(),
            eq: b.eq_channels(),
            horizon: b.horizon(),
            target,
            normal,
        })
    }
    pub fn anchor_key(&self) -> &contract::DspKey {
        &self.anchor
    }
    pub fn next_source_key(&self) -> &contract::DspKey {
        &self.next
    }
    pub fn gain_selection(&self) -> &contract::GainSelection {
        &self.selection
    }
    pub fn target(&self) -> &GainTarget {
        &self.target
    }
    pub fn normal_template(&self) -> &GainRampPlan {
        &self.normal
    }
    pub fn conversion_basis(&self) -> processing::eq::InputBasis {
        self.basis
    }
    pub fn gain_resolution(&self) -> processing::eq::GainResolution {
        self.gain
    }
    pub fn horizon(&self) -> usize {
        self.horizon
    }
    pub fn active_channels(&self) -> u32 {
        self.active
    }
    pub fn eq_channels(&self) -> u32 {
        self.eq
    }
    fn matches_numerical(&self, b: &CompiledDsp) -> bool {
        self.basis == b.input_basis()
            && self.gain == b.gain()
            && self.suppression == b.suppression_enabled()
            && self.active == b.active_channels()
            && self.eq == b.eq_channels()
            && self.horizon == b.horizon()
            && self.next.rate == b.rate()
            && self.next.precision == b.precision()
            && self.target == b.gain_target()
    }
}

/// One unordered pair's source-specific P guard/down/restore templates. At most
/// three such combinations are retained for three possible owners; only two run.
#[derive(Debug)]
pub struct SourcePairEntry {
    anchors: [contract::DspKey; 2],
    guards: processing::eq::GuardTargets,
    down: [GainRampPlan; 2],
    restore: [GainRampPlan; 2],
}
impl SourcePairEntry {
    fn ordinary_class(&self) -> CostResult<()> {
        for target in [&self.guards.old, &self.guards.new] {
            cost(target.ordinary_scalar_cost_class())?;
        }
        for curve in self.down.iter().chain(&self.restore) {
            cost(curve.ordinary_scalar_cost_class())?;
        }
        Ok(())
    }
    pub fn prepare(
        first: &SourceProfileEntry,
        b_first: &CompiledDsp,
        second: &SourceProfileEntry,
        b_second: &CompiledDsp,
    ) -> Result<Self> {
        if (first.anchor.token == second.anchor.token
            && first.anchor.dsp_revision == second.anchor.dsp_revision)
            || first.next.identity != second.next.identity
            || first.next.source != second.next.source
            || first.next.metadata_revision != second.next.metadata_revision
            || first.next.header_policy != second.next.header_policy
            || first.basis != second.basis
            || !first.matches_numerical(b_first)
            || !second.matches_numerical(b_second)
        {
            return Err(Error::HandoffNotReady);
        }
        let guards = transition_guard_targets(b_first, b_second).map_err(Error::Dsp)?;
        let total = nominal_frames(first.next.rate)?;
        let down = [
            prepare_gain_ramp(b_first, &first.target, &guards.old, total).map_err(Error::Dsp)?,
            prepare_gain_ramp(b_second, &second.target, &guards.new, total).map_err(Error::Dsp)?,
        ];
        let restore = [
            prepare_gain_ramp(b_first, &guards.old, &first.target, total).map_err(Error::Dsp)?,
            prepare_gain_ramp(b_second, &guards.new, &second.target, total).map_err(Error::Dsp)?,
        ];
        Ok(Self {
            anchors: [first.anchor.clone(), second.anchor.clone()],
            guards,
            down,
            restore,
        })
    }
    pub fn anchor_key(&self, index: usize) -> Option<&contract::DspKey> {
        self.anchors.get(index)
    }
    pub fn guard_target(&self, index: usize) -> Option<&GainTarget> {
        match index {
            0 => Some(&self.guards.old),
            1 => Some(&self.guards.new),
            _ => None,
        }
    }
    pub fn guard_down(&self, index: usize) -> Option<&GainRampPlan> {
        self.down.get(index)
    }
    pub fn restore(&self, index: usize) -> Option<&GainRampPlan> {
        self.restore.get(index)
    }
}

#[cfg(test)]
impl SourceRuntime {
    pub(super) fn probe_idle(&self) -> bool {
        self.active.is_none()
            && self.candidate.is_none()
            && self.held_reply.is_none()
            && !self.staged
            && self.receive.is_empty()
            && self.quota.count.load(Ordering::Acquire) == 0
    }
    pub(super) fn probe_source_valid(&self, candidate: Option<&Prepared>) -> bool {
        match (self.current(), candidate) {
            (None, _) => true,
            (Some(packet), Some(c)) => {
                packet
                    .entry(contract::DescriptorOwner::from_key(&c.key))
                    .is_some()
                    && c.source_binding == Some(packet.request.serial)
            }
            _ => false,
        }
    }
}

impl SourceRuntime {
    pub(super) fn live_desired(&self) -> Option<contract::IntentStamp> {
        self.desired
    }
    pub(super) fn live_predecessor(
        &self,
        active: &Prepared,
        effective: &contract::DspKey,
        binding: Option<contract::SourceBindingSerial>,
    ) -> bool {
        if self.candidate.is_some()
            || self.held_reply.is_some()
            || self.staged
            || !self.receive.is_empty()
            || self.quota.count.load(Ordering::Acquire) != usize::from(self.active.is_some())
        {
            return false;
        }
        match (self.active.as_deref(), binding) {
            (None, None) => active.source_binding.is_none() && active.key == *effective,
            (Some(packet), Some(serial)) => {
                if packet.request.serial != serial
                    || active.source_binding != Some(serial)
                    || packet.next_identity() != effective.identity
                    || active.effective_identity() != effective.identity
                    || packet.ordinary_scalar_cost_class().is_err()
                {
                    return false;
                }
                let Some(gain) = active.source_gain.as_ref().filter(|g| !g.pending()) else {
                    return false;
                };
                if active.key == *effective && active.source_identity.is_none() {
                    // A fresh native-B bank admitted at this retained binding.
                    return gain.hold == active.compiled.gain_target();
                }
                packet
                    .entry(contract::DescriptorOwner::from_key(&active.key))
                    .is_some_and(|entry| {
                        entry.anchor == active.key
                            && entry.next == *effective
                            && gain.hold == entry.target
                            && entry.target.state_compatible(&active.compiled)
                    })
            }
            _ => false,
        }
    }
}
impl Prepared {
    pub(super) fn prepare_live_rebound(
        &mut self,
        previous: &PreparationView,
        serial: contract::SourceBindingSerial,
    ) -> Result<()> {
        // Only state-compatible scalar changes have this source-bound reanchor.
        // Topology needs a separately qualified B-specific pair/guard plan.
        if !previous.compiled.state_compatible(&self.compiled)
            || !self
                .selected_transition()
                .is_some_and(|p| matches!(p.shape, Shape::Gain(_)))
        {
            return Err(Error::HandoffNotReady);
        }
        let target = self.compiled.gain_target();
        let normal = prepare_gain_ramp(
            &self.compiled,
            &target,
            &target,
            nominal_frames(self.key.rate)?,
        )
        .map_err(Error::Dsp)?;
        if normal.ordinary_scalar_cost_class().is_none() {
            return Err(Error::HandoffNotReady);
        }
        self.source_binding = Some(serial);
        self.source_gain = Some(SourceGain::held(normal, target));
        Ok(())
    }
}
