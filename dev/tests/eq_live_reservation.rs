//! GPL-3.0-only. Automatic prospective admission on original I/R owners, fake writes.
use super::*;
use render::LivePhase;

#[test]
fn qualified_editor_range_zero_one_four_thirtyone_thirtytwo_uses_scalar_class() {
    for count in [0, 1, 4, 31, 32] {
        let sandbox = Sandbox::new("eq-normal-range");
        let mut doc = document();
        if count == 0 {
            let point = doc.active_profile().unwrap().points.as_slice()[0].id;
            doc = doc
                .apply_action(&c::ProfileAction::DeletePoint {
                    profile: doc.active_profile_id,
                    point,
                })
                .unwrap();
        }
        let (mut owner, mut paced, ctx) = start_document_count(&sandbox, doc, count);
        assert_eq!(
            owner
                .view
                .eq
                .saved
                .active_profile()
                .unwrap()
                .points
                .as_slice()
                .len(),
            count
        );
        owner.eq_runtime.compiler.timing_qualification = Some(admission::TestQualification::new(
            &owner,
            snapshot(&ctx),
            NORMAL_RENDER_ALLOWANCE_NS.unwrap(),
        ));
        let application = app(&owner);
        let token = application
            .try_eq_action(
                c::ProfileAction::SetPreamp {
                    profile: owner.view.eq.saved.active_profile_id,
                    branch: c::PreampBranch::Applied,
                    value: c::PreampDb::new(-1.0).unwrap(),
                },
                owner.view.eq.saved.revision,
            )
            .unwrap();
        wait(|| {
            service(&mut owner);
            owner.eq_runtime.compiler.live_pending.is_some() || owner.view.eq.deferred.is_some()
        });
        assert!(
            owner.view.eq.deferred.is_none(),
            "supported class must not require exactly32 points"
        );
        paced.step();
        service(&mut owner);
        settle(&mut owner, &mut paced);
        assert_eq!(owner.view.eq.applied.as_ref().unwrap().key.token, token);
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
        close(owner, paced);
    }
}

fn qualified(sandbox: &Sandbox, dense: bool) -> (Owner, Paced, Arc<EqCompileContext>, Application) {
    let (mut owner, paced, ctx) = if dense {
        start_document(sandbox, dense_document())
    } else {
        start_document_count(sandbox, document(), 4)
    };
    owner.eq_runtime.compiler.timing_qualification = Some(admission::TestQualification::new(
        &owner,
        snapshot(&ctx),
        NORMAL_RENDER_ALLOWANCE_NS.unwrap(),
    ));
    let application = app(&owner);
    (owner, paced, ctx, application)
}
fn edit(owner: &mut Owner, application: &Application, value: f64) -> c::OperationToken {
    assert!(
        !owner.shared.closing.load(Ordering::Acquire),
        "original Application handle must be retained"
    );
    let profile = owner.view.eq.saved.active_profile().unwrap();
    let token = application
        .try_eq_action(
            c::ProfileAction::SetPoint {
                profile: profile.id,
                point: profile.points.as_slice()[0].id,
                field: c::PointField::Gain,
                value,
            },
            owner.view.eq.saved.revision,
        )
        .unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        service(owner);
        if owner
            .eq_runtime
            .compiler
            .live_pending
            .as_ref()
            .is_some_and(|p| p.key.token == token)
            || owner.view.eq.deferred.is_some()
                && state(owner, token).is_some_and(|s| s.phase == EqOperationPhase::Saved)
        {
            break;
        }
        assert!(
            Instant::now() < end,
            "bounded prospective compilation did not complete"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    token
}
fn phase(owner: &Owner) -> LivePhase {
    owner
        .eq_runtime
        .compiler
        .live_pending
        .as_ref()
        .unwrap()
        .ticket
        .phase()
}
fn settle(owner: &mut Owner, paced: &mut Paced) {
    for _ in 0..16 {
        paced.step();
        service(owner);
    }
}
fn close(mut owner: Owner, paced: Paced) {
    paced.close();
    // Actual synthetic owner is destroyed before the existing joined proof.
    let epoch = owner.eq_runtime.compiler.lane_epoch.unwrap();
    wait(|| {
        owner
            .eq_output_owner_retired(&Retired(epoch.get()))
            .unwrap()
            == EqOutputRetirementAck::Retired
    });
    owner.eq_close_compiler();
    assert!(owner.eq_runtime.compiler.live_pending.is_none());
    assert!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .all(Option::is_none)
    );
    assert!(owner.eq_runtime.compiler.lane.is_none());
}

