//! Real durable saves/original worker/R receipts; explicit failure-consumer rows.
use super::*;

#[derive(Clone, Copy, Debug)]
enum Phase {
    Provisional,
    Refused,
    Failed,
}

fn table_wait(
    owner: &mut Owner,
    phase: Phase,
    target_only: bool,
    stage: &str,
    mut predicate: impl FnMut(&mut Owner) -> bool,
) {
    eprintln!("table-stage {phase:?} target_only={target_only} {stage}: BEGIN");
    let began = std::time::Instant::now();
    while !predicate(owner) {
        if began.elapsed() >= Duration::from_secs(15) {
            let runtime = &owner.eq_runtime.compiler;
            let key = |k: &c::DspKey| {
                (
                    k.token.get(),
                    k.document_revision.get(),
                    k.dsp_revision.get(),
                    k.identity.source_generation,
                )
            };
            let queue = runtime
                .service
                .as_ref()
                .unwrap()
                .shared
                .queue
                .lock()
                .unwrap();
            eprintln!(
                "table-timeout {stage}: intent={:?} jobs={} ready={:?} preflight={} deferred={:?} dsp={:?} applied={:?} source_ready={} source_sent={:?} queue pending={:?} active={:?} result={:?} leased={:?}",
                runtime.intent,
                runtime.next_job,
                runtime.ready.as_ref().map(|r| key(&r.key)),
                runtime.preflight.is_some(),
                owner.view.eq.deferred,
                owner
                    .view
                    .eq
                    .dsp
                    .as_ref()
                    .map(|r| (key(&r.key), r.state, r.reason)),
                owner.view.eq.applied.as_ref().map(|a| key(&a.key)),
                runtime.source.ready().is_some(),
                runtime.source.submitted(),
                queue.pending.as_ref().map(|j| key(&j.key)),
                queue.active.as_ref().map(key),
                queue
                    .result
                    .as_ref()
                    .map(|r| (key(&r.job.key), r.result.is_ok())),
                queue.leased.as_ref().map(key)
            );
            panic!("Applied table timed out at {stage}: {phase:?} target_only={target_only}");
        }
        std::thread::yield_now();
    }
    eprintln!("table-stage {phase:?} target_only={target_only} {stage}: DONE");
}

fn next_action(owner: &Owner, target_only: bool) -> c::ProfileAction {
    let profile = owner.view.eq.saved.active_profile_id;
    if target_only {
        c::ProfileAction::SetTargetLoudness {
            profile,
            target: c::TargetLoudness::Minus23Lufs,
        }
    } else {
        c::ProfileAction::SetPoint {
            profile,
            point: owner
                .view
                .eq
                .saved
                .active_profile()
                .unwrap()
                .points
                .as_slice()[0]
                .id,
            field: c::PointField::Gain,
            value: -0.75,
        }
    }
}

