//! Application-owner dispatch of R's actual bounded lifecycle facts.
use super::*;
use crate::playback::device::{
    EqEventKey, EqLifecycleError, EqPlaybackEvent, EqPlaybackEventKind, EqReadyRole,
};

struct ReadyProgress {
    key: EqEventKey,
    identity: crate::pcm::Identity,
    installed: bool,
    prepared: bool,
}
#[derive(Default)]
pub(super) struct LifecycleRuntime {
    ready: [Option<ReadyProgress>; 2],
    diagnostic: Option<(EqEventKey, Arc<str>)>,
    // An unsafe completed owner is not ACKed/dropped as reusable. Retain its
    // bounded proof and DSP lane while the original failure is reported.
    unsafe_output: Option<Arc<EqPlaybackEvent>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EqDispatchStatus {
    Settled,
    Pending,
    Unsafe,
}

impl Owner {
    fn eq_ready_lane(&mut self, retiring: bool, key: EqEventKey) -> bool {
        if self.eq_runtime.compiler.lane_epoch == Some(key.output_epoch()) {
            return true;
        }
        if self.eq_runtime.compiler.lane.is_some() {
            return false;
        }
        if !self
            .eq_runtime
            .compiler
            .resources
            .session_available(key.output_epoch())
        {
            return false;
        }
        match self
            .eq_event_player(retiring)
            .and_then(DevicePlayback::take_dsp_lane)
        {
            Some(Ok(lane)) => {
                if let Err(reason) = self
                    .eq_runtime
                    .compiler
                    .resources
                    .insert_session(key.output_epoch(), lane.resource_progress_owners())
                {
                    self.eq_event_diagnostic(
                        key,
                        &format!("Original session resource admission refused: {reason:?}"),
                    );
                    return false;
                }
                if let Err(error) = lane
                    .progress()
                    .install_wake(self.shared.render_progress_wake())
                {
                    self.eq_event_diagnostic(
                        key,
                        &format!("Processing progress wake admission refused: {error:?}"),
                    );
                    return false;
                }
                lane.progress().subscribe(lane.progress().snapshot());
                self.eq_runtime.compiler.lane = Some(lane);
                self.eq_runtime.compiler.lane_epoch = Some(key.output_epoch());
                true
            }
            None | Some(Err(crate::playback::typed_transport::Error::Busy)) => false,
            Some(Err(error)) => {
                self.eq_event_diagnostic(
                    key,
                    &format!("EQ lane refused: {error:?}. No DSP was applied."),
                );
                false
            }
        }
    }
    fn eq_event_player(&self, retiring: bool) -> Option<&DevicePlayback> {
        if retiring {
            self.retiring.as_ref().map(|v| &v.playback)
        } else {
            self.playback.as_ref()
        }
    }
    fn eq_event_diagnostic(&mut self, key: EqEventKey, text: &str) {
        let state = &mut self.eq_runtime.compiler.lifecycle;
        if state
            .diagnostic
            .as_ref()
            .is_some_and(|(old, message)| *old == key && message.as_ref() == text)
        {
            return;
        }
        let text = bounded_error(text);
        state.diagnostic = Some((key, text.clone()));
        self.view.eq.audio_message = text.into();
        // EQ preparation diagnostics must never overwrite the original transport
        // terminal event/cause or sticky library-error Arc.
    }
    fn eq_ready_progress(
        &mut self,
        key: EqEventKey,
        identity: crate::pcm::Identity,
    ) -> Option<usize> {
        let slots = &mut self.eq_runtime.compiler.lifecycle.ready;
        if let Some(index) = slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|p| p.key == key))
        {
            return Some(index);
        }
        let index = slots.iter().position(Option::is_none)?;
        slots[index] = Some(ReadyProgress {
            key,
            identity,
            installed: false,
            prepared: false,
        });
        Some(index)
    }
    fn eq_forget_ready(&mut self, matches: impl Fn(&ReadyProgress) -> bool) {
        for slot in &mut self.eq_runtime.compiler.lifecycle.ready {
            if slot.as_ref().is_some_and(&matches) {
                slot.take();
            }
        }
    }
    pub(super) fn eq_forget_candidate_ready(&mut self, identity: crate::pcm::Identity) {
        self.eq_forget_ready(|p| p.identity == identity);
    }
    /// Existing owner tick only. R take/ACK return with State's mutex released;
    /// no callback into Application occurs under that lock or on audio threads.
    pub(crate) fn eq_dispatch_lifecycle(&mut self, retiring: bool) -> EqDispatchStatus {
        self.eq_candidate_cleanup_begin();
        self.eq_compiler_tick(); // Observe actual completion before any ACK retry.
        #[cfg(test)]
        if let Some(scenario) = &self.eq_runtime.compiler.startup_scenario
            && scenario.check_stale_ack.load(Ordering::Acquire)
            && let Some(player) = self.eq_event_player(retiring)
            && let Some(key) = *scenario.stale_key.lock().unwrap()
        {
            assert!(
                matches!(player.ack_eq_event(key), Err(EqLifecycleError::Stale)),
                "an obsolete actual Ready key must not acknowledge a new owner"
            );
            scenario.check_stale_ack.store(false, Ordering::Release);
            scenario.note(crate::application::startup_probe::STALE_ACK_REFUSED);
        }
        if let Some(error) = self
            .eq_event_player(retiring)
            .and_then(DevicePlayback::eq_lifecycle_error)
        {
            let message = format!(
                "EQ lifecycle producer reports {error}; original playback cleanup remains authoritative."
            );
            if self.view.eq.audio_message.as_ref() != message {
                self.view.eq.audio_message = bounded_error(&message).into();
            }
        }
        for _ in 0..6 {
            let Some(event) = self
                .eq_event_player(retiring)
                .and_then(DevicePlayback::take_eq_event)
            else {
                self.eq_candidate_cleanup_finish(retiring);
                return if self.eq_runtime.compiler.lifecycle.unsafe_output.is_some() {
                    EqDispatchStatus::Unsafe
                } else {
                    EqDispatchStatus::Settled
                };
            };
            let key = event.key();
            let admitted = match event.kind() {
                EqPlaybackEventKind::Ready { role, ready } => 'ready: {
                    if self.eq_candidate_cleanup_matches(ready.identity) {
                        // This exact obsolete original event is disposed and
                        // ACKed below without creating a new context/job.
                        self.eq_forget_ready(|p| p.key == key);
                        break 'ready true;
                    }
                    #[cfg(test)]
                    if let Some(scenario) = &self.eq_runtime.compiler.startup_scenario {
                        scenario.stale_key.lock().unwrap().get_or_insert(key);
                        scenario.note(crate::application::startup_probe::ACTUAL_READY);
                        if ((matches!(role, EqReadyRole::Successor)
                            && scenario.hold_successor_ready.load(Ordering::Acquire))
                            || scenario.hold_ready.load(Ordering::Acquire))
                            && !self.shared.closing.load(Ordering::Acquire)
                        {
                            return EqDispatchStatus::Pending;
                        }
                    }
                    let Some(index) = self.eq_ready_progress(key, ready.identity) else {
                        return EqDispatchStatus::Pending;
                    };
                    let role = match role {
                        EqReadyRole::Current => EqSegmentRole::Current,
                        EqReadyRole::Successor => EqSegmentRole::Successor,
                    };
                    if !self.eq_runtime.compiler.lifecycle.ready[index]
                        .as_ref()
                        .unwrap()
                        .installed
                    {
                        if ready.conversion.is_some()
                            && !self
                                .eq_runtime
                                .compiler
                                .resources
                                .context_fact_available(&self.eq_runtime.compiler.contexts)
                        {
                            return EqDispatchStatus::Pending;
                        }
                        let context = match EqCompileContext::from_ready(
                            ready,
                            key.basis_revision(),
                        ) {
                            Ok(value) => Arc::new(value),
                            Err(error) => {
                                self.eq_event_diagnostic(key,&format!("Actual EQ Ready facts refused: {error}. No DSP was applied."));
                                if !self.eq_ready_lane(retiring, key) {
                                    return EqDispatchStatus::Pending;
                                }
                                self.eq_refuse_initial_dsp(key.output_epoch(), c::DspReason::Stale);
                                break 'ready true;
                            }
                        };
                        if let Err(error) =
                            self.eq_set_compile_context(role, context, EQ_COMPILER_WORK_BYTES)
                        {
                            if error.kind() == io::ErrorKind::WouldBlock {
                                return EqDispatchStatus::Pending;
                            }
                            self.eq_event_diagnostic(
                                key,
                                &format!("EQ context admission refused: {error}"),
                            );
                            if !self.eq_ready_lane(retiring, key) {
                                return EqDispatchStatus::Pending;
                            }
                            self.eq_refuse_initial_dsp(
                                key.output_epoch(),
                                c::DspReason::NumericalFault,
                            );
                            break 'ready true;
                        }
                        self.eq_runtime.compiler.lifecycle.ready[index]
                            .as_mut()
                            .unwrap()
                            .installed = true;
                    }
                    if !self.eq_ready_lane(retiring, key) {
                        return EqDispatchStatus::Pending;
                    }
                    if role == EqSegmentRole::Current
                        && let Err(reason) =
                            self.eq_bind_startup_source(key.output_epoch(), ready.identity)
                    {
                        self.eq_refuse_initial_dsp(key.output_epoch(), reason);
                        break 'ready true;
                    }
                    if !self.eq_runtime.compiler.lifecycle.ready[index]
                        .as_ref()
                        .unwrap()
                        .prepared
                    {
                        match self.eq_prepare_saved_segment(role) {
                            Ok(_) => {
                                self.eq_runtime.compiler.lifecycle.ready[index]
                                    .as_mut()
                                    .unwrap()
                                    .prepared = true
                            }
                            Err(CommandAdmission::Busy | CommandAdmission::Full) => {
                                return EqDispatchStatus::Pending;
                            }
                            Err(error) => {
                                self.eq_event_diagnostic(
                                    key,
                                    &format!("Saved-segment EQ preparation refused: {error:?}."),
                                );
                                if !self.eq_ready_lane(retiring, key) {
                                    return EqDispatchStatus::Pending;
                                }
                                self.eq_refuse_initial_dsp(key.output_epoch(), c::DspReason::Stale);
                                break 'ready true;
                            }
                        }
                    }
                    true
                }
                EqPlaybackEventKind::SourceRetired { identity } => {
                    if self.eq_retire_compile_segment(*identity) {
                        self.eq_forget_ready(|p| p.identity == *identity);
                        true
                    } else {
                        false
                    }
                }
                EqPlaybackEventKind::Promoted { identity } => {
                    self.eq_promote_compile_successor(*identity).is_ok()
                }
                EqPlaybackEventKind::OutputRetired { proof } => {
                    if proof.owner_joined()
                        && proof.output_released()
                        && proof.sources_retired()
                        && proof.cleanup_safe()
                    {
                        let final_snapshot =
                            self.eq_event_player(retiring).map(DevicePlayback::snapshot);
                        if !self.eq_bind_paused_final(key.output_epoch(), final_snapshot.as_ref()) {
                            self.eq_event_diagnostic(key,
                                "Saved; paused preparation refused because final consumed source facts are unavailable. Resume requires fresh actual Ready facts.");
                        }
                    }
                    match self.eq_output_owner_retired(proof) {
                        Ok(EqOutputRetirementAck::Retired) => {
                            self.eq_forget_ready(|p| p.key.output_epoch() == key.output_epoch());
                            true
                        }
                        Ok(EqOutputRetirementAck::PendingCompiler) => false,
                        Err(error) => {
                            self.eq_event_diagnostic(
                                key,
                                &format!("EQ output retirement is unsafe: {error}"),
                            );
                            self.eq_runtime.compiler.lifecycle.unsafe_output = Some(event.clone());
                            return EqDispatchStatus::Unsafe;
                        }
                    }
                }
            };
            if !admitted {
                return EqDispatchStatus::Pending;
            }
            let ack = self
                .eq_event_player(retiring)
                .map(|player| player.ack_eq_event(key));
            match ack {
                Some(Ok(())) => self.eq_forget_ready(|p| p.key == key),
                Some(Err(EqLifecycleError::Busy)) => return EqDispatchStatus::Pending,
                Some(Err(error)) => {
                    self.eq_event_diagnostic(key, &format!("EQ lifecycle ACK refused: {error}"));
                    return EqDispatchStatus::Pending;
                }
                None => return EqDispatchStatus::Pending,
            }
        }
        self.eq_candidate_cleanup_finish(retiring);
        if self
            .eq_event_player(retiring)
            .is_some_and(DevicePlayback::eq_lifecycle_pending)
        {
            EqDispatchStatus::Pending
        } else {
            EqDispatchStatus::Settled
        }
    }
    pub(crate) fn eq_lifecycle_failed(&self) -> bool {
        self.eq_runtime.compiler.lifecycle.unsafe_output.is_some()
    }
}
