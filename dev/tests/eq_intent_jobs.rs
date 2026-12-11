//! Intent/job/source fences through the real retained compiler, no live gate.
use super::*;

#[test]
fn target_only_no_gain_save_keeps_latest_current_work_active_or_prepared() {
    for missing in [false, true] {
        for unsent_prepared in [false, true] {
            let sandbox = Sandbox::new("eq-neutral-target-preserves-work");
            let document = if missing {
                document()
            } else {
                let default = c::EqDocument::default();
                default
                    .apply_action(&c::ProfileAction::SetReplayGainMode {
                        profile: default.active_profile_id,
                        mode: c::ReplayGainMode::Disabled,
                    })
                    .unwrap()
            };
            let mut owner = owner(&sandbox, document);
            let app = app(&owner);
            let mut context = context(1, -7.0);
            if missing {
                let CaptureSource::Fixture(captured) =
                    &mut Arc::get_mut(&mut context).unwrap().capture
                else {
                    panic!("fixture capture")
                };
                let captured = Arc::get_mut(captured).unwrap();
                captured.availability = c::LoudnessAvailability::Missing;
                captured.snapshot = None;
            }
            install(&mut owner, EqSegmentRole::Current, context);
            let gate = owner
                .eq_runtime
                .compiler
                .service
                .as_ref()
                .unwrap()
                .shared
                .gate
                .clone();
            let mut hold = Some(gate.arm());
            let profile = owner.view.eq.saved.active_profile_id;
            let first = saved(
                &mut owner,
                &app,
                c::ProfileAction::SetPreamp {
                    profile,
                    branch: c::PreampBranch::WithoutGain,
                    value: c::PreampDb::new(-3.0).unwrap(),
                },
            );
            wait(|| gate.reached.load(Ordering::Acquire));
            app.try_take_eq_result(first).unwrap().unwrap();
            let old_view = if unsent_prepared {
                drop(hold.take());
                prepared(&mut owner, first);
                Some(Arc::downgrade(
                    &owner
                        .eq_runtime
                        .compiler
                        .ready
                        .as_ref()
                        .unwrap()
                        .prepared
                        .preparation_view(),
                ))
            } else {
                None
            };
            let first_stamp = owner.eq_runtime.compiler.intent.unwrap();
            let latest = saved(
                &mut owner,
                &app,
                c::ProfileAction::SetTargetLoudness {
                    profile,
                    target: c::TargetLoudness::Minus23Lufs,
                },
            );
            assert_eq!(
                owner.eq_runtime.compiler.next_job, 2,
                "target save must replace still-needed work: missing={missing}, prepared={unsent_prepared}"
            );
            let latest_stamp = owner.eq_runtime.compiler.intent.unwrap();
            assert!(latest_stamp.revision > first_stamp.revision);
            assert_eq!(latest_stamp.target, c::TargetLoudness::Minus23Lufs);
            assert_eq!(
                owner
                    .eq_runtime
                    .compiler
                    .intent_profile
                    .as_ref()
                    .unwrap()
                    .target_loudness,
                c::TargetLoudness::Minus23Lufs,
                "future source retains the new target"
            );
            assert!(state(&owner, latest).unwrap().owners_pending);
            if !unsent_prepared {
                assert!(
                    state(&owner, first).unwrap().owners_pending,
                    "cancel request does not retire the actual held compiler owner"
                );
                let queue = owner
                    .eq_runtime
                    .compiler
                    .service
                    .as_ref()
                    .unwrap()
                    .shared
                    .queue
                    .lock()
                    .unwrap();
                assert_eq!(queue.active.as_ref().unwrap().token, first);
                assert_eq!(queue.pending.as_ref().unwrap().key.token, latest);
            }
            assert!(
                owner
                    .shared
                    .eq
                    .lock()
                    .unwrap()
                    .slots
                    .iter()
                    .flatten()
                    .count()
                    <= 4
            );
            drop(hold.take());
            prepared(&mut owner, latest);
            assert!(state(&owner, first).is_none());
            if let Some(old_view) = old_view {
                assert!(old_view.upgrade().is_none());
            }
            let candidate = owner.eq_runtime.compiler.ready.as_ref().unwrap();
            assert_eq!(candidate.key.token, latest);
            assert_eq!(
                candidate.key.document_revision,
                owner.view.eq.saved.revision
            );
            assert_eq!(candidate.key.dsp_revision, latest_stamp.revision);
            assert_eq!(
                candidate.profile.as_ref(),
                owner.view.eq.saved.active_profile().unwrap()
            );
            assert_eq!(candidate.profile.preamp_without_db.get(), -3.0);
            assert_eq!(
                candidate.profile.target_loudness,
                c::TargetLoudness::Minus23Lufs
            );
            assert!(candidate.selection.selected.is_none());
            assert_eq!(candidate.selection.requested_db, -3.0);
            assert!(owner.view.eq.applied.is_none());
            let candidate_key = candidate.key.clone();
            let next_job = owner.eq_runtime.compiler.next_job;
            let next_intent = owner.eq_runtime.compiler.next_intent;
            let unchanged = app
                .try_eq_action(
                    c::ProfileAction::SetTargetLoudness {
                        profile,
                        target: c::TargetLoudness::Minus23Lufs,
                    },
                    owner.view.eq.saved.revision,
                )
                .unwrap();
            wait(|| {
                service(&mut owner);
                state(&owner, unchanged).is_some_and(|s| s.phase.terminal())
            });
            assert_eq!(
                app.try_take_eq_result(unchanged).unwrap().unwrap().phase,
                EqOperationPhase::NoChange
            );
            assert_eq!(owner.eq_runtime.compiler.next_job, next_job);
            assert_eq!(owner.eq_runtime.compiler.next_intent, next_intent);
            assert_eq!(
                owner.eq_runtime.compiler.ready.as_ref().unwrap().key,
                candidate_key,
                "genuine no-op keeps the exact candidate without a new compile"
            );
            app.try_take_eq_result(latest).unwrap().unwrap();
            owner.eq_close_compiler();
            assert!(state(&owner, latest).is_none());
        }
    }
}

