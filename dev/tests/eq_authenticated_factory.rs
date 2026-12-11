//! Real Ready/capture/compiler/retained-plan controls. Budgets are deliberately
//! synthetic predicate inputs; these executions qualify no timing or hardware.
use super::*;
#[path = "eq_paced_factory_timing.rs"]
mod paced;

struct NoReads;
impl crate::decoder_provider::Authority for NoReads {
    fn validate(&mut self, _: &worker::Segment) -> crate::decoder_provider::Result<()> {
        panic!("factory capture fixture must not open music")
    }
}

#[test]
fn factory_selected_source_generation_tracks_promoted_current_context() {
    let sandbox = Sandbox::new("eq-factory-promoted-source");
    let (mut owner, mut rig, a) = initial(&sandbox);
    owner.eq_submit_output(QualifiedLiveAdmission(())).unwrap();
    owner
        .eq_runtime
        .compiler
        .ready
        .as_mut()
        .unwrap()
        .prepared
        .require_ordinary_scalar_cost()
        .unwrap();
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    for _ in 0..4 {
        rig.step(&mut owner);
    }
    let a_snapshot = paced::snapshot(&a);
    let trace = admission::TestQualification::new(&owner, a_snapshot.clone(), 3_727_800);
    let (_, mut b_ready) = actual_ready(2);
    b_ready.identity.source_generation = 2;
    let b = Arc::new(EqCompileContext::from_ready(&b_ready, NonZeroU64::new(2).unwrap()).unwrap());
    assert_eq!(a.identity.session, b.identity.session);
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    assert!(trace.native_contexts(&owner, &a_snapshot).is_ok());
    let mut b_snapshot = a_snapshot.clone();
    b_snapshot.source_session = 2;
    assert_eq!(
        trace.native_contexts(&owner, &b_snapshot),
        Err(c::DspReason::Stale)
    );

    // Isolate factory role selection: model the already-retired A context, then
    // use the real promotion method. This is no native B retirement witness.
    let retained_a = owner.eq_runtime.compiler.contexts[0].take().unwrap();
    owner.eq_promote_compile_successor(b.identity).unwrap();
    assert!(Arc::ptr_eq(
        owner.eq_runtime.compiler.contexts[0].as_ref().unwrap(),
        &b
    ));
    assert!(trace.native_contexts(&owner, &b_snapshot).is_ok());
    assert_eq!(
        trace.native_contexts(&owner, &a_snapshot),
        Err(c::DspReason::Stale)
    );
    owner.eq_runtime.compiler.contexts[1] = Some(retained_a.clone());
    assert!(
        trace.native_contexts(&owner, &b_snapshot).is_ok(),
        "retained A is not the selected source"
    );

    for field in 0..4 {
        let (_, mut invalid) = actual_ready(3);
        invalid.identity.source_generation = 3;
        match field {
            0 => invalid.identity.session += 1,
            1 => invalid.identity.settings_revision += 1,
            2 => invalid.identity.output_epoch += 1,
            _ => {
                invalid.identity.device_generation += 1;
                invalid.decision.endpoint.generation += 1;
            }
        }
        let invalid =
            Arc::new(EqCompileContext::from_ready(&invalid, NonZeroU64::new(3).unwrap()).unwrap());
        owner.eq_runtime.compiler.contexts[1] = Some(invalid);
        assert_eq!(
            trace.native_contexts(&owner, &b_snapshot),
            Err(c::DspReason::Stale)
        );
    }
    owner.eq_runtime.compiler.contexts[1] = None;
    let selected = owner.eq_runtime.compiler.contexts[0].take().unwrap();
    assert_eq!(
        trace.native_contexts(&owner, &b_snapshot),
        Err(c::DspReason::Stale)
    );
    // Restore the untouched rig's original context before its ordinary cleanup.
    owner.eq_runtime.compiler.contexts[0] = Some(retained_a);
    drop(selected);
    assert!(owner.eq_live_admission().is_none());
    rig.close(&mut owner);
}
fn actual_ready(marker: u8) -> (Arc<EqCompileContext>, crate::playback::session::Ready) {
    actual_ready_gain(marker, -7.0)
}
fn actual_ready_gain(
    marker: u8,
    gain: f64,
) -> (Arc<EqCompileContext>, crate::playback::session::Ready) {
    let base = context(marker, gain);
    let provider =
        crate::playback::session::source::Owner::new(NoReads, crate::playback::runtime::get());
    let capture = provider
        .bind_loudness(u64::from(marker), base.captured().clone())
        .unwrap();
    let tuple = policy::Tuple::new(
        48000,
        3,
        pcm::Encoding::Float32,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "I factory synthetic output".into(),
            generation: 1,
        },
        policy::Source {
            rate: 48000,
            layout: base.layout,
            native: pcm::NativeSample::F64,
        },
        policy::Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    let ready = crate::playback::session::Ready {
        identity: base.identity,
        spec: pcm::StreamSpec {
            rate: 48000,
            layout: base.layout,
            native: pcm::NativeSample::F64,
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: Some(8192),
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Verified {
                leading: 0,
                trailing: 0,
            },
            timebase: pcm::Rational::new(1, 48000).unwrap(),
            revision: 1,
        },
        decision,
        period_frames: 480,
        buffer_frames: 1056,
        boundary_trim_unknown: false,
        incarnation: None, // This fixture does not create a decoder worker.
        conversion: None,
        dsp_facts: Some(Arc::new(crate::playback::session::source::DspFacts {
        seek_supported:true,
            loudness: Some(capture),
            inspection_header: None,
            expected_runtime_policy: None,
        })),
    };
    (
        Arc::new(EqCompileContext::from_ready(&ready, base.revision).unwrap()),
        ready,
    )
}
#[test]
fn actual_pipeline_ready_facts_reject_different_source_policy_and_epoch() {
    let (_, mut ready) = actual_ready_gain(7, -6.0);
    let tuple = ready.decision.wire.tuple();
    let config = crate::processing::ConversionConfig {
        source: ready.spec,
        identity: ready.identity,
        output_rate: tuple.rate(),
        output_layout: tuple.layout(),
        encoding: tuple.encoding(),
        precision: ready.decision.requested.precision,
        explicit_f64_stage: false,
        include_lfe: ready.decision.requested.include_lfe,
        lossless_integer_decoder: false,
        ordinary_eq: false,
        phase: crate::processing::FramePhase::ZERO,
        slot_frames: 528,
        native_period_frames: ready.buffer_frames,
    };
    let facts = |config| {
        crate::processing::Pipeline::new(crate::processing::Plan::new(config).unwrap())
            .unwrap()
            .conversion_facts()
            .unwrap()
    };
    ready.conversion = Some(facts(config));
    assert!(EqCompileContext::from_ready(&ready, NonZeroU64::new(77).unwrap()).is_ok());
    for variant in 0..7 {
        let mut other = config;
        match variant {
            0 => other.identity.output_epoch += 1,
            1 => other.source.timebase = crate::pcm::Rational::new(1, 44100).unwrap(),
            2 => other.output_rate = 44100,
            3 => other.precision = crate::pcm::PrecisionPolicy::ForceF64,
            4 => other.explicit_f64_stage = true,
            5 => other.include_lfe = crate::pcm::IncludeLfe::On,
            6 => other.native_period_frames += 1,
            _ => unreachable!(),
        }
        ready.conversion = Some(facts(other));
        assert!(
            EqCompileContext::from_ready(&ready, NonZeroU64::new(77).unwrap()).is_err(),
            "variant {variant}"
        );
    }
}

