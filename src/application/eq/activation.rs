//! Existing-owner publication through separate adopted live/startup registries.
use super::*;

#[derive(Clone, Copy)]
pub(crate) enum ExplicitSetup {
    Processing {
        output: c::OutputSetupIntent,
        intent: c::IntentStamp,
        processing: c::ProcessingIntent,
        requires_initial_float: bool,
        attempt: u64,
    },
    Passthrough(c::PassthroughIntent),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StartupPhase {
    Preparing,
    Submitted(c::OperationToken),
    Refused,
}
pub(super) struct StartupAttempt {
    pub(super) phase: StartupPhase,
    sequence: u64,
    intent: c::IntentStamp,
    processing: c::ProcessingIntent,
    source: Option<crate::pcm::Identity>,
    generation: Option<u64>,
    explicit_start: bool,
}
impl ExplicitSetup {
    /// Captured with this exact intent/profile, never reread from newer Saved.
    /// A representation choice only; actual source/plan/worker admission is T's.
    pub(crate) fn requires_initial_float(self) -> bool {
        match self {
            Self::Processing {
                requires_initial_float,
                ..
            } => requires_initial_float,
            Self::Passthrough(_) => false,
        }
    }
    /// Immutable complete capture for the original facade/session owner. Root
    /// wiring must forward this value rather than rereading newer Saved state.
    #[cfg(test)]
    pub(crate) fn processing_intent(self) -> Option<c::ProcessingIntent> {
        match self {
            Self::Processing { processing, .. } => Some(processing),
            Self::Passthrough(_) => None,
        }
    }
    /// Atomic queue admission carries this source-independent setup through the
    /// existing facade; passthrough is captured separately by capture().
    pub(crate) fn processing_capture(
        self,
        settings: crate::settings::audio::AudioSettings,
    ) -> crate::playback::device::ProcessingCapture {
        let (output, dsp) = match self {
            Self::Processing {
                output, processing, ..
            } => (Some(output), Some(processing)),
            Self::Passthrough(_) => (None, None),
        };
        crate::playback::device::ProcessingCapture {
            settings,
            output,
            dsp,
            requires_initial_float: self.requires_initial_float(),
        }
    }

