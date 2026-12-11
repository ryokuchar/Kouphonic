//! Two actual running owners recompiled for B on the existing compiler worker.
//! Source packet returns and descriptor returns remain separate original owners.
use super::*;

pub(crate) struct Anchor {
    view: Arc<render::ProcessingPreparationView>,
    profile: Arc<c::EqProfile>,
}
pub(crate) struct Build {
    reservation: render::ProcessingSourceReservation,
    anchors: [Option<Anchor>; 2],
    sequence: SourceBasisStamp,
}
impl Build {
    pub(in crate::application::eq::compiler) fn requires_float(&self) -> bool {
        self.anchors.iter().flatten().any(|anchor| {
            !anchor.view.key().intent().bypassed()
                && !anchor.profile.is_source_independent_passthrough()
        })
    }
}
pub(crate) struct Ready {
    packet: Box<render::ProcessingSourceReplacement>,
    records: [Option<Record>; 2],
    sequence: SourceBasisStamp,
}
pub(crate) enum Prepared {
    Ready(Ready),
    Blocked(Build),
}
struct Blocked {
    job: Job,
    build: Build,
    owners: usize,
}
struct Task {
    token: c::OperationToken,
    identity: crate::pcm::Identity,
    preparing: bool,
    ready: Option<Ready>,
    sent: Option<usize>,
    cancellation: Option<render::ProcessingSourceCancellation>,
    cancel_requested: bool,
    blocked: Option<Box<Blocked>>,
    retry_after: Option<SourceBasisStamp>,
    canceled: bool,
}
#[derive(Default)]
pub(super) struct Runtime {
    task: Option<Task>,
}
impl Runtime {
    pub(super) fn active(&self) -> bool {
        self.task.is_some()
    }
    pub(super) fn owns(&self, token: c::OperationToken) -> bool {
        self.task.as_ref().is_some_and(|t| t.token == token)
    }
}
pub(super) const WORK_BYTES: usize = std::mem::size_of::<Build>()
    + std::mem::size_of::<Ready>()
    + std::mem::size_of::<Blocked>()
    + 2 * (std::mem::size_of::<Record>()
        + std::mem::size_of::<p::CompiledDsp>()
        + std::mem::size_of::<render::ProcessingPrepared>()
        + std::mem::size_of::<p::DspState>()
        + 256)
    + render::ProcessingSourceReplacement::INLINE_BYTES;
