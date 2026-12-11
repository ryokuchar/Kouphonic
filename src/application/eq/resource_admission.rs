//! Original allocation admission and retention. No source/native/Applied grant.
use super::*;
use crate::playback::session::construction;
use crate::playback::typed_transport::worker::{BridgeResources, PreparedBridge};
use std::sync::{Mutex, Weak};

pub(super) const FACT_SLOTS: usize = 6;
// Six physical records, one provisional candidate, one compiler result and the
// two original source-preparation temporaries. These are Weak metadata handles.
pub(super) const VIEW_SLOTS: usize = 6 + 1 + 1 + 2;
pub(super) const SESSION_SLOTS: usize = 2; // current and original retiring graph
const fn arc_backing_bytes<T>() -> usize {
    let align = std::mem::align_of::<T>();
    let header = 2 * std::mem::size_of::<usize>();
    let payload = header.div_ceil(align) * align;
    let all_align = if align > std::mem::align_of::<usize>() {
        align
    } else {
        std::mem::align_of::<usize>()
    };
    (payload + std::mem::size_of::<T>()).div_ceil(all_align) * all_align
}
pub(super) const TOKEN_HEAP_BYTES: usize = FACT_SLOTS * arc_backing_bytes::<BridgeAdmission>()
    + SESSION_SLOTS * arc_backing_bytes::<SessionAdmission>()
    + SESSION_GATE_HEAP_BYTES;
pub(super) const SESSION_GATE_HEAP_BYTES: usize = arc_backing_bytes::<SessionGate>();
// Weak retains ArcInner backing after T::drop, not destroyed nested allocations.
// This bounded overlap permits the original R/facts credits to be reused while
// observers retain dead Weak handles. Live payloads keep their original charge.
pub(super) const WEAK_BACKING_OVERLAP_BYTES: usize =
    FACT_SLOTS * 2 * arc_backing_bytes::<crate::processing::ConversionFacts>()
        + FACT_SLOTS * VIEW_SLOTS * arc_backing_bytes::<render::ProcessingPreparationView>()
        + SESSION_SLOTS * 3 * arc_backing_bytes::<render::RenderProgress>();