#[test]
fn saved_without_applied_or_startup_defers_and_preserves_original_owners() {
    for retain_candidate in [false, true] {
        for target_only in [false, true] {
            let sandbox = Sandbox::new("eq-saved-no-startup");
            let mut owner = owner(&sandbox, document());
            let ctx = context(1, -7.0);
            install(&mut owner, EqSegmentRole::Current, ctx.clone());
            let initial = retain_candidate.then(|| {
                let token = owner
                    .eq_prepare_saved_segment(EqSegmentRole::Current)
                    .unwrap();
                ready(&mut owner, token);
                token
            });
            let original = owner
                .eq_runtime
                .compiler
                .ready
                .as_ref()
                .map(|r| (r.key.clone(), r.prepared.preparation_view()));
            let rig = Rig::new(&mut owner, &ctx);
            let app = app(&owner);
            let admitted = owner.eq_runtime.compiler.intent;
            let jobs = owner.eq_runtime.compiler.next_job;
            assert!(owner.eq_runtime.compiler.startup_attempt.is_none());
            let first = topology_edit(&mut owner, &app, -0.5);
            let first_status = state(&owner, first).unwrap();
            assert_eq!(first_status.dsp_state, Some(c::DspState::Saved));
            assert!(!first_status.owners_pending);
            app.try_take_eq_result(first).unwrap().unwrap();
            let action = next_action(&owner, target_only);
            let latest = saved(&mut owner, &app, action);
            let deferred = owner.view.eq.deferred.unwrap();
            assert_eq!(deferred.document, owner.view.eq.saved.revision);
            assert_eq!(deferred.start, c::DeferredStartState::AwaitingNewPlayback);
            assert_eq!(deferred.last_admitted, admitted);
            assert_eq!(
                state(&owner, latest).unwrap().dsp_state,
                Some(c::DspState::Saved)
            );
            assert!(!state(&owner, latest).unwrap().owners_pending);
            app.try_take_eq_result(latest).unwrap().unwrap();
            for _ in 0..3 {
                service(&mut owner);
                assert_eq!(owner.eq_runtime.compiler.intent, admitted);
                assert_eq!(owner.eq_runtime.compiler.next_job, jobs);
                assert!(owner.eq_runtime.compiler.preflight.is_none());
                assert!(owner.eq_runtime.compiler.startup_attempt.is_none());
                assert!(owner.view.eq.applied.is_none());
                assert_eq!(owner.view.eq.deferred, Some(deferred));
                assert!(Arc::ptr_eq(
                    owner.eq_runtime.compiler.contexts[0].as_ref().unwrap(),
                    &ctx
                ));
                assert_eq!(
                    owner.eq_runtime.compiler.lane_epoch.map(NonZeroU64::get),
                    Some(ctx.identity.output_epoch)
                );
                assert!(
                    owner
                        .eq_runtime
                        .compiler
                        .render_records
                        .iter()
                        .all(Option::is_none)
                );
                if let Some((key, view)) = &original {
                    let retained = owner.eq_runtime.compiler.ready.as_ref().unwrap();
                    assert_eq!(&retained.key, key);
                    assert!(Arc::ptr_eq(&retained.prepared.preparation_view(), view));
                    assert!(state(&owner, initial.unwrap()).unwrap().owners_pending);
                } else {
                    assert!(owner.eq_runtime.compiler.ready.is_none());
                    assert!(owner.eq_runtime.compiler.service.as_ref().unwrap().idle());
                }
            }
            rig.close(&mut owner);
            eprintln!(
                "saved-no-startup retained={retain_candidate} target_only={target_only}: PASS"
            );
        }
    }
}

