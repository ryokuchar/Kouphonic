//! Bounded final-volume control owner. Never an endpoint setter or audio ACK.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Desired {
    sequence: u64,
    target: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tag {
    revision: NonZeroU64,
    epoch: NonZeroU64,
    desired: Desired,
    rate: u32,
    precision: crate::pcm::Precision,
}
/// Final master scalar only. This cannot authorize a profile/source exchange.
struct MasterOutputAdmission(render::InstalledOutputSetup);
#[derive(Default)]
pub(super) struct OutputRuntime {
    next_revision: u64,
    desired: Option<Desired>,
    prepared: Option<Tag>,
    pending: Option<render::OutputCommand>,
    first_submitted: Option<(NonZeroU64, NonZeroU64)>,
    submitted: Option<Tag>,
    setup: Option<c::OutputSetupIntent>,
    cost_refused: Option<(NonZeroU64, NonZeroU64)>,
    actual_master: Option<render::MasterWriteReceipt>,
}
impl OutputRuntime {
    pub(super) fn installed_intent(&self) -> Option<c::OutputSetupIntent> {
        self.setup
    }
    pub(super) fn ordinary_pending(&self) -> Option<&render::OutputCommand> {
        self.pending.as_ref()
    }
    pub(super) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }
}
#[cfg(test)]
impl OutputRuntime {
    pub(super) fn pending_command(&self) -> Option<render::OutputCommand> {
        self.pending
    }
    pub(super) fn has_submission(&self) -> bool {
        self.submitted.is_some()
    }
}
impl Owner {
    fn eq_master_output_admission(&self) -> Result<MasterOutputAdmission, c::DspReason> {
        let runtime = &self.eq_runtime.compiler;
        if runtime.closed || self.shared.closing.load(Ordering::Acquire) {
            return Err(c::DspReason::OutputRetired);
        }
        let setup = runtime
            .lane
            .as_ref()
            .and_then(render::Port::installed_output_setup)
            .ok_or(c::DspReason::Busy)?;
        let snapshot = self.view.playback.as_ref().ok_or(c::DspReason::Busy)?;
        let actual = snapshot.output.as_ref().ok_or(c::DspReason::Busy)?;
        if runtime.lane_epoch != Some(setup.output_epoch)
            || snapshot.generation != setup.output_epoch.get()
            || !matches!(snapshot.state, DeviceState::Playing | DeviceState::Draining)
            || snapshot.failure.is_some()
            || snapshot.teardown_failure.is_some()
            || snapshot.output_stop_acknowledged
            || snapshot.worker_completed
            || actual.format.sample_rate != setup.rate
        {
            return Err(c::DspReason::OutputRetired);
        }
        if let Some(receipt) = runtime.output.actual_master {
            if receipt.content.transaction().output_epoch() != setup.output_epoch
                || receipt.content.identity().device_generation != snapshot.device_generation
                || !self.eq_general_master_matches(receipt.incarnation)
            {
                return Err(c::DspReason::Stale);
            }
            return Ok(MasterOutputAdmission(setup));
        }
        let mut contexts = runtime.contexts.iter().flatten();
        let first = contexts.next().ok_or(c::DspReason::Busy)?;
        for context in std::iter::once(first).chain(contexts) {
            if context.retired.load(Ordering::Acquire)
                || context.identity.output_epoch != setup.output_epoch.get()
                || context.identity.device_generation != snapshot.device_generation
                || context.precision != setup.precision
                || context.rate != setup.rate
                || context.layout.channels() != actual.format.channels as usize
            {
                return Err(c::DspReason::Stale);
            }
        }
        Ok(MasterOutputAdmission(setup))
    }

    pub(super) fn eq_publish_master_output(&mut self) {
        if !self.eq_runtime.compiler.output.has_pending() {
            return;
        }
        match self.eq_master_output_admission() {
            Ok(admission) => {
                let _ = self.eq_submit_output_inner(Some(admission));
            }
            Err(_) => {
                let message = "Volume preference retained; output application awaits a current active output.";
                if self.view.eq.output.message.as_ref() != message {
                    self.view.eq.output.message = message.into();
                }
            }
        }
    }
    /// Called by an admitted explicit Play/Resume before control admission. The
    /// private gate has no production constructor while composition is HOLD.
    #[allow(dead_code)]
    pub(super) fn eq_capture_output_setup(
        &mut self,
        _admission: QualifiedLiveAdmission,
    ) -> Result<c::OutputSetupIntent, crate::playback::device::DeviceControlError> {
        let setup = self
            .eq_prepare_output_setup()
            .map_err(|_| crate::playback::device::DeviceControlError::InvalidGain)?;
        self.playback
            .as_ref()
            .ok_or(crate::playback::device::DeviceControlError::Closed)?
            .capture_output_intent(setup)?;
        Ok(setup)
    }

