//! Actual R basis and I compiler/control consumers; no invented commit producer.
use super::*;
#[path = "eq_source_refresh.rs"]
mod refresh;

fn b_context() -> Arc<EqCompileContext> {
    b_context_gain(3.0)
}
fn b_context_gain(gain: f64) -> Arc<EqCompileContext> {
    let mut b = context(2, gain);
    let value = Arc::get_mut(&mut b).unwrap();
    value.identity.handoff_ticket = 1;
    let CaptureSource::Fixture(captured) = &mut value.capture else {
        panic!("fixture")
    };
    let captured = Arc::get_mut(captured).unwrap();
    captured.source.stream.total_frames = Some(8192);
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    b
}

#[test]
fn source_commit_projects_exact_b_candidate_before_separate_native_applied_receipt() {
    let sandbox = Sandbox::new("eq-source-gain-commit-applied");
    let (mut owner, mut rig, anchor) = started(&sandbox);
    let prior = owner.view.eq.gains.applied().unwrap().clone();
    let b = b_context_gain(-7.0);
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    let packet = owner.eq_runtime.compiler.source.ready().unwrap();
    let entry = packet.entry(c::DescriptorOwner::from_key(&anchor)).unwrap();
    let key = entry.next_source_key().clone();
    let expected = EqGainFacts::from_prepared(
        entry.gain_selection().clone(),
        entry.gain_resolution(),
        &key.source,
        b.header.as_deref(),
        b.expected_policy,
    )
    .unwrap();
    owner.eq_submit_source(QualifiedLiveAdmission(())).unwrap();
    refresh::next(&mut rig, &b);
    for _ in 0..512 {
        if rig.renderer.submissions().content > 8192 {
            break;
        }
        rig.render(1);
    }
    assert_eq!(rig.renderer.submissions().content, 8224);
    owner.eq_source_replies(); // actual R SourceCommitted only
    assert!(Arc::ptr_eq(owner.view.eq.gains.applied().unwrap(), &prior));
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, anchor);
    let candidate = owner.view.eq.gains.candidate().unwrap().clone();
    assert_eq!(candidate.key(), &key);
    assert_eq!(candidate.facts(), &expected);
    assert!(candidate.accepted_span().is_none());
    let status = owner.view.eq.dsp.as_ref().unwrap();
    assert_eq!(status.key, key);
    assert_eq!(status.state, c::DspState::Prepared);
    assert!(status.accepted_span.is_none());
    owner.eq_render_replies(); // post-source-drain native Applied
    let actual = owner.view.eq.gains.applied().unwrap();
    assert!(actual.matches_applied(owner.view.eq.applied.as_ref().unwrap()));
    assert_eq!(actual.key(), &key);
    assert_eq!(actual.facts(), &expected);
    assert_eq!(actual.accepted_span().unwrap().span.start, 8192);
    assert!(candidate.accepted_span().is_none());
    assert_eq!(rig.renderer.submissions().silence, 0);
    rig.retire(&mut owner);
}