#[test]
fn refused_or_failed_initial_attempt_defers_until_explicit_restart() {
    for phase in [Phase::Refused, Phase::Failed] {
        for target_only in [false, true] {
            let sandbox = Sandbox::new("eq-saved-terminal-initial");
            let mut owner = owner(&sandbox, document());
            let ctx = context(1, -7.0);
            install(&mut owner, EqSegmentRole::Current, ctx.clone());
            let setup = owner
                .eq_explicit_startup_setup_with(Some(QualifiedStartupAdmission(())))
                .unwrap();
            owner.eq_startup_admitted(setup, ctx.identity.output_epoch);
            let rig = Rig::new(&mut owner, &ctx);
            let app = app(&owner);
            let shared = owner
                .eq_runtime
                .compiler
                .service
                .as_ref()
                .unwrap()
                .shared
                .clone();
            let hold = shared.gate.arm();
            let first = topology_edit(&mut owner, &app, -0.5);
            wait(|| shared.gate.reached.load(Ordering::Acquire));
            let old_key = shared.queue.lock().unwrap().active.clone().unwrap();
            assert!(owner.eq_startup_receipt_matches(&old_key));
            drop(hold);
            wait(|| shared.queue.lock().unwrap().result.is_some());
            {
                let mut queue = shared.queue.lock().unwrap();
                let result = queue.result.as_mut().unwrap();
                assert!(result.result.is_ok());
                // Consume the original completion through the real initial
                // rejection path; this is neither an OOM nor numerical claim.
                result.result = Err(if matches!(phase, Phase::Refused) {
                    p::DspError::UnsafeFilterEnvelope
                } else {
                    p::DspError::Allocation
                });
            }
            wait(|| {
                service(&mut owner);
                !state(&owner, first).unwrap().owners_pending
            });
            assert!(matches!(
                owner.view.eq.deferred.unwrap().start,
                c::DeferredStartState::StartupFailed { .. }
            ));
            assert!(
                owner
                    .eq_runtime
                    .compiler
                    .startup_attempt
                    .as_ref()
                    .is_some_and(|a| a.phase == activation::StartupPhase::Refused)
            );
            let admitted = owner.eq_runtime.compiler.intent;
            let jobs = owner.eq_runtime.compiler.next_job;
            let sequence = owner.eq_runtime.compiler.next_startup;
            app.try_take_eq_result(first).unwrap().unwrap();
            let action = next_action(&owner, target_only);
            let latest = saved(&mut owner, &app, action);
            let deferred = owner.view.eq.deferred.unwrap();
            assert_eq!(deferred.document, owner.view.eq.saved.revision);
            assert_eq!(deferred.start, c::DeferredStartState::AwaitingNewPlayback);
            assert_eq!(
                state(&owner, latest).unwrap().dsp_state,
                Some(c::DspState::Saved)
            );
            app.try_take_eq_result(latest).unwrap().unwrap();
            owner.eq_publish_compile(
                old_key.clone(),
                c::DspState::Rejected,
                Some(c::DspReason::Stale),
                "Obsolete initial completion",
            );
            for _ in 0..3 {
                service(&mut owner);
                assert_eq!(owner.eq_runtime.compiler.intent, admitted);
                assert_eq!(owner.eq_runtime.compiler.next_job, jobs);
                assert_eq!(owner.eq_runtime.compiler.next_startup, sequence);
                assert!(owner.eq_runtime.compiler.ready.is_none());
                assert!(owner.eq_runtime.compiler.preflight.is_none());
                assert!(
                    owner
                        .eq_runtime
                        .compiler
                        .startup_attempt
                        .as_ref()
                        .is_some_and(|a| a.phase == activation::StartupPhase::Refused)
                );
                assert_eq!(owner.view.eq.deferred, Some(deferred));
                assert!(owner.view.eq.applied.is_none());
            }
            // Explicit control capture may select Saved again. It does not
            // fabricate a new Ready, native write or Applied receipt.
            owner
                .eq_explicit_startup_setup_with(Some(QualifiedStartupAdmission(())))
                .unwrap();
            assert_eq!(
                owner.eq_runtime.compiler.intent.unwrap().document,
                owner.view.eq.saved.revision
            );
            assert!(owner.eq_runtime.compiler.next_startup > sequence);
            assert!(
                owner
                    .eq_runtime
                    .compiler
                    .startup_attempt
                    .as_ref()
                    .is_some_and(|a| a.phase == activation::StartupPhase::Preparing)
            );
            assert_eq!(owner.eq_runtime.compiler.next_job, jobs);
            assert!(!owner.eq_startup_receipt_matches(&old_key));
            assert!(owner.view.eq.applied.is_none());
            rig.close(&mut owner);
            eprintln!("saved-terminal-initial phase={phase:?} target_only={target_only}: PASS");
        }
    }
}