fn sum(values: &[usize]) -> Result<usize, c::DspReason> {
    values.iter().try_fold(0usize, |n, v| {
        n.checked_add(*v).ok_or(c::DspReason::ResourceLimit)
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(super) struct BridgeCharge {
    pub constructor_screen_bytes: usize,
    pub constructor_limit_bytes: usize,
    pub software_screen_bytes: usize,
    pub software_limit_bytes: usize,
    pub software_frames: usize,
    pub software_frame_limit: usize,
    pub processing_heap_bytes: usize,
    pub embedded_pipeline_bridge_credit_bytes: usize,
    pub old_pool_payload_bytes: usize,
    pub future_pool_payload_bytes: usize,
    pub pool_control_bytes: usize,
    pub future_facts_owner_bytes: usize,
    pub future_facts_existing_context_slot_credit_bytes: usize,
    pub watermark_owner_bytes: usize,
    pub session_heap_bytes: usize,
    pub session_existing_baseline_credit_bytes: usize,
    pub disjoint_bridge_owned_bytes: usize,
    pub disjoint_after_context_session_credits_bytes: usize,
    pub shared_compiler_full_credit_bytes: usize,
}
impl BridgeCharge {
    pub(super) fn checked(
        old: crate::processing::Resources,
        new: crate::processing::Resources,
        r: BridgeResources,
        rate: u32,
    ) -> Result<Self, c::DspReason> {
        let inline = sum(&[
            std::mem::size_of::<crate::processing::Pipeline>(),
            crate::processing::FloatBridge::INLINE_BYTES,
        ])?;
        let heap = sum(&[
            old.processing_scratch_bytes,
            old.filter_state_bytes,
            new.processing_scratch_bytes,
            new.filter_state_bytes,
        ])?;
        let overlap = sum(&[heap, inline])?;
        let facts = sum(&[
            crate::processing::ConversionFacts::BYTES,
            2 * std::mem::size_of::<usize>(),
        ])?;
        let watermark = sum(&[
            std::mem::size_of::<c::RepresentationCutover>(),
            2 * std::mem::size_of::<usize>(),
        ])?;
        let session = crate::playback::session::CONTROL_HEAP_RESERVATION_BYTES;
        let controls = 4 * std::mem::size_of::<usize>();
        let peak = sum(&[overlap, facts, watermark, session, controls])?;
        if r.processing_overlap_bytes != overlap
            || r.facts_owner_bytes != facts
            || r.cutover_owner_bytes != watermark
            || r.session_control_heap_bytes != session
            || r.publication_control_heap_bytes != controls
            || r.conversion_owner_peak_bytes != peak
            || peak > BridgeResources::CONSTRUCTOR_ALLOWANCE_BYTES
            || r.software_peak_bytes > crate::pcm::POOL_BYTES
            || r.software_peak_frames > rate as usize / 2
            || r.software_peak_frames == 0
            || r.software_peak_bytes == 0
            || sum(&[old.prepared_pool_bytes, new.prepared_pool_bytes])? > r.software_peak_bytes
        {
            return Err(c::DspReason::ResourceLimit);
        }
        let owned = sum(&[
            heap,
            old.prepared_pool_bytes,
            new.prepared_pool_bytes,
            controls,
            facts,
            watermark,
            session,
        ])?;
        let credited = owned
            .checked_sub(facts)
            .and_then(|n| n.checked_sub(session))
            .ok_or(c::DspReason::ResourceLimit)?;
        Ok(Self {
            constructor_screen_bytes: peak,
            constructor_limit_bytes: BridgeResources::CONSTRUCTOR_ALLOWANCE_BYTES,
            software_screen_bytes: r.software_peak_bytes,
            software_limit_bytes: crate::pcm::POOL_BYTES,
            software_frames: r.software_peak_frames,
            software_frame_limit: rate as usize / 2,
            processing_heap_bytes: heap,
            embedded_pipeline_bridge_credit_bytes: inline,
            old_pool_payload_bytes: old.prepared_pool_bytes,
            future_pool_payload_bytes: new.prepared_pool_bytes,
            pool_control_bytes: controls,
            future_facts_owner_bytes: facts,
            future_facts_existing_context_slot_credit_bytes: facts,
            watermark_owner_bytes: watermark,
            session_heap_bytes: session,
            session_existing_baseline_credit_bytes: session,
            disjoint_bridge_owned_bytes: owned,
            disjoint_after_context_session_credits_bytes: credited,
            shared_compiler_full_credit_bytes: GENERAL_COMPILER_SETUP_BYTES,
        })
    }
}
/// Private token produced only after the original prepared allocation is joined.
/// The context retains it; the ledger additionally tracks final external owners.
pub(crate) struct BridgeAdmission {
    serial: c::CutoverSerial,
    identity: crate::pcm::Identity,
    _charge: BridgeCharge,
    old_facts: Weak<crate::processing::ConversionFacts>,
    future_facts: Weak<crate::processing::ConversionFacts>,
    views: Mutex<[Option<Weak<render::ProcessingPreparationView>>; VIEW_SLOTS]>,
    tracking_exhausted: AtomicBool,
    original_returned: AtomicBool,
    unapplied_returned: AtomicBool,
    future_representation: c::RepresentationIncarnation,
}
impl BridgeAdmission {
    pub(super) fn new(
        old: &Arc<crate::processing::ConversionFacts>,
        bridge: &PreparedBridge,
    ) -> Result<Arc<Self>, c::DspReason> {
        if !bridge.previous.matches(**old)
            || !bridge.replacement.matches(*bridge.conversion)
            || bridge.previous.identity() != bridge.replacement.identity()
            || bridge.previous.source_binding() != bridge.replacement.source_binding()
        {
            return Err(c::DspReason::Stale);
        }
        let charge = BridgeCharge::checked(
            old.resources(),
            bridge.conversion.resources(),
            bridge.resources,
            old.config().output_rate,
        )?;
        Ok(Arc::new(Self {
            serial: bridge.serial,
            identity: bridge.previous.identity(),
            _charge: charge,
            old_facts: Arc::downgrade(old),
            future_facts: Arc::downgrade(&bridge.conversion),
            views: Mutex::new(std::array::from_fn(|_| None)),
            tracking_exhausted: AtomicBool::new(false),
            original_returned: AtomicBool::new(false),
            unapplied_returned: AtomicBool::new(false),
            future_representation: bridge.replacement.representation(),
        }))
    }
    pub(super) fn observe(&self, view: &Arc<render::ProcessingPreparationView>) {
        if view.key().dsp().identity != self.identity {
            return;
        }
        let mut views = self.views.lock().unwrap_or_else(|e| e.into_inner());
        for slot in views.iter_mut() {
            if slot.as_ref().is_some_and(|v| v.strong_count() == 0) {
                *slot = None;
            }
            if slot
                .as_ref()
                .is_some_and(|v| std::ptr::eq(v.as_ptr(), Arc::as_ptr(view)))
            {
                return;
            }
        }
        if let Some(slot) = views.iter_mut().find(|v| v.is_none()) {
            *slot = Some(Arc::downgrade(view));
        } else {
            // Fail closed on an internal tracking-bound violation. Never erase
            // a retained charge or infer a final external return from a count.
            self.tracking_exhausted.store(true, Ordering::Release);
        }
    }
    pub(crate) fn releasable(&self) -> bool {
        self.original_returned.load(Ordering::Acquire)
            && !self.tracking_exhausted.load(Ordering::Acquire)
            && (self.unapplied_returned.load(Ordering::Acquire)
                || self.old_facts.strong_count() == 0)
            && self.future_facts.strong_count() == 0
            && self
                .views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .flatten()
                .all(|v| {
                    v.upgrade().is_none_or(|view| {
                        self.unapplied_returned.load(Ordering::Acquire)
                            && view.key().representation() != self.future_representation
                    })
                })
    }
    #[cfg(test)]
    pub(super) fn test_external_owners(
        &self,
    ) -> (
        Arc<crate::processing::ConversionFacts>,
        Arc<render::ProcessingPreparationView>,
    ) {
        let facts = self
            .future_facts
            .upgrade()
            .expect("actual retained future facts");
        let view = self
            .views
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .filter_map(Weak::upgrade)
            .find(|v| v.key().representation() == self.future_representation)
            .expect("actual future view");
        (facts, view)
    }
    pub(super) fn unapplied_returned(&self) {
        self.unapplied_returned.store(true, Ordering::Release);
        self.original_returned.store(true, Ordering::Release);
    }
    #[cfg(test)]
    pub(crate) fn report(&self) -> serde_json::Value {
        let views = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .flatten()
            .filter(|v| v.strong_count() != 0)
            .count();
        let releasable = self.releasable();
        serde_json::json!({"serial":self.serial.get(),"output_epoch":self.identity.output_epoch,
            "source_generation":self.identity.source_generation,"charge":self._charge,
            "original_returned":self.original_returned.load(Ordering::Acquire),
            "old_facts_retained":self.old_facts.strong_count()!=0,"future_facts_retained":self.future_facts.strong_count()!=0,
            "view_owners_retained":views,"unapplied_returned":self.unapplied_returned.load(Ordering::Acquire),
            "tracking_exhausted":self.tracking_exhausted.load(Ordering::Acquire),"releasable":releasable,
            "meaning":"Original requested allocation/resource token only; no native/source/Applied permission"})
    }
}
// One original token is allocated only after the common constructor has
// claimed its physical row under SessionGate::rows. The same Arc is unsized for
// T's guard and cloned by I; those handles never allocate another token payload.
pub(crate) struct SessionAdmission {
    epoch: NonZeroU64,
    state: Mutex<SessionState>,
    original_returned: AtomicBool,
}
#[derive(Default)]
struct SessionState {
    owners: Option<[Weak<render::RenderProgress>; 3]>,
    finished: Option<construction::Outcome>,
}
impl SessionState {
    fn retained(&self) -> [bool; 3] {
        self.owners.as_ref().map_or([false; 3], |owners| {
            std::array::from_fn(|i| owners[i].strong_count() != 0)
        })
    }
    fn released(&self, original_returned: bool) -> bool {
        match self.finished {
            Some(construction::Outcome::Abandoned) => !self.retained().into_iter().any(|v| v),
            Some(construction::Outcome::ReadyPublished) => {
                original_returned
                    && self.owners.is_some()
                    && !self.retained().into_iter().any(|v| v)
            }
            None => false,
        }
    }
}
impl SessionAdmission {
    fn matches_progress(&self, owners: [&Arc<render::RenderProgress>; 3]) -> bool {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.finished != Some(construction::Outcome::Abandoned)
            && state.owners.as_ref().is_some_and(|bound| {
                bound
                    .iter()
                    .zip(owners)
                    .all(|(old, new)| std::ptr::eq(old.as_ptr(), Arc::as_ptr(new)))
            })
    }
    #[cfg(test)]
    fn retained_control_reservation(&self) -> usize {
        if self.releasable() {
            0
        } else {
            accounting::SESSION_OWNER_CONTROL_HEAP_BYTES
        }
    }
    #[cfg(test)]
    pub(crate) fn report(&self) -> serde_json::Value {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let returned = self.original_returned.load(Ordering::Acquire);
        let releasable = state.released(returned);
        serde_json::json!({"output_epoch":self.epoch.get(),"epoch":self.epoch.get(),"original_returned":returned,
            "construction_finished":state.finished.map(|v|match v {construction::Outcome::Abandoned=>"abandoned",construction::Outcome::ReadyPublished=>"ready_published"}),
            "progress_bound":state.owners.is_some(),"per_owner_control_reservation_bytes":accounting::SESSION_OWNER_CONTROL_HEAP_BYTES,
            "retained_control_reservation_bytes":if releasable {0}else{accounting::SESSION_OWNER_CONTROL_HEAP_BYTES},
            "retained_progress_owners":state.retained(),"releasable":releasable})
    }
    pub(crate) fn releasable(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .released(self.original_returned.load(Ordering::Acquire))
    }
}
impl construction::Reservation for SessionAdmission {
    fn epoch(&self) -> NonZeroU64 {
        self.epoch
    }
    fn bind_progress(
        &self,
        owners: [&Arc<render::RenderProgress>; 3],
    ) -> crate::playback::typed_transport::Result<()> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.finished.is_some() {
            return Err(crate::playback::typed_transport::Error::Stale);
        }
        if let Some(bound) = &state.owners {
            return if bound
                .iter()
                .zip(owners)
                .all(|(old, new)| std::ptr::eq(old.as_ptr(), Arc::as_ptr(new)))
            {
                Ok(())
            } else {
                Err(crate::playback::typed_transport::Error::Stale)
            };
        }
        state.owners = Some(owners.map(Arc::downgrade));
        Ok(())
    }
    fn construction_finished(&self, epoch: NonZeroU64, outcome: construction::Outcome) {
        if epoch != self.epoch {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.finished.is_none()
            && (outcome == construction::Outcome::Abandoned || state.owners.is_some())
        {
            // Only T's original construction owner returns this ownership:
            // unbound escaped graphs retain it through actual finalizer drop.
            // Abandoned does not set original_returned or fabricate OutputRetired.
            state.finished = Some(outcome);
        }
    }
}
#[derive(Default)]
struct SessionGate {
    rows: Mutex<[Option<Arc<SessionAdmission>>; SESSION_SLOTS]>,
}
impl SessionGate {
    fn reap_rows(rows: &mut [Option<Arc<SessionAdmission>>; SESSION_SLOTS]) {
        for slot in rows {
            if slot
                .as_ref()
                .is_some_and(|s| Arc::strong_count(s) == 1 && s.releasable())
            {
                *slot = None;
            }
        }
    }
    fn reap(&self) {
        Self::reap_rows(&mut self.rows.lock().unwrap_or_else(|e| e.into_inner()));
    }
    fn tokens(&self) -> [Option<Arc<SessionAdmission>>; SESSION_SLOTS] {
        self.rows.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}
impl construction::Gate for SessionGate {
    fn reserve(
        &self,
        epoch: NonZeroU64,
    ) -> crate::playback::typed_transport::Result<Arc<dyn construction::Reservation>> {
        let mut rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        Self::reap_rows(&mut rows);
        if rows.iter().flatten().any(|s| s.epoch == epoch) {
            return Err(crate::playback::typed_transport::Error::Stale);
        }
        // Keep the row mutex throughout selection, allocation and insertion.
        // A rejected third construction allocates neither graph nor token.
        let slot = rows
            .iter_mut()
            .find(|s| s.is_none())
            .ok_or(crate::playback::typed_transport::Error::Busy)?;
        let token = Arc::new(SessionAdmission {
            epoch,
            state: Mutex::new(SessionState::default()),
            original_returned: AtomicBool::new(false),
        });
        *slot = Some(token.clone());
        Ok(token)
    }
}
#[derive(Default)]
pub(super) struct Runtime {
    bridges: [Option<Arc<BridgeAdmission>>; FACT_SLOTS],
    sessions: Arc<SessionGate>,
    pending_fact: Option<NonZeroU64>,
}
impl Runtime {
    pub(super) fn reap(&mut self) {
        for slot in &mut self.bridges {
            if slot
                .as_ref()
                .is_some_and(|token| Arc::strong_count(token) == 1 && token.releasable())
            {
                *slot = None;
            }
        }
        self.sessions.reap();
    }
    fn construction_gate(&self) -> Arc<dyn construction::Gate> {
        self.sessions.clone()
    }
    pub(super) fn bridge_tokens(&self) -> [Option<Arc<BridgeAdmission>>; FACT_SLOTS] {
        self.bridges.clone()
    }
    pub(super) fn session_tokens(&self) -> [Option<Arc<SessionAdmission>>; SESSION_SLOTS] {
        self.sessions.tokens()
    }
    fn fact_count(&self, contexts: &[Option<Arc<EqCompileContext>>; 2]) -> usize {
        let mut identities = [std::ptr::null(); FACT_SLOTS];
        let mut count = 0;
        let mut add = |ptr: *const crate::processing::ConversionFacts| {
            if !identities[..count.min(FACT_SLOTS)].contains(&ptr) {
                if count < FACT_SLOTS {
                    identities[count] = ptr;
                }
                count += 1;
            }
        };
        for context in contexts.iter().flatten() {
            if let Some(facts) = context.conversion.as_ref() {
                add(Arc::as_ptr(facts));
            }
        }
        for token in self.bridges.iter().flatten() {
            for facts in [&token.old_facts, &token.future_facts] {
                if facts.strong_count() != 0 {
                    add(facts.as_ptr());
                }
            }
        }
        count
    }
    pub(super) fn context_fact_available(
        &mut self,
        contexts: &[Option<Arc<EqCompileContext>>; 2],
    ) -> bool {
        self.reap();
        self.fact_count(contexts) + usize::from(self.pending_fact.is_some()) < FACT_SLOTS
    }
    pub(super) fn bridge_available(
        &mut self,
        contexts: &[Option<Arc<EqCompileContext>>; 2],
    ) -> bool {
        self.reap();
        self.pending_fact.is_none()
            && self.fact_count(contexts) < FACT_SLOTS
            && self.bridges.iter().any(Option::is_none)
    }
    pub(super) fn reserve_future_fact(
        &mut self,
        epoch: NonZeroU64,
        contexts: &[Option<Arc<EqCompileContext>>; 2],
    ) -> Result<(), c::DspReason> {
        if !self.bridge_available(contexts) {
            return Err(c::DspReason::Busy);
        }
        self.pending_fact = Some(epoch);
        Ok(())
    }
    pub(super) fn returned_future_fact(&mut self, epoch: NonZeroU64) {
        if self.pending_fact == Some(epoch) {
            self.pending_fact = None;
        }
    }
    pub(super) fn insert_bridge(
        &mut self,
        token: &Arc<BridgeAdmission>,
    ) -> Result<(), c::DspReason> {
        self.reap();
        if let Some(old) = self
            .bridges
            .iter()
            .flatten()
            .find(|old| old.serial == token.serial)
        {
            return if Weak::ptr_eq(&old.future_facts, &token.future_facts) {
                Ok(())
            } else {
                Err(c::DspReason::Stale)
            };
        }
        let slot = self
            .bridges
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(c::DspReason::Busy)?;
        *slot = Some(token.clone());
        Ok(())
    }
    pub(super) fn session_available(&mut self, epoch: NonZeroU64) -> bool {
        self.reap();
        // Ready is authentication of the preconstruction row, not admission.
        self.sessions
            .rows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .flatten()
            .any(|s| s.epoch == epoch)
    }
    pub(super) fn insert_session(
        &mut self,
        epoch: NonZeroU64,
        owners: [&Arc<render::RenderProgress>; 3],
    ) -> Result<(), c::DspReason> {
        self.reap();
        let rows = self.sessions.rows.lock().unwrap_or_else(|e| e.into_inner());
        let token = rows
            .iter()
            .flatten()
            .find(|s| s.epoch == epoch)
            .ok_or(c::DspReason::Stale)?;
        if token.matches_progress(owners) {
            Ok(())
        } else {
            Err(c::DspReason::Stale)
        }
    }
    pub(super) fn source_returned(&mut self, identity: crate::pcm::Identity) {
        for token in self
            .bridges
            .iter()
            .flatten()
            .filter(|t| t.identity == identity)
        {
            token.original_returned.store(true, Ordering::Release);
        }
        self.reap();
    }
    pub(super) fn output_returned(&mut self, epoch: NonZeroU64) {
        self.returned_future_fact(epoch);
        for session in self
            .sessions
            .tokens()
            .iter()
            .flatten()
            .filter(|s| s.epoch == epoch)
        {
            session.original_returned.store(true, Ordering::Release);
        }
        for token in self
            .bridges
            .iter()
            .flatten()
            .filter(|t| t.identity.output_epoch == epoch.get())
        {
            token.original_returned.store(true, Ordering::Release);
        }
        self.reap();
    }
    #[cfg(test)]
    fn weak_only_backing_bytes(&self) -> usize {
        let mut seen = [0usize; FACT_SLOTS * (2 + VIEW_SLOTS) + SESSION_SLOTS * 3];
        let mut used = 0;
        let mut total = 0;
        let mut add = |ptr: usize, bytes: usize| {
            if !seen[..used].contains(&ptr) {
                seen[used] = ptr;
                used += 1;
                total += bytes;
            }
        };
        for token in self.bridges.iter().flatten() {
            for facts in [&token.old_facts, &token.future_facts] {
                if facts.strong_count() == 0 {
                    add(
                        facts.as_ptr() as usize,
                        arc_backing_bytes::<crate::processing::ConversionFacts>(),
                    );
                }
            }
            for view in token
                .views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .flatten()
            {
                if view.strong_count() == 0 {
                    add(
                        view.as_ptr() as usize,
                        arc_backing_bytes::<render::ProcessingPreparationView>(),
                    );
                }
            }
        }
        for session in self.sessions.tokens().iter().flatten() {
            let state = session.state.lock().unwrap_or_else(|e| e.into_inner());
            for owner in state.owners.iter().flatten() {
                if owner.strong_count() == 0 {
                    add(
                        owner.as_ptr() as usize,
                        arc_backing_bytes::<render::RenderProgress>(),
                    );
                }
            }
        }
        total
    }
    #[cfg(test)]
    pub(super) fn report(&mut self) -> serde_json::Value {
        self.reap();
        let session_tokens = self.sessions.tokens();
        let sessions = session_tokens.iter().flatten().count();
        let session_controls = session_tokens
            .iter()
            .flatten()
            .map(|s| s.retained_control_reservation())
            .sum::<usize>();
        serde_json::json!({"bridge_tokens":self.bridges.iter().flatten().map(|t|t.report()).collect::<Vec<_>>(),
            "maximum_bridge_tokens":FACT_SLOTS,"maximum_original_sessions":SESSION_SLOTS,"future_fact_reserved_epoch":self.pending_fact.map(NonZeroU64::get),
            "retained_session_count":sessions,"retained_session_heap_bytes":session_controls,
            "session_baseline_credit_bytes":sessions*accounting::SESSION_OWNER_CONTROL_HEAP_BYTES,"session_baseline_reserved_bytes":accounting::SESSION_CONTROL_HEAP_BYTES,
            "retained_session_heaps_beyond_baseline_bytes":sessions.saturating_sub(SESSION_SLOTS)*accounting::SESSION_OWNER_CONTROL_HEAP_BYTES,
            "weak_backing_overlap_reservation_bytes":WEAK_BACKING_OVERLAP_BYTES,"observed_weak_only_backing_bytes":self.weak_only_backing_bytes(),
            "sessions":session_tokens.iter().flatten().map(|s|s.report()).collect::<Vec<_>>(),
            "session_construction_gate_heap_bytes":SESSION_GATE_HEAP_BYTES,"session_constructor_reservation_required":true,
            "compiler_duplicate_credit_bytes":GENERAL_COMPILER_SETUP_BYTES,
            "meaning":"Bounded original allocation lifetimes; screens and credits overlap and must not be summed twice"})
    }
}
impl Owner {
    /// I installs this same original gate before the first engine/facade start.
    /// Capturing its Arc creates no second ledger and carries no native grant.
    pub(crate) fn eq_session_construction_gate(&self) -> Arc<dyn construction::Gate> {
        self.eq_runtime.compiler.resources.construction_gate()
    }
    pub(crate) fn eq_bridge_resource_retention_tokens(
        &self,
    ) -> [Option<Arc<EqBridgeResourceAdmission>>; FACT_SLOTS] {
        self.eq_runtime.compiler.resources.bridge_tokens()
    }
    pub(crate) fn eq_session_resource_retention_tokens(
        &self,
    ) -> [Option<Arc<EqSessionResourceAdmission>>; SESSION_SLOTS] {
        self.eq_runtime.compiler.resources.session_tokens()
    }

}

#[cfg(test)]
mod controls {
    use super::*;
    use crate::playback::{output_policy as policy, session, typed_transport as t};
    use crate::{pcm, processing};
    fn constructed() -> (
        processing::ConversionFacts,
        processing::ConversionFacts,
        BridgeResources,
    ) {
        let layout = pcm::Layout::from_mask(3).unwrap();
        let spec = pcm::StreamSpec {
            rate: 48000,
            layout,
            native: pcm::NativeSample::Integer(
                pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
            ),
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: Some(173),
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Verified {
                leading: 0,
                trailing: 0,
            },
            timebase: pcm::Rational::new(1, 48000).unwrap(),
            revision: 1,
        };
        let config = processing::ConversionConfig {
            source: spec,
            identity: pcm::Identity {
                source: 1,
                source_generation: 1,
                session: 1,
                spec_revision: 1,
                output_epoch: 1,
                device_generation: 1,
                settings_revision: 1,
                segment: 1,
                ..Default::default()
            },
            output_rate: 48000,
            output_layout: layout,
            encoding: pcm::Encoding::Pcm32,
            precision: pcm::PrecisionPolicy::Adaptive,
            explicit_f64_stage: false,
            include_lfe: pcm::IncludeLfe::Off,
            lossless_integer_decoder: true,
            ordinary_eq: false,
            phase: processing::FramePhase::ZERO,
            slot_frames: 64,
            native_period_frames: 64,
        };
        let pipeline = processing::Pipeline::new(processing::Plan::new(config).unwrap()).unwrap();
        let bridge = pipeline.prepare_float_bridge().unwrap();
        let old_facts = pipeline.conversion_facts().unwrap();
        let new_facts = bridge.conversion_facts().unwrap();
        let old = old_facts.resources();
        let new = new_facts.resources();
        let overlap = old.processing_scratch_bytes
            + old.filter_state_bytes
            + new.processing_scratch_bytes
            + new.filter_state_bytes
            + std::mem::size_of::<processing::Pipeline>()
            + processing::FloatBridge::INLINE_BYTES;
        let facts = processing::ConversionFacts::BYTES + 2 * std::mem::size_of::<usize>();
        let watermark =
            std::mem::size_of::<c::RepresentationCutover>() + 2 * std::mem::size_of::<usize>();
        let session = session::CONTROL_HEAP_RESERVATION_BYTES;
        let controls = 4 * std::mem::size_of::<usize>();
        (
            old_facts,
            new_facts,
            BridgeResources {
                software_peak_bytes: pcm::POOL_BYTES,
                software_peak_frames: 24000,
                processing_overlap_bytes: overlap,
                facts_owner_bytes: facts,
                cutover_owner_bytes: watermark,
                session_control_heap_bytes: session,
                publication_control_heap_bytes: controls,
                conversion_owner_peak_bytes: overlap + facts + watermark + session + controls,
            },
        )
    }
    fn resources() -> (
        processing::Resources,
        processing::Resources,
        BridgeResources,
    ) {
        let (old, new, r) = constructed();
        (old.resources(), new.resources(), r)
    }
    #[test]
    fn weak_backing_layout_matches_actual_fact_and_progress_arc_allocation_requests() {
        let (facts, _, _) = constructed();
        let (owner, calls, bytes) = crate::performance_support::allocations(|| Arc::new(facts));
        assert_eq!(calls, 1);
        assert_eq!(
            bytes,
            arc_backing_bytes::<processing::ConversionFacts>() as u64
        );
        let weak = Arc::downgrade(&owner);
        drop(owner);
        assert_eq!(weak.strong_count(), 0);
        drop(weak);
        let (progress, calls, bytes) =
            crate::performance_support::allocations(|| Arc::new(render::RenderProgress::default()));
        assert_eq!(calls, 1);
        assert_eq!(bytes, arc_backing_bytes::<render::RenderProgress>() as u64);
        drop(progress);
        let (gate, calls, bytes) =
            crate::performance_support::allocations(|| Arc::new(SessionGate::default()));
        assert_eq!((calls, bytes), (1, SESSION_GATE_HEAP_BYTES as u64));
        let (reservation, calls, bytes) = crate::performance_support::allocations(|| {
            construction::Gate::reserve(gate.as_ref(), NonZeroU64::new(1).unwrap()).unwrap()
        });
        assert_eq!(
            (calls, bytes),
            (1, arc_backing_bytes::<SessionAdmission>() as u64)
        );
        let token = gate.tokens()[0].as_ref().unwrap().clone();
        assert!(std::ptr::eq(
            Arc::as_ptr(&token) as *const (),
            Arc::as_ptr(&reservation) as *const ()
        ));
        drop(token);
        drop(reservation);
        drop(gate);
    }
    #[test]
    fn exact_original_constructor_cap_accepts_boundary_and_refuses_one_byte_or_checked_overflow() {
        let (mut old, new, mut r) = resources();
        let extra = BridgeResources::CONSTRUCTOR_ALLOWANCE_BYTES - r.conversion_owner_peak_bytes;
        old.processing_scratch_bytes += extra;
        r.processing_overlap_bytes += extra;
        r.conversion_owner_peak_bytes += extra;
        let exact = BridgeCharge::checked(old, new, r, 48000).unwrap();
        assert_eq!(
            exact.constructor_screen_bytes,
            exact.constructor_limit_bytes
        );
        old.processing_scratch_bytes += 1;
        r.processing_overlap_bytes += 1;
        r.conversion_owner_peak_bytes += 1;
        assert_eq!(
            BridgeCharge::checked(old, new, r, 48000),
            Err(c::DspReason::ResourceLimit)
        );
        old.processing_scratch_bytes = usize::MAX;
        assert_eq!(
            BridgeCharge::checked(old, new, r, 48000),
            Err(c::DspReason::ResourceLimit)
        );
    }
    #[test]
    fn accepted_prepare_keeps_one_original_fact_slot_until_matching_original_return() {
        let mut ledger = Runtime::default();
        let contexts = [None, None];
        let epoch = NonZeroU64::new(7).unwrap();
        ledger.reserve_future_fact(epoch, &contexts).unwrap();
        assert_eq!(
            ledger.reserve_future_fact(epoch, &contexts),
            Err(c::DspReason::Busy)
        );
        ledger.returned_future_fact(NonZeroU64::new(8).unwrap());
        assert!(!ledger.bridge_available(&contexts));
        assert_eq!(ledger.report()["future_fact_reserved_epoch"], 7);
        ledger.returned_future_fact(epoch);
        assert!(ledger.bridge_available(&contexts));
        assert!(ledger.report()["future_fact_reserved_epoch"].is_null());
    }
    #[test]
    fn original_report_identity_and_disjoint_credits_reject_omitted_or_duplicate_owners() {
        let (old, new, r) = resources();
        let charge = BridgeCharge::checked(old, new, r, 48000).unwrap();
        assert_eq!(charge.shared_compiler_full_credit_bytes, 49240);
        assert_eq!(
            charge.future_facts_owner_bytes,
            charge.future_facts_existing_context_slot_credit_bytes
        );
        assert_eq!(
            charge.session_heap_bytes,
            accounting::SESSION_OWNER_CONTROL_HEAP_BYTES
        );
        assert_eq!(
            charge.session_heap_bytes,
            charge.session_existing_baseline_credit_bytes
        );
        assert_eq!(
            charge.processing_heap_bytes + charge.embedded_pipeline_bridge_credit_bytes,
            r.processing_overlap_bytes
        );
        assert_eq!(
            charge.disjoint_bridge_owned_bytes
                - charge.future_facts_existing_context_slot_credit_bytes
                - charge.session_existing_baseline_credit_bytes,
            charge.disjoint_after_context_session_credits_bytes
        );
        for field in 0..7 {
            let mut bad = r;
            match field {
                0 => bad.session_control_heap_bytes = 0,
                1 => bad.publication_control_heap_bytes = 0,
                2 => bad.facts_owner_bytes *= 2,
                3 => bad.cutover_owner_bytes = 0,
                4 => bad.software_peak_bytes += 1,
                5 => bad.software_peak_frames += 1,
                _ => bad.conversion_owner_peak_bytes -= 1,
            }
            assert_eq!(
                BridgeCharge::checked(old, new, bad, 48000),
                Err(c::DspReason::ResourceLimit)
            );
        }
    }
    fn progress_owners() -> [Arc<render::RenderProgress>; 3] {
        progress_owners_with(None, NonZeroU64::new(1).unwrap())
    }
    struct SoftwareDevice;
    impl t::Device for SoftwareDevice {
        fn clock(&mut self) -> t::Result<(u64, u64)> {
            Ok((0, 48000))
        }
        fn write(&mut self, _: usize, _: &[u8]) -> t::Result<()> {
            panic!("resource-only graph must not write PCM")
        }
        fn halt(&mut self) -> t::Result<()> {
            Ok(())
        }
    }
    fn progress_owners_with(
        construction: Option<&mut construction::Owner>,
        epoch: NonZeroU64,
    ) -> [Arc<render::RenderProgress>; 3] {
        let tuple = policy::Tuple::new(
            48000,
            3,
            pcm::Encoding::Float32,
            policy::HeaderForm::Extensible,
        )
        .unwrap();
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: "A resource-control software fixture".into(),
                generation: 1,
            },
            policy::Source {
                rate: tuple.rate(),
                layout: tuple.layout(),
                native: pcm::NativeSample::F64,
            },
            policy::Preferences::default(),
            tuple.wire(),
        )
        .unwrap();
        let plan = crate::playback::session::transport_plan::TransportPlan::from_layout(
            tuple.rate(),
            tuple.layout(),
            tuple.encoding(),
            512,
            128,
        )
        .unwrap();
        let (mut writer, mut renderer, control) = t::transport(
            &decision,
            t::Fence {
                epoch: epoch.get(),
                device: 1,
                session: 1,
                settings: 1,
            },
            plan.slot_frames(),
            512,
        )
        .unwrap();
        writer.install_incremental_plan(plan).unwrap();
        renderer.enable_incremental(plan).unwrap();
        let mut port = renderer.reserve_dsp(pcm::Precision::F64).unwrap();
        if let Some(construction) = construction {
            construction.bind(port.resource_progress_owners()).unwrap();
        }
        let owners = port.resource_progress_owners().map(Arc::clone);
        let worker = port.take_worker_cutover_lane().unwrap();
        let retire = epoch.get().checked_add(1).unwrap();
        control.request(retire).unwrap();
        renderer.quiesce(&mut SoftwareDevice).unwrap();
        assert_eq!(control.acknowledged(), retire);
        drop(worker);
        drop(port);
        drop(renderer);
        drop(writer);
        drop(control);
        owners
    }
    fn admitted_progress(
        ledger: &mut Runtime,
        epoch: NonZeroU64,
    ) -> [Arc<render::RenderProgress>; 3] {
        let gate = ledger.construction_gate();
        let (owners, mut original) = construction::construct(Some(&gate), epoch, |original| {
            Ok::<_, t::Error>(progress_owners_with(Some(original), epoch))
        })
        .unwrap();
        // A can see the Port before Ready: authentication must already succeed.
        ledger
            .insert_session(epoch, [&owners[0], &owners[1], &owners[2]])
            .unwrap();
        original.publish_ready();
        owners
    }
    #[derive(Default)]
    struct Signal;
    impl t::Wake for Signal {
        fn wake(&self) -> t::Result<()> {
            Ok(())
        }
    }
    impl session::Signal for Signal {
        fn wait(&self, _: u32) -> t::Result<bool> {
            Ok(false)
        }
    }
    #[test]
    fn actual_callback_survives_unsubscribe_and_original_return_until_last_child_arc() {
        let mut ledger = Runtime::default();
        let epoch = NonZeroU64::new(1).unwrap();
        let owners = admitted_progress(&mut ledger, epoch);
        let signal: Arc<dyn session::Signal> = Arc::new(Signal);
        let signal_weak = Arc::downgrade(&signal);
        let hook = session::SignalProgress::install(owners[2].clone(), signal.clone()).unwrap();
        let retained = owners[2].clone();
        retained.unsubscribe();
        drop(hook);
        drop(signal);
        drop(owners);
        ledger.output_returned(epoch);
        ledger.reap();
        assert!(
            signal_weak.strong_count() != 0,
            "original wake callback still retains its actual signal handle"
        );
        assert_eq!(ledger.report()["retained_session_count"], 1);
        drop(retained);
        ledger.reap();
        assert_eq!(signal_weak.strong_count(), 0);
        assert_eq!(ledger.report()["retained_session_count"], 0);
    }
    #[test]
    fn weak_only_arc_backing_is_covered_after_nested_callback_payload_is_destroyed() {
        let mut ledger = Runtime::default();
        let epoch = NonZeroU64::new(1).unwrap();
        let owners = admitted_progress(&mut ledger, epoch);
        let signal: Arc<dyn session::Signal> = Arc::new(Signal);
        let weak_signal = Arc::downgrade(&signal);
        let hook = session::SignalProgress::install(owners[2].clone(), signal.clone()).unwrap();
        ledger
            .insert_session(epoch, [&owners[0], &owners[1], &owners[2]])
            .unwrap();
        let token = ledger.session_tokens()[0].as_ref().unwrap().clone();
        drop(hook);
        drop(signal);
        drop(owners);
        ledger.output_returned(epoch);
        assert_eq!(
            weak_signal.strong_count(),
            0,
            "destroyed nested callback/signal payload must not be counted as retained"
        );
        let report = ledger.report();
        assert_eq!(report["retained_session_heap_bytes"], 0);
        assert_eq!(
            report["observed_weak_only_backing_bytes"],
            3 * arc_backing_bytes::<render::RenderProgress>()
        );
        assert!(ledger.weak_only_backing_bytes() <= WEAK_BACKING_OVERLAP_BYTES);
        assert!(token.releasable());
        drop(token);
        ledger.reap();
        assert_eq!(ledger.weak_only_backing_bytes(), 0);
        assert_eq!(ledger.report()["retained_session_count"], 0);
    }
    #[test]
    fn old_graph_resource_slots_do_not_reuse_on_unsubscribe_or_unmatched_retirement() {
        let mut ledger = Runtime::default();
        let a_epoch = NonZeroU64::new(1).unwrap();
        let b_epoch = NonZeroU64::new(2).unwrap();
        let next_epoch = NonZeroU64::new(3).unwrap();
        let a = admitted_progress(&mut ledger, a_epoch);
        let b = admitted_progress(&mut ledger, b_epoch);
        for owner in &a {
            owner.unsubscribe();
        }
        ledger.output_returned(NonZeroU64::new(99).unwrap());
        drop(a);
        ledger.reap();
        assert!(!ledger.session_available(next_epoch));
        assert!(matches!(
            ledger.construction_gate().reserve(next_epoch),
            Err(t::Error::Busy)
        ));
        ledger.output_returned(a_epoch);
        // A late Ready cannot allocate a missing preconstruction row.
        assert!(!ledger.session_available(next_epoch));
        let next = admitted_progress(&mut ledger, next_epoch);
        assert!(ledger.session_available(next_epoch));
        assert_eq!(ledger.report()["retained_session_count"], 2);
        assert_eq!(
            ledger.report()["retained_session_heaps_beyond_baseline_bytes"],
            0
        );
        drop(b);
        drop(next);
        ledger.output_returned(b_epoch);
        ledger.output_returned(next_epoch);
        assert_eq!(ledger.report()["retained_session_count"], 0);
    }
    #[test]
    fn original_ledger_gate_refuses_before_graph_or_token_allocation_and_retains_abandoned_children()
     {
        let mut ledger = Runtime::default();
        let gate = ledger.construction_gate();
        let one = NonZeroU64::new(1).unwrap();
        let two = NonZeroU64::new(2).unwrap();
        let three = NonZeroU64::new(3).unwrap();
        let a = admitted_progress(&mut ledger, one);
        let b = admitted_progress(&mut ledger, two);
        let external = ledger.session_tokens()[0].as_ref().unwrap().clone();
        let held = a[2].clone();
        for owner in &a {
            owner.unsubscribe();
        }
        ledger.output_returned(NonZeroU64::new(99).unwrap());
        drop(a);
        let mut entered = 0;
        let (refused, calls, bytes) = crate::performance_support::allocations(|| {
            construction::construct(Some(&gate), three, |original| {
                entered += 1;
                Ok::<_, t::Error>(progress_owners_with(Some(original), three))
            })
        });
        assert!(matches!(refused, Err(t::Error::Busy)));
        assert_eq!((entered, calls, bytes), (0, 0, 0));
        ledger.output_returned(one);
        assert!(
            matches!(gate.reserve(three), Err(t::Error::Busy)),
            "final original child still retains its row"
        );
        drop(held);
        assert!(external.releasable());
        assert!(
            matches!(gate.reserve(three), Err(t::Error::Busy)),
            "I's same original token still retains its row"
        );
        drop(external);

        // An actual constructor failure after binding escapes original children,
        // but never publishes Ready or claims a normal output-retirement proof.
        let mut escaped = None;
        let mut failed_token = None;
        let failed = construction::construct(Some(&gate), three, |original| {
            entered += 1;
            let owners = progress_owners_with(Some(original), three);
            failed_token = ledger
                .session_tokens()
                .into_iter()
                .flatten()
                .find(|s| s.epoch == three);
            let (send, recv) = std::sync::mpsc::sync_channel::<()>(1);
            drop(recv);
            assert!(send.send(()).is_err());
            escaped = Some(owners);
            Err::<(), _>(session::Fault::Disconnected)
        });
        assert!(matches!(failed, Err(session::Fault::Disconnected)));
        assert_eq!(entered, 1);
        let failed_token = failed_token.unwrap();
        assert_eq!(failed_token.report()["construction_finished"], "abandoned");
        assert_eq!(failed_token.report()["original_returned"], false);
        assert!(!failed_token.releasable());
        construction::Reservation::construction_finished(
            failed_token.as_ref(),
            NonZeroU64::new(99).unwrap(),
            construction::Outcome::ReadyPublished,
        );
        assert_eq!(failed_token.report()["construction_finished"], "abandoned");
        let four = NonZeroU64::new(4).unwrap();
        assert!(matches!(gate.reserve(four), Err(t::Error::Busy)));
        drop(escaped.take());
        assert!(failed_token.releasable());
        assert!(
            matches!(gate.reserve(four), Err(t::Error::Busy)),
            "external original token has not returned"
        );
        drop(failed_token);
        let next = admitted_progress(&mut ledger, four);
        assert_eq!(ledger.report()["retained_session_count"], 2);
        drop(next);
        ledger.output_returned(four);
        drop(b);
        ledger.output_returned(two);
        assert_eq!(ledger.report()["retained_session_count"], 0);

        // Also cover rejection before any DSP owner is bound, using the same
        // production RAII constructor and actual A gate.
        let unbound = NonZeroU64::new(5).unwrap();
        let failure =
            construction::construct(Some(&gate), unbound, |_| Err::<(), _>(t::Error::Capacity));
        assert!(matches!(failure, Err(t::Error::Capacity)));
        assert_eq!(ledger.report()["retained_session_count"], 0);
    }
    #[test]
    fn actual_unbound_optional_dsp_graph_retains_original_rows_until_t_finalizer_destruction() {
        let mut ledger = Runtime::default();
        construction::control_unbound_optional_dsp_failure(ledger.construction_gate());
        // All original unbound graph owners returned through the real finalizer;
        // no normal output-retirement flag is fabricated to release these rows.
        assert_eq!(ledger.report()["retained_session_count"], 0);
    }
    #[test]
    fn ready_authenticates_only_preconstruction_epoch_and_exact_original_progress() {
        let mut ledger = Runtime::default();
        let epoch = NonZeroU64::new(1).unwrap();
        let unadmitted = progress_owners();
        assert_eq!(
            ledger.insert_session(epoch, [&unadmitted[0], &unadmitted[1], &unadmitted[2]]),
            Err(c::DspReason::Stale)
        );
        let reservation = ledger.construction_gate().reserve(epoch).unwrap();
        let token = ledger.session_tokens()[0].as_ref().unwrap().clone();
        assert!(!token.releasable());
        // A foreign finish cannot release an unbound row; neither can an
        // unbound Ready publication stand in for actual progress binding.
        reservation.construction_finished(
            NonZeroU64::new(99).unwrap(),
            construction::Outcome::Abandoned,
        );
        reservation.construction_finished(epoch, construction::Outcome::ReadyPublished);
        assert_eq!(
            token.report()["construction_finished"],
            serde_json::Value::Null
        );
        assert_eq!(
            ledger.insert_session(epoch, [&unadmitted[0], &unadmitted[1], &unadmitted[2]]),
            Err(c::DspReason::Stale)
        );
        reservation
            .bind_progress([&unadmitted[0], &unadmitted[1], &unadmitted[2]])
            .unwrap();
        ledger
            .insert_session(epoch, [&unadmitted[0], &unadmitted[1], &unadmitted[2]])
            .unwrap();
        let foreign = progress_owners();
        assert_eq!(
            reservation.bind_progress([&foreign[0], &foreign[1], &foreign[2]]),
            Err(t::Error::Stale)
        );
        assert_eq!(
            ledger.insert_session(epoch, [&foreign[0], &foreign[1], &foreign[2]]),
            Err(c::DspReason::Stale)
        );
        reservation.construction_finished(epoch, construction::Outcome::ReadyPublished);
        // Matching repeated original publication cannot convert Ready into an
        // abandoned-construction release after successful ownership transfer.
        reservation.construction_finished(epoch, construction::Outcome::Abandoned);
        drop(reservation);
        drop(unadmitted);
        assert!(!token.releasable());
        ledger.output_returned(epoch);
        assert!(token.releasable());
        drop(token);
        ledger.reap();
        assert_eq!(ledger.report()["retained_session_count"], 0);
    }
}

#[cfg(all(test, windows))]
#[path="../../../dev/tests/renderer_owner_oom.rs"]
mod owner_oom_controls;

#[cfg(feature="ordinary-owner-verification")]
#[path="../../../dev/diagnostics/ordinary_owner_lifetime.rs"]
mod ordinary_owner_control;
#[cfg(feature="ordinary-owner-verification")]
impl crate::application::Application {
    pub fn ordinary_owner_lifetime_diagnostic()->serde_json::Value{ordinary_owner_control::run()}
}