    pub(crate) fn capture(
        &self,
        playback: &DevicePlayback,
    ) -> Result<(), crate::playback::device::DeviceControlError> {
        match *self {
            Self::Processing {
                output, processing, ..
            } => {
                playback.capture_output_intent(output)?;
                playback.capture_initial_dsp_intent(processing, self.requires_initial_float())
            }
            Self::Passthrough(intent) => playback.capture_passthrough_intent(intent),
        }
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(super) struct InitialRefusal {
    epoch: NonZeroU64,
    intent: c::IntentStamp,
    reason: c::DspReason,
}

impl Owner {
    /// A durable edit may replace an unsent initial candidate on this same
    /// output. Submitted token/receipt identity is never rebound here.
    pub(super) fn eq_rebind_preparing_startup(
        &mut self,
        previous: Option<c::IntentStamp>,
        intent: c::IntentStamp,
    ) {
        let runtime = &mut self.eq_runtime.compiler;
        let Some(processing) = runtime.processing_intent.filter(|p| p.stamp() == intent) else {
            return;
        };
        let Some(attempt) = runtime.startup_attempt.as_mut() else {
            return;
        };
        if runtime.closed
            || attempt.phase != StartupPhase::Preparing
            || Some(attempt.intent) != previous
            || runtime.render_records.iter().any(Option::is_some)
            || runtime.general.owners() != 0
            || runtime.preflight.is_some()
            || runtime.live_pending.is_some()
            || runtime.contexts[1].is_some()
            || runtime.contexts[0].as_ref().is_some_and(|context| {
                attempt.generation != Some(context.identity.output_epoch)
                    || context.retired.load(Ordering::Acquire)
            })
        {
            return;
        }
        let old = attempt.intent;
        attempt.intent = intent;
        attempt.processing = processing; // Preserve original source/attempt/epoch authorization.
        if let Some(status) = &mut self.view.eq.deferred
            && status.start == c::DeferredStartState::StartupPending(old)
        {
            status.document = intent.document;
            status.profile = intent.profile;
            status.profile_revision = intent.profile_revision;
            status.target = intent.target;
            status.start = c::DeferredStartState::StartupPending(intent);
        }
    }
    pub(crate) fn eq_explicit_startup_setup(
        &mut self,
    ) -> Result<Option<ExplicitSetup>, crate::playback::device::DeviceControlError> {
        self.eq_explicit_startup_setup_with(self.eq_startup_admission())
    }
    pub(crate) fn eq_continuity_startup_setup(
        &mut self,
    ) -> Result<Option<ExplicitSetup>, crate::playback::device::DeviceControlError> {
        // A first queue selection can restore Stopped before any source has
        // admitted processing. Capture Saved once for that initial intent.
        if self.eq_runtime.compiler.intent.is_none() {
            return self.eq_explicit_startup_setup();
        }
        self.eq_startup_setup_with(self.eq_startup_admission(), false)
    }
    pub(super) fn eq_explicit_startup_setup_with(
        &mut self,
        admission: Option<QualifiedStartupAdmission>,
    ) -> Result<Option<ExplicitSetup>, crate::playback::device::DeviceControlError> {
        self.eq_startup_setup_with(admission, true)
    }
    pub(super) fn eq_startup_setup_with(
        &mut self,
        admission: Option<QualifiedStartupAdmission>,
        new_playback: bool,
    ) -> Result<Option<ExplicitSetup>, crate::playback::device::DeviceControlError> {
        if new_playback {
            self.eq_restore_unpublished_preflight();
        } else {
            self.eq_pending_for_readmission();
        }
        // Decide from the complete captured audio intent, never the EQ checkbox
        // alone. Continuity may retain an older admitted profile after a Saved
        // deferral, so classify that exact immutable intent instead of Saved.
        let profile = if !new_playback
            && (self.eq_runtime.compiler.saved_requires_new_start
                || self.view.eq.deferred.is_some())
        {
            self.eq_runtime.compiler.intent_profile.as_deref()
        } else {
            self.view.eq.saved.active_profile().ok()
        };
        let bypassed = if !new_playback
            && (self.eq_runtime.compiler.saved_requires_new_start
                || self.view.eq.deferred.is_some())
        {
            self.eq_runtime
                .compiler
                .processing_intent
                .is_some_and(c::ProcessingIntent::bypassed)
        } else {
            self.view.eq.saved.processing_bypassed
        };
        if !bypassed
            && profile.is_some_and(c::EqProfile::is_source_independent_passthrough)
            && admission.is_none()
        {
            if new_playback {
                // Explicit starts capture Saved even after a prior live refusal.
                // Retire old candidates with the usual full-intent publication.
                self.eq_advance_intent()
                    .map_err(|_| crate::playback::device::DeviceControlError::StaleDspIntent)?;
                self.eq_runtime.compiler.saved_requires_new_start = false;
                self.view.eq.deferred = None;
            }
            // Ordinary transport already captures master gain. Do not install
            // an EQ barrier/descriptor or manufacture a DSP Applied receipt.
            self.eq_runtime.compiler.startup_attempt = None;
            self.view.eq.audio_message =
                "Neutral processing; ordinary playback uses the captured output settings.".into();
            let intent = self
                .eq_runtime
                .compiler
                .intent
                .ok_or(crate::playback::device::DeviceControlError::StaleDspIntent)?;
            let profile = self
                .eq_runtime
                .compiler
                .intent_profile
                .as_deref()
                .ok_or(crate::playback::device::DeviceControlError::StaleDspIntent)?;
            let neutral = c::PassthroughIntent::new(intent, profile)
                .map_err(|_| crate::playback::device::DeviceControlError::StaleDspIntent)?;
            return Ok(Some(ExplicitSetup::Passthrough(neutral)));
        }
        // General neutral startup also keeps the full initial barrier. Ready
        // constructs R's genuine neutral dry owner, without a scalar/filter
        // carrier, so a later first-enable has an actual accepted predecessor.
        let Some(_) = admission else {
            return Ok(None);
        };
        if !new_playback
            && (self.eq_runtime.compiler.saved_requires_new_start
                || self.view.eq.deferred.is_some())
        {
            let intent = self
                .eq_runtime
                .compiler
                .intent
                .ok_or(crate::playback::device::DeviceControlError::StaleDspIntent)?;
            return self.eq_prepare_startup_attempt(intent, new_playback).map(Some);
        }
        let profile = self
            .view
            .eq
            .saved
            .active_profile()
            .map_err(|_| crate::playback::device::DeviceControlError::StaleDspIntent)?;
        let intent = match self.eq_runtime.compiler.intent {
            Some(intent)
                if self.eq_runtime.compiler.processing_intent.is_some_and(|p| {
                    p.stamp() == intent && p.bypassed() == self.view.eq.saved.processing_bypassed
                }) && intent.document == self.view.eq.saved.revision
                    && intent.profile == profile.id
                    && intent.profile_revision == profile.revision
                    && intent.target == profile.target_loudness =>
            {
                intent
            }
            _ => self
                .eq_advance_intent()
                .map_err(|_| crate::playback::device::DeviceControlError::StaleDspIntent)?,
        };
        self.eq_prepare_startup_attempt(intent, new_playback).map(Some)
    }
    fn eq_prepare_startup_attempt(
        &mut self,
        intent: c::IntentStamp,
        new_playback: bool,
    ) -> Result<ExplicitSetup, crate::playback::device::DeviceControlError> {
        // Resume can retry the same already-admitted intent after its first
        // output was interrupted. A different deferred Saved intent stays out.
        let tracks_deferred = new_playback || self.view.eq.deferred.is_some_and(|status| {
            status.start == c::DeferredStartState::StartupInterrupted(intent)
        });
        if tracks_deferred {
            self.eq_deferred_start_captured(intent);
        }
        let setup = self.eq_setup_attempt(intent, new_playback);
        match &setup {
            Ok(_) if new_playback => self.eq_runtime.compiler.saved_requires_new_start = false,
            Err(error) if tracks_deferred => {
                use crate::playback::device::DeviceControlError;
                let reason = match error {
                    DeviceControlError::InvalidGain => c::DspReason::NumericalFault,
                    DeviceControlError::Exhausted => c::DspReason::ResourceLimit,
                    _ => c::DspReason::Stale,
                };
                self.eq_deferred_start_failed(intent, reason);
            }
            _ => {}
        }
        setup
    }
    fn eq_setup_attempt(
        &mut self,
        intent: c::IntentStamp,
        explicit_start: bool,
    ) -> Result<ExplicitSetup, crate::playback::device::DeviceControlError> {
        let Some(next) = self.eq_runtime.compiler.next_startup.checked_add(1) else {
            return Err(crate::playback::device::DeviceControlError::Exhausted);
        };
        let processing = self
            .eq_processing_intent_for(intent)
            .ok_or(crate::playback::device::DeviceControlError::StaleDspIntent)?;
        let profile = self
            .eq_runtime
            .compiler
            .intent_profile
            .as_deref()
            .ok_or(crate::playback::device::DeviceControlError::StaleDspIntent)?;
        if !processing.matches_profile(profile) {
            return Err(crate::playback::device::DeviceControlError::StaleDspIntent);
        }
        let requires_initial_float = !processing.is_source_independent_passthrough(profile);
        let output = self
            .eq_prepare_output_setup()
            .map_err(|_| crate::playback::device::DeviceControlError::InvalidGain)?;
        let runtime = &mut self.eq_runtime.compiler;
        runtime.next_startup = next;
        runtime.startup_attempt = Some(StartupAttempt {
            phase: StartupPhase::Preparing,
            sequence: next,
            intent,
            processing,
            source: None,
            generation: None,
            explicit_start,
        });
        Ok(ExplicitSetup::Processing {
            output,
            intent,
            processing,
            requires_initial_float,
            attempt: next,
        })
    }
    /// A never-submitted explicit start has no admitted audio to resume. Require
    /// the exact typed rejection and completed safe retirement, never Error alone.
    pub(crate) fn eq_retry_is_explicit_start(
        &self,
        snapshot: &crate::playback::device::DeviceSnapshot,
    ) -> bool {
        self.eq_runtime.compiler.startup_attempt.as_ref().is_some_and(|attempt| {
            attempt.explicit_start
                && attempt.generation == Some(snapshot.generation)
                && snapshot.state == crate::playback::device::DeviceState::Error
                && matches!(snapshot.failure, Some(crate::playback::device::DeviceFailure::InitialDspRejected(_)))
                && snapshot.worker_completed
                && snapshot.output_stop_acknowledged
                && snapshot.teardown_failure.is_none()
                && snapshot.submitted_content_frames == 0
                && snapshot.silent_frames == 0
                // This lane retires only from the original checked output proof.
                && self.eq_runtime.compiler.lane_epoch.is_none()
        })
    }
    pub(crate) fn eq_startup_admitted(&mut self, setup: Option<ExplicitSetup>, generation: u64) {
        if let (
            Some(ExplicitSetup::Processing {
                attempt: sequence,
                intent,
                ..
            }),
            Some(attempt),
        ) = (setup, self.eq_runtime.compiler.startup_attempt.as_mut())
            && attempt.sequence == sequence
            && attempt.intent == intent
        {
            attempt.generation = Some(generation);
        }
    }
    pub(crate) fn eq_startup_control_failed(&mut self, setup: Option<ExplicitSetup>) {
        if let (
            Some(ExplicitSetup::Processing {
                attempt: sequence,
                intent,
                ..
            }),
            Some(attempt),
        ) = (setup, self.eq_runtime.compiler.startup_attempt.as_ref())
            && attempt.sequence == sequence
            && attempt.intent == intent
            && attempt.generation.is_none()
        {
            // Exact underlying control error remains in Application's error;
            // this status reports unavailable output, never a safe-retirement proof.
            self.eq_deferred_start_failed(intent, c::DspReason::OutputRetired);
            self.eq_readmission_failed(intent);
            self.eq_runtime.compiler.startup_attempt = None;
        }
    }
    pub(crate) fn eq_observe_startup(
        &mut self,
        snapshot: &crate::playback::device::DeviceSnapshot,
    ) {
        if let Some(attempt) = self.eq_runtime.compiler.startup_attempt.as_ref()
            && attempt.generation == Some(snapshot.generation)
            && (snapshot.failure.is_some() || snapshot.teardown_failure.is_some())
        {
            let intent = attempt.intent;
            // Preserve DeviceSnapshot's primary/cleanup failure provenance.
            self.eq_deferred_start_failed(intent, c::DspReason::OutputRetired);
            self.eq_readmission_failed(intent);
            // Keep this exact failed generation until replies are drained: a
            // prior successful native write may still have an Applied receipt.
            // A new checked attempt supersedes it without accepting stale faults.
        }
    }
    pub(super) fn eq_startup_output_retired(&mut self, epoch: u64) {
        if let Some(attempt) = self.eq_runtime.compiler.startup_attempt.as_ref()
            && attempt.generation == Some(epoch)
            && let Some(status) = self.view.eq.deferred.as_mut()
            && status.start == c::DeferredStartState::StartupPending(attempt.intent)
        {
            // The original owner has joined and its write replies were drained.
            // A stopped or empty startup can retire without a failure or write.
            status.start = c::DeferredStartState::StartupInterrupted(attempt.intent);
            self.eq_runtime.compiler.startup_attempt = None;
        }
    }
    pub(super) fn eq_bind_startup_source(
        &mut self,
        epoch: NonZeroU64,
        identity: crate::pcm::Identity,
    ) -> Result<(), c::DspReason> {
        let Some(attempt) = self
            .eq_runtime
            .compiler
            .startup_attempt
            .as_mut()
            .filter(|a| a.generation == Some(epoch.get()))
        else {
            return Ok(());
        };
        if identity.output_epoch != epoch.get() || attempt.source.is_some_and(|old| old != identity)
        {
            return Err(c::DspReason::Stale);
        }
        attempt.source = Some(identity);
        Ok(())
    }
    pub(super) fn eq_startup_content_written(
        &mut self,
        observation: c::ProcessingWriteObservation,
    ) {
        let content = observation.content();
        let authority = self.eq_runtime.compiler.processing_intent == Some(observation.intent())
            || self
                .eq_runtime
                .compiler
                .startup_attempt
                .as_ref()
                .is_some_and(|a| a.processing == observation.intent());
        if authority
            && self
                .eq_runtime
                .compiler
                .startup_attempt
                .as_ref()
                .is_some_and(|a| {
                    a.generation == Some(content.transaction().output_epoch().get())
                        && a.source == Some(content.identity())
                        && content.physical().frames > 0
                        && content.transaction().matches(content.identity())
                })
        {
            // First successful source content crosses startup even when a newer
            // admitted edit is already transitioning. It proves no settled EQ.
            self.eq_runtime.compiler.startup_attempt = None;
        }
    }
    pub(super) fn eq_startup_processing_matches(&self, key: &c::ProcessingDescriptorKey) -> bool {
        self.eq_startup_receipt_matches(key.dsp())
            && self
                .eq_runtime
                .compiler
                .startup_attempt
                .as_ref()
                .is_some_and(|a| a.processing == key.intent())
    }
    pub(super) fn eq_startup_receipt_matches(&self, key: &c::DspKey) -> bool {
        self.eq_runtime
            .compiler
            .startup_attempt
            .as_ref()
            .is_some_and(|attempt| {
                attempt.generation == Some(key.identity.output_epoch)
                    && attempt.source.is_none_or(|source| source == key.identity)
                    && attempt.processing.stamp() == attempt.intent
                    && match attempt.phase {
                        StartupPhase::Preparing => true,
                        StartupPhase::Submitted(token) => token == key.token,
                        // A successful write can precede a later Start failure.
                        // Its exact original render receipt still owns the truth.
                        StartupPhase::Refused => false,
                    }
                    && attempt.intent.revision == key.dsp_revision
                    && attempt.intent.document == key.document_revision
                    && attempt.intent.profile == key.profile_id
                    && attempt.intent.profile_revision == key.profile_revision
            })
    }
    pub(super) fn eq_startup_applied(&mut self, key: &c::DspKey) {
        if self.eq_startup_receipt_matches(key) {
            self.eq_runtime.compiler.startup_attempt = None;
        }
    }
    pub(super) fn eq_refuse_initial_dsp(&mut self, epoch: NonZeroU64, reason: c::DspReason) {
        if let Some(intent) = self.eq_runtime.compiler.intent {
            if self
                .eq_runtime
                .compiler
                .startup_attempt
                .as_ref()
                .is_some_and(|attempt| {
                    attempt.intent == intent && attempt.generation == Some(epoch.get())
                })
            {
                self.eq_deferred_start_failed(intent, reason);
                if let Some(attempt) = self.eq_runtime.compiler.startup_attempt.as_mut() {
                    // Do not relabel a published descriptor. Its original write
                    // and retirement receipts remain independently authoritative.
                    if attempt.phase == StartupPhase::Preparing {
                        attempt.phase = StartupPhase::Refused;
                    }
                }
            }
            // The first unsent reason for this exact barrier is immutable.
            self.eq_runtime
                .compiler
                .initial_refusal
                .get_or_insert(InitialRefusal {
                    epoch,
                    intent,
                    reason,
                });
        }
        self.eq_retry_initial_refusal();
    }
    pub(super) fn eq_retry_initial_refusal(&mut self) {
        let runtime = &mut self.eq_runtime.compiler;
        let Some(refusal) = runtime.initial_refusal else {
            return;
        };
        if runtime.intent != Some(refusal.intent) || runtime.lane_epoch != Some(refusal.epoch) {
            runtime.initial_refusal = None;
            return;
        }
        let Some(lane) = runtime.lane.as_mut() else {
            return;
        };
        // Desire and refusal share R's one-item control lane. Busy keeps exactly
        // this command; Stale terminates it without relabelling a new revision.
        if !matches!(
            lane.reject_initial_dsp(refusal.intent.revision, refusal.reason),
            Err(crate::playback::typed_transport::Error::Busy)
        ) {
            runtime.initial_refusal = None;
        }
    }
    /// Explicit control preparation only. Capture on DevicePlayback happens
    /// inside the same admission closure immediately before Play/Resume/replay.
    #[cfg(test)]
    pub(crate) fn eq_explicit_output_setup(
        &mut self,
    ) -> Result<Option<c::OutputSetupIntent>, crate::playback::device::DeviceControlError> {
        self.eq_explicit_output_setup_with(self.eq_live_admission())
    }
    #[cfg(test)]
    pub(super) fn eq_explicit_output_setup_with(
        &mut self,
        admission: Option<QualifiedLiveAdmission>,
    ) -> Result<Option<c::OutputSetupIntent>, crate::playback::device::DeviceControlError> {
        let Some(_) = admission else { return Ok(None) };
        self.eq_prepare_output_setup()
            .map(Some)
            .map_err(|_| crate::playback::device::DeviceControlError::InvalidGain)
    }
    pub(super) fn eq_startup_admission(&self) -> Option<QualifiedStartupAdmission> {
        #[cfg(test)]
        if self
            .eq_runtime
            .compiler
            .startup_scenario
            .as_ref()
            .is_some_and(|s| s.enabled)
        {
            return Some(QualifiedStartupAdmission(()));
        }
        // Separate startup registry: no live predecessor/capacity condition.
        // Actual Ready, fresh preparation and preStart barrier remain mandatory.
        admission::reviewed_startup_available().then_some(QualifiedStartupAdmission(()))
    }
    pub(super) fn eq_live_admission(&self) -> Option<QualifiedLiveAdmission> {
        self.eq_production_live_admission()
    }
    pub(crate) fn eq_successor_requires_drain(&self) -> bool {
        // Startup qualification does not admit a source exchange on this output.
        // Classify the retained audible intent, including deferred Saved edits.
        self.eq_runtime
            .compiler
            .intent_profile
            .as_ref()
            .is_none_or(|profile| {
                self.eq_runtime
                    .compiler
                    .processing_intent
                    .is_none_or(|intent| !intent.is_source_independent_passthrough(profile))
            })
            && self.eq_live_admission().is_none()
    }
    pub(super) fn eq_publication_tick(&mut self) {
        // Final master gain belongs to the already admitted output, independently
        // of whether this source/profile can acquire a live EQ permit.
        self.eq_publish_master_output();
        if self.eq_general_context() {
            self.eq_general_tick();
            return;
        }
        #[cfg(test)]
        self.eq_normal_probe_owner_tick();
        if self.eq_runtime.compiler.startup_attempt.is_some()
            && let Some(admission) = self.eq_startup_admission()
        {
            self.eq_publish_startup_available(admission);
            return;
        }
        #[cfg(test)]
        if self.eq_runtime.compiler.timing_qualification.is_some() {
            match self.eq_test_qualified_live() {
                Ok(admission) => self.eq_publish_available(Some(admission)),
                Err(_) => self.eq_refuse_ready_preflight(),
            }
            return;
        }
        let admission = self.eq_live_admission();
        if admission.is_none() {
            let factual_pending = self.eq_runtime.compiler.contexts[0]
                .as_ref()
                .is_some_and(|context| context.conversion.is_some())
                && self.eq_inspect_factual_live(None) == Err(c::DspReason::Busy);
            if !factual_pending {
                self.eq_refuse_ready_preflight();
            }
        }
        self.eq_publish_available(admission);
    }
    pub(super) fn eq_publish_available(&mut self, admission: Option<QualifiedLiveAdmission>) {
        let Some(admission) = admission else { return };
        self.eq_retry_initial_refusal();
        if self.eq_runtime.compiler.closed || self.eq_runtime.compiler.lane.is_none() {
            return;
        }
        // Each path performs at most one bounded attempt. Busy retains the exact
        // candidate/command and its original owner reservation for a later tick.
        // Current desired descriptors precede source-batch and final gain work.
        if self.eq_runtime.compiler.ready.is_some() {
            let _ = self.eq_submit_prepared(admission);
        }
        if self.eq_runtime.compiler.source.has_ready() {
            let _ = self.eq_submit_source(admission);
        }
        // Private legacy composition fixtures explicitly mint this permit.
        // Production final gain uses only the independent output capability.
        #[cfg(test)]
        if self.eq_runtime.compiler.output.has_pending() {
            let _ = self.eq_submit_output(admission);
        }
    }
}

impl Owner {
    pub(super) fn eq_publish_startup_available(&mut self, admission: QualifiedStartupAdmission) {
        self.eq_retry_initial_refusal();
        let runtime = &self.eq_runtime.compiler;
        let Some(attempt) = runtime.startup_attempt.as_ref() else {
            return;
        };
        if attempt.phase != StartupPhase::Preparing {
            return; // Submitted awaits real native receipt; refusal is terminal.
        }
        let Some(generation) = attempt.generation else {
            return;
        };
        let Some(candidate) = runtime.ready.as_ref() else {
            return; // Actual compiler work/completion is still pending.
        };
        if candidate.key.identity.output_epoch != generation
            || runtime.lane_epoch.map(NonZeroU64::get) != Some(generation)
        {
            return; // Old owners must retire; they cannot fail the new attempt.
        }
        let Some(snapshot) = self
            .view
            .playback
            .clone()
            .filter(|s| s.generation == generation && s.output.is_some())
        else {
            return;
        };
        #[cfg(test)]
        if let Some(scenario) = &runtime.startup_scenario {
            if scenario.hold_publication.load(Ordering::Acquire) {
                scenario.note(crate::application::startup_probe::PUBLICATION_HELD);
                return;
            }
        }
        if !self.eq_startup_receipt_matches(&candidate.key) {
            self.eq_refuse_initial_dsp(NonZeroU64::new(generation).unwrap(), c::DspReason::Stale);
            return;
        }
        // Factual/numerical startup inspection is distinct from live overlap
        // and from an independently accepted engine deadline witness.
        match self.eq_prepare_startup_guard(&snapshot) {
            Ok(admission::StartupPurpose::Constructed) => {
                self.view.eq.audio_message = "Processing prepared against the current initialized output and constructed conversion; Applied awaits a successful content write.".into();
            }
            Ok(admission::StartupPurpose::ReviewedF64) => {}
            Ok(admission::StartupPurpose::ReviewedF64Startup(_, _)) => {
                self.view.eq.audio_message = "Adopted F64 startup bank prepared for this output route; Applied awaits a successful native write.".into();
            }
            Ok(admission::StartupPurpose::ReviewedIntegerF32(_, _)) => {
                self.view.eq.audio_message = "Adopted integer startup bank prepared for this output route; Applied awaits a successful native write.".into();
            }
            Ok(admission::StartupPurpose::ReviewedF32(_)) => {
                self.view.eq.audio_message = "Qualified stereo F32 startup bank prepared for the reviewed 48 kHz output route; Applied awaits a successful native write.".into();
            }
            Ok(admission::StartupPurpose::ReviewedFlacIdentity48) => {
                self.view.eq.audio_message = "Qualified48k integer-FLAC startup bank prepared; Applied awaits a successful native write.".into();
            }
            Ok(
                admission::StartupPurpose::ReviewedFlacSrc96
                | admission::StartupPurpose::ReviewedFlacSrc441,
            ) => {
                self.view.eq.audio_message = "Qualified integer-FLAC SRC startup bank prepared for the reviewed route; Applied awaits a successful native write.".into();
            }
            Err(c::DspReason::Busy) => return,
            Err(reason) => {
                self.eq_refuse_initial_dsp(NonZeroU64::new(generation).unwrap(), reason);
                if let Some(context) = self.eq_runtime.compiler.contexts[0].as_ref() {
                    self.view.eq.audio_message = bounded_error(&format!(
                        "Processing startup refused ({reason:?}). Actual native {:?} -> {:?}, source {} Hz/mask {}, processing {} Hz/mask {}, geometry {:?}, actual output (mode, format, period, buffer, reviewed-endpoint match) {:?}. Startup scope: {}. Settings remain Saved.",
                        context.negotiated.map(|g| g.input_native),
                        context.precision,
                        context.captured().source.stream.sample_rate,
                        context.captured().source.stream.channel_mask,
                        context.rate,
                        context.layout.mask(),
                        context.negotiated,
                        snapshot.output.as_ref().map(|o| (
                            o.actual_mode,
                            &o.format,
                            o.period_frames,
                            o.buffer_frames,
                            o.endpoint_id == admission::REVIEWED_ENDPOINT
                        )),
                        admission::LEGACY_STARTUP_SUPPORT,
                    )).into();
                }
                return;
            }
        }
        match self.eq_submit_startup_prepared(admission) {
            Ok(()) | Err(c::DspReason::Busy) => {}
            Err(reason) => self.eq_refuse_initial_dsp(NonZeroU64::new(generation).unwrap(), reason),
        }
    }
}

impl Owner {
    fn eq_refuse_ready_preflight(&mut self) {
        let Some(key) = self
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .map(|c| c.key.clone())
            .filter(|key| self.eq_preflight_matches(key))
        else {
            return;
        };
        self.eq_restore_unpublished_preflight();
        self.eq_retire_candidate(c::DspState::Saved);
        self.eq_defer_saved(key.token, Some(c::LiveDeferralReason::Unqualified));
    }
}

#[cfg(test)]
mod startup_intent_controls {
    use super::*;
    use crate::test_support::Sandbox;
    fn owner(sandbox: &Sandbox) -> Owner {
        let mut owner = crate::application::tests::owner(sandbox);
        owner
            .initialize_eq_coordinator(c::EqDocument::default())
            .unwrap();
        owner
    }
    fn changed_saved(owner: &mut Owner) {
        let saved = owner
            .view
            .eq
            .saved
            .apply_document_action(&c::ProcessingDocumentAction::SetBypassed(true))
            .unwrap();
        owner.view.eq.saved = Arc::new(saved);
    }
    #[test]
    fn neutral_start_retains_full_barrier_for_an_actual_dry_predecessor() {
        let sandbox = Sandbox::new("processing-neutral-startup-owner");
        let mut owner = crate::application::tests::owner(&sandbox);
        let mut document = c::EqDocument::default();
        let mut profile = document.active_profile().unwrap().clone();
        profile.rg_mode = c::ReplayGainMode::Disabled;
        profile.preamp_without_db = c::PreampDb::new(0.0).unwrap();
        document.profiles = c::BoundedVec::new(vec![profile]).unwrap();
        document.validate().unwrap();
        owner.initialize_eq_coordinator(document).unwrap();
        let setup = owner.eq_explicit_startup_setup().unwrap().unwrap();
        let captured = setup.processing_capture(crate::settings::audio::AudioSettings::default());
        let intent = captured.dsp.unwrap();
        assert!(!intent.bypassed());
        assert!(matches!(setup, ExplicitSetup::Processing { .. }));
        assert!(!setup.requires_initial_float());
        assert!(owner.eq_runtime.compiler.startup_attempt.is_some());
        assert!(
            c::PassthroughIntent::new(
                intent.stamp(),
                owner.view.eq.saved.active_profile().unwrap()
            )
            .is_ok()
        );
        assert!(owner.view.eq.processing_applied.is_none());
        assert!(owner.eq_runtime.compiler.general.owners() == 0);
        owner.eq_close_compiler();
    }
    #[test]
    fn unsent_startup_rebinds_full_intent_without_restarting_attempt() {
        let sandbox = Sandbox::new("processing-startup-latest-full");
        let mut owner = owner(&sandbox);
        let setup = owner.eq_explicit_startup_setup().unwrap().unwrap();
        owner.eq_startup_admitted(Some(setup), 55);
        let old = owner.eq_runtime.compiler.intent;
        let sequence = owner
            .eq_runtime
            .compiler
            .startup_attempt
            .as_ref()
            .unwrap()
            .sequence;
        changed_saved(&mut owner);
        let next = owner.eq_advance_intent().unwrap();
        owner.eq_rebind_preparing_startup(old, next);
        let attempt = owner.eq_runtime.compiler.startup_attempt.as_ref().unwrap();
        assert_eq!(attempt.sequence, sequence);
        assert_eq!(attempt.generation, Some(55));
        assert!(attempt.processing.bypassed());
        assert_eq!(attempt.intent, next);
        assert!(matches!(attempt.phase, StartupPhase::Preparing));
        assert!(owner.view.eq.processing_applied.is_none());
        owner.eq_close_compiler();
    }
    #[test]
    fn submitted_startup_is_not_relabelled_as_a_new_saved_intent() {
        let sandbox = Sandbox::new("processing-startup-sent-identity");
        let mut owner = owner(&sandbox);
        let setup = owner.eq_explicit_startup_setup().unwrap().unwrap();
        owner.eq_startup_admitted(Some(setup), 56);
        let old = owner.eq_runtime.compiler.intent;
        let initial = owner
            .eq_runtime
            .compiler
            .startup_attempt
            .as_ref()
            .unwrap()
            .processing;
        owner
            .eq_runtime
            .compiler
            .startup_attempt
            .as_mut()
            .unwrap()
            .phase = StartupPhase::Submitted(c::OperationToken::new(99).unwrap());
        changed_saved(&mut owner);
        let next = owner.eq_advance_intent().unwrap();
        owner.eq_rebind_preparing_startup(old, next);
        let attempt = owner.eq_runtime.compiler.startup_attempt.as_ref().unwrap();
        assert_eq!(attempt.processing, initial);
        assert_eq!(Some(attempt.intent), old);
        assert!(matches!(attempt.phase, StartupPhase::Submitted(_)));
        owner.eq_close_compiler();
    }
    #[test]
    fn explicit_setup_retains_its_own_complete_capture_when_saved_changes() {
        let sandbox = Sandbox::new("processing-startup-immutable-capture");
        let mut owner = owner(&sandbox);
        let setup = owner.eq_explicit_startup_setup().unwrap().unwrap();
        let original = setup.processing_intent().unwrap();
        changed_saved(&mut owner);
        owner.eq_advance_intent().unwrap();
        assert_eq!(setup.processing_intent(), Some(original));
        let capture = setup.processing_capture(crate::settings::audio::AudioSettings::default());
        assert_eq!(capture.dsp, Some(original));
        assert!(!capture.dsp.unwrap().bypassed());
        assert!(!original.bypassed());
        assert!(
            owner
                .eq_runtime
                .compiler
                .processing_intent
                .unwrap()
                .bypassed()
        );
        owner.eq_close_compiler();
    }
}

#[cfg(test)]
mod initial_representation_controls {
    use super::*;
    use crate::test_support::Sandbox;
    fn document(bypassed: bool, rg: c::ReplayGainMode, preamp: f64) -> c::EqDocument {
        let mut document = c::EqDocument::default();
        let mut profile = document.active_profile().unwrap().clone();
        profile.enabled = false;
        profile.rg_mode = rg;
        profile.preamp_without_db = c::PreampDb::new(preamp).unwrap();
        profile.suppress_boosts = false;
        document.profiles = c::BoundedVec::new(vec![profile]).unwrap();
        document.processing_bypassed = bypassed;
        document
    }
    fn explicit(owner: &mut Owner) -> ExplicitSetup {
        owner
            .eq_explicit_startup_setup_with(Some(QualifiedStartupAdmission(())))
            .unwrap()
            .unwrap()
    }
    #[test]
    fn startup_float_choice_joins_exact_profile_and_global_bypass_instead_of_bypass_alone() {
        for (bypass, rg, preamp, needs_float) in [
            (false, c::ReplayGainMode::TrackFallbackAlbum, 0.0, true),
            (false, c::ReplayGainMode::Disabled, -6.0, true),
            (false, c::ReplayGainMode::Disabled, 0.0, false),
            (true, c::ReplayGainMode::TrackFallbackAlbum, -6.0, false),
        ] {
            let sandbox = Sandbox::new("a-initial-representation-choice");
            let mut owner = crate::application::tests::owner(&sandbox);
            let document = document(bypass, rg, preamp);
            owner.initialize_eq_coordinator(document.clone()).unwrap();
            let setup = explicit(&mut owner);
            assert_eq!(setup.requires_initial_float(), needs_float);
            let intent = setup.processing_intent().unwrap();
            assert_eq!(intent.stamp().document, document.revision);
            assert_eq!(intent.bypassed(), bypass);
            assert!(intent.matches_profile(document.active_profile().unwrap()));
            assert!(owner.view.eq.processing_applied.is_none());
        }
    }
    #[test]
    fn initial_choice_stays_with_captured_admitted_intent_during_saved_deferral_and_continuity() {
        let sandbox = Sandbox::new("a-initial-choice-continuity");
        let mut owner = crate::application::tests::owner(&sandbox);
        owner
            .initialize_eq_coordinator(document(false, c::ReplayGainMode::TrackFallbackAlbum, 0.0))
            .unwrap();
        let captured = explicit(&mut owner);
        let old = captured.processing_intent().unwrap();
        assert!(captured.requires_initial_float());
        // Model a separately durable deferred Saved document; continuity must
        // retain admitted intent rather than bind its choice to this new value.
        let mut saved = (*owner.view.eq.saved).clone();
        saved.processing_bypassed = true;
        saved.revision = c::DocumentRevision::new(2).unwrap();
        owner.view.eq.saved = Arc::new(saved);
        owner.eq_runtime.compiler.saved_requires_new_start = true;
        let retained = owner.eq_continuity_startup_setup().unwrap().unwrap();
        assert_eq!(retained.processing_intent(), Some(old));
        assert!(retained.requires_initial_float());
        assert!(captured.requires_initial_float());
        let fresh = explicit(&mut owner);
        assert!(fresh.processing_intent().unwrap().bypassed());
        assert_eq!(
            fresh.processing_intent().unwrap().stamp().document,
            c::DocumentRevision::new(2).unwrap()
        );
        assert!(!fresh.requires_initial_float());
        assert!(owner.view.eq.processing_applied.is_none());
    }
}