#[test]
fn saved_transition_table_preserves_needed_work_and_admitted_owners() {
    // These are the six Applied rows. No-startup/terminal initial rows above
    // assert deferral; Preparing replacement uses the original-loop controls.
    {
        let applied = true;
        for phase in [Phase::Provisional, Phase::Refused, Phase::Failed] {
            for target_only in [false, true] {
                let sandbox = Sandbox::new("eq-saved-transition-table");
                let dense = applied && matches!(phase, Phase::Refused);
                let mut doc = if dense { dense_document() } else { document() };
                let id = doc.active_profile_id;
                doc = doc
                    .apply_action(&c::ProfileAction::SetReplayGainMode {
                        profile: id,
                        mode: c::ReplayGainMode::Disabled,
                    })
                    .unwrap();
                let ctx = if dense {
                    dense_context()
                } else {
                    context(1, -7.0)
                };
                eprintln!("table-stage {phase:?} target_only={target_only} initial-applied: BEGIN");
                let (mut owner, rig, initial) = if applied {
                    let (o, r, k) = started_context(&sandbox, doc, ctx);
                    (o, r, Some(k))
                } else {
                    let mut o = owner(&sandbox, doc);
                    install(&mut o, EqSegmentRole::Current, ctx.clone());
                    let r = Rig::new(&mut o, &ctx);
                    (o, r, None)
                };
                eprintln!("table-stage {phase:?} target_only={target_only} initial-applied: DONE");
                let app = app(&owner);
                let admitted = owner.eq_runtime.compiler.intent;
                let original = owner.view.eq.applied.clone();
                // This synthetic rig has real retained numerical/render owners,
                // but supplies no authenticated output snapshot/live scope.
                // Numerical work may run; class admission must still defer it.
                assert!(owner.view.playback.is_none());
                assert!(owner.eq_runtime.compiler.timing_qualification.is_none());
                let mut b_request = None;
                if let Some(initial) = &initial {
                    let b = if dense {
                        dense_context_for(2, 3.0, 1)
                    } else {
                        context(2, 3.0)
                    };
                    install(&mut owner, EqSegmentRole::Successor, b);
                    owner
                        .eq_prepare_saved_segment(EqSegmentRole::Successor)
                        .unwrap();
                    table_wait(&mut owner, phase, target_only, "successor-ready", |owner| {
                        service(owner);
                        owner.eq_runtime.compiler.source.ready().is_some()
                    });
                    assert!(
                        owner
                            .eq_runtime
                            .compiler
                            .source
                            .ready()
                            .unwrap()
                            .entry(c::DescriptorOwner::from_key(initial))
                            .is_some()
                    );
                    owner.eq_submit_source(QualifiedLiveAdmission(())).unwrap();
                    b_request = owner.eq_runtime.compiler.source.submitted();
                }
                let shared = owner
                    .eq_runtime
                    .compiler
                    .service
                    .as_ref()
                    .unwrap()
                    .shared
                    .clone();
                let gate = shared.gate.clone();
                let mut hold = Some(gate.arm());
                let first = topology_edit(&mut owner, &app, -0.5);
                table_wait(&mut owner, phase, target_only, "first-worker-entry", |_| {
                    gate.reached.load(Ordering::Acquire)
                });
                let old_key = shared
                    .queue
                    .lock()
                    .unwrap()
                    .active
                    .as_ref()
                    .unwrap()
                    .clone();
                if !matches!(phase, Phase::Provisional) {
                    drop(hold.take());
                    if !dense {
                        table_wait(
                            &mut owner,
                            phase,
                            target_only,
                            "first-worker-result",
                            |_| shared.queue.lock().unwrap().result.is_some(),
                        );
                        let mut q = shared.queue.lock().unwrap();
                        let result = q.result.as_mut().unwrap();
                        assert!(result.result.is_ok());
                        // Explicit consumer failure injection, not a P numerical
                        // rejection or OOM measurement. Initial refusal is a
                        // separate terminal-startup fixture above.
                        result.result = Err(if matches!(phase, Phase::Refused) {
                            p::DspError::UnsafeFilterEnvelope
                        } else {
                            p::DspError::Allocation
                        });
                    }
                    table_wait(
                        &mut owner,
                        phase,
                        target_only,
                        "first-owner-retirement",
                        |owner| {
                            service(owner);
                            !state(owner, first).unwrap().owners_pending
                        },
                    );
                }
                app.try_take_eq_result(first).unwrap().unwrap();
                let jobs_before_latest = owner.eq_runtime.compiler.next_job;
                let action = if target_only {
                    c::ProfileAction::SetTargetLoudness {
                        profile: id,
                        target: c::TargetLoudness::Minus23Lufs,
                    }
                } else {
                    c::ProfileAction::SetPoint {
                        profile: id,
                        point: owner
                            .view
                            .eq
                            .saved
                            .active_profile()
                            .unwrap()
                            .points
                            .as_slice()[0]
                            .id,
                        field: c::PointField::Gain,
                        value: -0.75,
                    }
                };
                let latest = saved(&mut owner, &app, action);
                if applied {
                    assert_eq!(
                        owner.eq_runtime.compiler.intent, admitted,
                        "{phase:?} target={target_only}"
                    );
                    assert_eq!(owner.eq_runtime.compiler.source.submitted(), b_request);
                    assert!(Arc::ptr_eq(
                        owner.view.eq.applied.as_ref().unwrap(),
                        original.as_ref().unwrap()
                    ));
                    assert!(
                        owner.eq_runtime.compiler.preflight.is_some(),
                        "latest Saved needs numerical assessment, {phase:?} target={target_only}"
                    );
                    assert!(
                        !owner.eq_preflight_matches(&old_key),
                        "obsolete key has no commit capability"
                    );
                    assert_eq!(owner.eq_runtime.compiler.intent, admitted);
                }
                owner.eq_publish_compile(
                    old_key,
                    c::DspState::Rejected,
                    Some(c::DspReason::Stale),
                    "Obsolete completion",
                );
                if matches!(phase, Phase::Provisional) {
                    assert!(
                        state(&owner, first).unwrap().owners_pending,
                        "cancellation is not original completion"
                    );
                }
                drop(hold.take());
                table_wait(
                    &mut owner,
                    phase,
                    target_only,
                    "latest-unqualified-deferral",
                    |owner| {
                        service(owner);
                        owner.eq_runtime.compiler.preflight.is_none()
                            && owner.view.eq.deferred.is_some_and(|status| {
                                status.document == owner.view.eq.saved.revision
                            })
                    },
                );
                assert!(
                    owner.eq_runtime.compiler.next_job > jobs_before_latest,
                    "latest Saved still needs its own assessment after replacing old work"
                );
                assert!(shared.queue.lock().unwrap().active.is_none());
                assert!(owner.eq_runtime.compiler.service.as_ref().unwrap().idle());
                assert!(owner.eq_runtime.compiler.ready.is_none());
                assert!(owner.eq_runtime.compiler.saved_requires_new_start);
                let deferred = owner.view.eq.deferred.unwrap();
                let saved_profile = owner.view.eq.saved.active_profile().unwrap();
                assert_eq!(deferred.document, owner.view.eq.saved.revision);
                assert_eq!(deferred.profile, saved_profile.id);
                assert_eq!(deferred.profile_revision, saved_profile.revision);
                assert_eq!(deferred.target, saved_profile.target_loudness);
                assert_eq!(deferred.reason, c::LiveDeferralReason::Unqualified);
                assert_eq!(deferred.last_admitted, admitted);
                assert_eq!(deferred.start, c::DeferredStartState::AwaitingNewPlayback);
                assert_eq!(
                    state(&owner, latest).unwrap().dsp_state,
                    Some(c::DspState::Saved)
                );
                assert!(!state(&owner, latest).unwrap().owners_pending);
                assert_eq!(owner.eq_runtime.compiler.intent, admitted);
                assert_eq!(owner.eq_runtime.compiler.source.submitted(), b_request);
                assert!(Arc::ptr_eq(
                    owner.view.eq.applied.as_ref().unwrap(),
                    original.as_ref().unwrap()
                ));
                assert_eq!(owner.view.eq.applied.is_some(), applied);
                app.try_take_eq_result(latest).unwrap().unwrap();
                rig.close(&mut owner);
                eprintln!(
                    "saved-transition applied={applied} phase={phase:?} target_only={target_only}: PASS"
                );
            }
        }
    }
}