#[test]
fn empty_source_poll_then_published_identical_b_keeps_applied_and_owner_retirement() {
    let sandbox = Sandbox::new("eq-source-two-ring-interleave");
    let (mut owner, mut rig, anchor) = started(&sandbox);
    let prior_gain = owner.view.eq.gains.applied().unwrap().clone();
    let b = b_context_gain(-7.0); // identical target: first B write can also be Applied
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    let batch = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    let packet = owner.eq_runtime.compiler.source.ready().unwrap();
    let expected = packet
        .entry(c::DescriptorOwner::from_key(&anchor))
        .unwrap()
        .next_source_key()
        .clone();
    owner.eq_submit_source(QualifiedLiveAdmission(())).unwrap();
    assert!(Arc::ptr_eq(
        owner.view.eq.gains.applied().unwrap(),
        &prior_gain
    ));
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
            layout: b.layout,
            native: crate::pcm::NativeSample::F64,
        },
        policy::Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    let spec = crate::pcm::StreamSpec {
        rate: 48000,
        layout: b.layout,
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
            identity: b.identity,
            decision,
            membership_revision: 1,
            query_revision: 1,
            lossless_integer: false,
            decode_generation: 1,
        })
        .unwrap();
    owner.eq_render_replies_after_poll(|| {
        // Consumer has completed its initial empty source drain, but has not
        // popped DSP yet. Publish through the real worker/Renderer/native write.
        for _ in 0..512 {
            if rig.renderer.submissions().content > 8192 {
                break;
            }
            rig.render(1);
        }
        assert!(
            rig.progress
                .contains(&Some(worker::Progress::CommittedNext(b.identity)))
        );
        assert_eq!(rig.renderer.submissions().content, 8224);
        assert_eq!(rig.renderer.submissions().silence, 0);
        // Both actual replies are visible before the shared DSP-pop loop.
    });
    assert_eq!(
        owner.view.eq.applied.as_ref().unwrap().key,
        expected,
        "DSP pop must observe the source binding published since the first poll"
    );
    assert_eq!(
        owner
            .view
            .eq
            .applied
            .as_ref()
            .unwrap()
            .accepted_span
            .span
            .start,
        8192
    );
    assert!(
        owner
            .view
            .eq
            .coefficients
            .applied
            .as_ref()
            .unwrap()
            .matches_applied(owner.view.eq.applied.as_ref().unwrap())
    );
    let gains = owner.view.eq.gains.applied().unwrap();
    assert_eq!(gains.key(), &expected);
    assert!(gains.matches_applied(owner.view.eq.applied.as_ref().unwrap()));
    assert_ne!(gains.key().source, prior_gain.key().source);
    assert_eq!(gains.key().source, b.captured().source);
    assert_eq!(gains.facts().selection().requested_db, -7.0);
    assert_eq!(gains.facts().numerical().requested_db, -7.0);
    assert!(owner.eq_runtime.compiler.source.submitted().is_none());
    assert!(
        state(&owner, batch).is_none(),
        "actual matching commit retires only its batch operation"
    );
    assert!(state(&owner, anchor.token).unwrap().owners_pending);
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .count(),
        1
    );
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        1
    );
    rig.retire(&mut owner);
    assert!(
        state(&owner, anchor.token).is_none(),
        "original owner still needs actual retirement"
    );
}
fn started(sandbox: &Sandbox) -> (Owner, Rig, c::DspKey) {
    let mut owner = owner(sandbox, document());
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait_candidate(&mut owner, token);
    let mut rig = Rig::new(&mut owner, &ctx);
    let (key, _) = publish(&mut owner);
    rig.until_applied(&mut owner, &key);
    rig.drive(&mut owner, 1);
    assert!(
        owner.eq_runtime.compiler.source.basis().is_some(),
        "actual R basis required"
    );
    (owner, rig, key)
}
fn publish_retry(owner: &mut Owner, rig: &mut Rig) -> c::DspKey {
    let key = owner
        .eq_runtime
        .compiler
        .ready
        .as_ref()
        .unwrap()
        .key
        .clone();
    for _ in 0..16 {
        match owner.eq_submit_prepared(QualifiedLiveAdmission(())) {
            Ok(()) => return key,
            Err(c::DspReason::Busy) => rig.drive(owner, 1),
            Err(error) => panic!("publication refused: {error:?}"),
        }
    }
    panic!("actual intent/descriptor publication did not become available")
}

#[test]
fn actual_basis_builds_b_scalars_on_existing_owner_without_fourth_prepared() {
    let sandbox = Sandbox::new("eq-source-packet-consumer");
    let (mut owner, rig, key) = started(&sandbox);
    let old_applied = owner.view.eq.applied.clone().unwrap();
    let old_view = owner
        .eq_runtime
        .compiler
        .render_records
        .iter()
        .flatten()
        .next()
        .unwrap()
        .preparation
        .clone();
    let b = b_context();
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    let intent = owner.eq_runtime.compiler.intent;
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    let packet = owner.eq_runtime.compiler.source.ready().unwrap();
    assert_eq!(packet.request().token, token);
    assert_eq!(packet.next_identity(), b.identity);
    let entry = packet.entry(c::DescriptorOwner::from_key(&key)).unwrap();
    assert_eq!(entry.anchor_key(), &key);
    assert_eq!(entry.next_source_key().identity, b.identity);
    assert_eq!(
        entry.gain_selection().requested_db,
        3.0,
        "actual B metadata resolves independently of A gain-7"
    );
    assert_eq!(owner.eq_runtime.compiler.intent, intent);
    assert!(owner.eq_runtime.compiler.ready.is_none());
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        1
    );
    assert!(Arc::ptr_eq(
        &old_view,
        &owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .next()
            .unwrap()
            .preparation
    ));
    assert!(
        Arc::ptr_eq(&old_applied, owner.view.eq.applied.as_ref().unwrap()),
        "packet preparation is not Applied"
    );
    owner.eq_submit_source(QualifiedLiveAdmission(())).unwrap();
    assert_eq!(
        owner.eq_runtime.compiler.source.submitted().unwrap().token,
        token
    );
    assert!(state(&owner, token).unwrap().owners_pending);
    assert_eq!(
        owner.eq_submit_source(QualifiedLiveAdmission(())),
        Err(c::DspReason::Busy)
    );
    drop(old_view);
    rig.retire(&mut owner);
    assert!(
        state(&owner, token).is_none(),
        "original joined owner retires submitted packet token"
    );
    assert!(owner.eq_runtime.compiler.source.submitted().is_none());
}

