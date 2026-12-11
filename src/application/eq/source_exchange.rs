//! Source-specific scalar preparation on the one existing compiler owner.
//! Immutable numerical owners and effective source bindings stay independent.
use super::*;

// Extra fixed/temporary numerical layouts; shared captures/profile/certificate
// heaps and thread stack remain caller aggregate charges, as for profile work.
pub(super) const WORK_BYTES: usize = 2 * std::mem::size_of::<p::CompiledDsp>()
    + 3 * std::mem::size_of::<render::SourceProfileEntry>()
    + 3 * std::mem::size_of::<render::SourcePairEntry>()
    + std::mem::size_of::<render::SourceExchangePacket>()
    // Three pending-or-sent source facts coexist with the old render records.
    // Source keys/diagnostics own bounded heaps; Arc control blocks and the
    // factory's transient selection/diagnostic copy are charged separately.
    // One current display candidate can additionally overlap these three facts.
    + 4 * (std::mem::size_of::<EqGainSnapshot>() + 2 * std::mem::size_of::<usize>()
        + c::MAX_OBJECT_KEY_BYTES + 4 * std::mem::size_of::<c::LoudnessReason>())
    + std::mem::size_of::<EqGainFacts>()
    + 8 * std::mem::size_of::<c::LoudnessReason>();

