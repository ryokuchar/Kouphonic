//! Additional exact source/new-start composition, same closed-gate rig.
use super::*;

#[test]
fn live_preflight_failure_projection_uses_exact_prospective_key_without_publishing_intent() {
    let sandbox = Sandbox::new("eq-preflight-failure-projection");
    let (mut owner, rig, admitted_key) = started(&sandbox);
    let app = app(&owner);
    let admitted = owner.eq_runtime.compiler.intent.unwrap();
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
    let token = topology_edit(&mut owner, &app, -0.5);
    wait(|| gate.reached.load(Ordering::Acquire));
    let key = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .queue
        .lock()
        .unwrap()
        .active
        .as_ref()
        .unwrap()
        .clone();
    // Protocol-consumer control, not a claimed numerical rejection: use the
    // original worker's exact key while it owns the real reservation.
    owner.eq_publish_compile(
        key.clone(),
        c::DspState::Rejected,
        Some(c::DspReason::UnsafeCombination),
        "Saved; preflight numerical admission refused. Admitted audio remains unchanged.",
    );
    assert_eq!(owner.view.eq.dsp.as_ref().unwrap().key, key);
    assert_eq!(
        owner.view.eq.dsp.as_ref().unwrap().state,
        c::DspState::Rejected
    );
    assert!(
        owner
            .view
            .eq
            .audio_message
            .contains("numerical admission refused")
    );
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    assert_eq!(
        owner.eq_runtime.compiler.published_intent.unwrap().1,
        admitted
    );
    assert!(
        owner.view.eq.deferred.is_none(),
        "actual failure is not policy deferral"
    );
    owner.eq_publish_compile(
        admitted_key,
        c::DspState::Prepared,
        None,
        "Earlier admitted owner status.",
    );
    assert_eq!(
        owner.view.eq.dsp.as_ref().unwrap().key,
        key,
        "older admitted progress cannot erase this Saved failure"
    );
    let accepted = owner.view.eq.applied.as_ref().unwrap().clone();
    owner.eq_render_reply(render::Reply {
        receipt: render::Receipt {
            token: accepted.key.token,
            revision: accepted.key.dsp_revision,
            identity: accepted.key.identity,
            state: c::DspState::Applied,
            reason: None,
            span: Some(accepted.accepted_span),
        },
        retired: None,
    });
    assert_eq!(
        owner.view.eq.dsp.as_ref().unwrap().key,
        key,
        "replayed original native receipt cannot erase a later Saved failure"
    );
    assert!(Arc::ptr_eq(
        owner.view.eq.applied.as_ref().unwrap(),
        &accepted
    ));
    owner.eq_restore_unpublished_preflight();
    drop(hold);
    wait(|| {
        service(&mut owner);
        !state(&owner, token).unwrap().owners_pending
    });
    app.try_take_eq_result(token).unwrap().unwrap();
    rig.close(&mut owner);
}

#[test]
fn live_preflight_real_native_gain_and_deferred_status_reach_actual_ui() {
    let sandbox = Sandbox::new("eq-preflight-native-ui");
    let (mut owner, rig, key) = started(&sandbox);
    let app = std::rc::Rc::new(app(&owner));
    let token = topology_edit(&mut owner, &app, -0.5);
    wait(|| {
        service(&mut owner);
        owner.view.eq.deferred.is_some()
    });
    let applied = owner.view.eq.applied.as_ref().unwrap().clone();
    let gain = owner.view.eq.gains.applied().unwrap().clone();
    assert_eq!(gain.key(), &key);
    crate::ui::with_eq_projection_integration(app.clone(), true, |view, present, finish, _| {
        present(&owner.view);
        view.invoke_eq_open();
        present(&owner.view);
        finish();
        assert!(
            view.get_eq_effective_status()
                .contains("EQ saved. Live update"),
            "{}", view.get_eq_effective_status()
        );
        assert!(view.get_eq_effective_status().contains("Pause/Resume"));
        assert!(
            view.get_eq_actual_path().is_empty(),
            "The legacy receipt lacks the representation identity required for an actual curve"
        );
        assert!(view.get_eq_gain_status().contains("Applied"));
        assert!(gain.matches_applied(owner.view.eq.applied.as_ref().unwrap()));
        assert!(Arc::ptr_eq(
            owner.view.eq.applied.as_ref().unwrap(),
            &applied
        ));
    });
    app.try_take_eq_result(token).unwrap().unwrap();
    eprintln!(
        "I live preflight layouts: marker={} compiler-runtime={} shared-compiler={} startup-attempt={} work-charge={}",
        std::mem::size_of::<deferral::LivePreflight>(),
        std::mem::size_of::<CompilerRuntime>(),
        std::mem::size_of::<SharedCompiler>(),
        std::mem::size_of::<activation::StartupAttempt>(),
        EQ_COMPILER_WORK_BYTES
    );
    rig.close(&mut owner);
}

