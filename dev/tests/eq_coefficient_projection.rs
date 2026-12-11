//! Actual P coefficient projection; receipt fixtures do not claim native writes.
use super::*;

#[test]
fn exact_returned_box_retires_its_anchor_without_accepting_stale_or_mixed_owner_status() {
    let sandbox = Sandbox::new("eq-exact-anchor-return");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, first);
    let (anchor, first_box) = submit_fixture(&mut owner);
    let b = context(2, 3.0);
    let mut bound = anchor.clone();
    bound.identity = b.identity;
    bound.source = b.captured().source.clone();
    owner
        .eq_runtime
        .compiler
        .render_records
        .iter_mut()
        .flatten()
        .find(|record| record.key == anchor)
        .unwrap()
        .binding = Some(SourceBinding {
        key: bound.clone(),
        serial: c::SourceBindingSerial::new(1).unwrap(),
    });
    let stale = receipt(&anchor, 0);
    owner.eq_render_reply(render::Reply {
        receipt: stale,
        retired: None,
    });
    assert!(owner.view.eq.applied.is_none());
    assert!(
        state(&owner, first).unwrap().owners_pending,
        "status without a returned Box is not retirement"
    );
    let profile = owner.view.eq.saved.active_profile_id;
    let second = saved(&mut owner, &app, preamp(profile, -2.0));
    app.try_take_eq_result(second).unwrap().unwrap();
    prepared(&mut owner, second);
    let (second_key, second_box) = submit_fixture(&mut owner);
    owner.eq_render_reply(render::Reply {
        receipt: render::Receipt {
            identity: bound.identity,
            ..stale
        },
        retired: Some(second_box),
    });
    assert!(
        owner.view.eq.applied.is_none(),
        "a mixed owner/Box reply cannot accept physical status"
    );
    assert!(
        state(&owner, second_key.token).is_none(),
        "only the actually returned second owner retires"
    );
    assert!(state(&owner, first).unwrap().owners_pending);
    owner.eq_render_reply(render::Reply {
        receipt: render::Receipt {
            state: c::DspState::Superseded,
            span: None,
            ..stale
        },
        retired: Some(first_box),
    });
    assert!(
        state(&owner, first).is_none(),
        "immutable A Box returns after effective B binding"
    );
    assert!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .all(Option::is_none)
    );
    assert!(owner.view.eq.applied.is_none());
    assert!(owner.view.eq.gains.applied().is_none());
    assert!(owner.view.eq.gains.candidate().is_none());
}

fn submit_fixture(owner: &mut Owner) -> (c::DspKey, Box<render::Prepared>) {
    let candidate = owner.eq_runtime.compiler.ready.take().unwrap();
    let key = candidate.key.clone();
    owner
        .eq_runtime
        .compiler
        .service
        .as_mut()
        .unwrap()
        .release(&key);
    let index = owner
        .eq_runtime
        .compiler
        .render_records
        .iter()
        .position(Option::is_none)
        .unwrap();
    owner.eq_runtime.compiler.render_records[index] = Some(RenderRecord {
        processing_intent: candidate.processing_intent,
        binding: None,
        key: key.clone(),
        preparation: candidate.prepared.preparation_view(),
        profile: candidate.profile,
        coefficients: candidate.coefficients,
        gains: Some(candidate.gains),
    });
    owner
        .shared
        .eq
        .lock()
        .unwrap()
        .slots
        .iter_mut()
        .flatten()
        .find(|s| s.status.token == key.token)
        .unwrap()
        .pipeline_owner = PipelineOwner::Render;
    (key, candidate.prepared)
}
fn receipt(key: &c::DspKey, start: u64) -> render::Receipt {
    render::Receipt {
        token: key.token,
        revision: key.dsp_revision,
        identity: key.identity,
        state: c::DspState::Applied,
        reason: None,
        span: Some(c::AcceptedOutputSpan {
            output_epoch: NonZeroU64::new(key.identity.output_epoch).unwrap(),
            span: crate::pcm::FrameSpan { start, frames: 8 },
        }),
    }
}
fn accepted(owner: &mut Owner, key: &c::DspKey, start: u64) {
    owner.eq_render_reply(render::Reply {
        receipt: receipt(key, start),
        retired: None,
    });
}
fn retired(owner: &mut Owner, key: &c::DspKey, prepared: Box<render::Prepared>) {
    owner.eq_render_reply(render::Reply {
        receipt: render::Receipt {
            state: c::DspState::Superseded,
            span: None,
            ..receipt(key, 0)
        },
        retired: Some(prepared),
    });
}

