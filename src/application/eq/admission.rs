//! Original-owner inspection for the adopted bounded production scope.
use super::*;

/// These fields have no configuration/environment/public constructor. An entry
/// requires the final P/R/source/resource/native/scheduler adoption together.
struct ReviewedScope {
    geometry: ReadyGeometry,
    routes: &'static [(crate::pcm::NativeSample, crate::pcm::Precision)],
    render_ns: u64,
    native_ns: u64,
    scheduling_ns: u64,
    numerical_policy: u32,
    ramp_policy: u32,
    cost_policy: u32,
    endpoint_id: &'static str,
    #[cfg(test)]
    endpoint_owned: Option<String>,
    #[cfg(test)]
    empirical_only: bool,
    mode: crate::playback::device::OutputMode,
}
// Both private registries retain only inline technical facts. Charge their
// actual normal/test layouts inside the existing fixed-root allowance.
pub(super) const REGISTRY_ROOT_BYTES: usize =
    std::mem::size_of::<std::sync::OnceLock<ReviewedScope>>()
        + std::mem::size_of::<std::sync::OnceLock<OrdinaryFacts<'static>>>();
fn reviewed_scope() -> Option<&'static ReviewedScope> {
    static LIVE: std::sync::OnceLock<ReviewedScope> = std::sync::OnceLock::new();
    Some(LIVE.get_or_init(|| ReviewedScope {
        geometry: reviewed_geometry(),
        routes: REVIEWED_ROUTES,
        // Adopted finite empirical service screen, not an OS worst-case bound
        // or a response-tail guarantee. The historical 100.0153 ms FAIL remains.
        render_ns: 4_664_200,
        native_ns: 2_008_200,
        scheduling_ns: 1_000_000,
        numerical_policy: 3,
        ramp_policy: 2,
        cost_policy: 1,
        endpoint_id: REVIEWED_ENDPOINT,
        #[cfg(test)]
        endpoint_owned: None,
        #[cfg(test)]
        empirical_only: false,
        mode: crate::playback::device::OutputMode::Shared,
    }))
}
pub(super) const REVIEWED_ENDPOINT: &str =
    "{0.0.0.00000000}.{358b1b1e-4bd2-417c-b141-a41814a7e357}";
const REVIEWED_ROUTES: &[(crate::pcm::NativeSample, crate::pcm::Precision)] =
    &[(crate::pcm::NativeSample::F64, crate::pcm::Precision::F64)];
fn reviewed_geometry() -> ReadyGeometry {
    ReadyGeometry {
        period_frames: 480,
        buffer_frames: 2400,
        input_native: crate::pcm::NativeSample::F64,
        output: crate::playback::output_policy::Tuple::new(
            48000,
            3,
            crate::pcm::Encoding::Float32,
            crate::playback::output_policy::HeaderForm::Extensible,
        )
        .expect("fixed reviewed output tuple"),
    }
}
// Separate qualitative startup registry. It contains no timing allowance,
// predecessor, Applied, live-capacity prerequisite or claimed startup deadline.
pub(super) fn reviewed_startup_available() -> bool {
    reviewed_startup_scope().is_some()
}
fn reviewed_startup_scope() -> Option<&'static OrdinaryFacts<'static>> {
    static STARTUP: std::sync::OnceLock<OrdinaryFacts<'static>> = std::sync::OnceLock::new();
    Some(STARTUP.get_or_init(|| OrdinaryFacts {
        geometry: reviewed_geometry(),
        routes: REVIEWED_ROUTES,
        numerical_policy: 3,
        ramp_policy: 2,
        cost_policy: 1,
        endpoint_id: REVIEWED_ENDPOINT,
        mode: crate::playback::device::OutputMode::Shared,
    }))
}

#[cfg(test)]
pub(super) fn assert_production_registry_mismatch_controls() {
    let live = reviewed_scope().unwrap();
    let startup = reviewed_startup_scope().unwrap();
    assert!(live.deadline().is_ok());
    assert_eq!(live.geometry, startup.geometry);
    assert_eq!(live.routes, REVIEWED_ROUTES);
    assert!(
        !live
            .routes
            .contains(&(crate::pcm::NativeSample::F32, crate::pcm::Precision::F32))
    );
    assert_ne!(
        std::any::TypeId::of::<QualifiedLiveAdmission>(),
        std::any::TypeId::of::<QualifiedStartupAdmission>()
    );
    // Exercise the immutable production service predicate with local copies;
    // no registry replacement or empirical admission is installed anywhere.
    for field in 0..5 {
        let mut bad = ReviewedScope {
            geometry: live.geometry,
            routes: live.routes,
            render_ns: live.render_ns,
            native_ns: live.native_ns,
            scheduling_ns: live.scheduling_ns,
            numerical_policy: live.numerical_policy,
            ramp_policy: live.ramp_policy,
            cost_policy: live.cost_policy,
            endpoint_id: live.endpoint_id,
            endpoint_owned: None,
            empirical_only: false,
            mode: live.mode,
        };
        match field {
            0 => bad.geometry.period_frames = 0,
            1 => bad.geometry.buffer_frames = p::MAX_HORIZON + 1,
            2 => bad.numerical_policy = 0,
            3 => bad.ramp_policy = 0,
            _ => bad.cost_policy = 0,
        }
        assert!(bad.deadline().is_err());
    }
    assert!(
        startup
            .numerical(
                None,
                crate::pcm::Precision::F64,
                p::OrdinaryCostKind::SingleInputNativeNormalUnityV1
            )
            .is_err()
    );
}