fn rig(owner: &mut Owner, ready: &crate::playback::session::Ready) -> Rig {
    let (writer, mut renderer, control) = t::transport(
        &ready.decision,
        t::Fence {
            epoch: ready.identity.output_epoch,
            device: ready.identity.device_generation,
            session: ready.identity.session,
            settings: ready.identity.settings_revision,
        },
        64,
        ready.buffer_frames,
    )
    .unwrap();
    owner.eq_runtime.compiler.lane = Some(renderer.reserve_dsp(pcm::Precision::F64).unwrap());
    owner.eq_runtime.compiler.lane_epoch = NonZeroU64::new(ready.identity.output_epoch);
    let mut worker = worker::Worker::new(Factory, writer);
    worker.set_period_guard(ready.period_frames).unwrap();
    worker
        .start(
            worker::Segment {
                spec: ready.spec.clone(),
                identity: ready.identity,
                decision: ready.decision.clone(),
                membership_revision: 1,
                query_revision: 1,
                lossless_integer: false,
                decode_generation: 1,
            },
            None,
        )
        .unwrap();
    Rig {
        worker,
        renderer,
        control,
        out: Output {
            rate: 48000,
            frames: 0,
            fail: false,
        },
        epoch: ready.identity.output_epoch,
    }
}
fn initial(sandbox: &Sandbox) -> (Owner, Rig, Arc<EqCompileContext>) {
    let (context, ready_facts) = actual_ready(1);
    let mut owner = owner(sandbox, document());
    install(&mut owner, EqSegmentRole::Current, context.clone());
    let rig = rig(&mut owner, &ready_facts);
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    ready(&mut owner, token);
    (owner, rig, context)
}
fn inspect(owner: &Owner, ctx: &EqCompileContext) -> Result<[usize; 5], c::DspReason> {
    admission::probe(
        owner,
        ctx.negotiated.unwrap(),
        [1_000_000, 2_000_000, 3_000_000],
    )
}