    fn eq_installed_output_setup(&mut self) {
        let runtime = &mut self.eq_runtime.compiler;
        let Some(installed) = runtime
            .lane
            .as_ref()
            .and_then(render::Port::installed_output_setup)
        else {
            return;
        };
        if runtime.lane_epoch != Some(installed.output_epoch)
            || runtime.output.setup != Some(installed.intent)
            || runtime.output.submitted.is_some_and(|old| {
                old.epoch == installed.output_epoch && old.revision >= installed.intent.revision
            })
        {
            return;
        }
        let tag = Tag {
            revision: installed.intent.revision,
            epoch: installed.output_epoch,
            desired: Desired {
                sequence: installed.intent.volume_sequence,
                target: installed.intent.target,
            },
            rate: installed.rate,
            precision: installed.precision,
        };
        // Actual setup transfer, not a late Ready-generated plan or native ACK.
        runtime.output.first_submitted = Some((tag.epoch, tag.revision));
        runtime.output.submitted = Some(tag);
        runtime.output.prepared = Some(tag);
        runtime.output.pending = None;
        self.view.eq.output.submitted_revision = Some(tag.revision);
        self.view.eq.output.prepared_revision = Some(tag.revision);
        self.view.eq.output.message =
            "Output setup installed before Start; native acceptance is pending.".into();
    }
    pub(crate) fn eq_record_output_intent(
        &mut self,
        target: f64,
        sequence: u64,
    ) -> Result<(), c::ContractError> {
        if !target.is_finite() || !(0.0..=1.0).contains(&target) {
            return Err(c::ContractError::Range);
        }
        let desired = Desired {
            sequence,
            target: if target == 0.0 { 0.0 } else { target },
        };
        let runtime = &mut self.eq_runtime.compiler.output;
        if runtime.desired.is_some_and(|old| sequence < old.sequence) {
            return Err(c::ContractError::Identity);
        }
        runtime.desired = Some(desired);
        self.view.eq.output.desired_volume_sequence = sequence;
        self.eq_output_tick();
        Ok(())
    }

    /// Pre-Start capture metadata. R's actual setup owner must install this
    /// before first real frames; an observational Ready is not that proof.
    #[allow(dead_code)]
    pub(crate) fn eq_prepare_output_setup(
        &mut self,
    ) -> Result<c::OutputSetupIntent, c::ContractError> {
        let runtime = &mut self.eq_runtime.compiler.output;
        let next = runtime
            .next_revision
            .checked_add(1)
            .ok_or(c::ContractError::Capacity)?;
        let setup = c::OutputSetupIntent {
            revision: NonZeroU64::new(next).unwrap(),
            volume_sequence: self.view.gain_processed,
            target: self.view.gain,
        };
        setup.validate()?;
        runtime.next_revision = next;
        runtime.setup = Some(setup);
        Ok(setup)
    }