#[test]
fn dense_normal_grant_commit_one_native_fake_applied_full_key() {
    let sandbox = Sandbox::new("eq-reservation-normal");
    let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
    let drain = render::select_probe::attach(
        &mut paced.renderer,
        owner.eq_runtime.compiler.lane.as_mut().unwrap(),
    );
    let prior = owner.eq_runtime.compiler.intent;
    let predecessor = Arc::downgrade(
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
    let token = edit(&mut owner, &application, -0.5);
    let key = owner
        .eq_runtime
        .compiler
        .live_pending
        .as_ref()
        .unwrap()
        .key
        .clone();
    assert_eq!(owner.eq_runtime.compiler.intent, prior);
    assert_eq!(phase(&owner), LivePhase::Requested);
    assert!(
        owner
            .eq_submit_startup_prepared(QualifiedStartupAdmission(()))
            .is_err(),
        "live reservation cannot release startup"
    );
    paced.step();
    assert_eq!(phase(&owner), LivePhase::Granted);
    assert_eq!(owner.eq_runtime.compiler.intent, prior);
    service(&mut owner);
    assert_eq!(phase(&owner), LivePhase::Committed);
    assert_eq!(
        owner.eq_runtime.compiler.intent.unwrap().revision,
        key.dsp_revision
    );
    assert_ne!(owner.view.eq.applied.as_ref().unwrap().key, key);
    settle(&mut owner, &mut paced);
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, key);
    assert!(owner.eq_runtime.compiler.live_pending.is_none());
    assert!(
        predecessor.upgrade().is_none(),
        "retired numerical predecessor must not be retained by the live transaction"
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
    assert!(owner.view.eq.deferred.is_none());
    assert_eq!(
        state(&owner, token).unwrap().dsp_state,
        Some(c::DspState::Applied)
    );
    let origin = paced.origin;
    close(owner, paced);
    let trace = drain.finish(origin);
    assert_eq!(
        trace["records"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["event"] == "reply_enqueue"
                && r["receipt_state"] == "Applied"
                && r["receipt_token"] == token.get())
            .count(),
        1
    );
}

#[test]
fn three_free_lower_point_and_benign_ui_inert_context_remain_eligible() {
    let sandbox = Sandbox::new("eq-reservation-lower");
    let (mut owner, mut paced, ctx, application) = qualified(&sandbox, false);
    assert_eq!(
        owner
            .view
            .eq
            .saved
            .active_profile()
            .unwrap()
            .points
            .as_slice()
            .len(),
        4
    );
    // Resource-independent retained context; no competing job, source packet or B work.
    owner.eq_runtime.compiler.contexts[1] = Some(ctx);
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
    edit(&mut owner, &application, -0.5);
    paced.renderer.live_fixture_keep_reply_slots(3);
    application.try_command(Command::CancelImport).unwrap();
    paced.step();
    assert_eq!(phase(&owner), LivePhase::Granted);
    service(&mut owner);
    assert_eq!(phase(&owner), LivePhase::Committed);
    settle(&mut owner, &mut paced);
    assert_eq!(
        owner
            .view
            .eq
            .applied
            .as_ref()
            .unwrap()
            .key
            .document_revision,
        owner.view.eq.saved.revision
    );
    close(owner, paced);
}

#[test]
fn two_free_refuses_before_promotion_and_drain_never_retries_saved() {
    let sandbox = Sandbox::new("eq-reservation-twofree");
    let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
    let prior = owner.eq_runtime.compiler.intent;
    let applied = owner.view.eq.applied.as_ref().unwrap().key.clone();
    edit(&mut owner, &application, -0.5);
    paced.renderer.live_fixture_keep_reply_slots(2);
    paced.step();
    assert_eq!(phase(&owner), LivePhase::Revoked);
    service(&mut owner);
    assert_eq!(owner.eq_runtime.compiler.intent, prior);
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, applied);
    assert!(owner.view.eq.deferred.is_some());
    settle(&mut owner, &mut paced);
    assert_eq!(owner.eq_runtime.compiler.intent, prior);
    assert!(owner.eq_runtime.compiler.live_pending.is_none());
    close(owner, paced);
}

