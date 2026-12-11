// GPL-3.0-only. Original compiler panic/join controls; no native device/window.
use super::*;

fn idle_failure(owner: &mut Owner) {
    let service = owner.eq_runtime.compiler.service.as_ref().unwrap();
    let shared = service.shared.clone();
    shared.test_fault.store(1, Ordering::Release);
    shared.update_wait_predicate(|| {});
    wait(|| {
        owner
            .eq_runtime
            .compiler
            .service
            .as_ref()
            .unwrap()
            .owner
            .as_ref()
            .unwrap()
            .is_finished()
    });
}

#[test]
fn eq_owner_failure_idle_zero_keys_must_reach_shutdown_error() {
    let sandbox = Sandbox::new("eq-owner-idle-failure");
    let mut owner = owner(&sandbox, document());
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    idle_failure(&mut owner);
    owner.eq_compiler_tick();
    assert!(owner.eq_runtime.compiler.service.is_none());
    assert_eq!(
        owner.view.eq.compiler_failure,
        Some(c::CompilerOwnerFailure::Panicked)
    );
    let app = app(&owner);
    let profile = owner.view.eq.saved.active_profile_id;
    let token = saved(&mut owner, &app, preamp(profile, 2.0));
    assert_eq!(state(&owner, token).unwrap().phase, EqOperationPhase::Saved);
    assert!(!state(&owner, token).unwrap().owners_pending);
    assert_eq!(
        owner.view.eq.compiler_failure,
        Some(c::CompilerOwnerFailure::Panicked)
    );
    assert!(owner.eq_runtime.compiler.closed && owner.eq_runtime.compiler.service.is_none());
    assert!(owner.view.eq.applied.is_none());
    // Directly seeded prior error tests bounded aggregation, not another
    // worker's physical failure. Original compiler/close owners remain real.
    owner.fail_shutdown("Earlier phase", "Generated prior shutdown diagnostic");
    owner.close_eq_operations();
    assert!(
        owner
            .view
            .shutdown_error
            .as_ref()
            .is_some_and(|s| s.contains("EQ compiler owner")),
        "An original failed join with zero operation keys cannot become successful Close"
    );
    let first = owner.view.shutdown_error.clone();
    assert!(first.as_ref().unwrap().contains("Earlier phase"));
    owner.close_eq_operations();
    assert_eq!(
        owner.view.shutdown_error, first,
        "compiler phase must append once"
    );
}

#[test]
fn eq_owner_failure_requested_close_and_late_panic_have_distinct_sticky_outcomes() {
    let mut normal = Service::new(Service::WORK_BYTES, std::sync::Weak::new()).unwrap();
    let result = normal.close();
    assert_eq!(result.outcome, CompilerOwnerOutcome::RequestedStop);
    assert!(result.retired.is_empty());
    assert_eq!(normal.close().outcome, result.outcome);

    let mut failed = Service::new(Service::WORK_BYTES, std::sync::Weak::new()).unwrap();
    let shared = failed.shared.clone();
    let hold = shared.test_exit_gate.arm();
    shared.test_fault.store(3, Ordering::Release);
    let release = thread::spawn(move || {
        wait(|| shared.test_exit_gate.reached.load(Ordering::Acquire));
        assert!(shared.closing.load(Ordering::Acquire));
        drop(hold);
    });
    let result = failed.close();
    release.join().unwrap();
    assert_eq!(
        result.outcome,
        CompilerOwnerOutcome::Failed(c::CompilerOwnerFailure::Panicked)
    );
    assert!(result.retired.is_empty());
    assert_eq!(failed.close().outcome, result.outcome);
    assert!(failed.close().retired.is_empty());

    // Distinguish a successful but unexpected exit at the close classifier.
    // This synthetic JoinHandle leg is not an original compiler-panic lifetime.
    let mut exited = Service::new(Service::WORK_BYTES, std::sync::Weak::new()).unwrap();
    exited.close();
    exited.shared.closing.store(false, Ordering::Release);
    exited.outcome = None;
    exited.owner = Some(thread::spawn(|| {}));
    wait(|| exited.owner.as_ref().unwrap().is_finished());
    assert_eq!(
        exited.close().outcome,
        CompilerOwnerOutcome::Failed(c::CompilerOwnerFailure::UnexpectedExit)
    );
}