#[test]
fn actual_b_worker_cancellation_waits_completion_and_unsent_packet_releases_permit() {
    let sandbox = Sandbox::new("eq-source-packet-cancel");
    let (mut owner, rig, _) = started(&sandbox);
    let b = b_context();
    install(&mut owner, EqSegmentRole::Successor, b.clone());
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
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    assert!(!owner.eq_retire_compile_segment(b.identity));
    assert!(state(&owner, token).unwrap().owners_pending);
    assert!(
        !owner.eq_runtime.compiler.contexts[0]
            .as_ref()
            .unwrap()
            .retired
            .load(Ordering::Acquire)
    );
    drop(hold);
    wait(|| {
        service(&mut owner);
        state(&owner, token).is_none()
    });
    assert!(owner.eq_retire_compile_segment(b.identity));
    assert!(owner.eq_runtime.compiler.source.ready().is_none());
    // Actual packet quota returned when the canceled work envelope is destroyed.
    let permit = owner
        .eq_runtime
        .compiler
        .lane
        .as_ref()
        .unwrap()
        .reserve_source_exchange()
        .unwrap();
    assert!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .reserve_source_exchange()
            .is_err()
    );
    drop(permit);
    let b = b_context();
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    assert!(owner.eq_retire_compile_segment(b.identity));
    assert!(owner.eq_runtime.compiler.source.ready().is_none());
    let permit = owner
        .eq_runtime
        .compiler
        .lane
        .as_ref()
        .unwrap()
        .reserve_source_exchange()
        .unwrap();
    drop(permit);
    wait(|| {
        // When the compiler's queue lock is busy, the owner reaps the
        // operation slot on its next tick. The packet permit returned above.
        service(&mut owner);
        state(&owner, token).is_none()
    });
    rig.retire(&mut owner);
}

#[test]
fn three_actual_descriptor_owners_share_one_b_batch_and_one_packet_permit() {
    let sandbox = Sandbox::new("eq-source-three-owner-batch");
    let (mut owner, mut rig, first) = started(&sandbox);
    let app = app(&owner);
    let profile = owner.view.eq.saved.active_profile_id;
    let point = owner
        .view
        .eq
        .saved
        .active_profile()
        .unwrap()
        .points
        .as_slice()[0]
        .id;
    // This owner-capacity fixture publishes through its explicit private seam;
    // it does not claim an overlapping public live switch is qualified.
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let second = saved(
        &mut owner,
        &app,
        c::ProfileAction::SetPoint {
            profile,
            point,
            field: c::PointField::Gain,
            value: -4.0,
        },
    );
    app.try_take_eq_result(second).unwrap().unwrap();
    wait_candidate(&mut owner, second);
    let second_key = publish_retry(&mut owner, &mut rig);
    for _ in 0..128 {
        let accepted = rig.renderer.dsp().unwrap().topology_progress().1;
        if accepted.phase == render::TopologyPhase::Fade && accepted.fade_frames > 0 {
            break;
        }
        rig.drive(&mut owner, 1);
    }
    assert_eq!(
        rig.renderer.dsp().unwrap().topology_progress().1.phase,
        render::TopologyPhase::Fade,
        "actual second bank must be audible before newer intent"
    );
    assert!(
        rig.renderer
            .dsp()
            .unwrap()
            .topology_progress()
            .1
            .fade_frames
            > 0,
        "Fade at offset0 has not submitted the second bank yet"
    );
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let third = saved(
        &mut owner,
        &app,
        c::ProfileAction::SetPoint {
            profile,
            point,
            field: c::PointField::Gain,
            value: -5.0,
        },
    );
    app.try_take_eq_result(third).unwrap().unwrap();
    wait_candidate(&mut owner, third);
    let third_key = publish_retry(&mut owner, &mut rig);
    rig.drive(&mut owner, 1); // R publishes exact two-running/one-pending basis
    let basis = owner.eq_runtime.compiler.source.basis().unwrap();
    assert_eq!(basis.running.iter().flatten().count(), 2);
    assert_eq!(
        basis.pending,
        Some(c::DescriptorOwner::from_key(&third_key))
    );
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        3
    );
    let b = b_context();
    install(&mut owner, EqSegmentRole::Successor, b);
    let batch = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    let packet = owner.eq_runtime.compiler.source.ready().unwrap();
    assert_eq!(packet.request().token, batch);
    for key in [&first, &second_key, &third_key] {
        let entry = packet.entry(c::DescriptorOwner::from_key(key)).unwrap();
        assert_eq!(entry.anchor_key(), key);
        assert_eq!(entry.gain_selection().requested_db, 3.0);
    }
    assert_eq!(
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .flatten()
            .count(),
        4
    );
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        3
    );
    assert!(
        owner.eq_runtime.compiler.ready.is_none(),
        "B creates no fourth Prepared"
    );
    assert!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .reserve_source_exchange()
            .is_err(),
        "initial packet quota already belongs to the one batch"
    );
    owner.eq_retire_source_candidate(c::DspState::Interrupted);
    assert!(state(&owner, batch).is_none());
    rig.retire(&mut owner);
}

