//! Single bounded prospective transaction. No render allocation, lock or wake.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub(crate) enum LivePhase {
    Idle = 0,
    Requested = 1,
    Granted = 2,
    Committed = 3,
    Revoked = 4,
    Consumed = 5,
    CommittedInvalidated = 6,
}

#[derive(Default)]
pub(crate) struct LiveFence(AtomicU64);
impl LiveFence {
    /// Public callers invalidate at the same atomic as commit, before mutation.
    /// Postcommit invalidation retains the winning commit for ordered handling.
    pub(crate) fn invalidate(&self) {
        let mut word = self.0.load(Ordering::Acquire);
        // The only forward races are Requested->Granted->Committed->Consumed.
        // Fixed attempts avoid a public/render CAS retry loop under contention.
        for _ in 0..3 {
            let phase = match word & 7 {
                1 | 2 => LivePhase::Revoked,
                3 => LivePhase::CommittedInvalidated,
                _ => return,
            };
            match self.0.compare_exchange(
                word,
                (word & !7) | phase as u64,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(observed) => word = observed,
            }
        }
    }
    fn request(self: &Arc<Self>) -> Result<LiveTicket> {
        let word = self.0.load(Ordering::Acquire);
        if word & 7 != LivePhase::Idle as u64 {
            return Err(Error::Busy);
        }
        let serial = (word & !7).checked_add(8).ok_or(Error::Capacity)?;
        self.0
            .compare_exchange(
                word,
                serial | LivePhase::Requested as u64,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|_| Error::Busy)?;
        Ok(LiveTicket {
            fence: self.clone(),
            serial,
        })
    }
}

#[derive(Clone)]
pub(crate) struct LiveTicket {
    fence: Arc<LiveFence>,
    serial: u64,
}
pub(crate) struct LiveGrant(LiveTicket);
pub(crate) struct LiveCommit(LiveTicket);
impl LiveCommit {
    pub(crate) fn matches(&self, ticket: &LiveTicket) -> bool {
        self.0.serial == ticket.serial && Arc::ptr_eq(&self.0.fence, &ticket.fence)
    }
}
impl LiveTicket {
    pub(crate) fn phase(&self) -> LivePhase {
        let word = self.fence.0.load(Ordering::Acquire);
        if word & !7 != self.serial {
            return LivePhase::Revoked;
        }
        match word & 7 {
            1 => LivePhase::Requested,
            2 => LivePhase::Granted,
            3 => LivePhase::Committed,
            5 => LivePhase::Consumed,
            6 => LivePhase::CommittedInvalidated,
            _ => LivePhase::Revoked,
        }
    }
    fn transition(&self, from: LivePhase, to: LivePhase) -> bool {
        self.fence
            .0
            .compare_exchange(
                self.serial | from as u64,
                self.serial | to as u64,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }
    pub(crate) fn grant(&self) -> Option<LiveGrant> {
        (self.phase() == LivePhase::Granted).then(|| LiveGrant(self.clone()))
    }
    pub(crate) fn invalidate(&self) {
        let mut word = self.fence.0.load(Ordering::Acquire);
        for _ in 0..3 {
            if word & !7 != self.serial {
                return;
            }
            let to = match word & 7 {
                1 | 2 => LivePhase::Revoked,
                3 => LivePhase::CommittedInvalidated,
                _ => return,
            };
            match self.fence.0.compare_exchange(
                word,
                self.serial | to as u64,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(observed) => word = observed,
            }
        }
    }
    pub(crate) fn release_after_original_return(&self) {
        self.release_returned_word(self.fence.0.load(Ordering::Acquire));
    }
    fn release_returned_word(&self, mut word: u64) {
        // Original return/join is the completion fence. Reset this exact serial
        // directly so an invalidation racing Committed->Consumed cannot strand
        // CommittedInvalidated. A foreign/reused serial must remain untouched.
        // At most four forward phase changes can race this original return;
        // strong CAS has no spurious failure and six attempts include success.
        for _ in 0..6 {
            if word & !7 != self.serial || word & 7 == LivePhase::Idle as u64 {
                return;
            }
            match self.fence.0.compare_exchange(
                word,
                self.serial | LivePhase::Idle as u64,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(observed) => word = observed,
            }
        }
    }
    /// Only original return/join or observed consumption releases the slot.
    pub(crate) fn release(&self) {
        let phase = self.phase();
        if matches!(phase, LivePhase::Revoked | LivePhase::Consumed) {
            self.transition(phase, LivePhase::Idle);
        }
    }
}

#[cfg(test)]
mod original_return_tests {
    use super::*;