#[test]
fn factory_ready_budget_and_exact_key_predicates_preserve_original_owners() {
    let sandbox = Sandbox::new("eq-authenticated-factory");
    let (mut owner, rig, ctx) = initial(&sandbox);
    assert_eq!(inspect(&owner, &ctx).unwrap(), [1, 1, 0, 0, 0]);
    let geometry = ctx.negotiated.unwrap();
    assert!(admission::probe(&owner, geometry, [u64::MAX, 1, 1]).is_err());
    assert!(admission::probe(&owner, geometry, [9_999_999, 1, 1]).is_err());
    assert!(
        admission::probe(
            &owner,
            ReadyGeometry {
                buffer_frames: 1024,
                ..geometry
            },
            [1, 1, 1]
        )
        .is_err()
    );
    let candidate = owner.eq_runtime.compiler.ready.as_mut().unwrap();
    let old_key = candidate.prepared.key.clone();
    candidate.prepared.key.source.object_key = c::BoundedVec::new(vec![9]).unwrap();
    assert_eq!(inspect(&owner, &ctx).err(), Some(c::DspReason::Stale));
    owner
        .eq_runtime
        .compiler
        .ready
        .as_mut()
        .unwrap()
        .prepared
        .key = old_key;
    let original = owner.eq_runtime.compiler.contexts[0]
        .replace(context(1, -7.0))
        .unwrap();
    assert!(
        inspect(&owner, &ctx).is_err(),
        "matrix fixture is not a Ready witness"
    );
    owner.eq_runtime.compiler.contexts[0] = Some(original);
    assert_eq!(inspect(&owner, &ctx).unwrap(), [1, 1, 0, 0, 0]);
    assert!(owner.view.eq.applied.is_none());
    assert!(owner.eq_live_admission().is_none());
    rig.close(&mut owner);
}

#[test]
fn factory_authenticates_actual_selected_plans_and_source_packet() {
    let sandbox = Sandbox::new("eq-authenticated-selected");
    let (mut owner, mut rig, ctx) = initial(&sandbox);
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    for _ in 0..32 {
        rig.step(&mut owner);
        if owner.view.eq.applied.is_some() {
            break;
        }
    }
    assert!(owner.view.eq.applied.is_some());
    let app = app(&owner);
    // This fixture inspects retained preparations through its explicit private
    // publication capability. Default Assess correctly defers at the closed
    // live gate; it cannot be used to await this preparation-only audit.
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let edit = topology_edit(&mut owner, &app, -0.5);
    ready(&mut owner, edit);
    assert_eq!(inspect(&owner, &ctx).unwrap(), [1, 2, 1, 0, 0]);
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    rig.step(&mut owner); // original second descriptor is now retained by R
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let edit = topology_edit(&mut owner, &app, -0.75);
    ready(&mut owner, edit);
    assert_eq!(inspect(&owner, &ctx).unwrap(), [1, 3, 2, 0, 0]);
    assert!(owner.eq_live_admission().is_none());
    rig.close(&mut owner);

    let sandbox = Sandbox::new("eq-authenticated-source");
    let (mut owner, mut rig, ctx) = initial(&sandbox);
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    for _ in 0..32 {
        rig.step(&mut owner);
        if owner.view.eq.applied.is_some() {
            break;
        }
    }
    let (successor, _) = actual_ready(2);
    install(&mut owner, EqSegmentRole::Successor, successor);
    owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner
            .eq_runtime
            .compiler
            .source
            .ordinary_pending()
            .is_some()
    });
    assert_eq!(inspect(&owner, &ctx).unwrap(), [2, 1, 0, 1, 0]);
    assert!(owner.eq_live_admission().is_none());
    rig.close(&mut owner);
}