pub(super) struct Anchor {
    processing_intent: c::ProcessingIntent,
    profile: Arc<c::EqProfile>,
    preparation: Arc<render::PreparationView>,
}
pub(super) struct Build {
    permit: render::SourceExchangePermit,
    request: render::SourceExchangeRequest,
    basis: render::SourceBasis,
    anchors: [Option<Anchor>; 3],
}
struct Pending {
    key: c::DspKey,
    packet: Box<render::SourceExchangePacket>,
    gains: [Option<Arc<EqGainSnapshot>>; 3],
}
struct Sent {
    key: c::DspKey,
    request: render::SourceExchangeRequest,
    epoch: NonZeroU64,
    bindings: [Option<c::DspKey>; 3],
    gains: [Option<Arc<EqGainSnapshot>>; 3],
    intent: c::IntentStamp,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Attempt {
    basis: render::SourceBasis,
    identity: crate::pcm::Identity,
    revision: NonZeroU64,
}
struct Coverage {
    identity: crate::pcm::Identity,
    intent: c::IntentStamp,
    owners: [Option<c::DescriptorOwner>; 3],
}
#[derive(Default)]
pub(super) struct Runtime {
    basis: Option<render::SourceBasis>,
    next_serial: u64,
    ready: Option<Pending>,
    sent: Option<Sent>,
    active: Option<(NonZeroU64, c::SourceBindingSerial)>,
    coverage: Option<Coverage>,
    watch: Option<(crate::pcm::Identity, NonZeroU64)>,
    attempted: Option<Attempt>,
}
impl Runtime {
    pub(super) fn owns(&self, token: c::OperationToken) -> bool {
        self.ready.as_ref().is_some_and(|p| p.key.token == token)
            || self.sent.as_ref().is_some_and(|p| p.key.token == token)
    }
    pub(super) fn ordinary_pending_key(&self) -> Option<&c::DspKey> {
        self.ready.as_ref().map(|pending| &pending.key)
    }
    pub(super) fn ordinary_pending(&self) -> Option<&render::SourceExchangePacket> {
        self.ready.as_ref().map(|pending| &*pending.packet)
    }
    pub(super) fn live_stable(&self, key: &c::DspKey, intent: Option<c::IntentStamp>) -> bool {
        if self.ready.is_some() || self.sent.is_some() {
            return false;
        }
        match self.active {
            None => self.watch.is_none(),
            Some((epoch, serial)) => {
                self.basis.is_some_and(|b| {
                    b.output_epoch == epoch
                        && b.binding == Some(serial)
                        && b.source == key.identity
                        && Some(b.latest) == intent
                }) && self
                    .coverage
                    .as_ref()
                    .is_some_and(|c| c.identity == key.identity)
            }
        }
    }
    pub(super) fn live_binding(&self) -> Option<c::SourceBindingSerial> {
        self.active.map(|(_, s)| s)
    }
    pub(super) fn has_ready(&self) -> bool {
        self.ready.is_some()
    }
}
#[cfg(test)]
impl Runtime {
    pub(super) fn probe_idle(&self) -> bool {
        self.ready.is_none() && self.sent.is_none() && self.active.is_none() && self.watch.is_none()
    }
    pub(super) fn basis(&self) -> Option<render::SourceBasis> {
        self.basis
    }
    pub(super) fn ready(&self) -> Option<&render::SourceExchangePacket> {
        self.ready.as_ref().map(|p| &*p.packet)
    }
    pub(super) fn submitted(&self) -> Option<render::SourceExchangeRequest> {
        self.sent.as_ref().map(|s| s.request)
    }
}

fn owners(basis: render::SourceBasis) -> [Option<c::DescriptorOwner>; 3] {
    [basis.running[0], basis.running[1], basis.pending]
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
fn map_error(error: crate::playback::typed_transport::Error) -> p::DspError {
    match error {
        crate::playback::typed_transport::Error::Dsp(error) => error,
        crate::playback::typed_transport::Error::Canceled => p::DspError::Canceled,
        _ => p::DspError::IncompatibleState,
    }
}
pub(super) fn compile(
    compiler: &mut p::DspCompiler,
    job: &Job,
    build: Build,
    shared: &SharedCompiler,
) -> Result<Box<render::SourceExchangePacket>, p::DspError> {
    let mut entries: [Option<render::SourceProfileEntry>; 3] = Default::default();
    let mut pairs: [Option<render::SourcePairEntry>; 3] = Default::default();
    // One B numerical descriptor at a time for entries; no Prepared/view/state.
    for (slot, anchor) in entries.iter_mut().zip(&build.anchors) {
        let Some(anchor) = anchor else { continue };
        if job.canceled(shared) {
            return Err(p::DspError::Canceled);
        }
        let (compiled, selection) = compile_profile_processing(
            compiler,
            &anchor.profile,
            &job.context,
            anchor.processing_intent.bypassed(),
            || job.canceled(shared),
        )?;
        let key = next_key(anchor.preparation.key(), &job.context);
        let running = build
            .basis
            .running
            .iter()
            .flatten()
            .map(|owner| {
                build
                    .anchors
                    .iter()
                    .flatten()
                    .find(|a| c::DescriptorOwner::from_key(a.preparation.key()) == *owner)
                    .unwrap()
                    .preparation
                    .key()
                    .clone()
            })
            .collect();
        let readiness = c::SuccessorDspReadiness {
            source: key.source.clone(),
            identity: key.identity,
            metadata_revision: key.metadata_revision,
            header_policy: key.header_policy,
            running: c::BoundedVec::new(running).map_err(|_| p::DspError::IncompatibleState)?,
            latest_desired_revision: build.basis.latest.revision,
            target: anchor.profile.target_loudness,
            eq_channels: compiled.eq_channels(),
            compatibility_revision: job.context.revision,
        };
        *slot = Some(
            render::SourceProfileEntry::prepare(
                &anchor.preparation,
                key,
                selection,
                readiness,
                &compiled,
            )
            .map_err(map_error)?,
        );
    }
    // Recompile unordered pairs sequentially with the existing certificate cache.
    // At most two temporary descriptors coexist, including all three-owner cases.
    let mut pair = 0;
    for i in 0..3 {
        for j in i + 1..3 {
            let (Some(a), Some(b)) = (&build.anchors[i], &build.anchors[j]) else {
                continue;
            };
            if job.canceled(shared) {
                return Err(p::DspError::Canceled);
            }
            let (first, _) = compile_profile_processing(
                compiler,
                &a.profile,
                &job.context,
                a.processing_intent.bypassed(),
                || job.canceled(shared),
            )?;
            let (second, _) = compile_profile_processing(
                compiler,
                &b.profile,
                &job.context,
                b.processing_intent.bypassed(),
                || job.canceled(shared),
            )?;
            pairs[pair] = Some(
                render::SourcePairEntry::prepare(
                    entries[i].as_ref().unwrap(),
                    &first,
                    entries[j].as_ref().unwrap(),
                    &second,
                )
                .map_err(map_error)?,
            );
            pair += 1;
        }
    }
    if job.canceled(shared) {
        return Err(p::DspError::Canceled);
    }
    render::SourceExchangePacket::prepare(build.permit, build.request, build.basis, entries, pairs)
        .map_err(map_error)
}

impl Owner {
    pub(super) fn eq_prepare_source(
        &mut self,
        token: c::OperationToken,
    ) -> Result<(), CommandAdmission> {
        self.eq_prepare_source_for(token, EqSegmentRole::Successor)
    }
    fn eq_prepare_source_for(
        &mut self,
        token: c::OperationToken,
        role: EqSegmentRole,
    ) -> Result<(), CommandAdmission> {
        if self.eq_runtime.compiler.contexts[role.index()]
            .as_ref()
            .is_some_and(|context| self.eq_candidate_cleanup_matches(context.identity))
        {
            return Err(CommandAdmission::Invalid);
        }
        self.eq_source_replies();
        let runtime = &mut self.eq_runtime.compiler;
        if runtime.source.ready.is_some() || runtime.source.sent.is_some() {
            return Err(CommandAdmission::Busy);
        }
        let basis = runtime.source.basis.ok_or(CommandAdmission::Busy)?;
        if runtime.intent != Some(basis.latest) || runtime.lane_epoch != Some(basis.output_epoch) {
            return Err(CommandAdmission::Busy);
        }
        let context = runtime.contexts[role.index()]
            .clone()
            .ok_or(CommandAdmission::Invalid)?;
        if context.identity.output_epoch != basis.output_epoch.get()
            || context.retired.load(Ordering::Acquire)
        {
            return Err(CommandAdmission::Invalid);
        }
        let mut anchors: [Option<Anchor>; 3] = Default::default();
        for (slot, owner) in anchors.iter_mut().zip(owners(basis)) {
            let Some(owner) = owner else { continue };
            let record = runtime
                .render_records
                .iter()
                .flatten()
                .find(|r| c::DescriptorOwner::from_key(&r.key) == owner)
                .ok_or(CommandAdmission::Busy)?;
            if record
                .binding
                .as_ref()
                .map_or(&record.key, |b| &b.key)
                .identity
                != basis.source
                || record
                    .binding
                    .as_ref()
                    .is_some_and(|b| Some(b.serial) != basis.binding)
            {
                return Err(CommandAdmission::Busy);
            }
            *slot = Some(Anchor {
                processing_intent: record.processing_intent,
                profile: record.profile.clone(),
                preparation: record.preparation.clone(),
            });
        }
        let permit = runtime
            .lane
            .as_ref()
            .ok_or(CommandAdmission::Busy)?
            .reserve_source_exchange()
            .map_err(|_| CommandAdmission::Busy)?;
        let next_job = runtime
            .next_job
            .checked_add(1)
            .ok_or(CommandAdmission::Closed)?;
        let next_serial = runtime
            .source
            .next_serial
            .max(basis.binding.map_or(0, |s| s.get()))
            .checked_add(1)
            .ok_or(CommandAdmission::Closed)?;
        let request = render::SourceExchangeRequest {
            token,
            job: c::CompileJobId::new(next_job).unwrap(),
            serial: c::SourceBindingSerial::new(next_serial).unwrap(),
        };
        let profile = runtime
            .intent_profile
            .clone()
            .ok_or(CommandAdmission::Busy)?;
        let mut key = context.key(token, &self.view.eq.saved, &profile, basis.latest.revision);
        key.document_revision = basis.latest.document;
        let processing_intent = runtime
            .processing_intent
            .filter(|p| p.stamp() == basis.latest)
            .ok_or(CommandAdmission::Busy)?;
        let job = Job {
            processing_intent,
            id: request.job,
            role: EqSegmentRole::Successor,
            intent: basis.latest,
            key,
            profile,
            context,
            source: Some(SourceBuild::Legacy(Build {
                permit,
                request,
                basis,
                anchors,
            })),
        };
        #[cfg(test)]
        self.shared.eq_probe_epoch.fetch_add(1, Ordering::AcqRel);
        runtime.source.watch = Some((job.context.identity, job.context.revision));
        runtime.source.attempted = Some(Attempt {
            basis,
            identity: job.context.identity,
            revision: job.context.revision,
        });
        runtime.next_job = next_job;
        runtime.source.next_serial = next_serial;
        let retired = runtime
            .service
            .as_mut()
            .ok_or(CommandAdmission::Busy)?
            .submit(job);
        // Admission guards ensure B never displaces queued/result A work.
        debug_assert!(retired.is_empty());
        for old in retired {
            self.eq_retire_compiler_token(old.token);
        }
        Ok(())
    }
    pub(super) fn eq_source_refresh_tick(&mut self) {
        let runtime = &self.eq_runtime.compiler;
        if runtime.live_pending.is_some() {
            return;
        }
        let Some(basis) = runtime.source.basis else {
            return;
        };
        let role = if runtime.contexts[1]
            .as_ref()
            .is_some_and(|c| !c.retired.load(Ordering::Acquire))
        {
            EqSegmentRole::Successor
        } else if basis.binding.is_some() {
            EqSegmentRole::Current
        } else {
            return;
        };
        let Some(context) = runtime.contexts[role.index()].as_ref() else {
            return;
        };
        if runtime.closed
            || context.retired.load(Ordering::Acquire)
            || context.identity.output_epoch != basis.output_epoch.get()
            || runtime.intent != Some(basis.latest)
            || runtime.lane_epoch != Some(basis.output_epoch)
            || runtime.source.watch != Some((context.identity, context.revision))
            || self.settings_outcome_uncertain()
        {
            return;
        }
        if context.identity == basis.source
            && runtime.render_records.iter().flatten().all(|r| {
                r.key.identity == context.identity && r.key.source == context.captured().source
            })
        {
            // The native-current bank owns its own exact placement. Keep the
            // old source packet charged/owned until a real successor exchange
            // or output retirement, rather than producing duplicate Applied.
            return;
        }
        let attempt = Attempt {
            basis,
            identity: context.identity,
            revision: context.revision,
        };
        let stale = runtime.source.ready.as_ref().is_some_and(|ready| {
            let captured = ready.packet.basis();
            captured.latest != basis.latest
                || captured.source != basis.source
                || captured.binding != basis.binding
                || ready.packet.next_identity() != context.identity
                || owners(basis)
                    .iter()
                    .flatten()
                    .any(|owner| ready.packet.entry(*owner).is_none())
        });
        if stale {
            self.eq_retire_source_candidate(c::DspState::Superseded);
        }
        let runtime = &self.eq_runtime.compiler;
        if runtime.ready.is_some()
            || runtime.source.ready.is_some()
            || runtime.source.sent.is_some()
            || runtime
                .service
                .as_ref()
                .is_none_or(|service| !service.idle())
            || runtime.source.attempted == Some(attempt)
        {
            return;
        }
        if runtime.source.active == basis.binding.map(|serial| (basis.output_epoch, serial))
            && runtime.source.coverage.as_ref().is_some_and(|coverage| {
                coverage.identity == attempt.identity
                    && coverage.intent == basis.latest
                    && owners(basis)
                        .iter()
                        .flatten()
                        .all(|owner| coverage.owners.contains(&Some(*owner)))
            })
        {
            return;
        }
        let owners = owners(basis);
        if owners.iter().all(Option::is_none)
            || owners.iter().flatten().any(|owner| {
                !runtime.render_records.iter().flatten().any(|record| {
                    c::DescriptorOwner::from_key(&record.key) == *owner
                        && record
                            .binding
                            .as_ref()
                            .map_or(&record.key, |binding| &binding.key)
                            .identity
                            == basis.source
                        && record
                            .binding
                            .as_ref()
                            .is_none_or(|binding| Some(binding.serial) == basis.binding)
                })
            })
        {
            return;
        }
        // Existing four-slot ledger, one idle compiler, one batch. A Busy permit
        // or slot is retried; identical failed numerical/basis work is not spun.
        let Ok(token) = self.eq_reserve_preparation() else {
            return;
        };
        if self.eq_prepare_source_for(token, role).is_err() {
            self.eq_retire_compiler_token(token);
        }
    }
    pub(super) fn eq_source_completed(
        &mut self,
        key: c::DspKey,
        packet: Box<render::SourceExchangePacket>,
        context: &EqCompileContext,
    ) {
        let basis = packet.basis();
        let mut gains: [Option<Arc<EqGainSnapshot>>; 3] = Default::default();
        let result = (|| -> Result<(), c::ContractError> {
            for (slot, owner) in std::iter::zip(&mut gains, owners(basis)) {
                let Some(owner) = owner else { continue };
                let entry = packet.entry(owner).ok_or(c::ContractError::Identity)?;
                let binding = entry.next_source_key();
                if binding.identity != context.identity
                    || binding.source != context.captured().source
                    || binding.metadata_revision != context.captured().metadata_revision
                    || binding.header_policy != context.expected_policy
                    || binding.rate != context.rate
                    || binding.layout != context.layout
                    || binding.precision != context.precision
                {
                    return Err(c::ContractError::Identity);
                }
                let facts = EqGainFacts::from_prepared(
                    entry.gain_selection().clone(),
                    entry.gain_resolution(),
                    &binding.source,
                    context.header.as_deref(),
                    context.expected_policy,
                )?;
                *slot = Some(EqGainSnapshot::prepared(binding.clone(), facts));
            }
            Ok(())
        })();
        if let Err(error) = result {
            drop(packet);
            drop(gains);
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
                &format!("Source gain facts refused: {error}; no packet transferred."),
            );
            self.eq_retire_compiler_token(key.token);
            return;
        }
        self.eq_runtime.compiler.source.ready = Some(Pending { key, packet, gains });
        self.view.eq.audio_message =
            "Source scalar packet prepared; qualified publication remains HOLD.".into();
    }
    pub(super) fn eq_retire_source_candidate(&mut self, state: c::DspState) {
        if let Some(pending) = self.eq_runtime.compiler.source.ready.take() {
            let key = pending.key.clone();
            drop(pending); // actual packet/permit destruction off render
            if let Some(service) = &mut self.eq_runtime.compiler.service {
                service.release(&key);
            }
            self.eq_token_dsp_state(key.token, state);
            self.eq_retire_compiler_token(key.token);
        }
    }
    #[allow(dead_code)] // No production constructor can open this gate.
    pub(super) fn eq_submit_source(
        &mut self,
        _admission: QualifiedLiveAdmission,
    ) -> Result<(), c::DspReason> {
        self.eq_source_replies();
        if !self.eq_publish_intent() {
            return Err(c::DspReason::Busy);
        }
        let runtime = &mut self.eq_runtime.compiler;
        if runtime.source.sent.is_some() {
            return Err(c::DspReason::Busy);
        }
        let pending = runtime.source.ready.take().ok_or(c::DspReason::Busy)?;
        let basis = pending.packet.basis();
        if runtime.intent != Some(basis.latest) || runtime.lane_epoch != Some(basis.output_epoch) {
            runtime.source.ready = Some(pending);
            return Err(c::DspReason::Stale);
        }
        let bindings = owners(basis).map(|owner| {
            owner.and_then(|o| pending.packet.entry(o).map(|e| e.next_source_key().clone()))
        });
        let request = pending.packet.request();
        let lane = runtime.lane.as_mut().ok_or(c::DspReason::Busy)?;
        match lane.submit_source_exchange(pending.packet) {
            Ok(()) => {
                runtime.service.as_mut().unwrap().release(&pending.key);
                runtime.source.sent = Some(Sent {
                    key: pending.key,
                    request,
                    epoch: basis.output_epoch,
                    bindings,
                    gains: pending.gains,
                    intent: basis.latest,
                });
                Ok(())
            }
            Err(packet) => {
                runtime.source.ready = Some(Pending {
                    key: pending.key,
                    packet,
                    gains: pending.gains,
                });
                Err(c::DspReason::Busy)
            }
        }
    }
    pub(super) fn eq_source_replies(&mut self) {
        // Bounded actual R publication; never infer a bank set from UI records.
        for _ in 0..2 {
            let basis = self
                .eq_runtime
                .compiler
                .lane
                .as_mut()
                .and_then(render::Port::take_source_basis);
            let Some(basis) = basis else { break };
            let runtime = &mut self.eq_runtime.compiler;
            if runtime.lane_epoch == Some(basis.output_epoch)
                && runtime.source.basis.is_none_or(|old| {
                    old.output_epoch != basis.output_epoch || old.sequence < basis.sequence
                })
            {
                runtime.source.basis = Some(basis);
            }
        }
        for _ in 0..2 {
            let reply = self
                .eq_runtime
                .compiler
                .lane
                .as_mut()
                .and_then(render::Port::take_source_exchange_reply);
            let Some(reply) = reply else { break };
            self.eq_source_reply(reply);
        }
    }
    fn eq_source_reply(&mut self, mut reply: render::SourceExchangeReply) {
        let request = reply.request();
        let kind = reply.kind();
        // Dispose exact transferred packet owners before freeing any operation.
        for index in 0..2 {
            drop(reply.take_returned(index));
        }
        let runtime = &mut self.eq_runtime.compiler;
        let matches = runtime
            .source
            .sent
            .as_ref()
            .is_some_and(|s| s.request == request && runtime.lane_epoch == Some(s.epoch));
        if !matches {
            return;
        }
        let sent = runtime.source.sent.as_ref().unwrap();
        let state = match kind {
            render::SourceReplyKind::Committed {
                serial,
                span,
                owners: covered,
            } => {
                if serial != request.serial
                    || span.output_epoch != sent.epoch
                    || span.span.frames == 0
                    || span.span.end().is_err()
                    || covered.iter().flatten().any(|o| {
                        !sent
                            .bindings
                            .iter()
                            .flatten()
                            .any(|k| c::DescriptorOwner::from_key(k) == *o)
                    })
                {
                    return;
                }
                for record in runtime.render_records.iter_mut().flatten() {
                    let owner = c::DescriptorOwner::from_key(&record.key);
                    if covered.contains(&Some(owner)) {
                        let Some(binding) = sent
                            .bindings
                            .iter()
                            .flatten()
                            .find(|k| c::DescriptorOwner::from_key(k) == owner)
                        else {
                            return;
                        };
                        record.binding = Some(SourceBinding {
                            key: binding.clone(),
                            serial,
                        });
                        record.gains = sent
                            .gains
                            .iter()
                            .flatten()
                            .find(|snapshot| snapshot.key() == binding)
                            .cloned();
                        self.view.eq.gains.clear_candidate(&record.key);
                        if runtime
                            .latest
                            .as_ref()
                            .is_some_and(|k| c::DescriptorOwner::from_key(k) == owner)
                            && let Some(gains) = &record.gains
                        {
                            self.view
                                .eq
                                .gains
                                .set_candidate(binding.clone(), gains.facts().clone());
                        }
                        record.coefficients = EqCoefficientSnapshot::candidate(
                            binding.clone(),
                            record.profile.clone(),
                            record.coefficients.geometry().clone(),
                        );
                        if runtime
                            .latest
                            .as_ref()
                            .is_some_and(|k| c::DescriptorOwner::from_key(k) == owner)
                        {
                            runtime.latest = Some(binding.clone());
                            self.view.eq.dsp = Some(Arc::new(c::DspReply {
                                key: binding.clone(),
                                state: c::DspState::Prepared,
                                accepted_span: None,
                                reason: None,
                            }));
                        }
                    }
                }
                runtime.source.active = Some((sent.epoch, serial));
                if let Some(binding) = sent.bindings.iter().flatten().next() {
                    runtime.source.coverage = Some(Coverage {
                        identity: binding.identity,
                        intent: sent.intent,
                        owners: covered,
                    });
                }
                // A source commit is not an Applied descriptor receipt.
                c::DspState::Prepared
            }
            render::SourceReplyKind::Rejected(_) => c::DspState::Rejected,
            render::SourceReplyKind::Superseded => c::DspState::Superseded,
            render::SourceReplyKind::Retired { .. } => return, // original owner proof required
        };
        let sent = runtime.source.sent.take().unwrap();
        self.eq_token_dsp_state(sent.key.token, state);
        self.eq_retire_compiler_token(sent.key.token);
    }
    pub(super) fn eq_retire_source_epoch(&mut self, epoch: NonZeroU64) {
        // Called only after the original joined/released/source-safe proof and
        // actual lane destruction, including its pending/active packet owners.
        if self
            .eq_runtime
            .compiler
            .source
            .ready
            .as_ref()
            .is_some_and(|r| r.key.identity.output_epoch == epoch.get())
        {
            self.eq_retire_source_candidate(c::DspState::Interrupted);
        }
        let runtime = &mut self.eq_runtime.compiler.source;
        if runtime.basis.is_some_and(|b| b.output_epoch == epoch) {
            runtime.basis = None;
        }
        if runtime.active.is_some_and(|(e, _)| e == epoch) {
            runtime.active = None;
            runtime.coverage = None;
        }
        if runtime
            .watch
            .is_some_and(|(identity, _)| identity.output_epoch == epoch.get())
        {
            runtime.watch = None;
            runtime.attempted = None;
        }
        if runtime.sent.as_ref().is_some_and(|s| s.epoch == epoch) {
            let sent = runtime.sent.take().unwrap();
            self.eq_token_dsp_state(sent.key.token, c::DspState::Interrupted);
            self.eq_retire_compiler_token(sent.key.token);
        }
    }
    pub(super) fn eq_retire_source_identity(&mut self, identity: crate::pcm::Identity) {
        if self
            .eq_runtime
            .compiler
            .source
            .ready
            .as_ref()
            .is_some_and(|r| r.key.identity == identity)
        {
            self.eq_retire_source_candidate(c::DspState::Interrupted);
        }
    }
    /// Only uncommitted B work. Active A/source binding and full source basis
    /// remain original; a submitted packet stays owned until its actual reply.
    pub(super) fn eq_cancel_candidate_source(&mut self, epoch: u64, source: u64) {
        self.eq_general_cancel_source(epoch, source);
        let matches = |identity: crate::pcm::Identity| {
            identity.output_epoch == epoch && identity.source_generation == source
        };
        if self
            .eq_runtime
            .compiler
            .source
            .ready
            .as_ref()
            .is_some_and(|r| matches(r.key.identity))
        {
            self.eq_retire_source_candidate(c::DspState::Interrupted);
        }
        let runtime = &mut self.eq_runtime.compiler.source;
        if runtime.watch.is_some_and(|(identity, _)| matches(identity)) {
            runtime.watch = None;
            runtime.attempted = None;
        }
    }
    pub(super) fn eq_candidate_source_pending(&self, epoch: u64, source: u64) -> bool {
        let matches = |identity: crate::pcm::Identity| {
            identity.output_epoch == epoch && identity.source_generation == source
        };
        if self.eq_general_source_pending(epoch, source) {
            return true;
        }
        let runtime = &self.eq_runtime.compiler.source;
        runtime
            .ready
            .as_ref()
            .is_some_and(|r| matches(r.key.identity))
            || runtime
                .sent
                .as_ref()
                .is_some_and(|r| matches(r.key.identity))
    }
}