/// A borrow prevents the caller from changing these I owners while inspecting
/// the result. No descriptor, certificate, source capture or permit is created.
struct ControlAudit<'a> {
    _runtime: &'a CompilerRuntime,
    _scope: &'a ReviewedScope,
    contexts: usize,
    banks: usize,
    selected_plans: usize,
    source_entries: usize,
    source_pairs: usize,
}
fn unqualified<T>() -> Result<T, c::DspReason> {
    Err(c::DspReason::PrimingUnqualified)
}
/// Actual geometry and numerical policy, carrying no scheduling/deadline claim.
struct OrdinaryFacts<'a> {
    geometry: ReadyGeometry,
    routes: &'a [(crate::pcm::NativeSample, crate::pcm::Precision)],
    numerical_policy: u32,
    ramp_policy: u32,
    cost_policy: u32,
    endpoint_id: &'a str,
    mode: crate::playback::device::OutputMode,
}
impl ReviewedScope {
    fn endpoint_name(&self) -> &str {
        #[cfg(test)]
        if let Some(id) = &self.endpoint_owned {
            return id;
        }
        self.endpoint_id
    }
    fn facts(&self) -> OrdinaryFacts<'_> {
        OrdinaryFacts {
            geometry: self.geometry,
            routes: self.routes,
            numerical_policy: self.numerical_policy,
            ramp_policy: self.ramp_policy,
            cost_policy: self.cost_policy,
            endpoint_id: self.endpoint_name(),
            mode: self.mode,
        }
    }
    fn deadline(&self) -> Result<(), c::DspReason> {
        if self.geometry.output.rate() != 48000
            || self.geometry.output.layout().mask() != 3
            || self.geometry.output.encoding() != crate::pcm::Encoding::Float32
            || self.geometry.output.form() != crate::playback::output_policy::HeaderForm::Extensible
            || self.geometry.period_frames < 256
            || self.geometry.buffer_frames < self.geometry.period_frames
            || self.geometry.buffer_frames > p::MAX_HORIZON
            || (self.render_ns == 0 && {
                #[cfg(test)]
                {
                    !self.empirical_only
                }
                #[cfg(not(test))]
                {
                    true
                }
            })
            || self.numerical_policy != p::NUMERICAL_POLICY
            || self.ramp_policy != p::RAMP_POLICY
            || self.cost_policy != p::ORDINARY_COST_POLICY
        {
            return unqualified();
        }
        #[cfg(test)]
        if self.empirical_only {
            // Measurement-only per-owner probe, never a deadline certificate.
            return Ok(());
        }
        let work = self
            .render_ns
            .checked_add(self.native_ns)
            .and_then(|n| n.checked_add(self.scheduling_ns))
            .and_then(|n| n.checked_mul(u64::from(self.geometry.output.rate())))
            .ok_or(c::DspReason::PrimingUnqualified)?;
        let period = u64::try_from(self.geometry.period_frames)
            .ok()
            .and_then(|n| n.checked_mul(1_000_000_000))
            .ok_or(c::DspReason::PrimingUnqualified)?;
        if work > period { unqualified() } else { Ok(()) }
    }
    fn native(
        &self,
        s: &crate::playback::device::DeviceSnapshot,
        c: &EqCompileContext,
    ) -> Result<(), c::DspReason> {
        self.facts().native(s, c)
    }
    fn numerical(
        &self,
        w: Option<p::OrdinaryCostWitness>,
        precision: crate::pcm::Precision,
        kind: p::OrdinaryCostKind,
    ) -> Result<(), c::DspReason> {
        self.facts().numerical(w, precision, kind)
    }
    fn context(&self, c: &EqCompileContext) -> Result<(), c::DspReason> {
        self.facts().context(c)
    }
    fn bank(&self, b: &p::CompiledDsp, c: &EqCompileContext) -> Result<(), c::DspReason> {
        self.facts().bank(b, c)
    }
}
impl OrdinaryFacts<'_> {
    fn native(
        &self,
        snapshot: &crate::playback::device::DeviceSnapshot,
        context: &EqCompileContext,
    ) -> Result<(), c::DspReason> {
        let output = snapshot
            .output
            .as_ref()
            .ok_or(c::DspReason::PrimingUnqualified)?;
        let format = crate::playback::conversion::AudioFormat::float32(48000, 2, 3);
        if snapshot.generation != context.identity.output_epoch
            || snapshot.device_generation != context.identity.device_generation
            || snapshot.failure.is_some()
            || snapshot.teardown_failure.is_some()
            || output.endpoint_id != self.endpoint_id
            || output.actual_mode != self.mode
            || output.period_frames != self.geometry.period_frames
            || output.buffer_frames as usize != self.geometry.buffer_frames
            || output.format != format
        {
            return Err(c::DspReason::Stale);
        }
        Ok(())
    }
    fn numerical(
        &self,
        witness: Option<p::OrdinaryCostWitness>,
        precision: crate::pcm::Precision,
        kind: p::OrdinaryCostKind,
    ) -> Result<(), c::DspReason> {
        let witness = witness.ok_or(c::DspReason::PrimingUnqualified)?;
        if witness.precision() != precision
            || witness.kind() != kind
            || witness.revision() != self.cost_policy
            || witness.numerical_policy() != self.numerical_policy
            || witness.ramp_policy() != self.ramp_policy
        {
            return unqualified();
        }
        Ok(())
    }
    fn context(&self, context: &EqCompileContext) -> Result<(), c::DspReason> {
        let actual = context.negotiated.ok_or(c::DspReason::PrimingUnqualified)?;
        let technical_native = match actual.input_native {
            crate::pcm::NativeSample::F32 => crate::metadata::technical::Native::F32,
            crate::pcm::NativeSample::F64 => crate::metadata::technical::Native::F64,
            crate::pcm::NativeSample::Integer(spec) => {
                crate::metadata::technical::Native::Integer {
                    signed: spec.signed(),
                    container_bits: spec.container_bits(),
                    valid_bits: spec.valid_bits(),
                }
            }
        };
        // Input route can differ between A/B; the exact allowed native/precision
        // pairs are part of the reviewed scope, never inferred from bit width.
        if actual.period_frames != self.geometry.period_frames
            || actual.buffer_frames != self.geometry.buffer_frames
            || actual.output != self.geometry.output
            || !self
                .routes
                .contains(&(actual.input_native, context.precision))
            || context.rate != actual.output.rate()
            || context.layout != actual.output.layout()
            || context.captured().source.stream.sample_rate != context.rate
            || context.captured().source.stream.channel_mask != 3
            || context.captured().source.stream.native != technical_native
            || context.horizon.min(p::ARITHMETIC_QUANTUM) != 256
            || context.retired.load(Ordering::Acquire)
        {
            return unqualified();
        }
        Ok(())
    }
    fn bank(&self, bank: &p::CompiledDsp, context: &EqCompileContext) -> Result<(), c::DspReason> {
        if bank.rate() != context.rate
            || bank.precision() != context.precision
            || bank.channels() != 2
            || bank.active_channels() != 3
            || bank.eq_channels() != 3
            || bank.horizon() != context.horizon
            || bank.horizon().min(p::ARITHMETIC_QUANTUM) != 256
            || bank.coefficient_view().len() > c::MAX_POINTS
        {
            return unqualified();
        }
        self.numerical(
            bank.ordinary_scalar_cost_class(),
            context.precision,
            p::OrdinaryCostKind::SingleInputNativeNormalUnityV1,
        )
    }
}
pub(super) fn context_for<'a>(
    runtime: &'a CompilerRuntime,
    key: &c::DspKey,
) -> Result<&'a EqCompileContext, c::DspReason> {
    runtime
        .contexts
        .iter()
        .flatten()
        .map(AsRef::as_ref)
        .find(|context| {
            key.identity == context.identity
                && key.source == context.captured().source
                && key.metadata_revision == context.captured().metadata_revision
                && key.header_policy == context.expected_policy
                && key.rate == context.rate
                && key.layout == context.layout
                && key.precision == context.precision
        })
        .ok_or(c::DspReason::Stale)
}
impl Owner {
    pub(super) fn eq_production_live_admission(&self) -> Option<QualifiedLiveAdmission> {
        if self.eq_runtime.compiler.contexts[0]
            .as_ref()
            .is_some_and(|c| c.conversion.is_some())
        {
            self.eq_inspect_factual_live(None).ok()?;
            return Some(QualifiedLiveAdmission(()));
        }
        // Legacy synthetic fixtures have no constructed Pipeline authority.
        #[cfg(not(test))]
        return None;
        #[cfg(test)]
        let scope = reviewed_scope()?;
        #[cfg(test)]
        {
            let snapshot = self.view.playback.as_ref()?;
            self.eq_inspect_ordinary(scope).ok()?;
            self.ordinary_native_live(scope, snapshot).ok()?;
            Some(QualifiedLiveAdmission(()))
        }
    }
    pub(super) fn eq_compiled_class_refusal(
        &self,
        key: &c::DspKey,
        compiled: &p::CompiledDsp,
    ) -> Option<c::DspReason> {
        if context_for(&self.eq_runtime.compiler, key).is_ok_and(|c| c.conversion.is_some()) {
            return self.eq_inspect_factual_bank(key, compiled).err();
        }
        let Some((scope, snapshot)) = self.ordinary_live_scope() else {
            return Some(c::DspReason::PrimingUnqualified);
        };
        (|| {
            scope.deadline()?;
            let context = context_for(&self.eq_runtime.compiler, key)?;
            scope.context(context)?;
            scope.bank(compiled, context)?;
            self.ordinary_native_live(scope, snapshot)
        })()
        .err()
    }
    fn ordinary_live_scope(
        &self,
    ) -> Option<(&ReviewedScope, &crate::playback::device::DeviceSnapshot)> {
        #[cfg(test)]
        if let Some(test) = &self.eq_runtime.compiler.timing_qualification {
            return Some((&test.scope, &test.snapshot));
        }
        Some((reviewed_scope()?, self.view.playback.as_ref()?))
    }
    fn ordinary_native_live(
        &self,
        scope: &ReviewedScope,
        snapshot: &crate::playback::device::DeviceSnapshot,
    ) -> Result<(), c::DspReason> {
        // Live purpose only; startup is authenticated by its separate registry.
        if snapshot.state != crate::playback::device::DeviceState::Playing
            || !snapshot.clock_available
            || !self
                .eq_runtime
                .compiler
                .lane
                .as_ref()
                .is_some_and(render::Port::ordinary_scalar_guard_active)
        {
            return unqualified();
        }
        self.ordinary_native_contexts(scope, snapshot)
    }
    fn ordinary_native_contexts(
        &self,
        scope: &ReviewedScope,
        snapshot: &crate::playback::device::DeviceSnapshot,
    ) -> Result<(), c::DspReason> {
        let current = self.eq_runtime.compiler.contexts[EqSegmentRole::Current.index()]
            .as_ref()
            .ok_or(c::DspReason::Stale)?;
        // DeviceSnapshot names the selected source generation. Automatic B
        // keeps A's transport session while advancing this source identity.
        if snapshot.source_session != current.identity.source_generation {
            return Err(c::DspReason::Stale);
        }
        for context in self.eq_runtime.compiler.contexts.iter().flatten() {
            if context.identity.session != current.identity.session
                || context.identity.settings_revision != current.identity.settings_revision
            {
                return Err(c::DspReason::Stale);
            }
            scope.native(snapshot, context)?;
        }
        Ok(())
    }
    pub(super) fn eq_candidate_class_refusal(
        &self,
        key: &c::DspKey,
        profile: &c::EqProfile,
        prepared: &mut render::Prepared,
    ) -> Option<c::DspReason> {
        if context_for(&self.eq_runtime.compiler, key).is_ok_and(|c| c.conversion.is_some()) {
            return self
                .eq_inspect_factual_live(Some((key, profile, prepared)))
                .err();
        }
        let Some((scope, snapshot)) = self.ordinary_live_scope() else {
            return Some(c::DspReason::PrimingUnqualified);
        };
        let result = (|| {
            self.eq_inspect_ordinary_with(scope, Some((key, profile, prepared)))?;
            self.ordinary_native_live(scope, snapshot)?;
            prepared.require_ordinary_scalar_cost()
        })();
        result.err()
    }
    fn eq_qualify_ordinary_live(&mut self) -> Result<QualifiedLiveAdmission, c::DspReason> {
        {
            let (scope, snapshot) = self
                .ordinary_live_scope()
                .ok_or(c::DspReason::PrimingUnqualified)?;
            self.eq_inspect_ordinary(scope)?;
            self.ordinary_native_live(scope, snapshot)?;
        }
        if let Some(candidate) = self.eq_runtime.compiler.ready.as_mut() {
            candidate.prepared.require_ordinary_scalar_cost()?;
        }
        Ok(QualifiedLiveAdmission(()))
    }
    fn eq_inspect_ordinary<'a>(
        &'a self,
        scope: &'a ReviewedScope,
    ) -> Result<ControlAudit<'a>, c::DspReason> {
        self.eq_inspect_ordinary_with(scope, None)
    }
    fn eq_inspect_ordinary_with<'a>(
        &'a self,
        scope: &'a ReviewedScope,
        prospective: Option<(&'a c::DspKey, &'a c::EqProfile, &'a render::Prepared)>,
    ) -> Result<ControlAudit<'a>, c::DspReason> {
        scope.deadline()?;
        let runtime = &self.eq_runtime.compiler;
        // The single leased result prevents another profile completion while
        // an older I Ready still exists. Refuse a violated ownership invariant;
        // never hide that owner by selecting the prospective tuple instead.
        if prospective.is_some() && runtime.ready.is_some() {
            return Err(c::DspReason::Busy);
        }
        let epoch = runtime.lane_epoch.ok_or(c::DspReason::Stale)?;
        if runtime.closed || runtime.lane.is_none() {
            return Err(c::DspReason::Stale);
        }
        if let Some(service) = &runtime.service {
            let q = service
                .shared
                .queue
                .lock()
                .map_err(|_| c::DspReason::Busy)?;
            // Unfinished prospective work cannot inherit an old class result.
            // Leased Ready ownership is retained and inspected below.
            if q.active.is_some() || q.pending.is_some() || q.result.is_some() {
                return Err(c::DspReason::Busy);
            }
            let expected = prospective
                .map(|(key, _, _)| key)
                .or_else(|| runtime.ready.as_ref().map(|ready| &ready.key))
                .or_else(|| runtime.source.ordinary_pending_key());
            if q.leased.as_ref() != expected {
                return Err(c::DspReason::Busy);
            }
        }
        let mut audit = ControlAudit {
            _runtime: runtime,
            _scope: scope,
            contexts: 0,
            banks: 0,
            selected_plans: 0,
            source_entries: 0,
            source_pairs: 0,
        };
        for context in runtime.contexts.iter().flatten() {
            scope.context(context)?;
            if context.identity.output_epoch != epoch.get() {
                return Err(c::DspReason::Stale);
            }
            audit.contexts += 1;
        }
        if audit.contexts == 0 {
            return unqualified();
        }
        for record in runtime.render_records.iter().flatten() {
            if record.preparation.key() != &record.key {
                return Err(c::DspReason::Stale);
            }
            let effective = record.binding.as_ref().map_or(&record.key, |b| &b.key);
            scope.bank(
                record.preparation.numerical(),
                context_for(runtime, effective)?,
            )?;
            audit.banks += 1;
        }
        let candidate = prospective.or_else(|| {
            runtime
                .ready
                .as_ref()
                .map(|candidate| (&candidate.key, &*candidate.profile, &*candidate.prepared))
        });
        if let Some((key, profile, prepared)) = candidate {
            let admitted = runtime.latest.as_ref() == Some(key)
                && runtime.intent.is_some_and(|intent| {
                    intent.revision == key.dsp_revision
                        && intent.document == key.document_revision
                        && intent.profile == key.profile_id
                        && intent.profile_revision == key.profile_revision
                        && intent.target == profile.target_loudness
                });
            if prepared.key != *key
                || profile.id != key.profile_id
                || profile.revision != key.profile_revision
                || (!admitted && !self.eq_preflight_matches(key))
            {
                return Err(c::DspReason::Stale);
            }
            let view = prepared.preparation_view();
            // One temporary reference to the existing view; no allocation or
            // new numerical owner/permit. It drops before this audit returns.
            if view.numerical().input_basis() != context_for(runtime, key)?.basis {
                return Err(c::DspReason::Stale);
            }
            scope.bank(view.numerical(), context_for(runtime, key)?)?;
            audit.banks += 1;
            for record in runtime.render_records.iter().flatten().filter(|record| {
                record
                    .binding
                    .as_ref()
                    .map_or(&record.key, |b| &b.key)
                    .identity
                    == key.identity
            }) {
                let witness = prepared.ordinary_scalar_cost_from_view(&record.preparation)?;
                if witness.predecessor() != c::DescriptorOwner::from_key(&record.key)
                    || witness.successor() != c::DescriptorOwner::from_key(key)
                {
                    return Err(c::DspReason::Stale);
                }
                scope.numerical(
                    Some(witness.numerical()),
                    key.precision,
                    p::OrdinaryCostKind::SingleInputNativeNormalUnityV1,
                )?;
                audit.selected_plans += 1;
            }
        }
        if let Some(packet) = runtime.source.ordinary_pending() {
            let basis = packet.basis();
            if basis.output_epoch != epoch || Some(basis.latest) != runtime.intent {
                return Err(c::DspReason::Stale);
            }
            let witness = packet.ordinary_scalar_cost_class()?;
            for entry in packet.ordinary_entries().iter().flatten() {
                let anchor = runtime
                    .render_records
                    .iter()
                    .flatten()
                    .find(|r| &r.key == entry.anchor_key())
                    .ok_or(c::DspReason::Stale)?;
                let context = context_for(runtime, entry.next_source_key())?;
                if entry.conversion_basis() != context.basis {
                    return Err(c::DspReason::Stale);
                }
                scope.bank(anchor.preparation.numerical(), context)?;
                scope.numerical(
                    Some(witness),
                    context.precision,
                    p::OrdinaryCostKind::SingleInputNativeNormalUnityV1,
                )?;
                if entry.horizon() != context.horizon {
                    return unqualified();
                }
                audit.source_entries += 1;
            }
            audit.source_pairs = packet.ordinary_pairs().iter().flatten().count();
        }
        if let Some(command) = runtime.output.ordinary_pending() {
            let context = runtime.contexts[0].as_ref().ok_or(c::DspReason::Stale)?;
            if command.output_epoch != epoch {
                return Err(c::DspReason::Stale);
            }
            scope.numerical(
                command.plan.ordinary_cost_class(),
                context.precision,
                p::OrdinaryCostKind::NativeOutputNormalOrMuteV1,
            )?;
        } else if !runtime
            .lane
            .as_ref()
            .is_some_and(render::Port::ordinary_scalar_guard_active)
        {
            // Only R's sticky guard authenticates actual held/reanchored output
            // when there is no I template. No new volume edit is required.
            return unqualified();
        }
        if audit.banks == 0 {
            return unqualified();
        }
        // Still no conversion to QualifiedLiveAdmission. R must annotate and
        // revalidate its complete actual owner set at the native boundary.
        Ok(audit)
    }

    /// Validate every control-side fact before annotating the original box.
    /// The separate production purpose and complete owner audit remain required.
    pub(super) fn eq_prepare_reviewed_ordinary_guard(
        &mut self,
        snapshot: &crate::playback::device::DeviceSnapshot,
    ) -> Result<(), c::DspReason> {
        if self.eq_runtime.compiler.contexts[0]
            .as_ref()
            .is_some_and(|c| c.conversion.is_some())
        {
            self.eq_inspect_factual_live(None)?;
            return self.eq_factual_native_contexts(snapshot);
        }
        let scope = reviewed_scope().ok_or(c::DspReason::PrimingUnqualified)?;
        let _audit = self.eq_inspect_ordinary(scope)?;
        self.ordinary_native_contexts(scope, snapshot)?;
        if let Some(candidate) = self.eq_runtime.compiler.ready.as_mut() {
            candidate.prepared.require_ordinary_scalar_cost()?;
        } else if !self
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .is_some_and(render::Port::ordinary_scalar_guard_active)
        {
            return unqualified();
        }
        // No QualifiedLiveAdmission is returned. Startup/live/source/output
        // policy and combined resource/native adoption remain separate.
        Ok(())
    }
}

