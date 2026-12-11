//! Saved live-refusal projection. Never manufactures a DSP key/native receipt.
use super::*;

pub(super) struct LivePreflight {
    intent: c::IntentStamp,
    processing_intent: c::ProcessingIntent,
    profile: Arc<c::EqProfile>,
    token: c::OperationToken,
    scheduled: bool,
    compiler_wait: Option<u64>,
    suspended: Option<c::ProcessingPendingReason>,
    scheduled_job: Option<(crate::pcm::Identity, NonZeroU64, c::CompileJobId)>,
    source_sequence: u64,
}

impl Owner {
    pub(super) fn eq_preflight_original_returned(&mut self, token: c::OperationToken) {
        let pending = self
            .eq_runtime
            .compiler
            .preflight
            .as_mut()
            .filter(|p| p.token == token);
        let Some(pending) = pending else {
            return;
        };
        if pending.suspended.is_some() {
            pending.scheduled = false;
            pending.scheduled_job = None;
            self.eq_project_suspended_preflight();
        } else {
            // The original prospective packet ended without a winning commit.
            // With no control suspension/fresh-Ready dependency it is terminal,
            // never an unschedulable forever-Pending or implicit timer retry.
            self.eq_restore_unpublished_preflight();
            self.eq_defer_saved_with_owner(token, Some(c::LiveDeferralReason::Unqualified), false);
        }
    }
    pub(super) fn eq_preflight_owns_token(&self, token: c::OperationToken) -> bool {
        self.eq_runtime
            .compiler
            .preflight
            .as_ref()
            .is_some_and(|p| p.token == token)
            || self.eq_runtime.compiler.readmission_token == Some(token)
    }
    pub(super) fn eq_mark_preflight_job(
        &mut self,
        key: &c::DspKey,
        context_revision: NonZeroU64,
        job: c::CompileJobId,
    ) {
        if let Some(pending) = self
            .eq_runtime
            .compiler
            .preflight
            .as_mut()
            .filter(|p| p.token == key.token && p.intent.revision == key.dsp_revision)
        {
            pending.scheduled_job = Some((key.identity, context_revision, job));
            pending.source_sequence = context_revision.get();
        }
    }
    pub(super) fn eq_preflight_retains_obsolete(
        &self,
        key: &c::DspKey,
        context_revision: NonZeroU64,
        job: c::CompileJobId,
    ) -> bool {
        self.eq_runtime
            .compiler
            .preflight
            .as_ref()
            .is_some_and(|p| {
                p.token == key.token
                    && p.intent.revision == key.dsp_revision
                    && (p.suspended.is_some()
                        || p.scheduled_job != Some((key.identity, context_revision, job)))
            })
    }
    pub(super) fn eq_suspend_preflight(&mut self, reason: c::ProcessingPendingReason) {
        let Some(pending) = self.eq_runtime.compiler.preflight.as_mut() else {
            return;
        };
        let token = pending.token;
        if reason == c::ProcessingPendingReason::PausedUntilExplicitResume
            || pending.suspended != Some(c::ProcessingPendingReason::PausedUntilExplicitResume)
        {
            pending.suspended = Some(reason);
        }
        pending.scheduled = false;
        if let Some((identity, revision, job)) = pending.scheduled_job {
            for context in self.eq_runtime.compiler.contexts.iter().flatten() {
                if context.identity == identity && context.revision == revision {
                    let _ = context.latest_job.compare_exchange(
                        job.get(),
                        0,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                }
            }
        }
        self.shared.eq_live_fence.invalidate();
        self.eq_general_retire_preflight(token);
        if self
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .is_some_and(|r| r.key.token == token)
        {
            self.eq_retire_candidate(c::DspState::Superseded);
        }
        self.eq_project_suspended_preflight();
    }
    fn eq_project_suspended_preflight(&mut self) {
        if let Some(pending) = &self.eq_runtime.compiler.preflight {
            let reason = pending
                .suspended
                .unwrap_or(c::ProcessingPendingReason::SourceCoherence);
            self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                token: pending.token,
                document: pending.intent.document,
                phase: c::ProcessingOperationPhase::PendingUnsent {
                    reason,
                    watch: c::ProcessingProgressWatch {
                        kind: if reason == c::ProcessingPendingReason::PausedUntilExplicitResume {
                            c::ProcessingProgressKind::ExplicitResume
                        } else {
                            c::ProcessingProgressKind::SourceReady
                        },
                        sequence: pending.source_sequence,
                    },
                },
            });
        }
    }
    pub(super) fn eq_readmission_failed(&mut self, intent: c::IntentStamp) {
        if self
            .eq_runtime
            .compiler
            .processing_intent
            .is_some_and(|p| p.stamp() == intent)
            && let Some(token) = self.eq_runtime.compiler.readmission_token.take()
        {
            self.eq_token_dsp_state(token, c::DspState::Interrupted);
            self.eq_retire_compiler_token(token);
            self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                token,
                document: intent.document,
                phase: c::ProcessingOperationPhase::Interrupted,
            });
        }
    }
    pub(super) fn eq_cancel_explicit_pending(&mut self) {
        let pending = self
            .eq_runtime
            .compiler
            .preflight
            .as_ref()
            .map(|p| (p.token, p.intent.document));
        self.eq_restore_unpublished_preflight();
        let readmission = self.eq_runtime.compiler.readmission_token.take();
        if let Some(token) = readmission {
            self.eq_retire_compiler_token(token);
        }
        if let Some((token, document)) =
            pending.or_else(|| readmission.map(|t| (t, self.view.eq.saved.revision)))
        {
            self.eq_token_dsp_state(token, c::DspState::Interrupted);
            self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                token,
                document,
                phase: c::ProcessingOperationPhase::Interrupted,
            });
        }
    }
    pub(super) fn eq_pending_for_readmission(&mut self) {
        self.eq_suspend_preflight(c::ProcessingPendingReason::SourceCoherence);
        // Only a previously explicit Pending desire participates. Refused Saved
        // has no preflight and therefore cannot silently re-enter here.
        let Some(pending) = self.eq_runtime.compiler.preflight.take() else {
            return;
        };
        let token = pending.token;
        self.eq_runtime.compiler.readmission_token = Some(token);
        self.eq_general_retire_preflight(token);
        let runtime = &mut self.eq_runtime.compiler;
        runtime.intent = Some(pending.intent);
        runtime.processing_intent = Some(pending.processing_intent);
        runtime.intent_profile = Some(pending.profile);
        runtime.saved_requires_new_start = false;
        self.view.eq.deferred = None;
        if let Some(service) = &runtime.service {
            service.shared.provisional.store(0, Ordering::Release);
            service
                .shared
                .latest
                .store(pending.intent.revision.get(), Ordering::Release);
            service.shared.wake.notify_one();
        }
        self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
            token,
            document: pending.intent.document,
            phase: c::ProcessingOperationPhase::PendingUnsent {
                reason: c::ProcessingPendingReason::SourceCoherence,
                watch: c::ProcessingProgressWatch {
                    kind: c::ProcessingProgressKind::SourceReady,
                    sequence: pending.source_sequence,
                },
            },
        });
    }
    pub(super) fn eq_processing_intent_for(
        &self,
        stamp: c::IntentStamp,
    ) -> Option<c::ProcessingIntent> {
        let runtime = &self.eq_runtime.compiler;
        runtime
            .preflight
            .as_ref()
            .map(|p| p.processing_intent)
            .filter(|p| p.stamp() == stamp)
            .or_else(|| runtime.processing_intent.filter(|p| p.stamp() == stamp))
    }
    pub(super) fn eq_can_preflight_live(&self) -> bool {
        let runtime = &self.eq_runtime.compiler;
        let Some(context) = runtime.contexts[0].as_ref() else {
            return false;
        };
        if context.incarnation.is_some() {
            return !context.retired.load(Ordering::Acquire)
                && !self.eq_is_paused_context(context)
                && (runtime.general.has_current(context.identity)
                    || runtime.general.has_running_current(context.identity));
        }
        !context.retired.load(Ordering::Acquire)
            && runtime
                .paused
                .context
                .as_ref()
                .is_none_or(|paused| paused.retired.load(Ordering::Acquire))
            && !self.eq_is_paused_context(context)
            && self.view.eq.applied.as_ref().is_some_and(|applied| {
                applied.accepted_span.output_epoch.get() == context.identity.output_epoch
            })
            && runtime.render_records.iter().flatten().any(|record| {
                record
                    .binding
                    .as_ref()
                    .map_or(&record.key, |binding| &binding.key)
                    .identity
                    == context.identity
            })
    }
    pub(super) fn eq_begin_live_preflight(
        &mut self,
        token: c::OperationToken,
    ) -> Result<(), c::DspReason> {
        if let Some(token) = self.eq_runtime.compiler.readmission_token.take() {
            self.eq_retire_compiler_token(token);
        }
        self.eq_runtime.compiler.saved_requires_new_start = true;
        let profile = Arc::new(
            self.view
                .eq
                .saved
                .active_profile()
                .map_err(|_| c::DspReason::Stale)?
                .clone(),
        );
        let runtime = &mut self.eq_runtime.compiler;
        let next = runtime
            .next_intent
            .checked_add(1)
            .ok_or(c::DspReason::Busy)?;
        let processing_intent =
            c::ProcessingIntent::capture(&self.view.eq.saved, c::DspRevision::new(next).unwrap())
                .map_err(|_| c::DspReason::Stale)?;
        let intent = processing_intent.stamp();
        runtime.next_intent = next;
        runtime.preflight = Some(LivePreflight {
            intent,
            processing_intent,
            profile,
            token,
            scheduled: false,
            compiler_wait: None,
            suspended: runtime
                .paused
                .context
                .as_ref()
                .is_some_and(|c| !c.retired.load(Ordering::Acquire))
                .then_some(c::ProcessingPendingReason::PausedUntilExplicitResume),
            scheduled_job: None,
            source_sequence: runtime.contexts[0].as_ref().map_or(0, |c| c.revision.get()),
        });
        if let Some(service) = &runtime.service {
            service.shared.provisional.store(next, Ordering::Release);
        }
        self.eq_hold_compiler_token(token);
        self.view.eq.deferred = None;
        self.view.eq.audio_message =
            "Saved; checking live applicability off render. Admitted audio remains unchanged."
                .into();
        self.eq_live_preflight_tick();
        Ok(())
    }
    pub(super) fn eq_live_preflight_tick(&mut self) {
        if self.eq_runtime.compiler.closed {
            if let Some(token) = self.eq_restore_unpublished_preflight() {
                self.eq_token_dsp_state(token, c::DspState::Interrupted);
                self.eq_retire_compiler_token(token);
                self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                    token,
                    document: self.view.eq.saved.revision,
                    phase: c::ProcessingOperationPhase::Interrupted,
                });
            }
            return;
        }
        if self
            .eq_runtime
            .compiler
            .preflight
            .as_ref()
            .is_some_and(|p| p.suspended.is_some())
        {
            let paused = self
                .eq_runtime
                .compiler
                .preflight
                .as_ref()
                .is_some_and(|p| {
                    p.suspended == Some(c::ProcessingPendingReason::PausedUntilExplicitResume)
                });
            if paused || !self.eq_can_preflight_live() {
                self.eq_project_suspended_preflight();
                return;
            }
            if let Some(pending) = &mut self.eq_runtime.compiler.preflight {
                pending.suspended = None;
            }
        }
        let runtime = &mut self.eq_runtime.compiler;
        let Some(pending) = &mut runtime.preflight else {
            return;
        };
        if pending.scheduled {
            return;
        }
        let Some(service) = runtime.service.as_ref() else {
            return;
        };
        let observed = service.shared.progress.snapshot();
        if !service.idle() {
            pending.compiler_wait = Some(observed);
            if service.shared.progress.subscribe(observed) {
                self.shared.signal_work();
            }
            self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                token: pending.token,
                document: pending.intent.document,
                phase: c::ProcessingOperationPhase::PendingUnsent {
                    reason: c::ProcessingPendingReason::CompilerBusy,
                    watch: c::ProcessingProgressWatch {
                        kind: c::ProcessingProgressKind::CompilerReturn,
                        sequence: observed,
                    },
                },
            });
            return;
        }
        service.shared.progress.unsubscribe();
        pending.compiler_wait = None;
        let Some(context) = runtime.contexts[0]
            .clone()
            .filter(|context| !context.retired.load(Ordering::Acquire))
        else {
            self.eq_suspend_preflight(c::ProcessingPendingReason::PendingForSuccessor);
            return;
        };
        pending.scheduled = true;
        let (token, intent, profile) = (pending.token, pending.intent, pending.profile.clone());
        self.eq_prepare_segment_intent(token, EqSegmentRole::Current, context, intent, profile);
    }
    pub(super) fn eq_preflight_matches(&self, key: &c::DspKey) -> bool {
        self.eq_runtime
            .compiler
            .preflight
            .as_ref()
            .is_some_and(|pending| {
                pending.intent.revision == key.dsp_revision
                    && pending.token == key.token
                    && pending.intent.document == key.document_revision
                    && pending.intent.profile == key.profile_id
                    && pending.intent.profile_revision == key.profile_revision
            })
    }
    pub(super) fn eq_restore_unpublished_preflight(&mut self) -> Option<c::OperationToken> {
        let pending = self.eq_runtime.compiler.preflight.take()?;
        self.eq_general_retire_preflight(pending.token);
        if let Some(service) = &self.eq_runtime.compiler.service {
            service.shared.progress.unsubscribe();
        }
        if let Some(live) = &self.eq_runtime.compiler.live_pending
            && live.key.token == pending.token
        {
            // A commit winner cannot be undone; precommit invalidation only.
            self.shared.eq_live_fence.invalidate();
        }
        if let Some(service) = &self.eq_runtime.compiler.service {
            service.shared.provisional.store(0, Ordering::Release);
            service.shared.wake.notify_one();
        }
        if !pending.scheduled {
            self.eq_retire_compiler_token(pending.token);
        }
        Some(pending.token)
    }
    pub(super) fn eq_accept_live_preflight(
        &mut self,
        key: &c::DspKey,
        commit: &render::LiveCommit,
    ) {
        if !self.eq_preflight_matches(key)
            || self
                .eq_runtime
                .compiler
                .live_pending
                .as_ref()
                .is_none_or(|p| p.key != *key || !commit.matches(&p.ticket))
        {
            return;
        }
        self.eq_promote_live_preflight(key);
    }
    pub(super) fn eq_accept_general_preflight(
        &mut self,
        key: &c::DspKey,
        commit: &render::LiveCommit,
        ticket: &render::LiveTicket,
    ) {
        if self.eq_preflight_matches(key) && commit.matches(ticket) {
            self.eq_promote_live_preflight(key);
        }
    }
    fn eq_promote_live_preflight(&mut self, key: &c::DspKey) {
        let pending = self.eq_runtime.compiler.preflight.take().unwrap();
        let runtime = &mut self.eq_runtime.compiler;
        runtime.intent = Some(pending.intent);
        runtime.processing_intent = Some(pending.processing_intent);
        runtime.saved_requires_new_start = false;
        runtime.intent_profile = Some(pending.profile);
        runtime.latest = Some(key.clone());
        if let Some(service) = &runtime.service {
            service
                .shared
                .latest
                .store(key.dsp_revision.get(), Ordering::Release);
            service.shared.provisional.store(0, Ordering::Release);
        }
        self.eq_retire_source_candidate(c::DspState::Superseded);
        self.view.eq.deferred = None;
        self.eq_publish_intent();
    }
    pub(super) fn eq_defer_saved(
        &mut self,
        token: c::OperationToken,
        reason: Option<c::LiveDeferralReason>,
    ) {
        self.eq_defer_saved_with_owner(token, reason, true);
    }
    pub(super) fn eq_defer_saved_with_owner(
        &mut self,
        token: c::OperationToken,
        reason: Option<c::LiveDeferralReason>,
        retire_owner: bool,
    ) {
        let Ok(profile) = self.view.eq.saved.active_profile() else {
            self.eq_retire_compiler_token(token);
            return;
        };
        let reason = reason
            .or(self.view.eq.deferred.map(|status| status.reason))
            .or(self
                .eq_runtime
                .compiler
                .saved_requires_new_start
                .then_some(c::LiveDeferralReason::Unqualified))
            .expect("live refusal or existing deferral");
        self.eq_runtime.compiler.saved_requires_new_start = true;
        self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
            token,
            document: self.view.eq.saved.revision,
            phase: c::ProcessingOperationPhase::RefusedDeferred,
        });
        self.view.eq.deferred = Some(c::DeferredEqStatus {
            document: self.view.eq.saved.revision,
            profile: profile.id,
            profile_revision: profile.revision,
            target: profile.target_loudness,
            reason,
            last_admitted: self.eq_runtime.compiler.intent,
            start: c::DeferredStartState::AwaitingNewPlayback,
        });
        if retire_owner {
            self.eq_token_dsp_state(token, c::DspState::Saved);
        } else if let Ok(mut mailbox) = self.shared.eq.try_lock()
            && let Some(slot) = mailbox
                .slots
                .iter_mut()
                .flatten()
                .find(|s| s.status.token == token)
        {
            slot.status.dsp_state = Some(c::DspState::Saved);
        }
        if retire_owner {
            self.eq_retire_compiler_token(token);
        }
        self.view.eq.audio_message =
            "EQ saved. Live update unavailable. Applying the saved settings requires a new playback start and startup qualification."
                .into();
    }
    pub(super) fn eq_deferred_start_captured(&mut self, intent: c::IntentStamp) {
        if let Some(status) = &mut self.view.eq.deferred
            && status.document == intent.document
            && status.profile == intent.profile
            && status.profile_revision == intent.profile_revision
            && status.target == intent.target
        {
            status.start = c::DeferredStartState::StartupPending(intent);
        }
    }
    pub(super) fn eq_deferred_start_failed(
        &mut self,
        intent: c::IntentStamp,
        reason: c::DspReason,
    ) {
        if let Some(status) = &mut self.view.eq.deferred
            && status.start == c::DeferredStartState::StartupPending(intent)
        {
            status.start = c::DeferredStartState::StartupFailed { intent, reason };
            self.eq_runtime.compiler.saved_requires_new_start = true;
        } else if self.view.eq.deferred.is_none()
            && self.view.eq.saved.revision == intent.document
            && self.view.eq.saved.active_profile().is_ok_and(|profile| {
                profile.id == intent.profile
                    && profile.revision == intent.profile_revision
                    && profile.target_loudness == intent.target
            })
        {
            // An idle Saved profile has no earlier live-refusal projection.
            // Its actual startup refusal must still be explicit. Older faults
            // cannot overwrite a newer Saved/deferred revision or first cause.
            let last_admitted = self
                .view
                .eq
                .processing_applied
                .map(|o| o.intent().stamp())
                .or_else(|| {
                    self.view.eq.applied.as_ref().map(|applied| c::IntentStamp {
                        revision: applied.key.dsp_revision,
                        document: applied.key.document_revision,
                        profile: applied.key.profile_id,
                        profile_revision: applied.key.profile_revision,
                        target: applied.profile.target_loudness,
                    })
                });
            self.view.eq.deferred = Some(c::DeferredEqStatus {
                document: intent.document,
                profile: intent.profile,
                profile_revision: intent.profile_revision,
                target: intent.target,
                reason: if reason == c::DspReason::ResourceLimit {
                    c::LiveDeferralReason::ResourceLimit
                } else {
                    c::LiveDeferralReason::Unqualified
                },
                last_admitted,
                start: c::DeferredStartState::StartupFailed { intent, reason },
            });
            self.eq_runtime.compiler.saved_requires_new_start = true;
            self.view.eq.audio_message =
                "Playback start refused. Saved for the next explicit playback start; startup qualification required."
                    .into();
        }
    }
    pub(super) fn eq_deferred_applied(&mut self, key: &c::DspKey) {
        if !self.eq_startup_receipt_matches(key) {
            return;
        }
        let Some(status) = self.view.eq.deferred else {
            return;
        };
        let intent = match status.start {
            c::DeferredStartState::StartupPending(intent)
            | c::DeferredStartState::StartupFailed { intent, .. } => intent,
            c::DeferredStartState::AwaitingNewPlayback
            | c::DeferredStartState::StartupInterrupted(_) => return,
        };
        if intent.document == key.document_revision
            && intent.profile == key.profile_id
            && intent.profile_revision == key.profile_revision
            && intent.revision == key.dsp_revision
        {
            self.view.eq.deferred = None;
        }
    }
}