#[test]
fn guarded_output_refusal_keeps_native_receipts_and_waits_for_new_intent() {
    let sandbox = Sandbox::new("eq-authenticated-output");
    let (mut owner, mut rig, ctx) = initial(&sandbox);
    owner.eq_submit_output(QualifiedLiveAdmission(())).unwrap();
    owner
        .eq_runtime
        .compiler
        .ready
        .as_mut()
        .unwrap()
        .prepared
        .require_ordinary_scalar_cost()
        .unwrap();
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    for _ in 0..40 {
        rig.step(&mut owner);
    }
    assert!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .ordinary_scalar_guard_active()
    );
    assert!(owner.view.eq.applied.is_some());
    let accepted = owner.view.eq.output.accepted.unwrap();
    let applied = owner.view.eq.applied.as_ref().unwrap().clone();
    // The held output is checked by R, without inventing another pending edit.
    assert_eq!(inspect(&owner, &ctx).unwrap(), [1, 1, 0, 0, 0]);
    // Earlier admitted output can finish after the newer explicit refusal.
    owner.eq_record_output_intent(0.75, 100).unwrap();
    owner.eq_submit_output(QualifiedLiveAdmission(())).unwrap();
    owner
        .eq_record_output_intent(f64::from_bits(1), 101)
        .unwrap();
    let revision = owner.view.eq.output.prepared_revision.unwrap();
    assert_eq!(
        owner.eq_submit_output(QualifiedLiveAdmission(())).err(),
        Some(c::DspReason::PrimingUnqualified)
    );
    assert!(owner.view.eq.output.message.contains("deferred"));
    assert!(
        owner
            .eq_runtime
            .compiler
            .output
            .ordinary_pending()
            .is_none()
    );
    for _ in 0..3 {
        owner.eq_output_tick();
    }
    assert_eq!(owner.view.eq.output.prepared_revision, Some(revision));
    assert!(
        owner
            .eq_runtime
            .compiler
            .output
            .ordinary_pending()
            .is_none(),
        "no automatic retry"
    );
    assert_eq!(owner.view.eq.output.accepted.unwrap(), accepted);
    assert!(Arc::ptr_eq(
        owner.view.eq.applied.as_ref().unwrap(),
        &applied
    ));
    for _ in 0..40 {
        rig.step(&mut owner);
    }
    assert!(owner.view.eq.output.accepted.unwrap().revision > accepted.revision);
    assert!(
        owner.view.eq.output.message.contains("deferred"),
        "older actual acceptance must not erase the newer refusal"
    );
    owner.eq_record_output_intent(0.5, 102).unwrap();
    assert!(owner.view.eq.output.prepared_revision.unwrap() > revision);
    let newer_message = owner.view.eq.output.message.clone();
    // Stale refusal consumer injection only; no native fault is claimed.
    owner.eq_output_cost_refused(
        NonZeroU64::new(ctx.identity.output_epoch).unwrap(),
        revision,
    );
    assert_eq!(owner.view.eq.output.message, newer_message);
    owner.eq_submit_output(QualifiedLiveAdmission(())).unwrap();
    for _ in 0..40 {
        rig.step(&mut owner);
    }
    assert!(owner.view.eq.output.accepted.unwrap().revision > accepted.revision);
    assert!(owner.eq_live_admission().is_none());
    rig.close(&mut owner);
}