    pub(super) fn eq_output_tick(&mut self) {
        self.eq_installed_output_setup();
        if let Some(revision) = self
            .eq_runtime
            .compiler
            .lane
            .as_mut()
            .and_then(render::Port::take_output_cost_refusal)
            && let Some(epoch) = self.eq_runtime.compiler.lane_epoch
        {
            self.eq_output_cost_refused(epoch, revision);
        }
        for _ in 0..10 {
            let Some(receipt) = self
                .eq_runtime
                .compiler
                .lane
                .as_mut()
                .and_then(render::Port::take_master_reply)
            else {
                break;
            };
            let incarnation = receipt.incarnation;
            let content = receipt.content;
            let runtime = &self.eq_runtime.compiler;
            let current = runtime.lane_epoch == Some(content.transaction().output_epoch())
                && content.transaction().matches(content.identity())
                && incarnation.identity() == content.identity()
                && self.eq_general_master_matches(incarnation)
                && runtime
                    .output
                    .first_submitted
                    .is_some_and(|(epoch, first)| {
                        epoch == content.transaction().output_epoch()
                            && incarnation.command_revision() >= first
                    })
                && runtime
                    .output
                    .submitted
                    .is_some_and(|sent| incarnation.command_revision() <= sent.revision);
            let newer = runtime.output.actual_master.is_none_or(|old| {
                old.content.transaction().output_epoch() < content.transaction().output_epoch()
                    || (old.content.transaction().output_epoch()
                        == content.transaction().output_epoch()
                        && old.content.physical().end().unwrap_or(u64::MAX)
                            < content.physical().end().unwrap_or(0))
            });
            if current && newer {
                self.eq_runtime.compiler.output.actual_master = Some(receipt);
                self.view.eq.output.accepted_master = Some((content, incarnation));
            }
        }
        // This finite existing-owner tick drains actual replies independently of
        // DSP status/operations; no extra timer, reservation or transport intent.
        for _ in 0..2 {
            let Some(reply) = self
                .eq_runtime
                .compiler
                .lane
                .as_mut()
                .and_then(render::Port::take_output_reply)
            else {
                break;
            };
            self.eq_output_reply(reply);
        }
        let runtime = &mut self.eq_runtime.compiler;
        let (Some(epoch), Some(context)) = (runtime.lane_epoch, runtime.contexts[0].as_ref())
        else {
            return;
        };
        if context.identity.output_epoch != epoch.get() || context.retired.load(Ordering::Acquire) {
            return;
        }
        let precision = runtime
            .output
            .actual_master
            .filter(|m| m.content.transaction().output_epoch() == epoch)
            .map_or(context.precision, |m| m.incarnation.precision());
        let desired = *runtime.output.desired.get_or_insert(Desired {
            sequence: self.view.gain_processed,
            target: self.view.gain,
        });
        self.view.eq.output.desired_volume_sequence = desired.sequence;
        if runtime.output.prepared.is_some_and(|old| {
            old.epoch == epoch
                && old.desired == desired
                && old.rate == context.rate
                && old.precision == precision
        }) {
            return;
        }
        let Some(next) = runtime.output.next_revision.checked_add(1) else {
            self.view.eq.output.message =
                "Output publication revision exhausted; no ramp submitted.".into();
            return;
        };
        let total = (context.rate / 50).max(1); // exact nominal20ms, control only
        let plan = match p::prepare_output_gain_ramp(
            precision,
            0.0,
            desired.target,
            std::num::NonZeroU32::new(total).unwrap(),
        ) {
            Ok(plan) => plan,
            Err(error) => {
                self.view.eq.output.message = bounded_error(&format!(
                    "Output ramp preparation refused: {error:?}; no ramp submitted."
                ));
                return;
            }
        };
        let revision = NonZeroU64::new(next).unwrap();
        let tag = Tag {
            revision,
            epoch,
            desired,
            rate: context.rate,
            precision,
        };
        runtime.output.next_revision = next;
        runtime.output.pending = Some(render::OutputCommand {
            revision,
            output_epoch: epoch,
            plan,
        });
        runtime.output.prepared = Some(tag);
        self.view.eq.output.prepared_revision = Some(revision);
        self.view.eq.output.message =
            "Output plan prepared; active output admission is pending.".into();
    }

    /// Legacy private composition fixtures retain their explicit live permit.
    #[cfg(test)]
    pub(super) fn eq_submit_output(
        &mut self,
        _admission: QualifiedLiveAdmission,
    ) -> Result<(), c::DspReason> {
        self.eq_submit_output_inner(None)
    }