#[test]
fn stale_candidate_never_appears_under_a_new_saved_receipt() {
    let sandbox = Sandbox::new("eq-projection-stale");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let original = owner.view.eq.coefficients.candidate().unwrap().clone();
    assert_eq!(original.key().token, initial);
    assert!(original.accepted_span().is_none());
    let gate = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .gate
        .clone();
    let hold = gate.arm();
    let id = owner.view.eq.saved.active_profile_id;
    let second = saved(&mut owner, &app, preamp(id, 2.0));
    wait(|| gate.reached.load(Ordering::Acquire));
    assert!(owner.view.eq.coefficients.candidate().is_none());
    let third = saved(&mut owner, &app, preamp(id, 3.0));
    assert!(owner.view.eq.coefficients.candidate().is_none());
    drop(hold);
    prepared(&mut owner, third);
    let latest = owner.view.eq.coefficients.candidate().unwrap();
    assert_eq!(latest.key().token, third);
    assert_ne!(latest.key().token, second);
    assert_eq!(latest.key().document_revision, owner.view.eq.saved.revision);
    assert_eq!(latest.profile().revision, latest.key().profile_revision);
    assert!(Arc::ptr_eq(original.geometry(), latest.geometry()));
    assert!(owner.view.eq.coefficients.applied().is_none());
    assert!(owner.view.eq.applied.is_none());
}

#[test]
fn same_coefficients_new_receipt_and_span_reuse_geometry_without_certificate_refs() {
    let sandbox = Sandbox::new("eq-projection-receipts");
    let doc = document();
    let mut owner = owner(&sandbox, doc.clone());
    let app = app(&owner);
    let ctx = context(1, -7.0);
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let original = owner.view.eq.coefficients.candidate().unwrap().clone();
    let mut cursor = EqCoefficientCursor::default();
    assert!(
        cursor
            .take_changed(&owner.view.eq.coefficients, true)
            .unwrap()
            .candidate_geometry_changed
    );
    assert!(
        cursor
            .take_changed(&owner.view.eq.coefficients, true)
            .is_none()
    );
    let gate = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .gate
        .clone();
    let hold = gate.arm();
    let id = owner.view.eq.saved.active_profile_id;
    let token = saved(&mut owner, &app, preamp(id, 2.0));
    wait(|| gate.reached.load(Ordering::Acquire));
    let pending = cursor
        .take_changed(&owner.view.eq.coefficients, true)
        .unwrap();
    assert!(pending.projection.candidate().is_none());
    assert!(!pending.candidate_geometry_changed);
    drop(hold);
    prepared(&mut owner, token);
    let update = cursor
        .take_changed(&owner.view.eq.coefficients, true)
        .unwrap();
    assert!(!update.candidate_geometry_changed);
    let candidate = update.projection.candidate().unwrap();
    assert!(Arc::ptr_eq(original.geometry(), candidate.geometry()));
    assert_ne!(original.key(), candidate.key());
    assert_eq!(
        candidate.key().rate,
        candidate.geometry().response_identity().rate
    );
    assert_eq!(
        candidate.key().precision,
        candidate.geometry().response_identity().precision
    );
    let (key, prepared_owner) = submit_fixture(&mut owner);
    accepted(&mut owner, &key, 0);
    let first = cursor
        .take_changed(&owner.view.eq.coefficients, true)
        .unwrap();
    assert!(first.applied_geometry_changed);
    assert!(
        first
            .projection
            .applied()
            .unwrap()
            .matches_applied(owner.view.eq.applied.as_ref().unwrap())
    );
    accepted(&mut owner, &key, 8);
    let later = cursor
        .take_changed(&owner.view.eq.coefficients, true)
        .unwrap();
    assert!(!later.applied_geometry_changed);
    assert!(!later.candidate_geometry_changed);
    assert_eq!(
        later
            .projection
            .applied()
            .unwrap()
            .accepted_span()
            .unwrap()
            .span
            .start,
        8
    );
    retired(&mut owner, &key, prepared_owner);
    // A separate actual compile proves that the display copy adds no certificate Arc.
    let mut compiler = p::DspCompiler::new(p::DspCompiler::CACHE_BYTES).unwrap();
    let profile = Arc::new(doc.active_profile().unwrap().clone());
    let job = Job {
        processing_intent: c::ProcessingIntent::capture(&doc, c::DspRevision::new(99).unwrap())
            .unwrap(),
        source: None,
        id: c::CompileJobId::new(99).unwrap(),
        role: EqSegmentRole::Current,
        intent: c::IntentStamp {
            revision: c::DspRevision::new(99).unwrap(),
            document: doc.revision,
            profile: profile.id,
            profile_revision: profile.revision,
            target: profile.target_loudness,
        },
        key: ctx.key(
            c::OperationToken::new(99).unwrap(),
            &doc,
            &profile,
            c::DspRevision::new(99).unwrap(),
        ),
        profile,
        context: ctx,
    };
    let (compiled, _) = compile_job(&mut compiler, &job, || false).unwrap();
    let certificate = compiled.section_certificate(0).unwrap();
    let count = Arc::strong_count(certificate);
    let copied = EqCoefficientGeometry::from_compiled(&compiled, None);
    assert_eq!(count, Arc::strong_count(certificate));
    for (view, actual) in copied.views().iter().zip(compiled.coefficient_view()) {
        assert_eq!(
            view.coefficients.values().map(f64::to_bits),
            actual.coefficients.values().map(f64::to_bits)
        );
        assert_eq!(view.band, actual.band);
        assert_eq!(view.activity, actual.activity);
    }
}