    #[test]
    fn resource_ownership_return_reclaims_every_phase_after_racing_invalidation() {
        for phase in [LivePhase::Requested, LivePhase::Granted, LivePhase::Committed] {
            let fence = Arc::new(LiveFence::default());
            let ticket = fence.request().unwrap();
            fence.0.store(ticket.serial | phase as u64, Ordering::Release);
            let before = fence.0.load(Ordering::Acquire);
            ticket.invalidate();
            // Deterministically place invalidation between the original read
            // and its CAS, then run the same completion path as production.
            ticket.release_returned_word(before);
            let next = fence.request().expect("original return releases the slot");
            assert!(next.serial > ticket.serial);
        }
    }

    #[test]
    fn resource_ownership_cancel_requires_return_and_old_return_cannot_release_reuse() {
        let fence = Arc::new(LiveFence::default());
        let old = fence.request().unwrap();
        assert!(old.transition(LivePhase::Requested, LivePhase::Granted));
        let commit = old.grant().unwrap().commit().unwrap();
        assert!(commit.matches(&old));
        fence.invalidate();
        assert_eq!(old.phase(), LivePhase::CommittedInvalidated);
        old.release();
        assert!(matches!(fence.request(), Err(Error::Busy)));
        old.release_after_original_return();
        let next = fence.request().unwrap();
        old.release_after_original_return();
        assert_eq!(next.phase(), LivePhase::Requested);
        next.release_after_original_return();
    }
}
impl LiveGrant {
    pub(crate) fn commit(self) -> Option<LiveCommit> {
        self.0
            .transition(LivePhase::Granted, LivePhase::Committed)
            .then_some(LiveCommit(self.0))
    }
}

pub(super) struct LiveRequest {
    pub(super) ticket: LiveTicket,
    predecessor: std::sync::Weak<PreparationView>,
    effective: contract::DspKey,
    binding: Option<contract::SourceBindingSerial>,
    consumed: bool,
}
impl Prepared {
    pub(crate) fn live_source_binding(&self) -> Option<contract::SourceBindingSerial> {
        self.source_binding
    }
    pub(crate) fn reserve_live(
        &mut self,
        fence: &Arc<LiveFence>,
        predecessor: Arc<PreparationView>,
        effective: &contract::DspKey,
        binding: Option<contract::SourceBindingSerial>,
    ) -> Result<LiveTicket> {
        if self.live.is_some()
            || (!self.ordinary_guard && !self.general_guard)
            || contract::DescriptorOwner::from_key(effective)
                != contract::DescriptorOwner::from_key(&predecessor.key)
            || self.key.identity != effective.identity
            || self.key.source != effective.source
            || self.key.metadata_revision != effective.metadata_revision
            || self.key.header_policy != effective.header_policy
            || self.key.rate != effective.rate
            || self.key.layout != effective.layout
            || self.key.precision != effective.precision
            || if self.general_guard {
                !self
                    .transition
                    .as_deref()
                    .into_iter()
                    .chain(self.alternate_transition.as_deref())
                    .any(|p| p.predecessor == predecessor.key)
            } else {
                self.ordinary_scalar_cost_from_view(&predecessor).is_err()
            }
        {
            return Err(Error::HandoffNotReady);
        }
        if let Some(serial) = binding {
            self.prepare_live_rebound(&predecessor, serial)?;
        } else if effective != predecessor.key() {
            return Err(Error::Stale);
        }
        let ticket = fence.request()?;
        self.live = Some(LiveRequest {
            ticket: ticket.clone(),
            predecessor: Arc::downgrade(&predecessor),
            effective: effective.clone(),
            binding,
            consumed: false,
        });
        Ok(ticket)
    }
}
impl Port {
    pub(super) fn invalidate_live(&self) {
        if let Some((_, ticket)) = &self.live {
            ticket.invalidate();
        }
    }
    pub(super) fn invalidate_live_desire(&self, revision: contract::DspRevision) {
        if self.live.as_ref().is_some_and(|(key, ticket)| {
            key.dsp_revision == revision
                && matches!(ticket.phase(), LivePhase::Committed | LivePhase::Consumed)
        }) {
            return;
        }
        self.invalidate_live();
    }
}
impl Facade {
    pub(super) fn revoke_live_owner(&self) {
        for p in [
            self.waiting.as_deref(),
            self.receive.peek().ok().map(|p| &**p),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(request) = &p.live {
                request.ticket.invalidate();
            }
        }
    }
    /// Called before any ordinary selection branch, including audible overlap.
    /// True means retain the stable old bank and keep this request inaudible.
    pub(super) fn select_live(&mut self, meta: pcm::BlockMeta, fence: Fence) -> Result<bool> {
        if self.waiting.is_none() && self.receive.peek().ok().is_some_and(|p| p.live.is_some()) {
            self.waiting = self.receive.pop().ok();
        }
        let Some(candidate) = self.waiting.as_ref().filter(|p| p.live.is_some()) else {
            return Ok(false);
        };
        let request = candidate.live.as_ref().unwrap();
        if request.consumed {
            return Ok(false);
        }
        let phase = request.ticket.phase();
        if matches!(
            phase,
            LivePhase::Committed | LivePhase::CommittedInvalidated
        ) {
            let expected = contract::IntentStamp {
                revision: candidate.key.dsp_revision,
                document: candidate.key.document_revision,
                profile: candidate.key.profile_id,
                profile_revision: candidate.key.profile_revision,
                target: candidate.readiness.target,
            };
            let latest = self.latest.load(Ordering::Acquire);
            if latest < expected.revision.get()
                || (latest == expected.revision.get()
                    && (self.sources.live_desired() != Some(expected)
                        || candidate
                            .processing
                            .is_some_and(|p| self.sources.desired_processing != Some(p.intent))))
            {
                // CAS orders admission, not the subsequent intent publication.
                // Keep the exact owner/resources and old audio while either the
                // revision or its full original-consumer metadata is lagging.
                return Ok(true);
            }
            // This exact reservation won. Subsequent fences use normal ordered
            // supersession/failure; never retroactively label it unadmitted.
            let ticket = request.ticket.clone();
            self.waiting
                .as_mut()
                .unwrap()
                .live
                .as_mut()
                .unwrap()
                .consumed = true;
            // One racing postcommit invalidation can advance Committed once.
            for _ in 0..2 {
                let observed = ticket.phase();
                if observed == LivePhase::Consumed
                    || ticket.transition(observed, LivePhase::Consumed)
                {
                    break;
                }
            }
            return Ok(false);
        }
        if phase == LivePhase::Granted && !self.live_envelope(candidate, meta, fence) {
            request.ticket.invalidate();
        }
        if phase == LivePhase::Requested {
            let valid = self.live_envelope(candidate, meta, fence);
            if valid {
                request
                    .ticket
                    .transition(LivePhase::Requested, LivePhase::Granted);
            } else {
                request.ticket.invalidate();
            }
        }
        let ticket = self
            .waiting
            .as_ref()
            .unwrap()
            .live
            .as_ref()
            .unwrap()
            .ticket
            .clone();
        if ticket.phase() == LivePhase::Revoked && self.room(1) {
            let candidate = self.waiting.take().unwrap();
            self.retire(
                candidate,
                contract::DspState::Rejected,
                contract::DspReason::PrimingUnqualified,
            );
        }
        Ok(true)
    }
    fn live_envelope(&self, candidate: &Prepared, meta: pcm::BlockMeta, fence: Fence) -> bool {
        let Some(active) = self.active.as_ref() else {
            return false;
        };
        let request = candidate.live.as_ref().unwrap();
        self.applied
            && self.second.is_none()
            && !self.topology.processing()
            && !self.topology.recovering()
            && !self.ramping
            && !self.gain_pending
            && self.accepted_ramp_frames >= self.ramp_offset
            && self.staged_len == 0
            && self.room(2)
            && self.sources.live_predecessor(active, &request.effective, request.binding)
            && candidate.source_binding == request.binding
            && !active.source_pending()
            && self.output.receive.is_empty()
            && self.output.applied
            && self
                .output
                .command
                .is_some_and(|c| self.output.accepted_offset >= c.plan.total_frames().get())
            && self.receive.is_empty()
            // Weak pins allocation identity without extending the retired
            // numerical owner/permit. Full immutable keys remain in the
            // original view, readiness and exact predecessor plan.
            && Arc::as_ptr(&active.preparation) == request.predecessor.as_ptr()
            && active.effective_identity() == candidate.key.identity
            && fence.accepts(candidate.key.identity)
            && candidate.key.identity == meta.identity
            && candidate.key.rate == meta.rate
            && candidate.key.layout == meta.layout
            && candidate.compiled.active_channels() == meta.active_channels
            && candidate.key.source == candidate.readiness.source
            && candidate.key.identity == candidate.readiness.identity
            && candidate.key.metadata_revision == candidate.readiness.metadata_revision
            && candidate.key.header_policy == candidate.readiness.header_policy
            && candidate.key.dsp_revision == candidate.readiness.latest_desired_revision
            && candidate.readiness.running.as_slice().contains(&active.key)
            && candidate.compiled.eq_channels() == candidate.readiness.eq_channels
            && if candidate.general_guard {
                self.transaction.is_some()
                    && self.window_frames > 0 && self.window_frames <= 256
                    && candidate.processing.is_some()
                    && candidate.compiled.precision() == self.output.precision
                    && candidate.key.rate == self.live_tuple.rate()
                    && candidate.key.layout == self.live_tuple.layout()
            } else {
                candidate.compiled.rate() == 48000
            && candidate.compiled.channels() == 2
            && candidate.compiled.precision() == pcm::Precision::F64
            && candidate.compiled.horizon() == 2400
            && self.live_buffer_frames == 2400
            && self.live_tuple.encoding() == pcm::Encoding::Float32
            && self.live_tuple.rate() == 48000
            && self.live_tuple.layout().mask() == 3
            && self.ordinary_eligibility(candidate).is_ok()
            }
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/render_live_reservation.rs"]
mod tests;

/// Dedicated payload reservation shares the original fence and operation budget.
/// A dry predecessor is authenticated by original immutable allocation identity.
pub(super) struct ProcessingLiveRequest {
    pub(super) ticket: LiveTicket,
    predecessor: std::sync::Weak<ProcessingPreparationView>,
    consumed: bool,
}
impl ProcessingLiveRequest {
    pub(super) fn permits_prospective_enqueue(
        &self,
        admitted: Option<contract::ProcessingIntent>,
        candidate: contract::ProcessingIntent,
    ) -> bool {
        self.ticket.phase() == LivePhase::Requested
            && admitted.is_some_and(|admitted| {
                candidate.stamp().revision > admitted.stamp().revision
                    && self.predecessor.upgrade().is_some_and(|view| {
                        view.key().intent().stamp().revision <= admitted.stamp().revision
                    })
            })
    }
}
impl ProcessingPrepared {
    pub(crate) fn reserve_live(
        &mut self,
        fence: &Arc<LiveFence>,
        predecessor: Arc<ProcessingPreparationView>,
    ) -> Result<LiveTicket> {
        let old = predecessor.key().dsp();
        let next = self.view.key.dsp();
        if self.live.is_some()
            || self.view.permit.get().is_some()
            || old.identity != next.identity
            || old.rate != next.rate
            || old.layout != next.layout
            || predecessor.key().source_binding() != self.view.key.source_binding()
        {
            return Err(Error::Stale);
        }
        let ticket = fence.request()?;
        self.live = Some(ProcessingLiveRequest {
            ticket: ticket.clone(),
            predecessor: Arc::downgrade(&predecessor),
            consumed: false,
        });
        Ok(ticket)
    }
}
impl Facade {
    pub(super) fn select_processing_live(
        &mut self,
        meta: pcm::BlockMeta,
        fence: Fence,
    ) -> Result<bool> {
        if !self.transaction_adoption() {
            return Ok(true);
        }
        let Some(candidate) = self
            .processing_waiting
            .as_ref()
            .filter(|p| p.live.is_some())
        else {
            return Ok(false);
        };
        let request = candidate.live.as_ref().unwrap();
        if request.consumed {
            return Ok(false);
        }
        let phase = request.ticket.phase();
        if matches!(
            phase,
            LivePhase::Committed | LivePhase::CommittedInvalidated
        ) {
            let expected = candidate.view.key.intent();
            if self.current_revision() < expected.stamp().revision.get()
                || self.current_revision() == expected.stamp().revision.get()
                    && self.sources.desired_processing != Some(expected)
            {
                return Ok(true);
            }
            let ticket = request.ticket.clone();
            self.processing_waiting
                .as_mut()
                .unwrap()
                .live
                .as_mut()
                .unwrap()
                .consumed = true;
            for _ in 0..2 {
                let phase = ticket.phase();
                if phase == LivePhase::Consumed || ticket.transition(phase, LivePhase::Consumed) {
                    break;
                }
            }
            self.progress.advance();
            return Ok(false);
        }
        let can_supersede = self
            .processing_fade
            .as_ref()
            .is_some_and(|fade| fade.phase == TopologyPhase::FadeOut);
        let healthy_predecessor = self.processing_active.as_ref().is_some_and(|active| {
            active.view.key.dsp().identity == meta.identity
                && self.authenticate_processing_binding(active.binding(), meta.identity)
                && fence.accepts(meta.identity)
                && candidate.view.key.dsp().identity == meta.identity
                && active.view.key.source_binding() == candidate.view.key.source_binding()
                && Arc::as_ptr(&active.view) == request.predecessor.as_ptr()
        });
        if phase == LivePhase::Requested
            && healthy_predecessor
            && self.processing_fade.is_some()
            && !can_supersede
        {
            // The real existing fade completion can make this eligible; retain
            // this exact request instead of manufacturing a permanent refusal.
            return Ok(true);
        }
        let valid = self.transaction.is_some()
            && (self.processing_fade.is_none() || can_supersede)
            && (self.processing_next.is_none() || can_supersede)
            && self.processing_active.as_ref().is_some_and(|active| {
                active.view.key.dsp().identity == meta.identity
                    && self.authenticate_processing_binding(active.binding(), meta.identity)
                    && fence.accepts(meta.identity)
                    && candidate.view.key.dsp().identity == meta.identity
                    && active.view.key.source_binding() == candidate.view.key.source_binding()
                    && Arc::as_ptr(&active.view) == request.predecessor.as_ptr()
            })
            && self.baseline_submitted
            && self.processing_return_send.slots() >= 3;
        if phase == LivePhase::Requested {
            if valid {
                request
                    .ticket
                    .transition(LivePhase::Requested, LivePhase::Granted);
            } else {
                request.ticket.invalidate();
            }
            self.progress.advance();
        } else if phase == LivePhase::Granted && !valid {
            request.ticket.invalidate();
            self.progress.advance();
        }
        let ticket = self
            .processing_waiting
            .as_ref()
            .unwrap()
            .live
            .as_ref()
            .unwrap()
            .ticket
            .clone();
        if ticket.phase() == LivePhase::Revoked {
            let rejected = self.processing_waiting.take().unwrap();
            self.retire_processing(rejected, contract::DspReason::Stale);
        }
        Ok(true)
    }
}
