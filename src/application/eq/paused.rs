//! Paused preparation retains the last actual tuple and shares its raw capture.
//! It never retains a render lane, submits audio, or substitutes for Resume Ready.
use super::*;

#[derive(Default)]
pub(super) struct Runtime {
    pub(super) context: Option<Arc<EqCompileContext>>,
    pending: Option<c::OperationToken>,
}
impl Runtime {
    pub(super) fn owns(&self, token: c::OperationToken) -> bool {
        self.pending == Some(token)
    }
    pub(super) fn has_pending_for(&self, context: &EqCompileContext) -> bool {
        self.pending.is_some()
            && self.context.as_ref().is_some_and(|paused| {
                std::ptr::eq(&**paused, context) && !paused.retired.load(Ordering::Acquire)
            })
    }
}
impl EqCompileContext {
    fn paused_copy(&self) -> Arc<Self> {
        Arc::new(Self {
            capture: self.capture.clone(),
            header: self.header.clone(),
            expected_policy: self.expected_policy,
            identity: self.identity,
            rate: self.rate,
            layout: self.layout,
            precision: self.precision,
            matrix: self.matrix,
            basis: self.basis,
            horizon: self.horizon,
            revision: self.revision,
            retired: AtomicBool::new(false),
            latest_job: AtomicU64::new(0),
            negotiated: self.negotiated,
            // Paused compilation is not proof of a current worker. Resume must
            // authenticate its own newly constructed Pipeline/Ready.
            conversion: None,
            incarnation: None,
            resource_admission: None,
        })
    }
}
impl Owner {
    pub(super) fn eq_bind_paused_final(
        &mut self,
        epoch: NonZeroU64,
        snapshot: Option<&crate::playback::device::DeviceSnapshot>,
    ) -> bool {
        let runtime = &mut self.eq_runtime.compiler;
        let Some(paused) = runtime.paused.context.as_ref() else {
            return true;
        };
        if paused.retired.load(Ordering::Acquire) {
            return true;
        }
        let Some(snapshot) = snapshot.filter(|snapshot| {
            snapshot.output_stop_acknowledged
                && snapshot.worker_completed
                && snapshot.clock_available
        }) else {
            self.eq_discard_paused_context();
            return false;
        };
        let matches = |context: &EqCompileContext| {
            context.identity.output_epoch == epoch.get()
                && context.identity.source_generation == snapshot.source_session
                && context.identity.device_generation == snapshot.device_generation
        };
        if matches(paused) {
            return true;
        }
        let mut candidates = runtime
            .contexts
            .iter()
            .flatten()
            .filter(|context| matches(context));
        let replacement = candidates.next().cloned();
        if candidates.next().is_none() && replacement.is_some() {
            // OutputRetired outranks Promoted. Bind final consumed facts before
            // cleanup/ACK can erase B's context and its still-queued promotion.
            // Remove the old independent wrapper before allocating its
            // replacement: current+successor+paused remains three fixed owners.
            if paused.latest_job.load(Ordering::Acquire) != 0
                && runtime
                    .service
                    .as_ref()
                    .is_some_and(|service| !service.idle())
            {
                self.eq_discard_paused_context();
                return false;
            }
            runtime.paused.context = None;
            runtime.paused.context = replacement.map(|context| context.paused_copy());
            return true;
        }
        self.eq_discard_paused_context();
        false
    }
    pub(crate) fn eq_hold_paused_context(&mut self) {
        self.eq_suspend_preflight(c::ProcessingPendingReason::PausedUntilExplicitResume);
        let runtime = &mut self.eq_runtime.compiler;
        if runtime.closed {
            return;
        }
        let Some(current) = runtime.contexts[0]
            .as_ref()
            .filter(|v| !v.retired.load(Ordering::Acquire))
        else {
            return;
        };
        if runtime.paused.context.as_ref().is_some_and(|paused| {
            paused.retired.load(Ordering::Acquire)
                || paused.identity == current.identity
                || paused.latest_job.load(Ordering::Acquire) != 0
        }) {
            return;
        }
        // The final consumed cursor may promote B during Pause teardown. Before
        // any paused job is admitted, replace A with the actual promoted facts.
        runtime.paused.context = Some(current.paused_copy());
    }
    pub(super) fn eq_current_or_paused_context(&self) -> Option<&Arc<EqCompileContext>> {
        self.eq_runtime
            .compiler
            .paused
            .context
            .as_ref()
            .filter(|v| !v.retired.load(Ordering::Acquire))
            .or(self.eq_runtime.compiler.contexts[0].as_ref())
    }
    pub(super) fn eq_is_paused_context(&self, context: &Arc<EqCompileContext>) -> bool {
        self.eq_runtime
            .compiler
            .paused
            .context
            .as_ref()
            .is_some_and(|paused| {
                Arc::ptr_eq(paused, context) && !paused.retired.load(Ordering::Acquire)
            })
    }
    pub(super) fn eq_queue_paused_save(&mut self, token: c::OperationToken) -> bool {
        if self
            .eq_runtime
            .compiler
            .paused
            .context
            .as_ref()
            .is_none_or(|v| v.retired.load(Ordering::Acquire))
        {
            return false;
        }
        if let Some(old) = self.eq_runtime.compiler.paused.pending.replace(token) {
            self.eq_token_dsp_state(old, c::DspState::Superseded);
            self.eq_retire_compiler_token(old);
        }
        self.eq_hold_compiler_token(token);
        self.eq_token_dsp_state(token, c::DspState::Pending);
        self.view.eq.audio_message =
            "Saved; paused preparation waits for original output/compiler retirement.".into();
        true
    }
    pub(super) fn eq_paused_tick(&mut self) {
        let runtime = &mut self.eq_runtime.compiler;
        let Some(context) = runtime.paused.context.as_ref() else {
            return;
        };
        if context.retired.load(Ordering::Acquire) {
            if runtime.service.as_ref().is_none_or(Service::idle) {
                runtime.paused.context = None;
            }
            return;
        }
        if runtime.paused.pending.is_none() {
            return;
        }
        // Wait for original joined output and actual cancellation completion.
        // An old-source ACK retry must never cancel a new paused job by identity.
        if runtime.closed
            || runtime.lane.is_some()
            || runtime.contexts.iter().any(Option::is_some)
            || runtime
                .service
                .as_ref()
                .is_some_and(|service| !service.idle())
        {
            return;
        }
        let context = context.clone();
        if let Some(token) = runtime.paused.pending.take() {
            self.eq_prepare_segment_with(token, EqSegmentRole::Current, context);
        }
    }
    pub(crate) fn eq_discard_paused(&mut self) {
        // Existing root Stop calls this path. New Ready uses the context-only
        // helper below; no presentation state is guessed to identify Stop.
        self.eq_cancel_explicit_pending();
        self.eq_discard_paused_context();
    }
    pub(super) fn eq_discard_paused_context(&mut self) {
        if let Some(context) = self.eq_runtime.compiler.paused.context.as_ref() {
            context.retired.store(true, Ordering::Release);
        }
        if let Some(token) = self.eq_runtime.compiler.paused.pending.take() {
            self.eq_token_dsp_state(token, c::DspState::Interrupted);
            self.eq_retire_compiler_token(token);
        }
        if self.eq_runtime.compiler.lane.is_none()
            && self
                .eq_runtime
                .compiler
                .ready
                .as_ref()
                .is_some_and(|candidate| {
                    self.eq_runtime
                        .compiler
                        .paused
                        .context
                        .as_ref()
                        .is_some_and(|context| context.identity == candidate.key.identity)
                })
        {
            self.eq_retire_candidate(c::DspState::Interrupted);
        }
        self.eq_paused_tick();
    }
}
