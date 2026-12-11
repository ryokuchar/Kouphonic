//! Actual independent dry/scalar/filter owner path. The legacy descriptor lane
//! remains separate for historical fixtures; both share the same three permits.
use super::*;
use p::scalar::{ScalarPlan, ScalarRequest};
#[path = "general_source.rs"]
mod source;
pub(super) use source::{
    Build as SourceBuild, Prepared as SourcePrepared, compile as compile_source,
};
pub(super) const SOURCE_WORK_BYTES: usize = source::WORK_BYTES;

pub(super) enum Numerical {
    Dry,
    Neutral(c::PassthroughIntent),
    Scalar(ScalarPlan, c::GainSelection),
    Filter(p::CompiledDsp, c::GainSelection),
    Infeasible(ScalarPlan, c::GainSelection, p::FilterInfeasibilityProof),
    WaitCertificates,
}
struct Candidate {
    key: c::ProcessingDescriptorKey,
    profile: Arc<c::EqProfile>,
    prepared: Box<render::ProcessingPrepared>,
    coefficients: Option<Arc<EqCoefficientSnapshot>>,
    gains: Option<Arc<EqGainSnapshot>>,
    reason: Option<c::FilterInfeasibilityReason>,
    ticket: Option<render::LiveTicket>,
}
struct Record {
    key: c::ProcessingDescriptorKey,
    profile: Arc<c::EqProfile>,
    view: Arc<render::ProcessingPreparationView>,
    coefficients: Option<Arc<EqCoefficientSnapshot>>,
    gains: Option<Arc<EqGainSnapshot>>,
    reason: Option<c::FilterInfeasibilityReason>,
}
struct Sent {
    key: c::ProcessingDescriptorKey,
    ticket: render::LiveTicket,
    prior: c::ProcessingIntent,
    context_revision: NonZeroU64,
}
// These weak references preserve the original render-produced allocation
// identity without pinning a retired numerical owner beyond its permit return.
struct RunningOwner {
    view: std::sync::Weak<render::ProcessingPreparationView>,
    identity: crate::pcm::Identity,
    intent: c::ProcessingIntent,
    representation: c::RepresentationIncarnation,
    source_binding: c::SourceBindingSerial,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceBasisStamp {
    Accepted(NonZeroU64),
    Prepared(NonZeroU64),
}
struct RunningBasis {
    sequence: NonZeroU64,
    owners: [Option<RunningOwner>; 2],
}
#[derive(Default)]
pub(super) struct Runtime {
    candidate: Option<Candidate>,
    records: [Option<Record>; 6],
    sent: Option<Sent>,
    retry: Option<(Job, usize)>,
    watch: Option<u64>,
    turn_sequence: Option<u64>,
    running: Option<RunningBasis>,
    preparation: Option<RunningBasis>,
    source: source::Runtime,
}
impl Runtime {
    #[cfg(test)]
    pub(super) fn prepared_key(&self) -> Option<&c::DspKey> {
        self.candidate.as_ref().map(|candidate| candidate.key.dsp())
    }
    pub(super) fn control_owns(&self, token: c::OperationToken) -> bool {
        self.candidate
            .as_ref()
            .is_some_and(|c| c.key.dsp().token == token)
            || self.retry.as_ref().is_some_and(|r| r.0.key.token == token)
            || self.source.owns(token)
    }
    pub(super) fn owners(&self) -> usize {
        self.records.iter().flatten().count()
    }
    pub(super) fn has_current(&self, identity: crate::pcm::Identity) -> bool {
        self.records
            .iter()
            .flatten()
            .any(|r| r.key.dsp().identity == identity)
    }
    pub(super) fn has_running_other_than(&self, identity: crate::pcm::Identity) -> bool {
        self.preparation
            .as_ref()
            .or(self.running.as_ref())
            .is_some_and(|basis| {
                basis
                    .owners
                    .iter()
                    .flatten()
                    .any(|owner| owner.identity != identity && owner.view.strong_count() != 0)
            })
    }
    pub(super) fn has_running_current(&self, identity: crate::pcm::Identity) -> bool {
        self.running.as_ref().is_some_and(|basis| {
            basis
                .owners
                .iter()
                .flatten()
                .any(|owner| owner.identity == identity && owner.view.strong_count() != 0)
        })
    }
    fn running_predecessor(
        &self,
        context: &EqCompileContext,
        admitted: c::ProcessingIntent,
    ) -> Option<Arc<render::ProcessingPreparationView>> {
        let basis = self.running.as_ref()?;
        let mut owners = basis.owners.iter().flatten();
        let owner = owners.next()?;
        let incarnation = context.incarnation?;
        if owners.next().is_some()
            || owner.identity != context.identity
            || owner.intent != admitted
            || owner.representation != incarnation.representation()
            || owner.source_binding != incarnation.source_binding()
        {
            return None;
        }
        owner.view.upgrade()
    }
    #[cfg(test)]
    pub(super) fn has_pending(&self) -> bool {
        self.candidate.is_some() || self.retry.is_some()
    }
}

pub(super) fn compile(
    compiler: &mut p::DspCompiler,
    job: &Job,
    _shared: &SharedCompiler,
) -> Result<Numerical, p::DspError> {
    if job.processing_intent.bypassed() {
        return Ok(Numerical::Dry);
    }
    if job.profile.is_source_independent_passthrough() {
        let proof = c::PassthroughIntent::new(job.intent, &job.profile)
            .map_err(|_| p::DspError::IncompatibleState)?;
        return Ok(Numerical::Neutral(proof));
    }
    let context = &job.context;
    let profile = &job.profile;
    let selection = crate::metadata::loudness::resolve_gain(
        profile,
        context.captured(),
        context.header.as_deref(),
        context.expected_policy,
    );
    // Decoder-owned mandatory gain is already accounted for by the exact
    // captured header policy. The common scalar/filter compiler applies only
    // the additional resolved host gain; native, numerical, state and resource
    // admission remain necessary before startup or a live commit.
    let gain = p::GainInput {
        requested_db: selection.requested_db,
        peak: selection
            .selected
            .and_then(|s| s.matching_peak)
            .map_or(p::PeakInput::Unknown, |p| p::PeakInput::Matching(p.get())),
    };
    let scalar = ScalarPlan::new(ScalarRequest {
        gain,
        suppress_boosts: profile.suppress_boosts,
        rate: context.rate,
        precision: context.precision,
        matrix: context.matrix,
        basis: context.basis,
    })?;
    if !profile.enabled
        || context.matrix.eq_channels() == 0
        || !profile
            .points
            .as_slice()
            .iter()
            .any(|b| b.gain_db.get() != 0.0 && b.frequency_hz.get() < f64::from(context.rate) * 0.5)
    {
        return Ok(Numerical::Scalar(scalar, selection));
    }
    let mut bands = [p::BandSpec {
        id: 0,
        frequency_hz: 1000.0,
        gain_db: 0.0,
        q: 1.0,
    }; c::MAX_POINTS];
    for (out, point) in bands.iter_mut().zip(profile.points.as_slice()) {
        *out = p::BandSpec {
            id: point.id.get(),
            frequency_hz: point.frequency_hz.get(),
            gain_db: point.gain_db.get(),
            q: point.q.get(),
        };
    }
    let request = p::CompileRequest {
        profile: p::ProfileDspSpec {
            enabled: true,
            bands: &bands[..profile.points.as_slice().len()],
            suppress_boosts: profile.suppress_boosts,
        },
        gain,
        rate: context.rate,
        precision: context.precision,
        matrix: context.matrix,
        basis: context.basis,
        horizon: context.horizon,
    };
    // Job cancellation is also rechecked by the original completion consumer.
    match compiler.prepare_filter(request, || {
        context.retired.load(Ordering::Acquire)
            || context.latest_job.load(Ordering::Acquire) != job.id.get()
    }) {
        p::FilterPreparationOutcome::Ready(bank) => Ok(Numerical::Filter(bank, selection)),
        p::FilterPreparationOutcome::TransientBlocked(_) => Ok(Numerical::WaitCertificates),
        p::FilterPreparationOutcome::FilterInfeasible(proof) if proof.matches_request(&request) => {
            Ok(Numerical::Infeasible(scalar, selection, proof))
        }
        p::FilterPreparationOutcome::FilterInfeasible(_) => Err(p::DspError::Basis),
        p::FilterPreparationOutcome::Failed(error) => Err(error),
    }
}
impl Owner {
    pub(super) fn eq_resource_observe_general_views(
        &self,
        token: &Arc<resource_admission::BridgeAdmission>,
    ) {
        for record in self.eq_runtime.compiler.general.records.iter().flatten() {
            token.observe(&record.view);
        }
        if let Some(candidate) = self.eq_runtime.compiler.general.candidate.as_ref() {
            token.observe(&candidate.prepared.preparation_view());
        }
    }
    pub(super) fn eq_general_bridge_record(
        &self,
        key: &c::DspKey,
        binding: crate::playback::typed_transport::worker::WorkerIncarnation,
    ) -> bool {
        self.eq_runtime
            .compiler
            .general
            .records
            .iter()
            .flatten()
            .any(|record| {
                record.key.dsp() == key
                    && record.key.representation() == binding.representation()
                    && record.key.source_binding() == binding.source_binding()
            })
    }
    pub(super) fn eq_general_bridge_view(
        &self,
        key: &c::DspKey,
    ) -> Option<Arc<render::ProcessingPreparationView>> {
        self.eq_runtime
            .compiler
            .general
            .records
            .iter()
            .flatten()
            .find(|record| record.key.dsp() == key)
            .map(|record| record.view.clone())
    }
    pub(super) fn eq_general_master_matches(&self, incarnation: c::MasterIncarnation) -> bool {
        self.eq_runtime
            .compiler
            .general
            .records
            .iter()
            .flatten()
            .any(|record| {
                record.key.dsp().identity == incarnation.identity()
                    && record.key.dsp().precision == incarnation.precision()
                    && record.key.representation() == incarnation.representation()
                    && record.key.source_binding() == incarnation.source_binding()
            })
    }
    pub(super) fn eq_general_context(&self) -> bool {
        let general = &self.eq_runtime.compiler.general;
        if self.eq_runtime.compiler.bridge.active()
            || general.owners() != 0
            || general.candidate.is_some()
            || general.sent.is_some()
            || general.retry.is_some()
            || general.source.active()
            || general.running.is_some()
        {
            return true;
        }
        self.eq_runtime
            .compiler
            .contexts
            .iter()
            .flatten()
            .any(|c| c.incarnation.is_some())
    }
    pub(super) fn eq_general_complete(&mut self, job: Job, numerical: Numerical) {
        let key = job.key.clone();
        if matches!(&numerical, Numerical::WaitCertificates) {
            let owners = self.eq_runtime.compiler.general.owners()
                + self
                    .eq_runtime
                    .compiler
                    .render_records
                    .iter()
                    .flatten()
                    .count();
            self.eq_runtime
                .compiler
                .service
                .as_mut()
                .unwrap()
                .release(&key);
            if owners == 0 {
                self.eq_publish_compile(key.clone(), c::DspState::Rejected, Some(c::DspReason::ResourceLimit),
                    "Filter preparation has no original certificate owner capable of releasing its blocked capacity.");
                self.eq_retire_compiler_token(key.token);
            } else {
                self.eq_runtime.compiler.general.retry = Some((job, owners));
                self.eq_general_wait(c::ProcessingPendingReason::RetiringOwners);
            }
            return;
        }
        let Some(binding) = job.context.incarnation else {
            return;
        };
        if !job
            .context
            .conversion
            .as_deref()
            .is_some_and(|f| binding.matches(*f))
        {
            return;
        }
        let Ok(descriptor) = c::ProcessingDescriptorKey::new(
            key.clone(),
            job.processing_intent,
            binding.representation(),
            binding.source_binding(),
        ) else {
            return;
        };
        let mut coefficients = None;
        let mut gains = None;
        let mut reason = None;
        let prepared = match numerical {
            Numerical::Dry => render::ProcessingPrepared::bypassed(descriptor.clone()),
            Numerical::Neutral(proof) => {
                render::ProcessingPrepared::neutral(descriptor.clone(), proof)
            }
            Numerical::Scalar(plan, selection) => {
                if let Ok(facts) = EqGainFacts::from_prepared(
                    selection,
                    plan.gain(),
                    &key.source,
                    job.context.header.as_deref(),
                    job.context.expected_policy,
                ) {
                    gains = Some(EqGainSnapshot::prepared(key.clone(), facts));
                }
                render::ProcessingPrepared::scalar(descriptor.clone(), plan)
            }
            Numerical::Filter(bank, selection) => {
                let geometry = EqCoefficientGeometry::from_compiled(
                    &bank,
                    self.eq_runtime.compiler.geometry.as_ref(),
                );
                coefficients = Some(EqCoefficientSnapshot::candidate(
                    key.clone(),
                    job.profile.clone(),
                    geometry.clone(),
                ));
                self.eq_runtime.compiler.geometry = Some(geometry);
                if let Ok(facts) = EqGainFacts::from_prepared(
                    selection,
                    bank.gain(),
                    &key.source,
                    job.context.header.as_deref(),
                    job.context.expected_policy,
                ) {
                    gains = Some(EqGainSnapshot::prepared(key.clone(), facts));
                }
                render::ProcessingPrepared::filtered(descriptor.clone(), bank)
            }
            Numerical::Infeasible(plan, selection, proof) => {
                // This narrow exception is startup-only until T supplies an
                // equally strong B pre-submission observation. Never live.
                let pre_submit = self.eq_startup_receipt_matches(&key)
                    && !self.eq_preflight_matches(&key)
                    && self.view.playback.as_ref().is_some_and(|s| {
                        s.generation == key.identity.output_epoch
                            && s.submitted_content_frames == 0
                            && s.silent_frames == 0
                    })
                    && !self.eq_runtime.compiler.general.has_current(key.identity);
                if !pre_submit {
                    self.eq_runtime
                        .compiler
                        .service
                        .as_mut()
                        .unwrap()
                        .release(&key);
                    self.eq_publish_compile(key.clone(), c::DspState::Rejected, Some(c::DspReason::UnsafeCombination),
                        "The exact filter is numerically infeasible; scalar fallback requires a genuine pre-submission source boundary.");
                    self.eq_restore_unpublished_preflight();
                    self.eq_retire_compiler_token(key.token);
                    return;
                }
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
                if let Ok(facts) = EqGainFacts::from_prepared(
                    selection,
                    plan.gain(),
                    &key.source,
                    job.context.header.as_deref(),
                    job.context.expected_policy,
                ) {
                    gains = Some(EqGainSnapshot::prepared(key.clone(), facts));
                }
                render::ProcessingPrepared::scalar(descriptor.clone(), plan)
            }
            Numerical::WaitCertificates => unreachable!(),
        };
        match prepared {
            Ok(prepared) => {
                let dry = prepared.preparation_view().scalar().is_none()
                    && prepared.preparation_view().numerical().is_none();
                if !descriptor.intent().bypassed() && !dry && gains.is_none() {
                    drop(prepared);
                    self.eq_runtime
                        .compiler
                        .service
                        .as_mut()
                        .unwrap()
                        .release(&key);
                    self.eq_publish_compile(key.clone(), c::DspState::Rejected, Some(c::DspReason::Stale),
                        "Prepared host gain facts do not match the exact captured source/header/numerical result.");
                    self.eq_retire_compiler_token(key.token);
                    return;
                }
                self.eq_general_retire_candidate(c::DspState::Superseded);
                self.view.eq.coefficients.candidate = coefficients.clone();
                if let Some(admission) = job.context.resource_admission.as_ref() {
                    admission.observe(&prepared.preparation_view());
                }
                self.eq_runtime.compiler.general.candidate = Some(Candidate {
                    key: descriptor,
                    profile: job.profile,
                    prepared,
                    coefficients,
                    gains,
                    reason,
                    ticket: None,
                });
                self.eq_publish_compile(key, c::DspState::Prepared, None, "Independent processing payload prepared; native content acceptance is pending.");
            }
            Err(error) => {
                self.eq_runtime
                    .compiler
                    .service
                    .as_mut()
                    .unwrap()
                    .release(&key);
                self.eq_publish_compile(
                    key.clone(),
                    c::DspState::Rejected,
                    Some(c::DspReason::Stale),
                    &format!("Processing payload refused: {error:?}"),
                );
                self.eq_retire_compiler_token(key.token);
            }
        }
    }
    pub(super) fn eq_general_retire_candidate(&mut self, state: c::DspState) {
        if let Some(candidate) = self.eq_runtime.compiler.general.candidate.take() {
            let key = candidate.key.dsp().clone();
            if let Some(ticket) = &candidate.ticket {
                ticket.invalidate();
            }
            let ticket = candidate.ticket.clone();
            drop(candidate);
            if let Some(ticket) = ticket {
                ticket.release_after_original_return();
            }
            if let Some(service) = self.eq_runtime.compiler.service.as_mut() {
                service.release(&key);
            }
            self.eq_token_dsp_state(key.token, state);
            self.eq_retire_compiler_token(key.token);
        }
    }
    pub(super) fn eq_general_retire_preflight(&mut self, token: c::OperationToken) {
        self.eq_bridge_cancel_token(token);
        if self
            .eq_runtime
            .compiler
            .general
            .candidate
            .as_ref()
            .is_some_and(|c| c.key.dsp().token == token)
        {
            self.eq_general_retire_candidate(c::DspState::Superseded);
        }
        if self
            .eq_runtime
            .compiler
            .general
            .retry
            .as_ref()
            .is_some_and(|r| r.0.key.token == token)
        {
            self.eq_runtime.compiler.general.retry.take();
            self.eq_retire_compiler_token(token);
        }
    }
    fn eq_general_wait(&mut self, reason: c::ProcessingPendingReason) {
        let runtime = &mut self.eq_runtime.compiler;
        let Some(lane) = runtime.lane.as_ref() else {
            return;
        };
        let sequence = runtime
            .general
            .turn_sequence
            .unwrap_or_else(|| lane.progress().snapshot());
        runtime.general.watch = Some(sequence);
        lane.progress().subscribe(sequence);
        let key = runtime
            .general
            .candidate
            .as_ref()
            .map(|c| c.key.dsp())
            .or_else(|| runtime.general.retry.as_ref().map(|r| &r.0.key));
        if let Some(key) = key {
            self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                token: key.token,
                document: key.document_revision,
                phase: c::ProcessingOperationPhase::PendingUnsent {
                    reason,
                    watch: c::ProcessingProgressWatch {
                        kind: match reason {
                            c::ProcessingPendingReason::PublicationCapacity => {
                                c::ProcessingProgressKind::PublicationCapacity
                            }
                            c::ProcessingPendingReason::TransitionInProgress => {
                                c::ProcessingProgressKind::TransitionSettled
                            }
                            _ => c::ProcessingProgressKind::OwnerReturn,
                        },
                        sequence,
                    },
                },
            });
        }
    }
    fn eq_general_running_basis(&mut self) {
        if let Some(basis) = self
            .eq_runtime
            .compiler
            .lane
            .as_mut()
            .and_then(render::Port::take_preparation_basis)
        {
            let worker = match basis.evidence {
                render::ProcessingPreparationEvidence::InitialPrepared(worker) => Some(worker),
                render::ProcessingPreparationEvidence::Frozen {
                    transaction,
                    worker,
                } => transaction.matches(worker.identity()).then_some(worker),
            };
            if let Some(worker) = worker
                && self.eq_runtime.compiler.lane_epoch.map(NonZeroU64::get)
                    == Some(worker.identity().output_epoch)
                && self
                    .eq_runtime
                    .compiler
                    .general
                    .preparation
                    .as_ref()
                    .is_none_or(|old| old.sequence < basis.sequence)
                && basis.owners.iter().flatten().all(|owner| {
                    owner.identity == worker.identity()
                        && owner.representation == worker.representation()
                        && owner.source_binding == worker.source_binding()
                        && owner.identity == owner.view.key().dsp().identity
                        && owner.intent == owner.view.key().intent()
                        && owner.mode == owner.view.mode()
                })
            {
                self.eq_runtime.compiler.general.preparation = Some(RunningBasis {
                    sequence: basis.sequence,
                    owners: basis.owners.map(|owner| {
                        owner.map(|owner| RunningOwner {
                            view: Arc::downgrade(&owner.view),
                            identity: owner.identity,
                            intent: owner.intent,
                            representation: owner.representation,
                            source_binding: owner.source_binding,
                        })
                    }),
                });
            }
        }
        let Some(basis) = self
            .eq_runtime
            .compiler
            .lane
            .as_mut()
            .and_then(render::Port::take_processing_basis)
        else {
            return;
        };
        let runtime = &mut self.eq_runtime.compiler;
        if runtime.lane_epoch != Some(basis.transaction.output_epoch())
            || runtime
                .general
                .running
                .as_ref()
                .is_some_and(|old| old.sequence >= basis.sequence)
            || basis.owners.iter().flatten().any(|owner| {
                !basis.transaction.matches(owner.identity)
                    || owner.identity != owner.view.key().dsp().identity
                    || owner.intent != owner.view.key().intent()
                    || owner.mode != owner.view.mode()
            })
        {
            return;
        }
        runtime.general.running = Some(RunningBasis {
            sequence: basis.sequence,
            owners: basis.owners.map(|owner| {
                owner.map(|owner| RunningOwner {
                    view: Arc::downgrade(&owner.view),
                    identity: owner.identity,
                    intent: owner.intent,
                    representation: owner.representation,
                    source_binding: owner.source_binding,
                })
            }),
        });
        // Actual allocation owners retain the strong views. A's observation
        // cannot keep a bank alive after its physical descriptor permit returns.
    }
    pub(super) fn eq_general_tick(&mut self) {
        if let Some(lane) = &self.eq_runtime.compiler.lane {
            let sequence = lane.progress().snapshot();
            lane.progress().subscribe(sequence);
            self.eq_runtime.compiler.general.watch = Some(sequence);
        }
        self.eq_processing_replies();
        self.eq_general_running_basis();
        self.eq_general_source_tick();
        for _ in 0..4 {
            let Some(returned) = self
                .eq_runtime
                .compiler
                .lane
                .as_mut()
                .and_then(render::Port::take_processing_return)
            else {
                break;
            };
            self.eq_processing_replies();
            let view = returned.prepared.preparation_view();
            let index = self
                .eq_runtime
                .compiler
                .general
                .records
                .iter()
                .position(|r| {
                    r.as_ref()
                        .is_some_and(|r| r.key == *view.key() && Arc::ptr_eq(&r.view, &view))
                });
            if let Some(index) = index {
                let record = self.eq_runtime.compiler.general.records[index]
                    .take()
                    .unwrap();
                let key = record.key.dsp().clone();
                drop(record);
                drop(returned);
                self.eq_bridge_descriptor_returned(&view);
                drop(view);
                self.eq_general_return_token(key.token);
            }
        }
        if let Some(sequence) = self.eq_runtime.compiler.general.watch.take()
            && let Some(lane) = &self.eq_runtime.compiler.lane
        {
            lane.progress().acknowledge(sequence);
        }
        if self.eq_runtime.compiler.closed || self.shared.closing.load(Ordering::Acquire) {
            self.eq_general_retire_candidate(c::DspState::Interrupted);
            if let Some((job, _)) = self.eq_runtime.compiler.general.retry.take() {
                self.eq_retire_compiler_token(job.key.token);
            }
            return;
        }
        self.eq_general_commit();
        self.eq_bridge_publish_tick();
        self.eq_runtime.compiler.general.turn_sequence = self
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .map(|l| l.progress().snapshot());
        let owners = self.eq_runtime.compiler.general.owners()
            + self
                .eq_runtime
                .compiler
                .render_records
                .iter()
                .flatten()
                .count();
        if self
            .eq_runtime
            .compiler
            .general
            .retry
            .as_ref()
            .is_some_and(|(_, old)| owners < *old)
        {
            let (job, _) = self.eq_runtime.compiler.general.retry.take().unwrap();
            if !job.canceled(&self.eq_runtime.compiler.service.as_ref().unwrap().shared) {
                let old = self
                    .eq_runtime
                    .compiler
                    .service
                    .as_mut()
                    .unwrap()
                    .submit(job);
                for key in old {
                    self.eq_retire_compiler_token(key.token);
                }
            } else {
                self.eq_retire_compiler_token(job.key.token);
            }
        }
        let Some(candidate) = self.eq_runtime.compiler.general.candidate.as_ref() else {
            return;
        };
        #[cfg(test)]
        if let Some(scenario) = &self.eq_runtime.compiler.startup_scenario
            && scenario.hold_publication.load(Ordering::Acquire)
            && !self.shared.closing.load(Ordering::Acquire)
        {
            scenario.note(crate::application::startup_probe::PUBLICATION_HELD);
            return;
        }
        let key = candidate.key.dsp().clone();
        if self.eq_runtime.compiler.closed {
            self.eq_general_retire_candidate(c::DspState::Interrupted);
            return;
        }
        let context_revision = self
            .eq_runtime
            .compiler
            .contexts
            .iter()
            .flatten()
            .find(|c| c.identity == key.identity && !c.retired.load(Ordering::Acquire))
            .map(|c| c.revision);
        if context_revision.is_none() {
            self.eq_general_retire_candidate(c::DspState::Interrupted);
            return;
        }
        let Some(snapshot) = self.view.playback.as_ref() else {
            return;
        };
        let dry = candidate.prepared.preparation_view().scalar().is_none()
            && candidate.prepared.preparation_view().numerical().is_none();
        let native = self.eq_factual_payload_contexts(snapshot, &candidate.key, dry);
        if native.is_err() {
            return;
        }
        if self
            .eq_runtime
            .compiler
            .general
            .candidate
            .as_ref()
            .is_some_and(|c| c.reason.is_some())
            && (snapshot.submitted_content_frames != 0 || snapshot.silent_frames != 0)
        {
            self.eq_general_retire_candidate(c::DspState::Rejected);
            self.eq_refuse_initial_dsp(
                NonZeroU64::new(key.identity.output_epoch).unwrap(),
                c::DspReason::Stale,
            );
            return;
        }
        if owners >= 3 {
            self.eq_general_wait(c::ProcessingPendingReason::RetiringOwners);
            return;
        }
        let live = self.eq_preflight_matches(&key);
        let mut ticket = self
            .eq_runtime
            .compiler
            .general
            .candidate
            .as_ref()
            .and_then(|c| c.ticket.clone());
        if live && ticket.is_none() {
            if self.eq_runtime.compiler.general.sent.is_some() {
                self.eq_general_wait(c::ProcessingPendingReason::TransitionInProgress);
                return;
            }
            let predecessor = self.eq_runtime.compiler.contexts[0]
                .as_ref()
                .zip(self.eq_runtime.compiler.processing_intent)
                .and_then(|(context, intent)| {
                    self.eq_runtime
                        .compiler
                        .general
                        .running_predecessor(context, intent)
                });
            let Some(predecessor) = predecessor else {
                self.eq_general_wait(c::ProcessingPendingReason::TransitionInProgress);
                return;
            };
            let reservation = self
                .eq_runtime
                .compiler
                .general
                .candidate
                .as_mut()
                .unwrap()
                .prepared
                .reserve_live(&self.shared.eq_live_fence, predecessor);
            match reservation {
                Ok(t) => {
                    self.eq_runtime
                        .compiler
                        .general
                        .candidate
                        .as_mut()
                        .unwrap()
                        .ticket = Some(t.clone());
                    ticket = Some(t);
                }
                Err(crate::playback::typed_transport::Error::Busy) => {
                    self.eq_general_wait(c::ProcessingPendingReason::RetiringOwners);
                    return;
                }
                Err(_) => {
                    self.eq_restore_unpublished_preflight();
                    self.eq_general_retire_candidate(c::DspState::Saved);
                    self.eq_defer_saved(key.token, Some(c::LiveDeferralReason::Unqualified));
                    return;
                }
            }
        }
        if !live && !self.eq_publish_intent() {
            self.eq_general_wait(c::ProcessingPendingReason::PublicationCapacity);
            return;
        }
        let startup = self
            .eq_runtime
            .compiler
            .general
            .candidate
            .as_ref()
            .is_some_and(|c| self.eq_startup_processing_matches(&c.key));
        // Close publishes its fence under this same lock. Serialize only the
        // intent installation and bounded payload transfer with that fence.
        let shared = self.shared.clone();
        let publication = shared.active_boundary.lock().unwrap_or_else(|e| e.into_inner());
        if shared.closing.load(Ordering::Acquire) {
            drop(publication);
            self.eq_general_retire_candidate(c::DspState::Interrupted);
            return;
        }
        if startup {
            let intent = self
                .eq_runtime
                .compiler
                .general
                .candidate
                .as_ref()
                .unwrap()
                .key
                .intent();
            if self
                .eq_runtime
                .compiler
                .lane
                .as_mut()
                .unwrap()
                .install_initial_processing_intent(intent)
                .is_err()
            {
                drop(publication);
                self.eq_general_wait(c::ProcessingPendingReason::PublicationCapacity);
                return;
            }
        }
        let candidate = self.eq_runtime.compiler.general.candidate.take().unwrap();
        let Candidate {
            key: descriptor,
            profile,
            prepared,
            coefficients,
            gains,
            reason,
            ticket: _,
        } = candidate;
        let view = prepared.preparation_view();
        let submitted = self
            .eq_runtime
            .compiler
            .lane
            .as_mut()
            .unwrap()
            .submit_processing(prepared);
        drop(publication);
        match submitted {
            Ok(()) => {
                let index = self
                    .eq_runtime
                    .compiler
                    .general
                    .records
                    .iter()
                    .position(Option::is_none)
                    .unwrap();
                self.eq_runtime.compiler.general.records[index] = Some(Record {
                    key: descriptor.clone(),
                    profile,
                    view,
                    coefficients,
                    gains,
                    reason,
                });
                self.eq_runtime
                    .compiler
                    .service
                    .as_mut()
                    .unwrap()
                    .release(&key);
                if let Some(ticket) = ticket {
                    let context_revision = context_revision.unwrap();
                    self.eq_runtime.compiler.general.sent = Some(Sent {
                        key: descriptor,
                        ticket,
                        prior: self.eq_runtime.compiler.processing_intent.unwrap(),
                        context_revision,
                    });
                } else {
                    if startup
                        && let Some(attempt) = self.eq_runtime.compiler.startup_attempt.as_mut()
                    {
                        attempt.phase = activation::StartupPhase::Submitted(key.token);
                        #[cfg(test)]
                        if let Some(scenario) = &self.eq_runtime.compiler.startup_scenario
                            && scenario.enabled
                        {
                            scenario.bind(&key).expect("one original startup submission per output");
                            scenario.note(crate::application::startup_probe::SUBMITTED);
                        }
                    }
                    // Original queue acceptance ends preparation. This is still
                    // not a successful content write or an Applied observation.
                    self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                        token: key.token,
                        document: key.document_revision,
                        phase: c::ProcessingOperationPhase::AwaitingWrite,
                    });
                }
                self.eq_bridge_payload_published(key.token, key.identity);
                self.eq_bridge_publish_tick();
                if let Some(slot) = self
                    .shared
                    .eq
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .slots
                    .iter_mut()
                    .flatten()
                    .find(|s| s.status.token == key.token)
                {
                    slot.pipeline_owner = PipelineOwner::Render;
                }
            }
            Err(prepared) => {
                self.eq_runtime.compiler.general.candidate = Some(Candidate {
                    key: descriptor,
                    profile,
                    prepared,
                    coefficients,
                    gains,
                    reason,
                    ticket,
                });
                self.eq_general_wait(c::ProcessingPendingReason::PublicationCapacity);
            }
        }
    }
    fn eq_general_commit(&mut self) {
        let Some(sent) = self.eq_runtime.compiler.general.sent.as_ref() else {
            return;
        };
        let phase = sent.ticket.phase();
        if phase == render::LivePhase::Consumed {
            self.eq_runtime
                .compiler
                .general
                .sent
                .take()
                .unwrap()
                .ticket
                .release();
            return;
        }
        if phase != render::LivePhase::Granted {
            return;
        }
        let key = sent.key.dsp().clone();
        let ticket = sent.ticket.clone();
        let prior = sent.prior;
        let revision = sent.context_revision;
        let shared = self.shared.clone();
        let Ok(commands) = shared.commands.try_lock() else {
            return;
        };
        let Ok(mailbox) = shared.eq.try_lock() else {
            return;
        };
        let Ok(settings) = shared.metadata_save.try_lock() else {
            return;
        };
        let current = !shared.closing.load(Ordering::Acquire)
            && !mailbox.uncertain
            && mailbox.latest_token == key.token.get()
            && !settings.reserved
            && settings.pending.is_none()
            && !commands.iter().any(|(_, c)| c.affects_live_eq())
            && self.view.eq.saved.revision == key.document_revision
            && self.eq_preflight_matches(&key)
            && self.eq_runtime.compiler.processing_intent == Some(prior)
            && self.eq_runtime.compiler.contexts[0]
                .as_ref()
                .is_some_and(|c| {
                    c.identity == key.identity
                        && c.revision == revision
                        && !c.retired.load(Ordering::Acquire)
                });
        if !current {
            ticket.invalidate();
            return;
        }
        let Some(commit) = ticket.grant().and_then(|g| g.commit()) else {
            return;
        };
        self.eq_accept_general_preflight(&key, &commit, &ticket);
    }
    fn eq_general_return_token(&mut self, token: c::OperationToken) {
        self.eq_preflight_original_returned(token);
        if self
            .eq_runtime
            .compiler
            .general
            .sent
            .as_ref()
            .is_some_and(|s| s.key.dsp().token == token)
        {
            self.eq_runtime
                .compiler
                .general
                .sent
                .take()
                .unwrap()
                .ticket
                .release_after_original_return();
        }
        let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = mailbox
            .slots
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.status.token == token))
        {
            let slot = mailbox.slots[index].as_mut().unwrap();
            let desire = self.eq_preflight_owns_token(token);
            let rendered = self
                .eq_runtime
                .compiler
                .general
                .records
                .iter()
                .flatten()
                .any(|r| r.key.dsp().token == token);
            let control = self.eq_runtime.compiler.bridge.owns(token)
                || self.eq_runtime.compiler.general.source.owns(token);
            slot.pipeline_owner = if rendered {
                PipelineOwner::Render
            } else if desire || control {
                PipelineOwner::Compiler
            } else {
                PipelineOwner::None
            };
            slot.status.owners_pending = desire || rendered || control;
            if !desire && !rendered && !control && slot.ui_observed && slot.status.phase.terminal()
            {
                mailbox.slots[index].take();
            }
        }
    }
    pub(super) fn eq_general_retired_epoch(&mut self, epoch: u64) {
        self.eq_general_source_retired_epoch(epoch);
        if self
            .eq_runtime
            .compiler
            .lane_epoch
            .is_none_or(|current| current.get() == epoch)
        {
            self.eq_runtime.compiler.general.running = None;
            self.eq_runtime.compiler.general.preparation = None;
        }
        if self
            .eq_runtime
            .compiler
            .general
            .candidate
            .as_ref()
            .is_some_and(|c| c.key.dsp().identity.output_epoch == epoch)
        {
            self.eq_general_retire_candidate(c::DspState::Interrupted);
        }
        if self
            .eq_runtime
            .compiler
            .general
            .retry
            .as_ref()
            .is_some_and(|r| r.0.key.identity.output_epoch == epoch)
        {
            let (job, _) = self.eq_runtime.compiler.general.retry.take().unwrap();
            self.eq_retire_compiler_token(job.key.token);
        }
        for index in 0..6 {
            if self.eq_runtime.compiler.general.records[index]
                .as_ref()
                .is_some_and(|r| r.key.dsp().identity.output_epoch == epoch)
            {
                let record = self.eq_runtime.compiler.general.records[index]
                    .take()
                    .unwrap();
                let token = record.key.dsp().token;
                drop(record);
                self.eq_general_return_token(token);
            }
        }
    }
    pub(super) fn eq_general_processing_write(
        &mut self,
        observation: c::ProcessingWriteObservation,
    ) -> bool {
        let Some(record) = self
            .eq_runtime
            .compiler
            .general
            .records
            .iter()
            .flatten()
            .find(|r| {
                r.key.intent() == observation.intent()
                    && r.key.dsp().identity == observation.content().identity()
                    && r.key.representation() == observation.representation()
                    && r.key.source_binding() == observation.source_binding()
                    && r.view.mode() == observation.phase().target()
            })
        else {
            return false;
        };
        if self.view.eq.processing_applied.is_some_and(|old| {
            old.content().transaction().output_epoch()
                > observation.content().transaction().output_epoch()
                || (old.content().transaction().output_epoch()
                    == observation.content().transaction().output_epoch()
                    && old.content().physical().end().unwrap_or(u64::MAX)
                        >= observation.content().physical().end().unwrap_or(0))
        }) {
            return true;
        }
        let key = record.key.dsp().clone();
        let span = c::AcceptedOutputSpan {
            output_epoch: observation.content().transaction().output_epoch(),
            span: observation.content().content_output(),
        };
        self.view.eq.processing_applied = Some(observation);
        self.view.eq.processing_applied_key = Some(Arc::new(key.clone()));
        self.view.eq.filter_infeasibility = record.reason;
        if let c::ProcessingSpanPhase::SettledNewOnly(mode) = observation.phase() {
            self.view.eq.applied = if mode == c::ProcessingMode::Filtered {
                Some(Arc::new(c::AppliedProfileSnapshot {
                    profile: record.profile.as_ref().clone(),
                    key: key.clone(),
                    accepted_span: span,
                }))
            } else {
                None
            };
            self.view.eq.coefficients.applied = record
                .coefficients
                .as_ref()
                .and_then(|c| c.accepted_for(&key, span).ok());
            if let Some(gains) = &record.gains {
                let _ = self
                    .view
                    .eq
                    .gains
                    .rebind_applied(key.clone(), gains.facts().clone(), span);
            } else if let Some(old) = self.view.eq.gains.applied().map(|g| g.key().clone()) {
                self.view.eq.gains.clear_applied(&old);
            }
            self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                token: key.token,
                document: key.document_revision,
                phase: c::ProcessingOperationPhase::Applied,
            });
            self.eq_deferred_applied(&key);
            self.eq_startup_applied(&key);
        } else {
            self.view.eq.coefficients.applied = None;
            self.view.eq.processing_operation = Some(c::ProcessingOperationObservation {
                token: key.token,
                document: key.document_revision,
                phase: c::ProcessingOperationPhase::AwaitingWrite,
            });
        }
        self.eq_bridge_observe_write(observation);
        self.eq_startup_content_written(observation);
        true
    }
}