#[test]
fn historical_schema_five_native_qa_fixtures_keep_exact_eq_but_are_not_current_settings() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("dev/artifacts/eq-implementation-20261020-r1/editor-ui/native-qa/fixtures");
    for name in [
        "full32-font28",
        "full32-font36-cap8",
        "smoke-font14",
        "smoke-one-profile",
    ] {
        let bytes = std::fs::read(base.join(name).join("settings.json")).unwrap();
        let historical: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(historical["schema_version"], 5);
        assert_eq!(historical["volume_percent"], 2);
        assert!(serde_json::from_slice::<settings::Settings>(&bytes).is_err());
        let document: c::EqDocument = serde_json::from_value(historical["eq"].clone()).unwrap();
        document.validate().unwrap();
        let encoded = serde_json::to_vec(&document).unwrap();
        let round_trip: c::EqDocument = serde_json::from_slice(&encoded).unwrap();
        round_trip.validate().unwrap();
        assert_eq!(
            round_trip, document,
            "exact profile/point/target precision in {name}"
        );
        assert_eq!(
            std::fs::read(base.join(name).join("settings.json")).unwrap(),
            bytes
        );
    }
}

#[test]
fn b_job_reuses_intent_without_canceling_a_and_source_cancel_is_local() {
    let sandbox = Sandbox::new("eq-intent-a-b-jobs");
    let mut owner = owner(&sandbox, c::EqDocument::default());
    let a = context(1, -7.0);
    let b = context(2, 3.0);
    install(&mut owner, EqSegmentRole::Current, a.clone());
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
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    let original = owner.eq_runtime.compiler.latest.clone().unwrap();
    let stamp = owner.eq_runtime.compiler.intent.unwrap();
    let second = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    {
        let service = owner.eq_runtime.compiler.service.as_ref().unwrap();
        let queue = service.shared.queue.lock().unwrap();
        assert_eq!(queue.active.as_ref().unwrap().token, first);
        assert_eq!(queue.active_job.unwrap().get(), 1);
        let b_job = queue.pending.as_ref().unwrap();
        assert_eq!(b_job.id.get(), 2);
        assert_eq!(b_job.key.token, second);
        assert_eq!(b_job.intent, stamp);
        assert_eq!(b_job.key.dsp_revision, original.dsp_revision);
        assert!(!b_job.canceled(&service.shared));
        assert_eq!(
            service.shared.latest.load(Ordering::Acquire),
            stamp.revision.get()
        );
    }
    assert_eq!(owner.eq_runtime.compiler.latest.as_ref(), Some(&original));
    assert!(!a.retired.load(Ordering::Acquire));
    assert!(!owner.eq_retire_compile_segment(a.identity));
    {
        let service = owner.eq_runtime.compiler.service.as_ref().unwrap();
        let queue = service.shared.queue.lock().unwrap();
        assert!(!queue.pending.as_ref().unwrap().canceled(&service.shared));
        assert_eq!(
            service.shared.latest.load(Ordering::Acquire),
            stamp.revision.get()
        );
    }
    drop(hold);
    wait(|| {
        service(&mut owner);
        state(&owner, first).is_none()
    });
    assert!(owner.eq_retire_compile_segment(a.identity));
    // A successful B numerical completion is not another Prepared/state bank
    // while B is still a successor. It waits in the existing result slot.
    wait(|| {
        service(&mut owner);
        owner
            .eq_runtime
            .compiler
            .service
            .as_ref()
            .unwrap()
            .shared
            .queue
            .lock()
            .unwrap()
            .result
            .as_ref()
            .is_some_and(|result| result.job.key.token == second)
    });
    assert!(owner.eq_runtime.compiler.ready.is_none());
    assert!(!b.retired.load(Ordering::Acquire));
    owner.eq_promote_compile_successor(b.identity).unwrap();
    wait(|| {
        service(&mut owner);
        owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .is_some_and(|ready| ready.key.token == second)
    });
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .unwrap()
            .key
            .dsp_revision,
        stamp.revision
    );
    assert_eq!(owner.eq_runtime.compiler.next_intent, 1);
    assert_eq!(owner.eq_runtime.compiler.next_job, 2);
    assert!(owner.view.eq.applied.is_none());
    assert!(owner.eq_retire_compile_segment(b.identity));
    assert!(state(&owner, second).is_none());
}