#[cfg(test)]
#[derive(Clone)]
pub(super) struct TimingEvent {
    pub at: std::time::Instant,
    pub kind: &'static str,
    pub token: c::OperationToken,
    pub document: Option<c::DocumentRevision>,
    pub key: Option<c::DspKey>,
}
#[cfg(test)]
pub(super) struct TestQualification {
    scope: ReviewedScope,
    snapshot: crate::playback::device::DeviceSnapshot,
    empirical_scenario: Option<Arc<crate::application::startup_probe::Scenario>>,
    pub events: Mutex<Vec<TimingEvent>>,
    pub owner_turns: Mutex<Vec<[std::time::Instant; 5]>>,
}
#[cfg(test)]
impl TestQualification {
    pub fn native_contexts(
        &self,
        owner: &Owner,
        snapshot: &crate::playback::device::DeviceSnapshot,
    ) -> Result<(), c::DspReason> {
        owner.ordinary_native_contexts(&self.scope, snapshot)
    }
    pub fn new(
        owner: &Owner,
        snapshot: crate::playback::device::DeviceSnapshot,
        render_ns: u64,
    ) -> Arc<Self> {
        Self::new_for_endpoint(
            owner,
            snapshot,
            render_ns,
            "I factory synthetic output",
            100_000,
        )
    }
    pub fn new_for_endpoint(
        owner: &Owner,
        snapshot: crate::playback::device::DeviceSnapshot,
        render_ns: u64,
        endpoint: &'static str,
        native_ns: u64,
    ) -> Arc<Self> {
        let geometry = owner.eq_runtime.compiler.contexts[0]
            .as_ref()
            .unwrap()
            .negotiated
            .unwrap();
        let scope = ReviewedScope {
            geometry,
            routes: &[(crate::pcm::NativeSample::F64, crate::pcm::Precision::F64)],
            render_ns,
            native_ns,
            scheduling_ns: 1_000_000,
            numerical_policy: p::NUMERICAL_POLICY,
            ramp_policy: p::RAMP_POLICY,
            cost_policy: p::ORDINARY_COST_POLICY,
            endpoint_id: endpoint,
            endpoint_owned: None,
            empirical_only: false,
            mode: crate::playback::device::OutputMode::Shared,
        };
        owner.eq_inspect_ordinary(&scope).unwrap();
        owner.ordinary_native_live(&scope, &snapshot).unwrap();
        Arc::new(Self {
            empirical_scenario: None,
            scope,
            snapshot,
            events: Mutex::new(Vec::with_capacity(128)),
            owner_turns: Mutex::new(Vec::with_capacity(256)),
        })
    }
    pub(crate) fn note(
        &self,
        kind: &'static str,
        token: c::OperationToken,
        document: Option<c::DocumentRevision>,
        key: Option<&c::DspKey>,
    ) {
        self.note_at(kind, token, document, key, std::time::Instant::now());
    }
    pub(crate) fn note_at(
        &self,
        kind: &'static str,
        token: c::OperationToken,
        document: Option<c::DocumentRevision>,
        key: Option<&c::DspKey>,
        at: std::time::Instant,
    ) {
        if let Some(scenario) = &self.empirical_scenario {
            scenario.record(kind, token.get(), document.map(|d| d.get()), key, at);
            return;
        }
        let mut events = self.events.lock().unwrap();
        if let Some(event) = events
            .iter_mut()
            .find(|e| e.kind == kind && e.token == token)
        {
            if kind == "publication_begin" {
                event.at = at;
            }
            return;
        }
        assert!(events.len() < 128, "bounded timing observer");
        events.push(TimingEvent {
            at,
            kind,
            token,
            document,
            key: key.cloned(),
        });
    }
}
#[cfg(test)]
impl Owner {
    pub(crate) fn eq_timing_owner_turn(&self, turn: [std::time::Instant; 5]) {
        if let Some(trace) = &self.eq_runtime.compiler.timing_qualification {
            if trace.empirical_scenario.is_some() {
                return;
            }
            let mut turns = trace.owner_turns.lock().unwrap();
            assert!(turns.len() < 256, "bounded owner-turn observer");
            turns.push(turn);
        }
    }
    pub(crate) fn eq_timing_at(
        &self,
        kind: &'static str,
        token: c::OperationToken,
        at: std::time::Instant,
    ) {
        if let Some(trace) = &self.eq_runtime.compiler.timing_qualification {
            trace.note_at(kind, token, None, None, at);
        } else if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
            s.record(kind, token.get(), None, None, at);
        }
    }
    pub(crate) fn eq_timing_saved_ack(
        &self,
        token: c::OperationToken,
        document: Option<c::DocumentRevision>,
    ) {
        if let Some(test) = &self.eq_runtime.compiler.timing_qualification {
            test.note("saved_ack", token, document, None);
        } else if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
            s.record(
                "saved_ack",
                token.get(),
                document.map(|d| d.get()),
                None,
                std::time::Instant::now(),
            );
        }
    }
    pub(super) fn eq_timing_prepared(&self, key: &c::DspKey) {
        if let Some(test) = &self.eq_runtime.compiler.timing_qualification {
            test.note(
                "prepared",
                key.token,
                Some(key.document_revision),
                Some(key),
            );
        } else if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
            s.record(
                "prepared",
                key.token.get(),
                Some(key.document_revision.get()),
                Some(key),
                std::time::Instant::now(),
            );
        }
    }
    pub(super) fn eq_timing_submitted(&self, key: &c::DspKey) {
        if let Some(test) = &self.eq_runtime.compiler.timing_qualification {
            test.note(
                "submitted",
                key.token,
                Some(key.document_revision),
                Some(key),
            );
        } else if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
            s.record(
                "submitted",
                key.token.get(),
                Some(key.document_revision.get()),
                Some(key),
                std::time::Instant::now(),
            );
        }
    }
    pub(super) fn eq_timing_publication_begin(&self, key: &c::DspKey) {
        if let Some(test) = &self.eq_runtime.compiler.timing_qualification {
            test.note(
                "publication_begin",
                key.token,
                Some(key.document_revision),
                Some(key),
            );
        } else if let Some(s) = &self.eq_runtime.compiler.startup_scenario {
            s.record(
                "publication_begin",
                key.token.get(),
                Some(key.document_revision.get()),
                Some(key),
                std::time::Instant::now(),
            );
        }
    }
    pub(super) fn eq_test_qualified_live(
        &mut self,
    ) -> Result<QualifiedLiveAdmission, c::DspReason> {
        let admission = self.eq_qualify_ordinary_live()?;
        if let (Some(test), Some(candidate)) = (
            &self.eq_runtime.compiler.timing_qualification,
            &self.eq_runtime.compiler.ready,
        ) {
            test.note(
                "qualified",
                candidate.key.token,
                Some(candidate.key.document_revision),
                Some(&candidate.key),
            );
        }
        Ok(admission)
    }
}

