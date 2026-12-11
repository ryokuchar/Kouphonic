//! Admission joins actual constructed conversion, initialized native geometry,
//! source provenance and retained owners. No endpoint or measured-time registry.
use super::*;

fn factual_context(
    context: &EqCompileContext,
    allow_integer_dry: bool,
) -> Result<(), c::DspReason> {
    let conversion = context
        .conversion
        .as_deref()
        .ok_or(c::DspReason::PrimingUnqualified)?;
    let actual = context.negotiated.ok_or(c::DspReason::PrimingUnqualified)?;
    let config = conversion.config();
    let source = &context.captured().source.stream;
    let native = match config.source.native {
        crate::pcm::NativeSample::F32 => crate::metadata::technical::Native::F32,
        crate::pcm::NativeSample::F64 => crate::metadata::technical::Native::F64,
        crate::pcm::NativeSample::Integer(n) => crate::metadata::technical::Native::Integer {
            signed: n.signed(),
            container_bits: n.container_bits(),
            valid_bits: n.valid_bits(),
        },
    };
    if context.retired.load(Ordering::Acquire)
        || config.identity != context.identity
        || config.source.validate().is_err()
        || config.source.native != actual.input_native
        || config.source.rate != source.sample_rate
        || config.source.layout.mask() != source.channel_mask
        || config.source.native != actual.input_native
        || source.native != native
        || config.source.revision != context.identity.spec_revision
        || config.output_rate != context.rate
        || config.output_layout != context.layout
        || config.encoding != actual.output.encoding()
        || actual.output.rate() != context.rate
        || actual.output.layout() != context.layout
        || actual.period_frames == 0
        || actual.buffer_frames == 0
        || actual.period_frames > actual.buffer_frames
        || config.native_period_frames != actual.buffer_frames
        || config.slot_frames == 0
        || conversion.selected_precision() != context.precision
        || conversion.matrix() != context.matrix
        || context.matrix.active_channels() != conversion.active_channels()
        || context.matrix.eq_channels() != conversion.eq_channels()
        || context.horizon == 0
        || context.horizon > p::MAX_HORIZON
        || conversion.arithmetic_quantum() == 0
    {
        return Err(c::DspReason::Stale);
    }
    // I32 remains dry until the original worker publishes its actual float cut.
    // A never reinterprets a slot or invents W from decoded-ahead progress.
    if conversion.integer_bridge_required() && !allow_integer_dry {
        return Err(c::DspReason::Busy);
    }
    Ok(())
}

fn factual_bank(bank: &p::CompiledDsp, context: &EqCompileContext) -> Result<(), c::DspReason> {
    factual_context(context, false)?;
    if bank.rate() != context.rate
        || bank.precision() != context.precision
        || bank.channels() != context.layout.channels()
        || bank.active_channels() != context.matrix.active_channels()
        || bank.eq_channels() != context.matrix.eq_channels()
        || bank.horizon() != context.horizon
        || bank.input_basis() != context.basis
        || bank.coefficient_view().len() > c::MAX_POINTS
    {
        return Err(c::DspReason::Stale);
    }
    // Checked work descriptions are observations, not a fabricated scheduler
    // deadline. R must reserve actual state/transition/transaction capacity.
    bank.filter_work(context.horizon.min(p::ARITHMETIC_QUANTUM))
        .map_err(|_| c::DspReason::ResourceLimit)?;
    Ok(())
}