#[cfg(test)]
mod pending_controls {
    use super::*;
    use crate::test_support::Sandbox;

    // These are actual Application operation-ledger controls over an admitted
    // Saved fixture. They create no native/worker/DSP or successful-write permit.
    fn owner(sandbox: &Sandbox, bypassed: bool) -> Owner {
        let mut owner = crate::application::tests::owner(sandbox);
        let document = c::EqDocument {
            processing_bypassed: bypassed,
            ..Default::default()
        };
        owner.initialize_eq_coordinator(document).unwrap();
        owner
    }
    fn held(owner: &Owner, token: c::OperationToken) -> bool {
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .flatten()
            .any(|s| {
                s.status.token == token
                    && s.status.owners_pending
                    && s.pipeline_owner != PipelineOwner::None
            })
    }
    #[test]
    fn paused_desire_keeps_one_original_reservation_until_stop() {
        let sandbox = Sandbox::new("processing-pending-pause-ledger");
        let mut owner = owner(&sandbox, true);
        let token = owner.eq_reserve_preparation().unwrap();
        owner.eq_begin_live_preflight(token).unwrap();
        let intent = owner
            .eq_runtime
            .compiler
            .preflight
            .as_ref()
            .unwrap()
            .processing_intent;
        owner.eq_suspend_preflight(c::ProcessingPendingReason::PausedUntilExplicitResume);
        owner.eq_retire_compiler_token(token); // original canceled compiler completion
        owner.eq_reap_compiler_tokens(false);
        assert!(held(&owner, token));
        assert_eq!(owner.eq_runtime.compiler.intent, None);
        assert!(matches!(
            owner.view.eq.processing_operation.unwrap().phase,
            c::ProcessingOperationPhase::PendingUnsent {
                reason: c::ProcessingPendingReason::PausedUntilExplicitResume,
                ..
            }
        ));
        assert_eq!(
            owner
                .eq_runtime
                .compiler
                .preflight
                .as_ref()
                .unwrap()
                .processing_intent,
            intent
        );
        owner.eq_discard_paused(); // actual existing root Stop route
        owner.eq_reap_compiler_tokens(false);
        assert!(!held(&owner, token));
        assert!(owner.eq_runtime.compiler.preflight.is_none());
        assert!(owner.view.eq.processing_applied.is_none());
    }
    #[test]
    fn explicit_readmission_preserves_full_intent_and_token_through_ready_cleanup() {
        let sandbox = Sandbox::new("processing-pending-readmission");
        let mut owner = owner(&sandbox, true);
        let token = owner.eq_reserve_preparation().unwrap();
        owner.eq_begin_live_preflight(token).unwrap();
        owner.eq_suspend_preflight(c::ProcessingPendingReason::PausedUntilExplicitResume);
        let intent = owner
            .eq_runtime
            .compiler
            .preflight
            .as_ref()
            .unwrap()
            .processing_intent;
        owner.eq_pending_for_readmission();
        assert_eq!(owner.eq_runtime.compiler.processing_intent, Some(intent));
        assert_eq!(owner.eq_runtime.compiler.intent, Some(intent.stamp()));
        assert_eq!(owner.eq_runtime.compiler.readmission_token, Some(token));
        assert!(owner.eq_runtime.compiler.preflight.is_none());
        owner.eq_discard_paused_context(); // fresh Ready cleanup is not Stop
        owner.eq_reap_compiler_tokens(false);
        assert!(held(&owner, token));
        assert_eq!(owner.eq_runtime.compiler.readmission_token, Some(token));
        assert!(owner.view.eq.processing_applied.is_none());
        owner.eq_cancel_explicit_pending();
        owner.eq_reap_compiler_tokens(false);
        assert!(!held(&owner, token));
    }
    #[test]
    fn refused_saved_cannot_reenter_through_continuity_capture() {
        let sandbox = Sandbox::new("processing-refused-readmission");
        let mut owner = owner(&sandbox, false);
        let admitted = owner.eq_advance_intent().unwrap();
        let token = owner.eq_reserve_preparation().unwrap();
        owner.eq_defer_saved(token, Some(c::LiveDeferralReason::Unqualified));
        let refused = owner.view.eq.deferred;
        owner.eq_pending_for_readmission();
        assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
        assert_eq!(owner.view.eq.deferred, refused);
        assert!(owner.eq_runtime.compiler.preflight.is_none());
        assert!(owner.eq_runtime.compiler.readmission_token.is_none());
        assert!(owner.view.eq.processing_applied.is_none());
    }
    #[test]
    fn superseded_suspended_desire_does_not_expand_the_aggregate_ledger() {
        let sandbox = Sandbox::new("processing-suspended-latest-ledger");
        let mut owner = owner(&sandbox, false);
        let old = owner.eq_reserve_preparation().unwrap();
        owner.eq_begin_live_preflight(old).unwrap();
        owner.eq_suspend_preflight(c::ProcessingPendingReason::PausedUntilExplicitResume);
        owner.eq_restore_unpublished_preflight();
        let latest = owner.eq_reserve_preparation().unwrap();
        owner.eq_begin_live_preflight(latest).unwrap();
        owner.eq_suspend_preflight(c::ProcessingPendingReason::PausedUntilExplicitResume);
        owner.eq_reap_compiler_tokens(false);
        assert!(!held(&owner, old));
        assert!(held(&owner, latest));
        assert_eq!(
            owner
                .shared
                .eq
                .lock()
                .unwrap()
                .slots
                .iter()
                .flatten()
                .count(),
            1
        );
        assert_eq!(
            owner.eq_runtime.compiler.preflight.as_ref().unwrap().token,
            latest
        );
        owner.eq_discard_paused();
    }
}