#[test]
fn live_preflight_deleted_admitted_profile_survives_refusal_and_automatic_b() {
    let sandbox = Sandbox::new("eq-preflight-deleted-profile-b");
    let mut doc = dense_document();
    let old = doc.active_profile_id;
    doc = doc
        .apply_action(&c::ProfileAction::Duplicate {
            profile: old,
            name: c::ProfileName::new("Replacement").unwrap(),
        })
        .unwrap();
    let new = doc.active_profile_id;
    let point = doc.active_profile().unwrap().points.as_slice()[0].id;
    doc = doc
        .apply_action(&c::ProfileAction::SetPoint {
            profile: new,
            point,
            field: c::PointField::Gain,
            value: -0.5,
        })
        .unwrap();
    doc = doc
        .apply_action(&c::ProfileAction::Select { profile: old })
        .unwrap();
    let (mut owner, mut rig, key) = started_document(&sandbox, doc);
    let app = app(&owner);
    let admitted = owner.eq_runtime.compiler.intent.unwrap();
    let profile = Arc::downgrade(owner.eq_runtime.compiler.intent_profile.as_ref().unwrap());
    let preparation = Arc::downgrade(
        &owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .next()
            .unwrap()
            .preparation,
    );
    let b = dense_context_for(2, 3.0, 1);
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    let batch = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    let packet = owner.eq_runtime.compiler.source.ready().unwrap();
    assert_eq!(packet.basis().latest, admitted);
    let expected = packet
        .entry(c::DescriptorOwner::from_key(&key))
        .unwrap()
        .next_source_key()
        .clone();
    assert_eq!(expected.profile_id, old);
    assert_eq!(expected.source, b.captured().source);
    let token = saved(&mut owner, &app, c::ProfileAction::Delete { profile: old });
    assert!(owner.eq_runtime.compiler.preflight.is_some());
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .source
            .ready()
            .unwrap()
            .basis()
            .latest,
        admitted
    );
    assert!(state(&owner, batch).unwrap().owners_pending);
    owner.eq_submit_source(QualifiedLiveAdmission(())).unwrap();
    let sent = owner.eq_runtime.compiler.source.submitted().unwrap();
    wait(|| {
        service(&mut owner);
        owner.view.eq.deferred.is_some()
    });
    assert_eq!(owner.eq_runtime.compiler.source.submitted(), Some(sent));
    assert_eq!(owner.view.eq.saved.active_profile_id, new);
    assert!(
        owner
            .view
            .eq
            .saved
            .profiles
            .as_slice()
            .iter()
            .all(|p| p.id != old)
    );
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    assert_eq!(profile.upgrade().unwrap().id, old);
    let tuple = policy::Tuple::new(
        b.rate,
        b.layout.mask(),
        pcm::Encoding::Float64,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "I deferred fake output".into(),
            generation: 1,
        },
        policy::Source {
            rate: b.rate,
            layout: b.layout,
            native: pcm::NativeSample::F64,
        },
        policy::Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    let spec = pcm::StreamSpec {
        rate: b.rate,
        layout: b.layout,
        native: pcm::NativeSample::F64,
        organization: pcm::Organization::Interleaved,
        exact_presentation_total: Some(8192),
        trim_owner: pcm::TrimOwner::Symphonia,
        trim: pcm::TrimStatus::Verified {
            leading: 0,
            trailing: 0,
        },
        timebase: pcm::Rational::new(1, u64::from(b.rate)).unwrap(),
        revision: 1,
    };
    rig.worker
        .next(worker::Segment {
            spec,
            identity: b.identity,
            decision,
            membership_revision: 1,
            query_revision: 1,
            lossless_integer: false,
            decode_generation: 1,
        })
        .unwrap();
    for _ in 0..600 {
        rig.step(&mut owner);
        if owner.view.eq.applied.as_ref().unwrap().key == expected {
            break;
        }
    }
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, expected);
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().profile.id, old);
    let gain = owner.view.eq.gains.applied().unwrap();
    assert_eq!(gain.key(), &expected);
    assert_eq!(gain.facts().selection().requested_db, 3.0);
    assert!(gain.matches_applied(owner.view.eq.applied.as_ref().unwrap()));
    assert_eq!(
        owner.view.eq.deferred.unwrap().start,
        c::DeferredStartState::AwaitingNewPlayback
    );
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    assert!(state(&owner, batch).is_none());
    app.try_take_eq_result(token).unwrap().unwrap();
    rig.close(&mut owner);
    assert!(preparation.upgrade().is_none());
    // The known Applied display intentionally retains its immutable profile
    // after output retirement. It retires with that original display owner.
    assert!(profile.upgrade().is_some());
    drop(owner);
    drop(app);
    assert!(profile.upgrade().is_none());
}