#[test]
fn public_stop_before_grant_and_after_grant_defers_without_promotion() {
    for granted in [false, true] {
        let sandbox = Sandbox::new(if granted {
            "eq-reservation-stop-grant"
        } else {
            "eq-reservation-stop-request"
        });
        let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
        let prior = owner.eq_runtime.compiler.intent;
        edit(&mut owner, &application, -0.5);
        if granted {
            paced.step();
            assert_eq!(phase(&owner), LivePhase::Granted);
        }
        application.try_command(Command::Stop).unwrap();
        assert_eq!(phase(&owner), LivePhase::Revoked);
        service(&mut owner);
        assert_eq!(owner.eq_runtime.compiler.intent, prior);
        assert!(owner.view.eq.deferred.is_some());
        settle(&mut owner, &mut paced);
        close(owner, paced);
    }
}

#[test]
fn commit_guard_contention_preserves_same_grant_until_retry_and_original_retirement() {
    for eq_lock in [false, true] {
        let sandbox = Sandbox::new(if eq_lock {
            "eq-reservation-eq-lock"
        } else {
            "eq-reservation-command-lock"
        });
        let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
        let prior = owner.eq_runtime.compiler.intent;
        let applied = owner.view.eq.applied.as_ref().unwrap().key.clone();
        let predecessor = Arc::downgrade(
            &owner
                .eq_runtime
                .compiler
                .render_records
                .iter()
                .flatten()
                .find(|r| r.key == applied)
                .unwrap()
                .preparation,
        );
        let token = edit(&mut owner, &application, -0.5);
        let pending = owner.eq_runtime.compiler.live_pending.as_ref().unwrap();
        let key = pending.key.clone();
        let ticket = pending.ticket.clone();
        paced.step();
        assert_eq!(ticket.phase(), LivePhase::Granted);
        let shared = owner.shared.clone();
        if eq_lock {
            let guard = shared.eq.lock().unwrap();
            owner.eq_live_reservation_tick();
            owner.eq_live_reservation_tick();
            drop(guard);
        } else {
            let guard = shared.commands.lock().unwrap();
            owner.eq_live_reservation_tick();
            owner.eq_live_reservation_tick();
            drop(guard);
        }
        // The processing contract distinguishes transient Busy from definite
        // refusal. Keep this exact grant/owner and prior audio until a retry.
        assert_eq!(ticket.phase(), LivePhase::Granted);
        assert_eq!(phase(&owner), LivePhase::Granted);
        let pending = owner.eq_runtime.compiler.live_pending.as_ref().unwrap();
        assert_eq!(pending.key, key);
        assert!(!pending.deferred);
        assert!(owner.view.eq.deferred.is_none());
        assert_eq!(owner.eq_runtime.compiler.intent, prior);
        assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, applied);
        assert!(predecessor.upgrade().is_some());

        service(&mut owner);
        assert_eq!(ticket.phase(), LivePhase::Committed);
        assert_eq!(
            owner.eq_runtime.compiler.intent.unwrap().revision,
            key.dsp_revision
        );
        assert_eq!(
            owner.view.eq.applied.as_ref().unwrap().key,
            applied,
            "commit alone is not a successful native write"
        );
        settle(&mut owner, &mut paced);
        assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, key);
        assert_eq!(
            state(&owner, token).unwrap().dsp_state,
            Some(c::DspState::Applied)
        );
        assert!(owner.eq_runtime.compiler.live_pending.is_none());
        assert!(owner.view.eq.deferred.is_none());
        assert!(
            predecessor.upgrade().is_none(),
            "original predecessor actually retired"
        );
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
        close(owner, paced);
    }
}