    fn eq_submit_output_inner(
        &mut self,
        master: Option<MasterOutputAdmission>,
    ) -> Result<(), c::DspReason> {
        self.eq_output_tick();
        let runtime = &mut self.eq_runtime.compiler;
        let tag = runtime.output.prepared.ok_or(c::DspReason::Busy)?;
        if runtime.lane_epoch != Some(tag.epoch) || runtime.output.desired != Some(tag.desired) {
            return Err(c::DspReason::Stale);
        }
        if runtime
            .lane
            .as_ref()
            .is_some_and(render::Port::ordinary_scalar_guard_active)
            && runtime
                .output
                .pending
                .as_ref()
                .is_some_and(|command| command.plan.ordinary_cost_class().is_none())
        {
            runtime.output.pending = None;
            self.eq_output_cost_refused(tag.epoch, tag.revision);
            return Err(c::DspReason::PrimingUnqualified);
        }
        let general = runtime.general.owners() > 0;
        let lane = runtime.lane.as_mut().ok_or(c::DspReason::Busy)?;
        let command = runtime.output.pending.take().ok_or(c::DspReason::Busy)?;
        let submitted = if general && master.is_some() {
            lane.submit_output_desire(command, tag.desired.target)
        } else {
            match master {
                Some(MasterOutputAdmission(setup)) => lane.submit_master_output(setup, command),
                None => lane.submit_output(command),
            }
        };
        match submitted {
            Ok(()) => {
                if runtime
                    .output
                    .first_submitted
                    .is_none_or(|(epoch, _)| epoch != tag.epoch)
                {
                    runtime.output.first_submitted = Some((tag.epoch, tag.revision));
                }
                runtime.output.submitted = Some(tag);
                self.view.eq.output.submitted_revision = Some(tag.revision);
                self.view.eq.output.message =
                    "Output plan submitted; native acceptance is pending.".into();
                Ok(())
            }
            Err(command) => {
                runtime.output.pending = Some(command);
                Err(c::DspReason::Busy)
            }
        }
    }

    pub(super) fn eq_output_cost_refused(&mut self, epoch: NonZeroU64, revision: NonZeroU64) {
        let runtime = &mut self.eq_runtime.compiler;
        if runtime.lane_epoch != Some(epoch)
            || ![runtime.output.prepared, runtime.output.submitted]
                .into_iter()
                .flatten()
                .any(|tag| tag.epoch == epoch && tag.revision == revision)
            || runtime
                .output
                .prepared
                .is_some_and(|tag| tag.epoch == epoch && tag.revision > revision)
        {
            return;
        }
        runtime.output.cost_refused = Some((epoch, revision));
        self.view.eq.output.message =
            "Output change deferred: actual ramp is outside the qualified cost class; accepted output remains unchanged.".into();
        // Prepared identity remains, so a normal tick does not retry the same
        // refused intent. A newer explicit volume sequence may prepare again.
    }

    pub(super) fn eq_output_reply(&mut self, reply: render::OutputReceipt) {
        let runtime = &self.eq_runtime.compiler;
        let Some(sent) = runtime.output.submitted else {
            return;
        };
        let Some((first_epoch, first_revision)) = runtime.output.first_submitted else {
            return;
        };
        if runtime.lane_epoch != Some(sent.epoch)
            || reply.span.output_epoch != sent.epoch
            || first_epoch != sent.epoch
            || reply.revision < first_revision
            || reply.revision > sent.revision
            || reply.span.span.frames == 0
            || reply.span.span.end().is_err()
        {
            return;
        }
        if self.view.eq.output.accepted.is_some_and(|old| {
            old.span.output_epoch > reply.span.output_epoch
                || (old.span.output_epoch == reply.span.output_epoch
                    && (old.revision >= reply.revision
                        || old
                            .span
                            .span
                            .end()
                            .is_ok_and(|end| reply.span.span.end().is_ok_and(|next| next <= end))))
        }) {
            return;
        }
        // R is the actual bounded producer. No old target value is invented from
        // coalesced revision gaps; this projection reports only its real receipt.
        self.view.eq.output.accepted = Some(reply);
        if !runtime
            .output
            .prepared
            .is_some_and(|tag| runtime.output.cost_refused == Some((tag.epoch, tag.revision)))
        {
            self.view.eq.output.message =
                "Output ramp new-only frames accepted; consumption is separate.".into();
        }
    }

    pub(super) fn eq_retire_output_epoch(&mut self, epoch: NonZeroU64) {
        let runtime = &mut self.eq_runtime.compiler.output;
        if runtime.prepared.is_some_and(|p| p.epoch == epoch) {
            runtime.prepared = None;
            runtime.pending = None;
        }
        if runtime.submitted.is_some_and(|s| s.epoch == epoch) {
            runtime.submitted = None;
            runtime.first_submitted = None;
        }
        // An already accepted span remains immutable evidence after termination.
        runtime.setup = None;
        if runtime
            .cost_refused
            .is_some_and(|(old_epoch, _)| old_epoch == epoch)
        {
            runtime.cost_refused = None;
        }
    }
}