#[test]
fn eq_owner_failure_active_job_interrupts_and_refuses_exact_initial_intent_without_applied() {
    use crate::playback::{output_policy as policy, typed_transport as t};
    let sandbox = Sandbox::new("eq-owner-active-failure");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    let ctx = context(1, -7.0);
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let shared = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .clone();
    let hold = shared.gate.arm();
    let profile = owner.view.eq.saved.active_profile_id;
    let token = saved(&mut owner, &app, preamp(profile, 2.0));
    wait(|| shared.gate.reached.load(Ordering::Acquire));
    let key = shared
        .queue
        .lock()
        .unwrap()
        .active
        .as_ref()
        .unwrap()
        .clone();
    let receipt = app.try_take_eq_result(token).unwrap().unwrap();
    assert!(receipt.owners_pending);

    let tuple = policy::Tuple::new(
        ctx.rate,
        ctx.layout.mask(),
        crate::pcm::Encoding::Float64,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "Generated compiler failure bus".into(),
            generation: ctx.identity.device_generation,
        },
        policy::Source {
            rate: ctx.rate,
            layout: ctx.layout,
            native: crate::pcm::NativeSample::F64,
        },
        policy::Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    let (_writer, mut renderer, _control) = t::transport(
        &decision,
        t::Fence {
            epoch: ctx.identity.output_epoch,
            device: ctx.identity.device_generation,
            session: ctx.identity.session,
            settings: ctx.identity.settings_revision,
        },
        64,
        128,
    )
    .unwrap();
    owner.eq_runtime.compiler.lane =
        Some(renderer.reserve_dsp(crate::pcm::Precision::F64).unwrap());
    owner.eq_runtime.compiler.lane_epoch = NonZeroU64::new(ctx.identity.output_epoch);
    let intent = owner.eq_runtime.compiler.intent.unwrap();
    let processing_intent = owner.eq_runtime.compiler.processing_intent.unwrap();
    owner
        .eq_runtime
        .compiler
        .lane
        .as_mut()
        .unwrap()
        .install_initial_dsp_intent(intent)
        .unwrap();
    shared.test_fault.store(2, Ordering::Release);
    drop(hold);
    wait(|| {
        owner
            .eq_runtime
            .compiler
            .service
            .as_ref()
            .unwrap()
            .owner
            .as_ref()
            .unwrap()
            .is_finished()
    });
    owner.eq_compiler_tick();
    assert!(owner.eq_runtime.compiler.service.is_none());
    assert!(
        state(&owner, token).is_none(),
        "observed token retires only after actual failed join"
    );
    let reply = owner.view.eq.dsp.as_ref().unwrap();
    assert_eq!(reply.key, key);
    assert_eq!(reply.state, c::DspState::Interrupted);
    assert_eq!(reply.reason, Some(c::DspReason::CompilerOwnerStopped));
    assert!(
        owner.eq_runtime.compiler.initial_refusal.is_some(),
        "full original control lane retains refusal until consumed"
    );

    struct Allow;
    impl crate::decoder_provider::Authority for Allow {
        fn validate(&mut self, _: &t::worker::Segment) -> crate::decoder_provider::Result<()> {
            Ok(())
        }
    }
    let source = crate::playback::session::source::Owner::new(
        Allow,
        crate::decoder_provider::OptionalRuntime::unavailable("Compiler refusal fixture"),
    );
    let capture = source.bind_loudness(1, ctx.captured().clone()).unwrap();
    let setup = render::InitialDspSetup {
        intent: processing_intent,
        active_channels: 3,
        facts: Arc::new(crate::playback::session::source::DspFacts {
        seek_supported:true,
            loudness: Some(capture),
            inspection_header: None,
            expected_runtime_policy: None,
        }),
    };
    assert!(!renderer.prepare_initial_dsp(&setup, ctx.identity).unwrap());
    owner.eq_retry_initial_refusal();
    assert_eq!(
        renderer.prepare_initial_dsp(&setup, ctx.identity),
        Err(t::Error::InitialDspRejected(
            c::DspReason::CompilerOwnerStopped
        ))
    );
    assert_eq!(renderer.submissions().content, 0);
    assert!(owner.view.eq.applied.is_none());
    owner.eq_advance_intent().unwrap();
    owner.eq_publish_compile(
        key,
        c::DspState::Interrupted,
        Some(c::DspReason::CompilerOwnerStopped),
        "Stale original owner failure",
    );
    assert!(
        owner.eq_runtime.compiler.initial_refusal.is_none(),
        "old key cannot refuse newer intent"
    );
    drop(renderer);
    owner.eq_runtime.compiler.lane = None; // Local test bus, never a native owner.
    owner.eq_runtime.compiler.lane_epoch = None;
    owner.close_eq_operations();
    assert!(owner.view.shutdown_error.is_some());
}

#[test]
fn eq_owner_failure_original_application_join_must_report_idle_compiler_panic() {
    use std::sync::mpsc;
    let (send, receive) = mpsc::sync_channel(1);
    let original = thread::spawn(move || {
        let sandbox = Sandbox::new("eq-owner-original-application");
        let mut owner = owner(&sandbox, document());
        install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
        idle_failure(&mut owner);
        send.send(owner.shared.clone()).unwrap();
        owner.run();
    });
    let shared = receive.recv_timeout(Duration::from_secs(15)).unwrap();
    let application = Application {
        shared,
        owner: std::sync::Mutex::new((Some(original), false)),
    };
    let result = application.join();
    assert!(
        matches!(result, Err(ApplicationCloseError::Shutdown(ref error)) if error.contains("EQ compiler owner")),
        "Strict original Application join must retain the compiler panic: {result:?}"
    );
}