impl Owner {
    pub(super) fn eq_factual_native_contexts(
        &self,
        snapshot: &crate::playback::device::DeviceSnapshot,
    ) -> Result<(), c::DspReason> {
        self.eq_factual_native_contexts_with(snapshot, false)
    }
    pub(super) fn eq_factual_payload_contexts(
        &self,
        snapshot: &crate::playback::device::DeviceSnapshot,
        descriptor: &c::ProcessingDescriptorKey,
        dry: bool,
    ) -> Result<(), c::DspReason> {
        self.eq_factual_native_contexts_with(snapshot, true)?;
        let key = descriptor.dsp();
        let prospective = self.eq_bridge_prospective(key);
        let context = if let Some(context) = prospective.as_deref().filter(|context| {
            context.incarnation.is_some_and(|worker| {
                worker.representation() == descriptor.representation()
                    && worker.source_binding() == descriptor.source_binding()
            })
        }) {
            context
        } else {
            admission::context_for(&self.eq_runtime.compiler, key)?
        };
        if key.rate != context.rate
            || key.layout != context.layout
            || key.precision != context.precision
            || context.incarnation.is_none_or(|worker| {
                worker.representation() != descriptor.representation()
                    || worker.source_binding() != descriptor.source_binding()
            })
        {
            return Err(c::DspReason::Stale);
        }
        factual_context(context, dry)
    }
    fn eq_factual_native_contexts_with(
        &self,
        snapshot: &crate::playback::device::DeviceSnapshot,
        allow_integer_dry: bool,
    ) -> Result<(), c::DspReason> {
        let runtime = &self.eq_runtime.compiler;
        let output = snapshot.output.as_ref().ok_or(c::DspReason::Busy)?;
        let current = runtime.contexts[0]
            .as_ref()
            .or(runtime.contexts[1].as_ref())
            .ok_or(c::DspReason::Busy)?;
        if runtime.closed
            || runtime.lane.is_none()
            || runtime.lane_epoch.map(NonZeroU64::get) != Some(snapshot.generation)
            || runtime.contexts[0]
                .as_ref()
                .is_some_and(|c| snapshot.source_session != c.identity.source_generation)
            || snapshot.failure.is_some()
            || snapshot.teardown_failure.is_some()
            || snapshot.output_stop_acknowledged
            || output.endpoint_id.is_empty()
        {
            return Err(c::DspReason::OutputRetired);
        }
        for context in runtime.contexts.iter().flatten() {
            factual_context(context, allow_integer_dry)?;
            let geometry = context.negotiated.unwrap();
            let tuple = geometry.output;
            if context.identity.output_epoch != snapshot.generation
                || context.identity.device_generation != snapshot.device_generation
                || context.identity.session != current.identity.session
                || context.identity.settings_revision != current.identity.settings_revision
                || geometry.period_frames != output.period_frames
                || geometry.buffer_frames != output.buffer_frames as usize
                || tuple.rate() != output.format.sample_rate
                || tuple.layout().channels() != usize::from(output.format.channels)
                || u64::from(tuple.layout().mask()) != output.format.channel_mask
                || tuple.container_bits() != output.format.container_bits
                || tuple.valid_bits() != output.format.valid_bits
                || tuple.encoding().integer()
                    != (output.format.encoding
                        == crate::playback::conversion::SampleEncoding::SignedInteger)
            {
                return Err(c::DspReason::Stale);
            }
        }
        // Both actual Shared and Exclusive are admitted by their native owner.
        // Mode/endpoint are never selected or modified by this coordinator.
        Ok(())
    }
    pub(super) fn eq_inspect_factual_bank(
        &self,
        key: &c::DspKey,
        bank: &p::CompiledDsp,
    ) -> Result<(), c::DspReason> {
        let context = admission::context_for(&self.eq_runtime.compiler, key)?;
        factual_bank(bank, context)?;
        self.eq_factual_native_contexts(self.view.playback.as_ref().ok_or(c::DspReason::Busy)?)
    }
    pub(super) fn eq_inspect_factual_live(
        &self,
        prospective: Option<(&c::DspKey, &c::EqProfile, &render::Prepared)>,
    ) -> Result<(), c::DspReason> {
        let runtime = &self.eq_runtime.compiler;
        let snapshot = self.view.playback.as_ref().ok_or(c::DspReason::Busy)?;
        if snapshot.state != crate::playback::device::DeviceState::Playing
            || !snapshot.clock_available
        {
            return Err(c::DspReason::Busy);
        }
        self.eq_factual_native_contexts(snapshot)?;
        if prospective.is_some() && runtime.ready.is_some() {
            return Err(c::DspReason::Busy);
        }
        if let Some(service) = &runtime.service {
            let q = service
                .shared
                .queue
                .try_lock()
                .map_err(|_| c::DspReason::Busy)?;
            if q.active.is_some() || q.pending.is_some() || q.result.is_some() {
                return Err(c::DspReason::Busy);
            }
            let expected = prospective
                .map(|(k, _, _)| k)
                .or_else(|| runtime.ready.as_ref().map(|r| &r.key))
                .or_else(|| runtime.source.ordinary_pending_key());
            if q.leased.as_ref() != expected {
                return Err(c::DspReason::Busy);
            }
        }
        for record in runtime.render_records.iter().flatten() {
            if record.preparation.key() != &record.key {
                return Err(c::DspReason::Stale);
            }
            let key = record.binding.as_ref().map_or(&record.key, |b| &b.key);
            let context = admission::context_for(runtime, key)?;
            // A source exchange retains allocation anchors. R owns B's actual
            // replacement numerical state; A cannot treat A's old basis as B's.
            if record.binding.is_none() {
                factual_bank(record.preparation.numerical(), context)?;
            }
        }
        let candidate = prospective.or_else(|| {
            runtime
                .ready
                .as_ref()
                .map(|r| (&r.key, &*r.profile, &*r.prepared))
        });
        if let Some((key, profile, prepared)) = candidate {
            let stamp = c::IntentStamp {
                revision: key.dsp_revision,
                document: key.document_revision,
                profile: key.profile_id,
                profile_revision: key.profile_revision,
                target: profile.target_loudness,
            };
            let processing = self.eq_processing_intent_for(stamp);
            if processing.is_none_or(|p| {
                !p.matches_profile(profile)
                    || p.stamp().revision != key.dsp_revision
                    || p.stamp().document != key.document_revision
            }) || prepared.key != *key
                || profile.id != key.profile_id
                || profile.revision != key.profile_revision
                || (!self.eq_preflight_matches(key) && runtime.latest.as_ref() != Some(key))
            {
                return Err(c::DspReason::Stale);
            }
            factual_bank(
                prepared.preparation_view().numerical(),
                admission::context_for(runtime, key)?,
            )?;
        }
        if let Some(packet) = runtime.source.ordinary_pending() {
            let basis = packet.basis();
            if Some(basis.output_epoch) != runtime.lane_epoch
                || Some(basis.latest) != runtime.intent
            {
                return Err(c::DspReason::Stale);
            }
            for entry in packet.ordinary_entries().iter().flatten() {
                let context = admission::context_for(runtime, entry.next_source_key())?;
                factual_context(context, false)?;
                if entry.conversion_basis() != context.basis
                    || entry.horizon() != context.horizon
                    || !runtime
                        .render_records
                        .iter()
                        .flatten()
                        .any(|r| &r.key == entry.anchor_key())
                {
                    return Err(c::DspReason::Stale);
                }
            }
        }
        Ok(())
    }
    pub(super) fn eq_inspect_factual_startup(
        &self,
        snapshot: &crate::playback::device::DeviceSnapshot,
    ) -> Result<admission::StartupPurpose, c::DspReason> {
        let runtime = &self.eq_runtime.compiler;
        let candidate = runtime.ready.as_ref().ok_or(c::DspReason::Busy)?;
        let key = &candidate.key;
        if !self.eq_startup_receipt_matches(key)
            || runtime.contexts[1].is_some()
            || runtime.render_records.iter().any(Option::is_some)
            || runtime.preflight.is_some()
            || runtime.live_pending.is_some()
            || runtime.source.has_ready()
            || runtime.latest.as_ref() != Some(key)
        {
            return Err(c::DspReason::Stale);
        }
        let context = admission::context_for(runtime, key)?;
        if !matches!(context.capture, CaptureSource::Ready(_))
            || runtime.contexts[0]
                .as_ref()
                .is_none_or(|c| c.identity != key.identity)
            || candidate.profile.id != key.profile_id
            || candidate.profile.revision != key.profile_revision
            || runtime
                .intent
                .is_none_or(|i| i.target != candidate.profile.target_loudness)
        {
            return Err(c::DspReason::Stale);
        }
        self.eq_factual_native_contexts(snapshot)?;
        factual_bank(candidate.prepared.preparation_view().numerical(), context)?;
        let service = runtime.service.as_ref().ok_or(c::DspReason::Stale)?;
        let q = service
            .shared
            .queue
            .try_lock()
            .map_err(|_| c::DspReason::Busy)?;
        if q.active.is_some()
            || q.pending.is_some()
            || q.result.is_some()
            || q.leased.as_ref() != Some(key)
        {
            return Err(c::DspReason::Busy);
        }
        drop(q);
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
        Ok(admission::StartupPurpose::Constructed)
    }
}