#[cfg(test)]
pub(super) fn probe(
    owner: &Owner,
    geometry: ReadyGeometry,
    budgets: [u64; 3],
) -> Result<[usize; 5], c::DspReason> {
    let scope = ReviewedScope {
        geometry,
        routes: &[(crate::pcm::NativeSample::F64, crate::pcm::Precision::F64)],
        render_ns: budgets[0],
        native_ns: budgets[1],
        scheduling_ns: budgets[2],
        numerical_policy: p::NUMERICAL_POLICY,
        ramp_policy: p::RAMP_POLICY,
        cost_policy: p::ORDINARY_COST_POLICY,
        endpoint_id: "I factory synthetic output",
        endpoint_owned: None,
        empirical_only: false,
        mode: crate::playback::device::OutputMode::Shared,
    };
    let audit = owner.eq_inspect_ordinary(&scope)?;
    assert!(reviewed_scope().is_some());
    assert!(owner.eq_live_admission().is_none());
    Ok([
        audit.contexts,
        audit.banks,
        audit.selected_plans,
        audit.source_entries,
        audit.source_pairs,
    ])
}

impl Owner {
    pub(super) fn eq_live_binding_state(&self, key: &c::DspKey) -> Result<(), c::DspReason> {
        if context_for(&self.eq_runtime.compiler, key).is_ok_and(|c| c.conversion.is_some()) {
            if self.eq_runtime.compiler.contexts[0]
                .as_ref()
                .is_none_or(|c| c.identity != key.identity)
            {
                return Err(c::DspReason::Stale);
            }
            return self.eq_inspect_factual_live(None);
        }
        if self.eq_live_binding_current(key) {
            Ok(())
        } else {
            Err(c::DspReason::PrimingUnqualified)
        }
    }
    pub(super) fn eq_live_binding_current(&self, key: &c::DspKey) -> bool {
        if context_for(&self.eq_runtime.compiler, key).is_ok_and(|c| c.conversion.is_some()) {
            return self.eq_inspect_factual_live(None).is_ok()
                && self.eq_runtime.compiler.contexts[0]
                    .as_ref()
                    .is_some_and(|c| c.identity == key.identity);
        }
        let Some((scope, snapshot)) = self.ordinary_live_scope() else {
            return false;
        };
        let runtime = &self.eq_runtime.compiler;
        let Some(context) = runtime.contexts[0].as_ref() else {
            return false;
        };
        key.identity == context.identity
            && key.source == context.captured().source
            && key.metadata_revision == context.captured().metadata_revision
            && key.header_policy == context.expected_policy
            && key.rate == context.rate
            && key.layout == context.layout
            && key.precision == context.precision
            && runtime.lane_epoch.map(NonZeroU64::get) == Some(key.identity.output_epoch)
            && scope.geometry.period_frames == 480
            && scope.geometry.buffer_frames == 2400
            && scope.geometry.input_native == crate::pcm::NativeSample::F64
            && context.precision == crate::pcm::Precision::F64
            && scope.deadline().is_ok()
            && scope.context(context).is_ok()
            && self.ordinary_native_live(scope, snapshot).is_ok()
    }
}