fn error(e: crate::playback::typed_transport::Error) -> p::DspError {
    match e {
        crate::playback::typed_transport::Error::Dsp(e) => e,
        _ => p::DspError::IncompatibleState,
    }
}
fn next_key(anchor: &c::DspKey, context: &EqCompileContext) -> c::DspKey {
    let mut key = anchor.clone();
    key.identity = context.identity;
    key.source = context.captured().source.clone();
    key.metadata_revision = context.captured().metadata_revision;
    key.header_policy = context.expected_policy;
    key.rate = context.rate;
    key.layout = context.layout;
    key.precision = context.precision;
    key
}
pub(crate) fn compile(
    compiler: &mut p::DspCompiler,
    job: &Job,
    build: Build,
    shared: &SharedCompiler,
) -> Result<Prepared, p::DspError> {
    let binding = job
        .context
        .incarnation
        .ok_or(p::DspError::IncompatibleState)?;
    let facts = job
        .context
        .conversion
        .clone()
        .ok_or(p::DspError::IncompatibleState)?;
    if !binding.matches(*facts) {
        return Err(p::DspError::IncompatibleState);
    }
    let mut replacements = [None, None];
    let mut records = [None, None];
    for index in 0..2 {
        let Some(anchor) = build.anchors[index].as_ref() else {
            continue;
        };
        if job.canceled(shared) {
            return Err(p::DspError::Canceled);
        }
        let intent = anchor.view.key().intent();
        let key = next_key(anchor.view.key().dsp(), &job.context);
        let subjob = Job {
            id: job.id,
            role: job.role,
            intent: intent.stamp(),
            processing_intent: intent,
            key: key.clone(),
            profile: anchor.profile.clone(),
            context: job.context.clone(),
            source: None,
        };
        let numerical = super::compile(compiler, &subjob, shared)?;
        let descriptor = c::ProcessingDescriptorKey::new(
            key.clone(),
            intent,
            binding.representation(),
            binding.source_binding(),
        )
        .map_err(|_| p::DspError::IncompatibleState)?;
        let mut coefficients = None;
        let mut gains = None;
        let mut reason = None;
        let payload = match numerical {
            Numerical::Dry => render::ProcessingPrepared::bypassed(descriptor.clone()),
            Numerical::Neutral(proof) => {
                render::ProcessingPrepared::neutral(descriptor.clone(), proof)
            }
            Numerical::Scalar(plan, selection) => {
                let f = EqGainFacts::from_prepared(
                    selection,
                    plan.gain(),
                    &key.source,
                    job.context.header.as_deref(),
                    job.context.expected_policy,
                )
                .map_err(|_| p::DspError::IncompatibleState)?;
                gains = Some(EqGainSnapshot::prepared(key.clone(), f));
                render::ProcessingPrepared::scalar(descriptor.clone(), plan)
            }
            Numerical::Filter(bank, selection) => {
                let geometry = EqCoefficientGeometry::from_compiled(&bank, None);
                coefficients = Some(EqCoefficientSnapshot::candidate(
                    key.clone(),
                    anchor.profile.clone(),
                    geometry,
                ));
                let f = EqGainFacts::from_prepared(
                    selection,
                    bank.gain(),
                    &key.source,
                    job.context.header.as_deref(),
                    job.context.expected_policy,
                )
                .map_err(|_| p::DspError::IncompatibleState)?;
                gains = Some(EqGainSnapshot::prepared(key.clone(), f));
                render::ProcessingPrepared::filtered(descriptor.clone(), bank)
            }
            Numerical::Infeasible(plan, selection, proof) => {
                // The reserved source packet is the only route across R's actual
                // closed first-B-content barrier. No B bytes can precede this
                // payload; the private P proof already matched this exact request.
                reason = Some(match proof.numerical_limit() {
                    p::FilterNumericalLimit::Coefficient => {
                        c::FilterInfeasibilityReason::RoundedCoefficients
                    }
                    p::FilterNumericalLimit::RoundedPoles => {
                        c::FilterInfeasibilityReason::RoundedStability
                    }
                    p::FilterNumericalLimit::Certificate => {
                        c::FilterInfeasibilityReason::BoundCertificate
                    }
                });
                let f = EqGainFacts::from_prepared(
                    selection,
                    plan.gain(),
                    &key.source,
                    job.context.header.as_deref(),
                    job.context.expected_policy,
                )
                .map_err(|_| p::DspError::IncompatibleState)?;
                gains = Some(EqGainSnapshot::prepared(key.clone(), f));
                render::ProcessingPrepared::scalar(descriptor.clone(), plan)
            }
            Numerical::WaitCertificates => {
                drop(replacements);
                drop(records);
                return Ok(Prepared::Blocked(build));
            }
        }
        .map_err(error)?;
        let view = payload.preparation_view();
        if let Some(admission) = job.context.resource_admission.as_ref() {
            admission.observe(&view);
        }
        records[index] = Some(Record {
            key: descriptor,
            profile: anchor.profile.clone(),
            view,
            coefficients,
            gains,
            reason,
        });
        replacements[index] = Some((anchor.view.clone(), payload));
    }
    if job.canceled(shared) {
        return Err(p::DspError::Canceled);
    }
    let sequence = build.sequence;
    let packet = render::ProcessingSourceReplacement::prepare(
        build.reservation,
        facts,
        binding,
        replacements,
    )
    .map_err(error)?;
    Ok(Prepared::Ready(Ready {
        packet,
        records,
        sequence,
    }))
}
impl Owner {
    pub(in crate::application::eq::compiler) fn eq_general_prepare_source(
        &mut self,
        token: c::OperationToken,
    ) -> Result<(), CommandAdmission> {
        let identity = self.eq_runtime.compiler.contexts[1]
            .as_ref()
            .ok_or(CommandAdmission::Invalid)?
            .identity;
        if self.eq_runtime.compiler.general.source.task.is_some() {
            return Err(CommandAdmission::Busy);
        }
        self.eq_runtime.compiler.general.source.task = Some(Task {
            token,
            identity,
            preparing: false,
            ready: None,
            sent: None,
            cancellation: None,
            cancel_requested: false,
            blocked: None,
            retry_after: None,
            canceled: false,
        });
        match self.eq_general_schedule_source() {
            Ok(()) => Ok(()),
            Err(e) => {
                self.eq_runtime.compiler.general.source.task = None;
                Err(e)
            }
        }
    }
    fn eq_general_schedule_source(&mut self) -> Result<(), CommandAdmission> {
        let runtime = &mut self.eq_runtime.compiler;
        let task = runtime
            .general
            .source
            .task
            .as_ref()
            .ok_or(CommandAdmission::Invalid)?;
        if task.canceled || runtime.closed {
            return Err(CommandAdmission::Closed);
        }
        if !runtime.service.as_ref().is_some_and(Service::idle) {
            return Err(CommandAdmission::Busy);
        }
        let context = runtime
            .contexts
            .iter()
            .flatten()
            .find(|c| c.identity == task.identity && !c.retired.load(Ordering::Acquire))
            .cloned()
            .ok_or(CommandAdmission::Invalid)?;
        let incarnation = context.incarnation.ok_or(CommandAdmission::Invalid)?;
        let facts = context
            .conversion
            .as_ref()
            .ok_or(CommandAdmission::Invalid)?;
        if !incarnation.matches(**facts) {
            return Err(CommandAdmission::Invalid);
        }
        let (basis, stamp) = if let Some(basis) = runtime.general.preparation.as_ref() {
            (basis, SourceBasisStamp::Prepared(basis.sequence))
        } else if let Some(basis) = runtime.general.running.as_ref() {
            (basis, SourceBasisStamp::Accepted(basis.sequence))
        } else {
            return Err(CommandAdmission::Busy);
        };
        if task.retry_after == Some(stamp) {
            return Err(CommandAdmission::Busy);
        }
        let mut anchors: [Option<Anchor>; 2] = [None, None];
        for (slot, owner) in anchors.iter_mut().zip(&basis.owners) {
            let Some(owner) = owner else {
                continue;
            };
            if owner.identity == context.identity {
                return Err(CommandAdmission::Busy);
            }
            let view = owner.view.upgrade().ok_or(CommandAdmission::Busy)?;
            let profile = runtime
                .general
                .records
                .iter()
                .flatten()
                .find(|r| Arc::ptr_eq(&r.view, &view))
                .map(|r| r.profile.clone())
                .or_else(|| {
                    runtime
                        .processing_intent
                        .filter(|i| *i == owner.intent)
                        .and(runtime.intent_profile.clone())
                })
                .ok_or(CommandAdmission::Busy)?;
            if !owner.intent.matches_profile(&profile) {
                return Err(CommandAdmission::Invalid);
            }
            *slot = Some(Anchor { view, profile });
        }
        if anchors.iter().all(Option::is_none) {
            return Err(CommandAdmission::Busy);
        }
        let sequence = stamp;
        let reservation = runtime
            .lane
            .as_ref()
            .ok_or(CommandAdmission::Busy)?
            .reserve_processing_source()
            .map_err(|_| CommandAdmission::Busy)?;
        let next = runtime
            .next_job
            .checked_add(1)
            .ok_or(CommandAdmission::Closed)?;
        let intent = runtime.processing_intent.ok_or(CommandAdmission::Busy)?;
        let profile = runtime
            .intent_profile
            .clone()
            .ok_or(CommandAdmission::Busy)?;
        let token = task.token;
        let mut key = context.key(
            token,
            &self.view.eq.saved,
            &profile,
            intent.stamp().revision,
        );
        key.document_revision = intent.stamp().document;
        let job = Job {
            id: c::CompileJobId::new(next).unwrap(),
            role: EqSegmentRole::Successor,
            intent: intent.stamp(),
            processing_intent: intent,
            key: key.clone(),
            profile,
            context,
            source: Some(super::super::SourceBuild::General(Build {
                reservation,
                anchors,
                sequence,
            })),
        };
        runtime.next_job = next;
        runtime.general.source.task.as_mut().unwrap().preparing = true;
        runtime.general.source.task.as_mut().unwrap().retry_after = Some(sequence);
        let retired = self.eq_submit_compiler_job(job);
        debug_assert!(retired.is_empty());
        self.eq_hold_compiler_token(token);
        self.eq_publish_compile(
            key,
            c::DspState::Pending,
            None,
            "Preparing the actual running owners for the successor's own metadata and conversion.",
        );
        Ok(())
    }
    pub(in crate::application::eq::compiler) fn eq_general_source_complete(
        &mut self,
        job: Job,
        prepared: Prepared,
    ) {
        let key = job.key.clone();
        self.eq_runtime
            .compiler
            .service
            .as_mut()
            .unwrap()
            .release(&key);
        let task = self
            .eq_runtime
            .compiler
            .general
            .source
            .task
            .as_mut()
            .filter(|task| task.token == key.token && task.identity == key.identity);
        let Some(task) = task else {
            self.eq_retire_compiler_token(key.token);
            return;
        };
        task.preparing = false;
        if task.canceled {
            self.eq_runtime.compiler.general.source.task = None;
            self.eq_retire_compiler_token(key.token);
            return;
        }
        match prepared {
            Prepared::Ready(ready) => task.ready = Some(ready),
            Prepared::Blocked(build) => {
                let owners = self
                    .eq_runtime
                    .compiler
                    .lane
                    .as_ref()
                    .map_or(0, render::Port::preparation_owners);
                self.eq_runtime
                    .compiler
                    .general
                    .source
                    .task
                    .as_mut()
                    .unwrap()
                    .blocked = Some(Box::new(Blocked { job, build, owners }));
                self.eq_general_wait(c::ProcessingPendingReason::RetiringOwners);
            }
        }
    }
    pub(in crate::application::eq::compiler) fn eq_general_source_job_canceled(
        &mut self,
        token: c::OperationToken,
    ) {
        let runtime = &mut self.eq_runtime.compiler;
        let Some(task) = runtime
            .general
            .source
            .task
            .as_mut()
            .filter(|t| t.token == token && t.preparing)
        else {
            return;
        };
        task.preparing = false;
        if task.canceled
            || runtime.closed
            || !runtime.contexts.iter().flatten().any(|context| {
                context.identity == task.identity && !context.retired.load(Ordering::Acquire)
            })
        {
            runtime.general.source.task = None;
        }
        // Only a new actual accepted basis can retry retained source continuity.
    }
    pub(in crate::application::eq::compiler) fn eq_general_source_job_ended(
        &mut self,
        token: c::OperationToken,
    ) {
        if self
            .eq_runtime
            .compiler
            .general
            .source
            .task
            .as_ref()
            .is_some_and(|t| t.token == token && t.preparing)
        {
            self.eq_runtime.compiler.general.source.task = None;
        }
    }
    pub(super) fn eq_general_source_tick(&mut self) {
        if let Some(task) = self.eq_runtime.compiler.general.source.task.as_mut()
            && (task.canceled || self.eq_runtime.compiler.closed)
            && !task.cancel_requested
            && let Some(ticket) = &task.cancellation
        {
            let _ = ticket.cancel(); // A request only; the original Box is the ACK.
            task.cancel_requested = true;
        }
        if self.eq_runtime.compiler.closed {
            if let Some(task) = self.eq_runtime.compiler.general.source.task.as_mut() {
                task.canceled = true;
                task.ready = None;
                task.blocked = None;
            }
        }
        if let Some(mut returned) = self
            .eq_runtime
            .compiler
            .lane
            .as_mut()
            .and_then(render::Port::take_processing_source_return)
        {
            let pointer = (&*returned as *const render::ProcessingSourceReplacement) as usize;
            let matched = self
                .eq_runtime
                .compiler
                .general
                .source
                .task
                .as_ref()
                .is_some_and(|task| task.sent == Some(pointer));
            if matched {
                let disposition = returned.disposition();
                for unused in returned.take_unused().into_iter().flatten() {
                    let view = unused.preparation_view();
                    let index = self
                        .eq_runtime
                        .compiler
                        .general
                        .records
                        .iter()
                        .position(|r| r.as_ref().is_some_and(|r| Arc::ptr_eq(&r.view, &view)));
                    if let Some(index) = index {
                        let record = self.eq_runtime.compiler.general.records[index]
                            .take()
                            .unwrap();
                        let token = record.key.dsp().token;
                        drop(record);
                        drop(unused);
                        drop(view);
                        self.eq_general_return_token(token);
                    }
                }
                let task = self
                    .eq_runtime
                    .compiler
                    .general
                    .source
                    .task
                    .as_mut()
                    .unwrap();
                task.sent = None;
                task.cancellation = None;
                task.cancel_requested = false;
                let accepted = matches!(disposition,
                    render::ProcessingSourceDisposition::NativeAccepted(span)
                    if span.identity() == task.identity && span.transaction().matches(task.identity));
                let terminal = task.canceled
                    || !matches!(
                        disposition,
                        render::ProcessingSourceDisposition::Rejected(c::DspReason::Stale)
                    );
                if terminal {
                    let task = self.eq_runtime.compiler.general.source.task.take().unwrap();
                    let state = if accepted {
                        c::DspState::Applied
                    } else {
                        c::DspState::Interrupted
                    };
                    let token = task.token;
                    let identity = task.identity;
                    drop(returned); // Original packet release precedes operation release.
                    drop(task); // Includes the final retained cancellation ticket.
                    self.eq_bridge_source_returned(token, identity);
                    self.eq_token_dsp_state(token, state);
                    self.eq_retire_compiler_token(token);
                }
            }
        }
        let runtime = &self.eq_runtime.compiler;
        let Some(task) = runtime.general.source.task.as_ref() else {
            return;
        };
        if task.canceled {
            if !task.preparing && task.sent.is_none() {
                let token = task.token;
                self.eq_runtime.compiler.general.source.task = None;
                self.eq_retire_compiler_token(token);
            }
            return;
        }
        if task.preparing || task.sent.is_some() {
            return;
        }
        if let Some(blocked) = task.blocked.as_ref() {
            if !runtime.service.as_ref().is_some_and(Service::idle) {
                return;
            }
            let owners = runtime
                .lane
                .as_ref()
                .map_or(0, render::Port::preparation_owners);
            if owners >= blocked.owners {
                return;
            }
            let blocked = self
                .eq_runtime
                .compiler
                .general
                .source
                .task
                .as_mut()
                .unwrap()
                .blocked
                .take()
                .unwrap();
            let Blocked { mut job, build, .. } = *blocked;
            if job.canceled(&self.eq_runtime.compiler.service.as_ref().unwrap().shared) {
                let token = job.key.token;
                self.eq_runtime.compiler.general.source.task = None;
                self.eq_retire_compiler_token(token);
                return;
            }
            job.source = Some(super::super::SourceBuild::General(build));
            self.eq_runtime
                .compiler
                .general
                .source
                .task
                .as_mut()
                .unwrap()
                .preparing = true;
            let retired = self.eq_submit_compiler_job(job);
            debug_assert!(retired.is_empty());
            return;
        }
        if task.ready.is_none() {
            let _ = self.eq_general_schedule_source();
            return;
        }
        let ready = self
            .eq_runtime
            .compiler
            .general
            .source
            .task
            .as_mut()
            .unwrap()
            .ready
            .take()
            .unwrap();
        let valid = self.eq_runtime.compiler.contexts.iter().flatten().any(|c| {
            c.identity
                == self
                    .eq_runtime
                    .compiler
                    .general
                    .source
                    .task
                    .as_ref()
                    .unwrap()
                    .identity
                && !c.retired.load(Ordering::Acquire)
        });
        if !valid {
            drop(ready);
            self.eq_runtime
                .compiler
                .general
                .source
                .task
                .as_mut()
                .unwrap()
                .canceled = true;
            return;
        }
        if self
            .eq_runtime
            .compiler
            .general
            .records
            .iter()
            .filter(|r| r.is_none())
            .count()
            < ready.records.iter().flatten().count()
        {
            self.eq_runtime
                .compiler
                .general
                .source
                .task
                .as_mut()
                .unwrap()
                .ready = Some(ready);
            return;
        }
        let Ready {
            packet,
            records,
            sequence,
        } = ready;
        let pointer = (&*packet as *const render::ProcessingSourceReplacement) as usize;
        let cancellation = packet.cancellation_ticket();
        match self
            .eq_runtime
            .compiler
            .lane
            .as_mut()
            .unwrap()
            .submit_processing_source(packet)
        {
            Ok(()) => {
                for record in records.into_iter().flatten() {
                    let index = self
                        .eq_runtime
                        .compiler
                        .general
                        .records
                        .iter()
                        .position(Option::is_none)
                        .unwrap();
                    self.eq_runtime.compiler.general.records[index] = Some(record);
                }
                self.eq_runtime
                    .compiler
                    .general
                    .source
                    .task
                    .as_mut()
                    .unwrap()
                    .sent = Some(pointer);
                let task = self
                    .eq_runtime
                    .compiler
                    .general
                    .source
                    .task
                    .as_mut()
                    .unwrap();
                task.cancellation = Some(cancellation);
                task.cancel_requested = false;
                let (token, identity) = (task.token, task.identity);
                self.eq_bridge_payload_published(token, identity);
                self.eq_runtime
                    .compiler
                    .general
                    .source
                    .task
                    .as_mut()
                    .unwrap()
                    .retry_after = Some(sequence);
            }
            Err(packet) => {
                self.eq_runtime
                    .compiler
                    .general
                    .source
                    .task
                    .as_mut()
                    .unwrap()
                    .ready = Some(Ready {
                    packet,
                    records,
                    sequence,
                })
            }
        }
    }
    pub(in crate::application::eq::compiler) fn eq_general_source_published(
        &self,
        token: c::OperationToken,
        identity: crate::pcm::Identity,
    ) -> bool {
        self.eq_runtime
            .compiler
            .general
            .source
            .task
            .as_ref()
            .is_some_and(|task| {
                task.token == token && task.identity == identity && task.sent.is_some()
            })
    }
    pub(in crate::application::eq::compiler) fn eq_general_cancel_source(
        &mut self,
        epoch: u64,
        source: u64,
    ) {
        let matches = |identity: crate::pcm::Identity| {
            identity.output_epoch == epoch && identity.source_generation == source
        };
        if self
            .eq_runtime
            .compiler
            .general
            .candidate
            .as_ref()
            .is_some_and(|c| matches(c.key.dsp().identity))
        {
            self.eq_general_retire_candidate(c::DspState::Interrupted);
        }
        if self
            .eq_runtime
            .compiler
            .general
            .retry
            .as_ref()
            .is_some_and(|r| matches(r.0.key.identity))
        {
            let (job, _) = self.eq_runtime.compiler.general.retry.take().unwrap();
            let token = job.key.token;
            drop(job);
            self.eq_retire_compiler_token(token);
        }
        if let Some(task) = self
            .eq_runtime
            .compiler
            .general
            .source
            .task
            .as_mut()
            .filter(|t| t.identity.output_epoch == epoch && t.identity.source_generation == source)
        {
            task.canceled = true;
            task.ready = None;
            task.blocked = None;
            if !task.cancel_requested
                && let Some(ticket) = &task.cancellation
            {
                let _ = ticket.cancel();
                task.cancel_requested = true;
            }
        }
    }
    pub(in crate::application::eq::compiler) fn eq_general_source_pending(
        &self,
        epoch: u64,
        source: u64,
    ) -> bool {
        self.eq_runtime
            .compiler
            .general
            .records
            .iter()
            .flatten()
            .any(|record| {
                let identity = record.key.dsp().identity;
                identity.output_epoch == epoch && identity.source_generation == source
            })
            || self
                .eq_runtime
                .compiler
                .general
                .source
                .task
                .as_ref()
                .is_some_and(|t| {
                    t.identity.output_epoch == epoch && t.identity.source_generation == source
                })
    }
    pub(super) fn eq_general_source_retired_epoch(&mut self, epoch: u64) {
        if self
            .eq_runtime
            .compiler
            .general
            .source
            .task
            .as_ref()
            .is_some_and(|t| t.identity.output_epoch == epoch)
        {
            let task = self.eq_runtime.compiler.general.source.task.take().unwrap();
            let token = task.token;
            drop(task);
            self.eq_retire_compiler_token(token);
        }
    }
}