#[test]
fn actual_advanced_transition_is_explicitly_deferred_preserving_admitted_intent() {
    let sandbox = Sandbox::new("eq-reservation-overlap");
    let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
    edit(&mut owner, &application, -0.5);
    paced.step();
    service(&mut owner);
    for _ in 0..3 {
        paced.step();
        service(&mut owner);
    }
    assert!(matches!(
        paced.renderer.dsp().unwrap().topology_progress().0.phase,
        render::TopologyPhase::Guard | render::TopologyPhase::Fade | render::TopologyPhase::Restore
    ));
    let prior = owner.eq_runtime.compiler.intent;
    let applied = owner.view.eq.applied.as_ref().unwrap().key.clone();
    edit(&mut owner, &application, -0.75);
    assert!(owner.view.eq.deferred.is_some());
    assert_eq!(owner.eq_runtime.compiler.intent, prior);
    assert_eq!(owner.view.eq.applied.as_ref().unwrap().key, applied);
    settle(&mut owner, &mut paced);
    assert_eq!(owner.eq_runtime.compiler.intent, prior);
    close(owner, paced);
}

#[test]
fn current_full_key_and_geometry_changes_between_grant_commit_refuse() {
    for field in 0..9 {
        let sandbox = Sandbox::new(&format!("eq-reservation-stale-{field}"));
        let (mut owner, mut paced, ctx, application) = qualified(&sandbox, true);
        let prior = owner.eq_runtime.compiler.intent;
        edit(&mut owner, &application, -0.5);
        paced.step();
        assert_eq!(phase(&owner), LivePhase::Granted);
        // Mutate the exact pending key, leaving the authentic original R request
        // untouched. No reduced token/profile projection may authorize this.
        let key = &mut owner.eq_runtime.compiler.live_pending.as_mut().unwrap().key;
        match field {
            0 => key.identity.source_generation += 1,
            1 => key.identity.session += 1,
            2 => key.source.stream.total_frames = Some(1),
            3 => key.metadata_revision = NonZeroU64::new(999),
            4 => {
                key.header_policy = Some(c::RuntimePolicyIdentity {
                    policy_revision: std::num::NonZeroU32::new(99).unwrap(),
                    runtime_set_sha256: [99; 32],
                    decoder_policy_sha256: [99; 32],
                })
            }
            5 => key.rate = 44100,
            6 => key.layout = pcm::Layout::from_mask(4).unwrap(),
            7 => key.precision = pcm::Precision::F32,
            _ => key.identity.settings_revision += 1,
        }
        let original = owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .flatten()
            .find(|r| r.key.document_revision == owner.view.eq.saved.revision)
            .unwrap()
            .key
            .clone();
        owner.eq_live_reservation_tick();
        assert_eq!(owner.eq_runtime.compiler.intent, prior);
        assert!(owner.view.eq.deferred.is_some());
        // Restore diagnostic ownership identity so actual original return can ACK.
        owner.eq_runtime.compiler.live_pending.as_mut().unwrap().key = original;
        assert_eq!(
            owner.eq_runtime.compiler.contexts[0]
                .as_ref()
                .unwrap()
                .identity,
            ctx.identity
        );
        settle(&mut owner, &mut paced);
        close(owner, paced);
    }
}