#[cfg(test)]
impl TestQualification {
    pub(super) fn replace_snapshot(&mut self, snapshot: crate::playback::device::DeviceSnapshot) {
        self.snapshot = snapshot;
    }
    pub(super) fn refuse_cost(&mut self) {
        self.scope.render_ns = u64::MAX;
    }
}

/// Private startup qualification purpose. Exact integer-FLAC and authenticated
/// stereo F32 processing scopes were independently accepted and adopted on2026-10-24.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartupPurpose {
    ReviewedF64,
    Constructed,
    ReviewedFlacIdentity48,
    // Exact SRC rows adopted after semantic/resource and finite native review.
    ReviewedFlacSrc96,
    ReviewedFlacSrc441,
    // Adopted processing shapes; decoder/provider prerequisites remain separate.
    ReviewedF32(crate::processing::F32StereoConversion),
    // Adopted bounded integer classes; original native provenance remains required.
    ReviewedIntegerF32(
        crate::processing::IntegerF32Class,
        crate::processing::F32StereoConversion,
    ),
    // Adopted actual-Pipeline F64 startup only; no live registry extension.
    ReviewedF64Startup(
        crate::processing::F64NativeClass,
        crate::processing::F64StereoConversion,
    ),
}
pub(super) const LEGACY_STARTUP_SUPPORT: &str = "adopted actual-Pipeline F64 startup from original F32/F64 or canonical integer valid8/16/24/32 (ForceF64; Adaptive only nativeF64/valid32), at48000 identity/44100 or96000 to48000; adopted authenticated canonical I32 valid8/16/24 -> Adaptive F32 at48000 identity or44100 ->48000 SRC; adopted authenticated native F32 -> Adaptive F32 at48000Hz identity or44100Hz ->48000Hz SRC, or adopted native F64 -> F64 at 48000 Hz, or adopted Optional FFmpeg FLAC signed I32/16 or24 valid bits at48000Hz -> Adaptive F32 identity; adopted Optional FFmpeg FLAC signed I32/24 at96000Hz or I32/16 at44100Hz -> Adaptive F32 SRC to48000Hz; stereo/mask3, exact reviewed Shared Extensible Float32 endpoint/period480/buffer2400 and actual numerical3/ramp2/cost1 bank/output";
#[cfg(test)]
pub(super) fn inspect_startup_for_test(context: &EqCompileContext) -> bool {
    StartupPurpose::inspect(context, reviewed_startup_scope().unwrap()).is_ok()
}
impl StartupPurpose {
    fn inspect(
        context: &EqCompileContext,
        facts: &OrdinaryFacts<'_>,
    ) -> Result<Self, c::DspReason> {
        if let Ok(purpose) = Self::inspect_flac(context, facts) {
            return Ok(purpose);
        }
        if let Some(conversion) = context.conversion.as_deref().copied()
            && let Some((class, shape)) = conversion.f64_stereo_startup()
        {
            let actual = context.negotiated.ok_or(c::DspReason::PrimingUnqualified)?;
            let source = &context.captured().source.stream;
            let config = conversion.config();
            let native = match config.source.native {
                crate::pcm::NativeSample::F32 => crate::metadata::technical::Native::F32,
                crate::pcm::NativeSample::F64 => crate::metadata::technical::Native::F64,
                crate::pcm::NativeSample::Integer(n) => {
                    crate::metadata::technical::Native::Integer {
                        signed: n.signed(),
                        container_bits: n.container_bits(),
                        valid_bits: n.valid_bits(),
                    }
                }
            };
            if actual.input_native != config.source.native
                || source.native != native
                || source.sample_rate != config.source.rate
                || source.channel_mask != config.source.layout.mask()
                || config.identity != context.identity
                || context.matrix != conversion.matrix()
                || context.precision != crate::pcm::Precision::F64
                || context.rate != 48000
                || context.layout != crate::pcm::Conventional::Stereo.layout()
                || actual.output != facts.geometry.output
                || actual.period_frames != facts.geometry.period_frames
                || actual.buffer_frames != facts.geometry.buffer_frames
                || config.native_period_frames != actual.buffer_frames
                || context.horizon != 2400
                || context.retired.load(Ordering::Acquire)
            {
                return unqualified();
            }
            return Ok(Self::ReviewedF64Startup(class, shape));
        }
        // Actual unsupported F64 facts must not fall through to the legacy
        // native-F64 fixture/identity route and bypass operation authentication.
        if context.conversion.is_some() && context.precision == crate::pcm::Precision::F64 {
            return unqualified();
        }
        if let Some(conversion) = context.conversion.as_deref().copied()
            && let Some((purpose, native)) = conversion
                .f32_stereo_startup()
                .map(|shape| {
                    (
                        Self::ReviewedF32(shape),
                        crate::metadata::technical::Native::F32,
                    )
                })
                .or_else(|| {
                    conversion
                        .integer_f32_stereo_startup()
                        .and_then(|(class, shape)| {
                            let crate::pcm::NativeSample::Integer(spec) =
                                conversion.config().source.native
                            else {
                                return None;
                            };
                            Some((
                                Self::ReviewedIntegerF32(class, shape),
                                crate::metadata::technical::Native::Integer {
                                    signed: spec.signed(),
                                    container_bits: spec.container_bits(),
                                    valid_bits: spec.valid_bits(),
                                },
                            ))
                        })
                })
        {
            let actual = context.negotiated.ok_or(c::DspReason::PrimingUnqualified)?;
            let source = &context.captured().source.stream;
            let config = conversion.config();
            if actual.input_native != config.source.native
                || source.native != native
                || source.sample_rate != config.source.rate
                || source.channel_mask != config.source.layout.mask()
                || config.identity != context.identity
                || context.matrix != conversion.matrix()
                || context.precision != crate::pcm::Precision::F32
                || context.rate != 48000
                || context.layout.mask() != 3
                || actual.output != facts.geometry.output
                || actual.period_frames != facts.geometry.period_frames
                || actual.buffer_frames != facts.geometry.buffer_frames
                || context.horizon != 2400
                || context.retired.load(Ordering::Acquire)
            {
                return unqualified();
            }
            // Ready is delivered only by the admitted original provider/session.
            // Decoder-specific provenance, trim/EOF and Opus header accounting
            // stay in the captured source and canonical gain resolver, not here.
            return Ok(purpose);
        }
        if context
            .negotiated
            .is_some_and(|g| g.input_native == crate::pcm::NativeSample::F64)
        {
            facts.context(context)?;
            return Ok(Self::ReviewedF64);
        }
        Self::inspect_flac(context, facts)
    }
    fn inspect_flac(
        context: &EqCompileContext,
        facts: &OrdinaryFacts<'_>,
    ) -> Result<Self, c::DspReason> {
        use crate::{metadata::technical as m, pcm};
        let actual = context.negotiated.ok_or(c::DspReason::PrimingUnqualified)?;
        let pcm::NativeSample::Integer(native) = actual.input_native else {
            return unqualified();
        };
        let source = &context.captured().source.stream;
        let purpose = match (source.sample_rate, native.valid_bits()) {
            (48000, 16 | 24) => Self::ReviewedFlacIdentity48,
            (96000, 24) => Self::ReviewedFlacSrc96,
            (44100, 16) => Self::ReviewedFlacSrc441,
            _ => return unqualified(),
        };
        let runtime = crate::playback::runtime::get();
        let stereo = pcm::Conventional::Stereo.layout();
        let matrix = pcm::Matrix::<f32>::new(stereo, stereo, pcm::IncludeLfe::Off)
            .map_err(|_| c::DspReason::PrimingUnqualified)?;
        let basis = p::MatrixBasis::from_matrix(&matrix, source.sample_rate, 48000)
            .map_err(|_| c::DspReason::PrimingUnqualified)?;
        if !runtime.available()
            || runtime.set_id() != "p4-abi2-artwork-packet-20261101-r1-debug"
            || runtime.production_mask() & kouphonic_ffmpeg_abi::CAP_FLAC == 0
            || source.backend != m::Backend::OptionalFfmpeg
            || source.container != m::Container::Flac
            || source.codec != m::Codec::Flac
            || native.container_bits() != 32
            || !native.signed()
            || !matches!(native.valid_bits(), 16 | 24)
            || native.alignment() != pcm::Alignment::Left
            || source.native
                != (m::Native::Integer {
                    signed: true,
                    container_bits: 32,
                    valid_bits: native.valid_bits(),
                })
            || source.channel_mask != 3
            || context.precision != pcm::Precision::F32
            || context.rate != 48000
            || context.layout != stereo
            || context.matrix != basis
            || actual.output != facts.geometry.output
            || actual.period_frames != facts.geometry.period_frames
            || actual.buffer_frames != facts.geometry.buffer_frames
            || context.horizon != 2400
            || context.horizon.min(p::ARITHMETIC_QUANTUM) != 256
            || context.header.is_some()
            || context.expected_policy != runtime.header_gain_policy()
            || context.retired.load(Ordering::Acquire)
        {
            return unqualified();
        }
        // F32 was selected from actual native I32 by from_ready's exact policy
        // check; ForceF64/explicit F64 cannot yield this precision. Source codec
        // and exact approved runtime are authenticated separately from bit width.
        Ok(purpose)
    }
}