#[test]
fn queued_a_has_priority_and_new_saved_intent_retires_old_b_without_extra_slot() {
    let sandbox = Sandbox::new("eq-intent-current-priority");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    let a = context(1, -7.0);
    let b = context(2, 3.0);
    install(&mut owner, EqSegmentRole::Current, a.clone());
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
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    let id = owner.view.eq.saved.active_profile_id;
    let current = saved(&mut owner, &app, preamp(id, 1.0));
    let before = owner.shared.eq.lock().unwrap().latest_token;
    assert_eq!(
        owner.eq_prepare_saved_segment(EqSegmentRole::Successor),
        Err(CommandAdmission::Busy)
    );
    assert_eq!(owner.shared.eq.lock().unwrap().latest_token, before);
    {
        let service = owner.eq_runtime.compiler.service.as_ref().unwrap();
        let queue = service.shared.queue.lock().unwrap();
        assert_eq!(queue.active.as_ref().unwrap().token, first);
        assert_eq!(queue.pending.as_ref().unwrap().key.token, current);
    }
    drop(hold);
    prepared(&mut owner, current);
    assert!(state(&owner, first).is_none());
    app.try_take_eq_result(current).unwrap().unwrap();
    let second = owner
        .eq_prepare_saved_segment(EqSegmentRole::Successor)
        .unwrap();
    {
        let service = owner.eq_runtime.compiler.service.as_ref().unwrap();
        let queue = service.shared.queue.lock().unwrap();
        assert_eq!(queue.pending.as_ref().unwrap().id.get(), 3);
        assert_eq!(queue.pending.as_ref().unwrap().intent.revision.get(), 2);
        assert!(queue.leased.is_some());
    }
    let hold = gate.arm();
    let latest = saved(&mut owner, &app, preamp(id, 2.0));
    assert!(
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .flatten()
            .count()
            <= 4
    );
    assert!(!a.retired.load(Ordering::Acquire));
    assert!(!b.retired.load(Ordering::Acquire));
    drop(hold);
    prepared(&mut owner, latest);
    assert!(
        state(&owner, second).is_none(),
        "pending/active B completes real retirement"
    );
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .unwrap()
            .key
            .dsp_revision
            .get(),
        3
    );
    assert_eq!(owner.eq_runtime.compiler.next_job, 4);
    assert_eq!(owner.eq_runtime.compiler.next_intent, 3);
}