#[test]
fn actual_native_b_commit_rebinds_owner_and_applied_before_original_anchor_return() {
    let sandbox = Sandbox::new("eq-source-native-commit-consumer");
    let (mut owner, mut rig, anchor) = started(&sandbox);
    let b = b_context();
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    let batch = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    wait(|| {
        service(&mut owner);
        owner.eq_runtime.compiler.source.ready().is_some()
    });
    let expected = owner
        .eq_runtime
        .compiler
        .source
        .ready()
        .unwrap()
        .entry(c::DescriptorOwner::from_key(&anchor))
        .unwrap()
        .next_source_key()
        .clone();
    let serial = owner
        .eq_runtime
        .compiler
        .source
        .ready()
        .unwrap()
        .request()
        .serial;
    owner.eq_submit_source(QualifiedLiveAdmission(())).unwrap();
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
            layout: b.layout,
            native: crate::pcm::NativeSample::F64,
        },
        policy::Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    let spec = crate::pcm::StreamSpec {
        rate: 48000,
        layout: b.layout,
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
            identity: b.identity,
            decision,
            membership_revision: 1,
            query_revision: 1,
            lossless_integer: false,
            decode_generation: 1,
        })
        .unwrap();
    for _ in 0..512 {
        if owner
            .view
            .eq
            .applied
            .as_ref()
            .is_some_and(|a| a.key == expected)
        {
            break;
        }
        rig.drive(&mut owner, 1);
    }
    assert!(
        rig.progress
            .contains(&Some(worker::Progress::ProducedEnd(anchor.identity))),
        "real A end must be observed: {:?}",
        rig.progress
    );
    assert!(
        rig.progress
            .contains(&Some(worker::Progress::CommittedNext(b.identity))),
        "real B handoff must commit: {:?}",
        rig.progress
    );
    let submitted = rig.renderer.submissions();
    assert!(
        submitted.content > 8192,
        "B must submit real content: {submitted:?}"
    );
    assert_eq!(
        submitted.silence, 0,
        "native silence is not B progress: {submitted:?}"
    );
    assert_eq!(rig.output.accepted, submitted.content);
    assert_eq!(
        owner.view.eq.applied.as_ref().unwrap().key,
        expected,
        "actual accepted={} basis={:?} submitted={:?} binding={:?} DSP={:?}",
        rig.output.accepted,
        owner.eq_runtime.compiler.source.basis(),
        owner.eq_runtime.compiler.source.submitted(),
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .next()
            .map(|r| r.binding.as_ref().map(|b| (&b.key, b.serial))),
        owner.view.eq.dsp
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
            >= 8192,
        "B Applied uses its own native span, never old A's accepted span"
    );
    let record = owner
        .eq_runtime
        .compiler
        .render_records
        .iter()
        .flatten()
        .next()
        .unwrap();
    assert_eq!(record.key, anchor);
    assert_eq!(record.preparation.key(), &anchor);
    assert_eq!(record.binding.as_ref().unwrap().key, expected);
    assert_eq!(record.binding.as_ref().unwrap().serial, serial);
    assert!(
        owner
            .view
            .eq
            .coefficients
            .applied
            .as_ref()
            .unwrap()
            .matches_applied(owner.view.eq.applied.as_ref().unwrap())
    );
    assert!(
        state(&owner, batch).is_none(),
        "matching private commit completes only batch token"
    );
    assert!(
        state(&owner, anchor.token).unwrap().owners_pending,
        "source commit does not retire original Prepared owner"
    );
    rig.retire(&mut owner);
    assert!(state(&owner, anchor.token).is_none());
    eprintln!(
        "I->R B consumer: actual content={} silence={} handoff={:?} binding={} original owner retired",
        submitted.content,
        submitted.silence,
        b.identity,
        serial.get()
    );
}

#[path = "eq_i_maximum.rs"]
mod accounting_max;
pub(super) fn accounting_maximum() -> serde_json::Value {
    accounting_max::run()
}