#[test]
fn close_and_write_failure_retain_original_cleanup_truth() {
    for mode in 0..5 {
        let sandbox = Sandbox::new(&format!("eq-reservation-terminal-{mode}"));
        let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
        let prior = owner.eq_runtime.compiler.intent;
        edit(&mut owner, &application, -0.5);
        if mode != 0 {
            paced.step();
            assert_eq!(phase(&owner), LivePhase::Granted);
        }
        match mode {
            0 => {
                owner.eq_live_reservation_tick();
                assert_eq!(phase(&owner), LivePhase::Requested);
                application.request_close();
                assert_eq!(phase(&owner), LivePhase::Revoked);
            }
            1 => {
                application.request_close();
                owner.eq_live_reservation_tick();
                assert_eq!(phase(&owner), LivePhase::Revoked);
            }
            2 => {
                paced.out.fail = true;
                // Actual failed native write while the granted candidate remains inaudible.
                for _ in 0..32 {
                    paced.worker.pump(&worker::Monotonic::default()).unwrap();
                }
                assert_eq!(
                    paced.renderer.service(
                        &mut paced.out,
                        480,
                        pcm::Gain::new(1.0, false).unwrap()
                    ),
                    Err(t::Error::WriteFailed)
                );
                paced.out.fail = false;
                owner.eq_live_reservation_tick();
            }
            3 => {
                owner.eq_live_reservation_tick();
                assert_eq!(phase(&owner), LivePhase::Committed);
                application.request_close();
                assert_eq!(phase(&owner), LivePhase::CommittedInvalidated);
            }
            _ => {
                application.try_command(Command::Stop).unwrap();
                assert_eq!(phase(&owner), LivePhase::Revoked);
            }
        }
        if mode != 3 {
            assert_eq!(owner.eq_runtime.compiler.intent, prior);
        } else {
            assert_ne!(owner.eq_runtime.compiler.intent, prior);
        }
        assert!(
            owner.eq_runtime.compiler.live_pending.is_some(),
            "cancel is not return"
        );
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
        close(owner, paced);
    }
}

#[test]
fn refused_saved_explicit_start_is_separate_from_continuity_and_live_grants() {
    let sandbox = Sandbox::new("eq-reservation-startup-purpose");
    let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
    let admitted = owner.eq_runtime.compiler.intent.unwrap();
    edit(&mut owner, &application, -0.5);
    paced.renderer.live_fixture_keep_reply_slots(2);
    paced.step();
    service(&mut owner);
    assert!(owner.view.eq.deferred.is_some());
    for _ in 0..2 {
        let setup = owner
            .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), false)
            .unwrap()
            .unwrap();
        owner.eq_startup_admitted(Some(setup), 1);
        assert_eq!(owner.eq_runtime.compiler.intent, Some(admitted));
    }
    let setup = owner
        .eq_startup_setup_with(Some(QualifiedStartupAdmission(())), true)
        .unwrap()
        .unwrap();
    let next = owner.eq_runtime.compiler.intent.unwrap();
    assert_eq!(next.document, owner.view.eq.saved.revision);
    assert!(next.revision > admitted.revision);
    owner.eq_startup_admitted(Some(setup), 1);
    assert!(
        owner
            .eq_submit_startup_prepared(QualifiedStartupAdmission(()))
            .is_err(),
        "no fresh Ready/prepared candidate"
    );
    owner.eq_refuse_initial_dsp(
        NonZeroU64::new(1).unwrap(),
        c::DspReason::PrimingUnqualified,
    );
    assert!(matches!(
        owner.view.eq.deferred.unwrap().start,
        c::DeferredStartState::StartupFailed { .. }
    ));
    assert!(owner.eq_startup_admission().is_some());
    assert!(owner.eq_live_admission().is_none());
    assert_ne!(
        std::any::TypeId::of::<QualifiedStartupAdmission>(),
        std::any::TypeId::of::<render::LiveTicket>()
    );
    close(owner, paced);
}

