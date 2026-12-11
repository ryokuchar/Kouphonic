//! Real B refresh, same-source post-B edit and subsequent C through one owner.
use super::*;

pub(super) fn next(rig: &mut Rig, context: &EqCompileContext) {
    let tuple = policy::Tuple::new(
        48000,
        3,
        crate::pcm::Encoding::Float64,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "I output retirement fake".into(),
            generation: 1,
        },
        policy::Source {
            rate: 48000,
            layout: context.layout,
            native: crate::pcm::NativeSample::F64,
        },
        policy::Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    let spec = crate::pcm::StreamSpec {
        rate: 48000,
        layout: context.layout,
        native: crate::pcm::NativeSample::F64,
        organization: crate::pcm::Organization::Interleaved,
        exact_presentation_total: Some(8192),
        trim_owner: crate::pcm::TrimOwner::Symphonia,
        trim: crate::pcm::TrimStatus::Verified {
            leading: 0,
            trailing: 0,
        },
        timebase: crate::pcm::Rational::new(1, 48000).unwrap(),
        revision: 1,
    };
    rig.worker
        .next(worker::Segment {
            spec,
            identity: context.identity,
            decision,
            membership_revision: 1,
            query_revision: 1,
            lossless_integer: false,
            decode_generation: 1,
        })
        .unwrap();
}
fn edit(owner: &mut Owner, app: &Application, db: f64) -> c::OperationToken {
    let profile = owner.view.eq.saved.active_profile_id;
    // Isolate original source-packet refresh/retirement through the fixture's
    // private publication seam. Do not manufacture public live qualification.
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let token = saved(
        owner,
        app,
        c::ProfileAction::SetPreamp {
            profile,
            branch: c::PreampBranch::Applied,
            value: c::PreampDb::new(db).unwrap(),
        },
    );
    app.try_take_eq_result(token).unwrap().unwrap();
    wait_candidate(owner, token);
    token
}
fn qualified_tick(owner: &mut Owner, rig: &mut Rig) {
    owner.eq_publish_available(Some(QualifiedLiveAdmission(())));
    rig.drive(owner, 1);
}
fn refreshed(owner: &mut Owner, rig: &mut Rig) -> render::SourceExchangeRequest {
    wait(|| {
        if owner.eq_runtime.compiler.source.ready().is_some() {
            return true;
        }
        owner.eq_publish_available(Some(QualifiedLiveAdmission(())));
        service(owner);
        if owner.eq_runtime.compiler.source.ready().is_some() {
            return true;
        }
        rig.drive(owner, 1);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    let packet = owner.eq_runtime.compiler.source.ready().unwrap();
    assert_eq!(
        Some(packet.basis().latest),
        owner.eq_runtime.compiler.intent
    );
    packet.request()
}

#[test]
fn latest_b_refresh_then_post_b_edit_and_c_use_effective_predecessors_without_idle_rebuilds() {
    let sandbox = Sandbox::new("eq-source-refresh-b-c");
    let (mut owner, mut rig, anchor) = started(&sandbox);
    let app = app(&owner);
    let b = b_context();
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    let obsolete = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    let second = edit(&mut owner, &app, -2.0);
    assert!(
        state(&owner, obsolete).is_none(),
        "actual unsent packet was disposed"
    );
    let jobs = owner.eq_runtime.compiler.next_job;
    for _ in 0..3 {
        service(&mut owner);
    }
    assert_eq!(
        owner.eq_runtime.compiler.next_job, jobs,
        "leased current candidate precedes B refresh"
    );
    let second_key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    let refreshed_request = refreshed(&mut owner, &mut rig);
    assert_ne!(refreshed_request.token, obsolete);
    let packet = owner.eq_runtime.compiler.source.ready().unwrap();
    let entry = packet
        .entry(c::DescriptorOwner::from_key(&second_key))
        .unwrap();
    assert_eq!(
        entry.gain_selection().requested_db,
        1.0,
        "B gain3 plus saved preamp-2"
    );
    let b_key = entry.next_source_key().clone();
    let b_facts = EqGainFacts::from_prepared(
        entry.gain_selection().clone(),
        entry.gain_resolution(),
        &b_key.source,
        b.header.as_deref(),
        b.expected_policy,
    )
    .unwrap();
    let prior_gain = owner.view.eq.gains.applied().unwrap().clone();
    assert_eq!(packet.next_identity(), b.identity);
    assert!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners()
            <= 3
    );
    owner.eq_submit_source(QualifiedLiveAdmission(())).unwrap();
    assert!(Arc::ptr_eq(
        owner.view.eq.gains.applied().unwrap(),
        &prior_gain
    ));
    next(&mut rig, &b);
    for _ in 0..640 {
        if owner
            .view
            .eq
            .applied
            .as_ref()
            .is_some_and(|a| a.key == b_key)
        {
            break;
        }
        qualified_tick(&mut owner, &mut rig);
    }
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, b_key);
    let actual_gain = owner.view.eq.gains.applied().unwrap();
    assert_eq!(actual_gain.key(), &b_key);
    assert!(actual_gain.matches_applied(owner.view.eq.applied.as_ref().unwrap()));
    assert_eq!(actual_gain.facts(), &b_facts);
    assert_eq!(
        actual_gain.facts().selection().selected.unwrap().raw_db,
        3.0
    );
    assert_ne!(actual_gain.key().source, prior_gain.key().source);
    assert!(
        owner
            .view
            .eq
            .applied
            .as_ref()
            .unwrap()
            .accepted_span
            .span
            .start
            >= 8192
    );
    assert!(state(&owner, refreshed_request.token).is_none());
    assert_eq!(rig.renderer.submissions().silence, 0);
    assert!(owner.eq_retire_compile_segment(anchor.identity));
    owner.eq_promote_compile_successor(b.identity).unwrap();
    assert!(owner.eq_runtime.compiler.contexts[1].is_none());
    let idle_jobs = owner.eq_runtime.compiler.next_job;
    let idle_tokens = owner.shared.eq.lock().unwrap().latest_token;
    for _ in 0..16 {
        service(&mut owner);
    }
    assert_eq!(owner.eq_runtime.compiler.next_job, idle_jobs);
    assert_eq!(owner.shared.eq.lock().unwrap().latest_token, idle_tokens);

    let third = edit(&mut owner, &app, -3.0);
    let third_key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    assert_eq!(third_key.token, third);
    assert_eq!(third_key.identity, b.identity);
    let same_source = refreshed(&mut owner, &mut rig);
    let packet = owner.eq_runtime.compiler.source.ready().unwrap();
    assert_eq!(
        packet.next_identity(),
        b.identity,
        "refresh uses promoted Current, not absent successor"
    );
    assert!(
        packet
            .entry(c::DescriptorOwner::from_key(&third_key))
            .is_some()
    );
    owner.eq_submit_source(QualifiedLiveAdmission(())).unwrap();
    for _ in 0..128 {
        if owner
            .view
            .eq
            .applied
            .as_ref()
            .is_some_and(|a| a.key == third_key)
        {
            break;
        }
        qualified_tick(&mut owner, &mut rig);
    }
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, third_key);
    assert!(
        owner
            .view
            .eq
            .gains
            .applied()
            .unwrap()
            .matches_applied(owner.view.eq.applied.as_ref().unwrap())
    );
    assert!(state(&owner, same_source.token).is_none());
    assert_eq!(
        owner.eq_runtime.compiler.next_intent, 3,
        "source jobs never invent desired intents"
    );
    assert!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .all(|record| record.preparation.key() == &record.key)
    );

    let mut c = context(3, -4.0);
    let value = Arc::get_mut(&mut c).unwrap();
    value.identity.handoff_ticket = 2;
    let CaptureSource::Fixture(captured) = &mut value.capture else {
        panic!("fixture")
    };
    let captured = Arc::get_mut(captured).unwrap();
    captured.source.stream.total_frames = Some(8192);
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    install(&mut owner, EqSegmentRole::Successor, c.clone());
    let c_batch = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    let packet = owner.eq_runtime.compiler.source.ready().unwrap();
    let entry = packet
        .entry(c::DescriptorOwner::from_key(&third_key))
        .unwrap();
    assert_eq!(entry.gain_selection().requested_db, -7.0);
    let c_key = entry.next_source_key().clone();
    owner.eq_submit_source(QualifiedLiveAdmission(())).unwrap();
    next(&mut rig, &c);
    for _ in 0..640 {
        if owner
            .view
            .eq
            .applied
            .as_ref()
            .is_some_and(|a| a.key == c_key)
        {
            break;
        }
        qualified_tick(&mut owner, &mut rig);
    }
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, c_key);
    assert!(
        owner
            .view
            .eq
            .gains
            .applied()
            .unwrap()
            .matches_applied(owner.view.eq.applied.as_ref().unwrap())
    );
    assert_eq!(
        owner.view.eq.gains.applied().unwrap().key().source,
        c_key.source
    );
    assert!(
        owner
            .view
            .eq
            .applied
            .as_ref()
            .unwrap()
            .accepted_span
            .span
            .start
            >= 16384
    );
    assert_eq!(rig.renderer.submissions().silence, 0);
    assert!(state(&owner, c_batch).is_none());
    assert!(
        state(&owner, second).is_none(),
        "original second descriptor is returned after supersession"
    );
    rig.retire(&mut owner);
    assert!(state(&owner, third).is_none());
}