#[test]
fn qualified_prospective_refusal_preserves_admitted_intent_and_existing_b() {
    let sandbox = Sandbox::new("eq-qualified-prospective-refusal");
    let (mut owner, mut rig, ctx) = initial(&sandbox);
    owner.eq_submit_output(QualifiedLiveAdmission(())).unwrap();
    owner
        .eq_runtime
        .compiler
        .ready
        .as_mut()
        .unwrap()
        .prepared
        .require_ordinary_scalar_cost()
        .unwrap();
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    for _ in 0..4 {
        rig.step(&mut owner);
    }
    assert!(owner.view.eq.applied.is_some());
    let trace = admission::TestQualification::new(&owner, paced::snapshot(&ctx), 3_727_800);
    owner.eq_runtime.compiler.timing_qualification = Some(trace);
    let (b, _) = actual_ready(2);
    install(&mut owner, EqSegmentRole::Successor, b);
    owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.submitted().is_some()
    });
    let admitted = owner.eq_runtime.compiler.intent;
    let request = owner.eq_runtime.compiler.source.submitted();
    let applied = owner.view.eq.applied.as_ref().unwrap().clone();
    let shared = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .clone();
    let hold = shared.gate.arm();
    let app = app(&owner);
    let latest = topology_edit(&mut owner, &app, -0.5);
    wait(|| shared.gate.reached.load(Ordering::Acquire));
    drop(hold);
    wait(|| shared.queue.lock().unwrap().result.is_some());
    {
        let mut queue = shared.queue.lock().unwrap();
        let completion = queue.result.as_mut().unwrap();
        assert!(completion.result.is_ok());
        let actual = &completion.job.context;
        let matrix =
            pcm::Matrix::<f64>::new(actual.layout, actual.layout, pcm::IncludeLfe::Off).unwrap();
        let shorter = EqCompileContext::from_matrix(
            Arc::new(actual.captured().clone()),
            None,
            None,
            actual.identity,
            &matrix,
            actual.rate,
            actual.revision,
            64,
        )
        .unwrap();
        // Explicit stale-certificate consumer injection. P creates a valid
        // same-profile/same-source numerical object with a shorter horizon;
        // this is not claimed as an observed compiler defect or allowed tuple.
        let result = compile_profile(
            &mut p::DspCompiler::new(p::DspCompiler::CACHE_BYTES).unwrap(),
            &completion.job.profile,
            &shorter,
            || false,
        )
        .unwrap();
        assert_eq!(result.0.horizon(), 64);
        completion.result = Ok(CompileOutput::Profile(Box::new(result)));
    }
    wait(|| {
        service(&mut owner);
        owner.view.eq.deferred.is_some()
    });
    assert_eq!(owner.eq_runtime.compiler.intent, admitted);
    assert_eq!(owner.eq_runtime.compiler.source.submitted(), request);
    assert!(Arc::ptr_eq(
        owner.view.eq.applied.as_ref().unwrap(),
        &applied
    ));
    assert_eq!(
        owner
            .view
            .eq
            .saved
            .active_profile()
            .unwrap()
            .points
            .as_slice()[0]
            .gain_db
            .get(),
        -0.5
    );
    assert!(owner.eq_runtime.compiler.preflight.is_none());
    assert!(owner.eq_live_admission().is_none());
    app.try_take_eq_result(latest).unwrap().unwrap();
    rig.close(&mut owner);
}

#[test]
fn completed_candidate_publication_is_attempted_in_the_same_owner_turn() {
    let sandbox = Sandbox::new("eq-same-turn-publication");
    let (mut owner, mut rig, ctx) = paced::start(&sandbox);
    let trace = admission::TestQualification::new(&owner, paced::snapshot(&ctx), 4_944_800);
    owner.eq_runtime.compiler.timing_qualification = Some(trace.clone());
    let application = app(&owner);
    let profile = owner.view.eq.saved.active_profile().unwrap();
    let token = application
        .try_eq_action(
            c::ProfileAction::SetPoint {
                profile: profile.id,
                point: profile.points.as_slice()[0].id,
                field: c::PointField::Gain,
                value: -0.25,
            },
            owner.view.eq.desired.revision,
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        rig.step();
        service(&mut owner);
        if paced::event(&trace, token, "prepared").is_some() {
            assert!(
                paced::event(&trace, token, "submitted").is_some(),
                "free descriptor lane must be attempted in the preparation turn"
            );
            break;
        }
        assert!(Instant::now() < deadline);
    }
    assert!(owner.eq_live_admission().is_none());
    rig.close();
    wait(|| owner.eq_output_owner_retired(&Retired(1)).unwrap() == EqOutputRetirementAck::Retired);
    owner.eq_close_compiler();
}

#[path = "eq_application_native_case.rs"]
pub(crate) mod native_case;