#[test]
fn deleted_applied_survives_rejected_profile_then_newer_applied_and_unrelated_failure() {
    let sandbox = Sandbox::new("eq-projection-deleted");
    let doc = document();
    let a_id = doc.active_profile_id;
    let doc = doc
        .apply_action(&c::ProfileAction::Duplicate {
            profile: a_id,
            name: c::ProfileName::new("B").unwrap(),
        })
        .unwrap();
    let doc = doc
        .apply_action(&c::ProfileAction::Select { profile: a_id })
        .unwrap();
    let mut owner = owner(&sandbox, doc);
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let (a_key, a_owner) = submit_fixture(&mut owner);
    accepted(&mut owner, &a_key, 0);
    let a = owner.view.eq.coefficients.applied().unwrap().clone();
    let mut cursor = EqCoefficientCursor::default();
    cursor
        .take_changed(&owner.view.eq.coefficients, true)
        .unwrap();
    // Fault fixture only; production cannot mutate validated private contexts.
    let mut bad_context = context(1, -7.0);
    let raw = Arc::get_mut(&mut bad_context).unwrap();
    raw.precision = crate::pcm::Precision::F32;
    raw.revision = NonZeroU64::new(9).unwrap();
    install(&mut owner, EqSegmentRole::Current, bad_context);
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let rejected = saved(&mut owner, &app, c::ProfileAction::Delete { profile: a_id });
    wait(|| {
        service(&mut owner);
        owner.view.eq.coefficients.unavailable().is_some()
    });
    let failure = owner.view.eq.coefficients.unavailable().unwrap();
    assert_eq!(failure.key.token, rejected);
    assert_eq!(failure.error, p::DspError::Tuple);
    assert!(owner.view.eq.coefficients.candidate().is_none());
    assert!(Arc::ptr_eq(
        owner.view.eq.coefficients.applied().unwrap(),
        &a
    ));
    assert!(a.matches_applied(owner.view.eq.applied.as_ref().unwrap()));
    assert!(
        owner
            .view
            .eq
            .saved
            .profiles
            .as_slice()
            .iter()
            .all(|p| p.id != a_id)
    );
    assert!(
        !cursor
            .take_changed(&owner.view.eq.coefficients, true)
            .unwrap()
            .applied_geometry_changed
    );
    app.try_take_eq_result(rejected).unwrap().unwrap();
    let mut good = context(1, -7.0);
    Arc::get_mut(&mut good).unwrap().revision = NonZeroU64::new(10).unwrap();
    install(&mut owner, EqSegmentRole::Current, good);
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let third = saved(&mut owner, &app, c::ProfileAction::New);
    prepared(&mut owner, third);
    let (c_key, c_owner) = submit_fixture(&mut owner);
    accepted(&mut owner, &c_key, 8);
    let c = owner.view.eq.coefficients.applied().unwrap().clone();
    assert_ne!(c.profile().id, a.profile().id);
    assert!(c.matches_applied(owner.view.eq.applied.as_ref().unwrap()));
    accepted(&mut owner, &a_key, 0); // late old receipt cannot roll C back
    assert!(Arc::ptr_eq(
        owner.view.eq.coefficients.applied().unwrap(),
        &c
    ));
    app.try_take_eq_result(third).unwrap().unwrap();
    let bytes = br#"{"schema_version":4,"preserve":"later unrelated save"}"#;
    std::fs::write(owner.paths.settings_path(), bytes).unwrap();
    let fail = app
        .try_eq_action(preamp(c_key.profile_id, 3.0), owner.view.eq.saved.revision)
        .unwrap();
    wait(|| {
        service(&mut owner);
        state(&owner, fail).unwrap().phase == EqOperationPhase::Rejected
    });
    assert!(Arc::ptr_eq(
        owner.view.eq.coefficients.applied().unwrap(),
        &c
    ));
    assert_eq!(std::fs::read(owner.paths.settings_path()).unwrap(), bytes);
    retired(&mut owner, &a_key, a_owner);
    retired(&mut owner, &c_key, c_owner);
}