#[test]
fn live_preflight_unqualified_ordinary_candidate_explicitly_defers() {
    let sandbox = Sandbox::new("eq-preflight-ordinary-publication");
    let (mut owner, rig, old) = started_context(&sandbox, document(), context(1, -7.0));
    let app = app(&owner);
    let admitted = owner.eq_runtime.compiler.intent.unwrap();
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
    let token = topology_edit(&mut owner, &app, -6.0);
    wait(|| gate.reached.load(Ordering::Acquire));
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    assert_eq!(
        owner.eq_runtime.compiler.published_intent.unwrap().1,
        admitted
    );
    drop(hold);
    wait(|| {
        service(&mut owner);
        owner.view.eq.deferred.is_some()
    });
    assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    assert!(owner.eq_runtime.compiler.ready.is_none());
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, old);
    assert_eq!(
        owner.view.eq.deferred.unwrap().reason,
        c::LiveDeferralReason::Unqualified
    );
    assert!(owner.eq_live_admission().is_none());
    app.try_take_eq_result(token).unwrap().unwrap();
    rig.close(&mut owner);
}

#[test]
fn live_preflight_explicit_new_output_uses_saved_before_first_native_applied() {
    let sandbox = Sandbox::new("eq-preflight-next-explicit-start");
    let (mut owner, rig, old) = started(&sandbox);
    let app = app(&owner);
    let token = topology_edit(&mut owner, &app, -0.5);
    wait(|| {
        service(&mut owner);
        owner.view.eq.deferred.is_some()
    });
    let saved = owner.view.eq.saved.clone();
    rig.retire_output(&mut owner);
    let setup = owner
        .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), true)
        .unwrap();
    let selected = owner.eq_runtime.compiler.intent.unwrap();
    assert_eq!(selected.document, saved.revision);
    assert!(selected.revision > old.dsp_revision);
    owner.eq_startup_admitted(setup, 2);
    let ctx = dense_context_for(1, -7.0, 2);
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let initial = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    ready(&mut owner, initial);
    let key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    assert_eq!(key.document_revision, saved.revision);
    assert_eq!(key.identity.output_epoch, 2);
    let mut fresh = Rig::new(&mut owner, &ctx);
    assert_eq!(fresh.out.frames, 0);
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    for _ in 0..32 {
        fresh.step(&mut owner);
        if owner.view.eq.applied.as_ref().is_some_and(|p| p.key == key) {
            break;
        }
    }
    let actual = owner.view.eq.applied.as_ref().unwrap();
    assert_eq!(actual.key, key);
    assert_eq!(actual.profile, *saved.active_profile().unwrap());
    assert_eq!(actual.accepted_span.span.start, 0);
    assert!(fresh.out.frames > 0);
    assert!(owner.view.eq.deferred.is_none());
    app.try_take_eq_result(token).unwrap().unwrap();
    fresh.close(&mut owner);
}