#[test]
fn composed_audio_committed_fault_and_compiler_failure_close_preserves_both_causes_and_bytes() {
    use std::sync::mpsc;
    let sandbox = Arc::new(Sandbox::new("composed-audio-compiler-close"));
    let child_sandbox = sandbox.clone();
    let (send, receive) = mpsc::sync_channel(1);
    let original = thread::spawn(move || {
        let mut owner = owner(&child_sandbox, document());
        install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        let app = app(&owner);
        let saved_audio = owner.view.audio.session.saved();
        let saved_eq = owner.view.eq.saved.clone();
        let applied = owner.view.eq.applied.clone();
        let mut draft = saved_audio;
        draft.config.force_f64 = !draft.config.force_f64;
        app.test_fail_next_audio_ack();
        owner.library.lose_next_field_mirror_reply();
        app.try_save_audio(draft, saved_audio.revision, 901)
            .unwrap();
        owner.metadata_save_tick();
        let queued = app
            .try_eq_action(c::ProfileAction::New, saved_eq.revision)
            .unwrap();
        owner.eq_tick();
        assert_eq!(
            state(&owner, queued).unwrap().phase,
            EqOperationPhase::Queued
        );
        wait(|| {
            owner.metadata_save_tick();
            owner.view.audio.save_state
                == crate::application::AudioSaveState::CommittedButUnsynchronized
        });
        let bytes = std::fs::read(child_sandbox.paths.settings_path()).unwrap();
        let stored =
            settings::load_settings_owned(&child_sandbox.paths, &owner.installation).unwrap();
        assert_eq!(stored.audio.config, draft.config);
        assert_eq!(owner.view.audio.session.saved(), saved_audio);
        assert_eq!(owner.view.eq.applied, applied);
        let receipt = owner.view.audio.save_attempt;
        assert!(receipt.is_some());
        assert!(!owner.settings_outcome_uncertain());
        // The same real durable document's original SQL mirror loses its ACK;
        // its original readback then fails. This is a third retained cause,
        // exercising the blocked producer in the actual EQ -> settings Close.
        wait(|| {
            owner.metadata_save_tick();
            matches!(
                owner.view.fields.document_sync,
                crate::application::FieldDocumentSync::Uncertain { .. }
            )
        });
        owner.library.fail_next_field_mirror();
        wait(|| {
            owner.fields_tick();
            owner.field_mirror_unresolved()
        });
        // The actual original compiler panics and its actual join is observed;
        // no seeded shutdown string substitutes for this independent cause.
        idle_failure(&mut owner);
        owner.eq_compiler_tick();
        assert!(owner.eq_runtime.compiler.service.is_none());
        assert_eq!(
            owner.view.eq.compiler_failure,
            Some(c::CompilerOwnerFailure::Panicked)
        );
        send.send((owner.shared.clone(), bytes.clone())).unwrap();
        owner.run();
        assert_eq!(owner.view.state, ApplicationState::Closed);
        assert_eq!(
            owner.view.audio.save_state,
            crate::application::AudioSaveState::CommittedButUnsynchronized
        );
        assert_eq!(owner.view.audio.save_attempt, receipt);
        assert_eq!(owner.view.audio.session.saved(), saved_audio);
        assert_eq!(owner.view.eq.saved, saved_eq);
        assert_eq!(
            owner.view.eq.compiler_failure,
            Some(c::CompilerOwnerFailure::Panicked)
        );
        assert_eq!(
            state(&owner, queued).unwrap().phase,
            EqOperationPhase::Interrupted
        );
        assert!(owner.settings_writer.writer.is_none());
        let errors = owner.view.shutdown_error.clone().unwrap();
        assert_eq!(errors.matches("EQ compiler owner:").count(), 1);
        assert_eq!(errors.matches("Field mirror:").count(), 1);
        assert_eq!(
            errors
                .matches("Audio settings saved on disk; local synchronization failed")
                .count(),
            1
        );
        assert!(errors.contains("final replacement refused"));
        owner.close_eq_operations();
        owner.close_metadata_saves();
        assert_eq!(
            owner.view.shutdown_error.as_ref(),
            Some(&errors),
            "Each owner failure appends once"
        );
        assert_eq!(
            std::fs::read(child_sandbox.paths.settings_path()).unwrap(),
            bytes
        );
    });
    let (shared, bytes) = receive.recv_timeout(Duration::from_secs(15)).unwrap();
    let application = Application {
        shared,
        owner: std::sync::Mutex::new((Some(original), false)),
    };
    let outcome = application.join();
    assert!(
        matches!(outcome, Err(ApplicationCloseError::Shutdown(ref text))
        if text.contains("EQ compiler owner") && text.contains("saved on disk")),
        "Original strict join retained both causes: {outcome:?}"
    );
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}