#[test]
fn changed_output_tuple_and_precision_have_distinct_actual_geometry() {
    let sandbox = Sandbox::new("eq-projection-tuple");
    let mut owner = owner(&sandbox, document());
    let a = context(1, -7.0);
    install(&mut owner, EqSegmentRole::Current, a.clone());
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let old = owner.view.eq.coefficients.candidate().unwrap().clone();
    let mut cursor = EqCoefficientCursor::default();
    cursor
        .take_changed(&owner.view.eq.coefficients, true)
        .unwrap();
    assert!(owner.eq_retire_compile_segment(a.identity));
    let b = context(2, 2.0);
    let mut captured = b.captured().clone();
    captured.source.stream.native = technical::Native::F32;
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    let mut identity = b.identity;
    identity.output_epoch = 2;
    identity.device_generation = 2;
    let layout = crate::pcm::Layout::from_mask(3).unwrap();
    let matrix =
        crate::pcm::Matrix::<f32>::new(layout, layout, crate::pcm::IncludeLfe::Off).unwrap();
    let b = Arc::new(
        EqCompileContext::from_matrix(
            Arc::new(captured),
            None,
            None,
            identity,
            &matrix,
            44100,
            NonZeroU64::new(2).unwrap(),
            64,
        )
        .unwrap(),
    );
    install(&mut owner, EqSegmentRole::Current, b);
    let next = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, next);
    let current = owner.view.eq.coefficients.candidate().unwrap();
    assert_eq!(current.key().rate, 44100);
    assert_eq!(current.key().precision, crate::pcm::Precision::F32);
    assert_eq!(current.key().identity.output_epoch, 2);
    assert_eq!(current.geometry().response_identity().rate, 44100);
    assert_eq!(
        current.geometry().response_identity().precision,
        crate::pcm::Precision::F32
    );
    assert!(!Arc::ptr_eq(old.geometry(), current.geometry()));
    assert!(
        cursor
            .take_changed(&owner.view.eq.coefficients, true)
            .unwrap()
            .candidate_geometry_changed
    );
}

#[test]
fn hidden_consumer_does_not_clone_advance_or_evaluate_and_reopens_at_latest() {
    let sandbox = Sandbox::new("eq-projection-hidden");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, initial);
    let mut cursor = EqCoefficientCursor::default();
    let count = Arc::strong_count(owner.view.eq.coefficients.candidate().unwrap());
    for _ in 0..100 {
        assert!(
            cursor
                .take_changed(&owner.view.eq.coefficients, false)
                .is_none()
        );
    }
    assert_eq!(
        count,
        Arc::strong_count(owner.view.eq.coefficients.candidate().unwrap())
    );
    let id = owner.view.eq.saved.active_profile_id;
    let token = saved(&mut owner, &app, preamp(id, 2.0));
    prepared(&mut owner, token);
    for _ in 0..100 {
        assert!(
            cursor
                .take_changed(&owner.view.eq.coefficients, false)
                .is_none()
        );
    }
    let update = cursor
        .take_changed(&owner.view.eq.coefficients, true)
        .unwrap();
    assert_eq!(update.projection.candidate().unwrap().key().token, token);
    assert!(update.candidate_geometry_changed);
    assert!(update.projection.applied().is_none());
    for _ in 0..100 {
        assert!(
            cursor
                .take_changed(&owner.view.eq.coefficients, true)
                .is_none()
        );
    }
    assert!(owner.view.eq.applied.is_none());
}