impl Owner {
    pub(super) fn eq_prepare_startup_guard(
        &mut self,
        snapshot: &crate::playback::device::DeviceSnapshot,
    ) -> Result<StartupPurpose, c::DspReason> {
        if self.eq_runtime.compiler.contexts[0]
            .as_ref()
            .is_some_and(|c| c.conversion.is_some())
        {
            return self.eq_inspect_factual_startup(snapshot);
        }
        #[cfg(not(test))]
        return unqualified();
        #[cfg(test)]
        if let Some(scenario) = self
            .eq_runtime
            .compiler
            .startup_scenario
            .clone()
            .filter(|s| s.enabled)
        {
            let opens = scenario.opens.lock().unwrap();
            let opened = opens
                .iter()
                .find(|o| o.epoch == snapshot.generation)
                .ok_or(c::DspReason::Busy)?;
            let expected_period = scenario.expected_period.load(Ordering::Acquire);
            if (expected_period != 0 && expected_period != opened.period as u64)
                || scenario
                    .expected_endpoint
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|id| id != &opened.endpoint)
            {
                return unqualified();
            }
            let facts = OrdinaryFacts {
                geometry: ReadyGeometry {
                    period_frames: opened.period,
                    buffer_frames: opened.buffer,
                    input_native: opened.input_native,
                    output: opened.tuple,
                },
                routes: &[(crate::pcm::NativeSample::F64, crate::pcm::Precision::F64)],
                numerical_policy: p::NUMERICAL_POLICY,
                ramp_policy: p::RAMP_POLICY,
                cost_policy: p::ORDINARY_COST_POLICY,
                endpoint_id: &opened.endpoint,
                mode: crate::playback::device::OutputMode::Shared,
            };
            // No render/native/scheduler nanoseconds exist in this test scope.
            return self.eq_inspect_startup_facts(&facts, snapshot);
        }
        #[cfg(test)]
        {
            let facts = reviewed_startup_scope().ok_or(c::DspReason::PrimingUnqualified)?;
            self.eq_inspect_startup_facts(facts, snapshot)
        }
    }
    fn eq_inspect_startup_facts(
        &mut self,
        facts: &OrdinaryFacts<'_>,
        snapshot: &crate::playback::device::DeviceSnapshot,
    ) -> Result<StartupPurpose, c::DspReason> {
        let runtime = &self.eq_runtime.compiler;
        let candidate = runtime.ready.as_ref().ok_or(c::DspReason::Busy)?;
        let key = &candidate.key;
        if facts.geometry.period_frames == 0
            || facts.geometry.buffer_frames < facts.geometry.period_frames
            || facts.geometry.buffer_frames > p::MAX_HORIZON
            || facts.geometry.output.rate() != 48000
            || facts.geometry.output.layout().mask() != 3
            || facts.geometry.output.encoding() != crate::pcm::Encoding::Float32
            || facts.geometry.output.form()
                != crate::playback::output_policy::HeaderForm::Extensible
            || facts.numerical_policy != p::NUMERICAL_POLICY
            || facts.ramp_policy != p::RAMP_POLICY
            || facts.cost_policy != p::ORDINARY_COST_POLICY
        {
            return unqualified();
        }
        if !self.eq_startup_receipt_matches(key)
            || runtime.closed
            || runtime.contexts[1].is_some()
            || runtime.render_records.iter().any(Option::is_some)
            || runtime.preflight.is_some()
            || runtime.live_pending.is_some()
            || runtime.source.has_ready()
            || runtime.latest.as_ref() != Some(key)
        {
            return Err(c::DspReason::Stale);
        }
        let context = context_for(runtime, key)?;
        if !matches!(&context.capture, CaptureSource::Ready(_))
            || runtime.contexts[0]
                .as_ref()
                .is_none_or(|ctx| ctx.identity != key.identity)
            || snapshot.source_session != key.identity.source_generation
            || Some(context.identity.output_epoch) != runtime.lane_epoch.map(NonZeroU64::get)
            || candidate.profile.id != key.profile_id
            || candidate.profile.revision != key.profile_revision
            || runtime
                .intent
                .is_none_or(|i| i.target != candidate.profile.target_loudness)
        {
            return Err(c::DspReason::Stale);
        }
        facts.native(snapshot, context)?;
        let purpose = StartupPurpose::inspect(context, facts)?;
        let preparation = candidate.prepared.preparation_view();
        if preparation.numerical().input_basis() != context.basis {
            return Err(c::DspReason::Stale);
        }
        facts.bank(preparation.numerical(), context)?;
        let service = runtime.service.as_ref().ok_or(c::DspReason::Stale)?;
        let queue = service
            .shared
            .queue
            .lock()
            .map_err(|_| c::DspReason::Busy)?;
        if queue.active.is_some()
            || queue.pending.is_some()
            || queue.result.is_some()
            || queue.leased.as_ref() != Some(key)
        {
            return Err(c::DspReason::Busy);
        }
        drop(queue);
        let installed = runtime
            .lane
            .as_ref()
            .and_then(render::Port::installed_output_setup)
            .ok_or(c::DspReason::Busy)?;
        if runtime.output.installed_intent() != Some(installed.intent)
            || installed.output_epoch.get() != key.identity.output_epoch
            || installed.rate != key.rate
            || installed.precision != key.precision
        {
            return Err(c::DspReason::Stale);
        }
        #[cfg(test)]
        if let Some(scenario) = &runtime.startup_scenario {
            scenario.bind(key)?;
        }
        self.eq_runtime
            .compiler
            .ready
            .as_mut()
            .unwrap()
            .prepared
            .require_ordinary_scalar_cost()?;
        Ok(purpose)
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/support/eq_normal_owner_20261023.rs"]
mod normal_qualification_owner;