#[test]
#[ignore = "one explicitly invoked original-owner integration observation"]
fn original_owner_normal_and_forced_outcomes() {
    let mut reports = Vec::new();
    for forced in [false, true] {
        let sandbox = Sandbox::new(if forced {
            "eq-reservation-original-forced"
        } else {
            "eq-reservation-original-normal"
        });
        let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
        let trace = owner
            .eq_runtime
            .compiler
            .timing_qualification
            .as_ref()
            .unwrap()
            .clone();
        let drain = render::select_probe::attach(
            &mut paced.renderer,
            owner.eq_runtime.compiler.lane.as_mut().unwrap(),
        );
        owner.publish();
        let join = std::thread::Builder::new()
            .name("kouphonic-application".into())
            .spawn(move || owner.run())
            .unwrap();
        let thread = format!("{:?}", join.thread().id());
        let origin = paced.origin;
        let ns = |at: Instant| at.duration_since(origin).as_nanos() as u64;
        let mut cases = Vec::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let initial = application.snapshot().unwrap().eq.saved.revision;
            let (first, begin, returned) = action(&application, initial, -0.5);
            let observation = measure(
                &mut paced,
                &trace,
                first,
                begin,
                returned,
                "integrated_normal_first_guard",
            );
            let first_key = event(&trace, first, "submitted").unwrap().key.unwrap();
            assert!(event(&trace, first, "live_committed").is_some());
            cases.push(observation);
            if forced {
                // Real prior Guard/Fade/Restore remains incomplete, with all
                // original timing included; automatic policy must refuse Saved.
                let snapshot = application.snapshot().unwrap();
                assert_ne!(snapshot.eq.applied.as_ref().unwrap().key, first_key);
                let profile = snapshot.eq.saved.active_profile().unwrap();
                let began = Instant::now();
                let second = application
                    .try_eq_action(
                        c::ProfileAction::SetPoint {
                            profile: profile.id,
                            point: profile.points.as_slice()[0].id,
                            field: c::PointField::Gain,
                            value: -0.75,
                        },
                        snapshot.eq.saved.revision,
                    )
                    .unwrap();
                let returned = Instant::now();
                let deadline = Instant::now() + Duration::from_secs(5);
                // Explicit synthetic render-service hold preserves the real
                // advanced transition. No interval is subtracted from latency.
                while !application
                    .snapshot()
                    .is_some_and(|s| s.eq.deferred.is_some())
                {
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
                let observed = Instant::now();
                let snapshot = application.snapshot().unwrap();
                let deferred = snapshot.eq.deferred.unwrap();
                assert_eq!(deferred.document, snapshot.eq.saved.revision);
                assert_eq!(
                    deferred.last_admitted.unwrap().revision,
                    first_key.dsp_revision
                );
                assert!(event(&trace, second, "live_committed").is_none());
                assert!(event(&trace, second, "submitted").is_none());
                cases.push(serde_json::json!({"token":second.get(),"outcome":"Saved for next explicit playback start","call_begin_ns":ns(began),"call_return_ns":ns(returned),"deferred_observed_ns":ns(observed),"begin_to_observed_ns":observed.duration_since(began).as_nanos() as u64,"return_to_observed_ns":observed.duration_since(returned).as_nanos() as u64,"admitted_full_key":format!("{:?}",first_key),"deferred":format!("{:?}",deferred)}));
            }
            drive_until(&mut paced, |_| {
                application
                    .snapshot()
                    .is_some_and(|s| s.eq.applied.as_ref().is_some_and(|a| a.key == first_key))
            });
            assert_eq!(
                application
                    .snapshot()
                    .unwrap()
                    .eq
                    .applied
                    .as_ref()
                    .unwrap()
                    .key,
                first_key
            );
        }));
        let events = trace.events.lock().unwrap().iter().map(|e|serde_json::json!({"event":e.kind,"at_ns":ns(e.at),"token":e.token.get(),"key":e.key.as_ref().map(|k|format!("{k:?}"))})).collect::<Vec<_>>();
        let frames = paced.out.frames;
        let services = paced.steps.iter().map(|s|serde_json::json!({"service_begin_ns":ns(s.service_begin),"service_end_ns":ns(s.service_end),"frames_begin":s.frames_begin,"frames_end":s.frames_end,"accepted":progress_json(s.after.1)})).collect::<Vec<_>>();
        paced.close();
        application.request_close();
        join.join().unwrap();
        let cleanup = application.snapshot().unwrap().shutdown_error.is_none();
        assert!(cleanup);
        let selects = drain.finish(origin);
        reports.push(serde_json::json!({"leg":if forced {"forced_overlap"}else{"normal_dense32"},"original_application_thread":thread,"cases":cases,"events":events,"services":services,"select_trace":selects,"native_fake_frames":frames,"original_application_joined":true,"renderer_worker_retired":true,"shutdown_error":false,"completed":result.is_ok()}));
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    }
    let path = std::env::var_os("KOUPHONIC_CAPACITY_OUTPUT").expect("explicit output required");
    write_paced_receipt(
        path,
        &serde_json::json!({"legs":reports,"production":"CLOSED","scope":"One integrated original-owner automatic normal/forced outcome execution. Synthetic native writes, no physical/startup/resource/reliable100ms acceptance. Historical100.0153ms FAIL retained."}),
    );
}
#[test]
fn actual_output_geometry_epoch_and_cost_changes_after_grant_defer() {
    for field in 0..6 {
        let sandbox = Sandbox::new(&format!("eq-reservation-output-{field}"));
        let (mut owner, mut paced, ctx, application) = qualified(&sandbox, true);
        let prior = owner.eq_runtime.compiler.intent;
        edit(&mut owner, &application, -0.5);
        paced.step();
        assert_eq!(phase(&owner), LivePhase::Granted);
        let mut changed = snapshot(&ctx);
        let output = Arc::get_mut(changed.output.as_mut().unwrap()).unwrap();
        match field {
            0 => output.buffer_frames -= 1,
            1 => output.period_frames = 512,
            2 => output.endpoint_id = "changed actual endpoint".into(),
            3 => output.actual_mode = crate::playback::device::OutputMode::Exclusive,
            4 => changed.device_generation += 1,
            _ => {}
        }
        let scope = Arc::get_mut(
            owner
                .eq_runtime
                .compiler
                .timing_qualification
                .as_mut()
                .unwrap(),
        )
        .unwrap();
        scope.replace_snapshot(changed);
        if field == 5 {
            scope.refuse_cost();
        }
        owner.eq_live_reservation_tick();
        assert_eq!(phase(&owner), LivePhase::Revoked);
        assert_eq!(owner.eq_runtime.compiler.intent, prior);
        assert!(owner.view.eq.deferred.is_some());
        settle(&mut owner, &mut paced);
        close(owner, paced);
    }
}

#[test]
fn settings_save_admitted_after_grant_invalidates_before_commit() {
    let sandbox = Sandbox::new("eq-reservation-settings-save");
    let (mut owner, mut paced, _, application) = qualified(&sandbox, true);
    let prior = owner.eq_runtime.compiler.intent;
    edit(&mut owner, &application, -0.5);
    paced.step();
    assert_eq!(phase(&owner), LivePhase::Granted);
    let mut draft = owner.view.metadata.saved.as_ref().clone();
    draft.artist.swap(0, 1);
    application
        .try_save_metadata(draft, owner.view.metadata.saved.revision, 991)
        .unwrap();
    assert_eq!(phase(&owner), LivePhase::Revoked);
    owner.eq_live_reservation_tick();
    assert_eq!(owner.eq_runtime.compiler.intent, prior);
    assert!(owner.view.eq.deferred.is_some());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        service(&mut owner);
        if !owner.shared.metadata_save.lock().unwrap().reserved {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    settle(&mut owner, &mut paced);
    close(owner, paced);
}

#[path = "eq_commit_publication.rs"]
pub(crate) mod publication;

#[path = "eq_rebound_reservation.rs"]
mod rebound;
