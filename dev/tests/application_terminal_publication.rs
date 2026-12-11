// GPL-3.0-only. Original terminal CAS/policy-store and halt/join controls.
use super::*;
use crate::playback::typed_transport::boundary as b;

fn known_final() -> Harness {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    h.row(1);
    until(|| {
        let s = present(&mut h);
        (h.owner
            .queue_continuation_test_observation()
            .is_some_and(|p| p.3 == "no-next-known")
            && s.playback.as_ref().unwrap().state == DeviceState::Playing)
            .then_some(())
    });
    h.settle();
    h
}

#[test]
fn terminal_publication_gap_keeps_original_no_next_until_real_retirement() {
    let mut h = known_final();
    let original = h.owner.queue_continuation_test_observation().unwrap();
    let proof = h.owner.queue_continuation_test_proof().unwrap();
    let boundary = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    let expected = boundary.gate.snapshot();
    let policy = boundary.policy().unwrap().load();
    let publication = boundary.terminal_policy_test_gate.arm();
    let halt = h.simulation.halt_gate.arm();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        boundary
            .terminal_policy_test_gate
            .reached
            .load(Ordering::Acquire)
            .then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    assert_eq!(boundary.gate.snapshot().state(), b::State::ClosedAtTerminal);
    assert_eq!(
        boundary.gate.snapshot().authorization(),
        expected.authorization()
    );
    assert_eq!(boundary.observed_terminal_policy(), None);
    for _ in 0..4 {
        let s = present(&mut h);
        assert_eq!(
            h.owner
                .queue_continuation_test_proof_state(&proof, s.playback.as_ref().unwrap()),
            "terminal-publication-pending"
        );
        assert_eq!(
            h.owner.queue_continuation_test_observation(),
            Some(original)
        );
        assert!(!h.owner.queue_continuation_needs_resolution());
        assert!(!h.owner.queue_continuation_ended());
        assert!(s.transport_stoppable);
        assert_eq!(s.playback.unwrap().state, DeviceState::Playing);
        assert_eq!(h.simulation.output_audit().2, 1);
    }
    drop(publication);
    until(|| {
        h.simulation
            .halt_gate
            .reached
            .load(Ordering::Acquire)
            .then_some(())
    });
    assert_eq!(boundary.observed_terminal_policy(), Some(policy));
    present(&mut h);
    assert_eq!(
        h.owner.queue_continuation_test_observation(),
        Some(original)
    );
    drop(halt);
    until(|| {
        let s = present(&mut h);
        let p = s.playback.unwrap();
        (p.state == DeviceState::Ended && p.worker_completed && p.output_stop_acknowledged)
            .then_some(())
    });
    assert_eq!(
        h.owner.queue_continuation_test_observation().unwrap().3,
        "exhausted"
    );
    assert!(!h.owner.queue_continuation_needs_resolution());
    assert!(h.owner.queues.terminal_boundary_used.is_none());
    let s = h.app.snapshot().unwrap();
    assert!(!s.transport_stoppable);
    assert_eq!(s.playback.unwrap().played_position_frames, 48000);
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
}

#[test]
fn terminal_publication_pending_keeps_real_supersession_and_close_guards() {
    for control in ["pause", "stop", "next", "row", "select", "close"] {
        let mut h = known_final();
        let destination = (control == "select").then(|| h.create("New selected queue", Some(2)));
        let proof = h.owner.queue_continuation_test_proof().unwrap();
        let original_action = h.owner.action;
        let boundary = h
            .owner
            .playback
            .as_ref()
            .unwrap()
            .boundary_handle()
            .unwrap();
        let publication = boundary.terminal_policy_test_gate.arm();
        let halt = h.simulation.halt_gate.arm();
        until(|| {
            h.simulation.credit.store(128, Ordering::Release);
            boundary
                .terminal_policy_test_gate
                .reached
                .load(Ordering::Acquire)
                .then_some(())
        });
        h.simulation.credit.store(0, Ordering::Release);
        match control {
            "pause" => h.send(Command::Pause),
            "stop" => h.send(Command::Stop),
            "next" => h.send(Command::Next),
            "row" => h.send(Command::Queue(QueueCommand::PlayRow(
                TrackId::new(2).unwrap(),
            ))),
            "select" => h.send(Command::Queue(QueueCommand::Select(destination.unwrap()))),
            "close" => h.owner.shared.closing.store(true, Ordering::Release),
            _ => unreachable!(),
        }
        let snapshot = h.owner.refresh_playback_snapshot().unwrap();
        assert_eq!(
            h.owner
                .queue_continuation_test_proof_state(&proof, &snapshot),
            "invalid",
            "{control}"
        );
        assert!(!h.owner.queue_continuation_needs_resolution(), "{control}");
        assert!(!h.owner.queue_continuation_pending(), "{control}");
        assert_eq!(h.simulation.output_audit().2, 1, "{control}");
        if control != "close" {
            assert!(h.owner.shared.latest_action.load(Ordering::Acquire) > original_action);
        }
        drop(publication);
        until(|| {
            h.simulation
                .halt_gate
                .reached
                .load(Ordering::Acquire)
                .then_some(())
        });
        drop(halt);
        if control != "close" {
            h.settle();
            let snapshot = h.state();
            assert_eq!(
                h.owner
                    .queue_continuation_test_proof_state(&proof, &snapshot),
                "invalid",
                "{control}"
            );
            assert!(h.owner.queues.terminal_boundary_used.is_none(), "{control}");
            assert_eq!(
                h.simulation.output_audit().2,
                if matches!(control, "row" | "select") {
                    2
                } else {
                    1
                }
            );
        }
        h.close();
    }
}

#[test]
fn terminal_publication_foreign_identity_and_revoked_authorization_are_invalid() {
    let mut h = known_final();
    let proof = h.owner.queue_continuation_test_proof().unwrap();
    let boundary = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    let snapshot = h.state();
    let mut foreign = snapshot.clone();
    foreign.generation += 1;
    assert_eq!(
        h.owner
            .queue_continuation_test_proof_state(&proof, &foreign),
        "invalid"
    );
    foreign = snapshot.clone();
    foreign.source_session += 1;
    assert_eq!(
        h.owner
            .queue_continuation_test_proof_state(&proof, &foreign),
        "invalid"
    );
    assert_eq!(
        h.owner
            .queue_continuation_test_proof_state(&proof, &snapshot),
        "current"
    );
    let authorization = boundary.gate.snapshot().authorization();
    h.preferences(settings::RepeatMode::Queue, false);
    assert!(boundary.gate.snapshot().authorization() > authorization);
    let snapshot = h.state();
    assert_eq!(
        h.owner
            .queue_continuation_test_proof_state(&proof, &snapshot),
        "invalid"
    );
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
}

#[test]
fn terminal_publication_real_currency_loss_retires_original_proof_irreversibly() {
    let mut h = known_final();
    let proof = h.owner.queue_continuation_test_proof().unwrap();
    let boundary = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    let publication = boundary.terminal_policy_test_gate.arm();
    let halt = h.simulation.halt_gate.arm();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        boundary
            .terminal_policy_test_gate
            .reached
            .load(Ordering::Acquire)
            .then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    let revision = h.owner.library.database_generation();
    let folder = h._root.paths.root().join("terminal-currency-renewal");
    fs::create_dir(&folder).unwrap();
    let request = h.owner.library.try_import(&folder).unwrap();
    until(|| {
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(())
    });
    assert!(h.owner.library.database_generation() > revision);
    let snapshot = h.owner.refresh_playback_snapshot().unwrap();
    assert_eq!(
        h.owner
            .queue_continuation_test_proof_state(&proof, &snapshot),
        "invalid"
    );
    assert_eq!(
        h.owner.queue_continuation_test_observation().unwrap().3,
        "unresolved"
    );
    drop(publication);
    until(|| {
        h.simulation
            .halt_gate
            .reached
            .load(Ordering::Acquire)
            .then_some(())
    });
    assert!(boundary.observed_terminal_policy().is_some());
    let snapshot = h.owner.refresh_playback_snapshot().unwrap();
    assert_eq!(
        h.owner
            .queue_continuation_test_proof_state(&proof, &snapshot),
        "invalid"
    );
    assert_eq!(
        h.owner.queue_continuation_test_observation().unwrap().3,
        "unresolved"
    );
    drop(halt);
    h.owner.queue_library_changed();
    h.settle();
    let snapshot = h.state();
    assert_eq!(
        h.owner
            .queue_continuation_test_proof_state(&proof, &snapshot),
        "invalid"
    );
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
}

#[test]
fn terminal_publication_pre_cut_full_policy_change_does_not_revive_old_proof() {
    let mut h = known_final();
    let proof = h.owner.queue_continuation_test_proof().unwrap();
    let boundary = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    let original_gate = boundary.gate.snapshot();
    let original_policy = boundary.policy().unwrap().load();
    h.preferences(settings::RepeatMode::Off, true);
    assert_eq!(
        boundary.gate.snapshot().authorization(),
        original_gate.authorization()
    );
    assert_ne!(boundary.policy().unwrap().load(), original_policy);
    let snapshot = h.state();
    assert_eq!(
        h.owner
            .queue_continuation_test_proof_state(&proof, &snapshot),
        "invalid"
    );
    let halt = h.simulation.halt_gate.arm();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.simulation
            .halt_gate
            .reached
            .load(Ordering::Acquire)
            .then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    assert_ne!(boundary.observed_terminal_policy(), Some(original_policy));
    let snapshot = h.owner.refresh_playback_snapshot().unwrap();
    assert_eq!(
        h.owner
            .queue_continuation_test_proof_state(&proof, &snapshot),
        "invalid"
    );
    drop(halt);
    h.settle();
    let snapshot = h.state();
    assert_eq!(
        h.owner
            .queue_continuation_test_proof_state(&proof, &snapshot),
        "invalid"
    );
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
}

#[test]
fn terminal_publication_frozen_no_next_survives_later_saved_policy() {
    for mode in [settings::RepeatMode::Off, settings::RepeatMode::Queue] {
        let mut h = known_final();
        let original = h.owner.queue_continuation_test_observation().unwrap();
        let boundary = h
            .owner
            .playback
            .as_ref()
            .unwrap()
            .boundary_handle()
            .unwrap();
        let policy = boundary.policy().unwrap().load();
        let halt = h.simulation.halt_gate.arm();
        until(|| {
            h.simulation.credit.store(128, Ordering::Release);
            h.simulation
                .halt_gate
                .reached
                .load(Ordering::Acquire)
                .then_some(())
        });
        h.simulation.credit.store(0, Ordering::Release);
        assert_eq!(boundary.gate.snapshot().state(), b::State::ClosedAtTerminal);
        assert_eq!(boundary.observed_terminal_policy(), Some(policy));
        present(&mut h);
        assert_eq!(
            h.owner.queue_continuation_test_observation(),
            Some(original)
        );
        h.preferences(mode, true);
        let saved = boundary.policy().unwrap().load();
        assert!(saved.ordinal() > policy.ordinal());
        assert_eq!(boundary.observed_terminal_policy(), Some(policy));
        assert_eq!(h.owner.saved_playback_preferences().repeat_mode, mode);
        assert!(h.owner.saved_playback_preferences().launch_autoplay);
        present(&mut h);
        assert_eq!(
            h.owner.queue_continuation_test_observation(),
            Some(original)
        );
        assert!(!h.owner.queue_continuation_needs_resolution());
        assert!(h.app.snapshot().unwrap().transport_stoppable);
        drop(halt);
        until(|| (present(&mut h).playback.unwrap().state == DeviceState::Ended).then_some(()));
        h.settle();
        assert_eq!(
            h.owner.queue_continuation_test_observation().unwrap().3,
            "exhausted"
        );
        assert!(h.owner.queues.terminal_boundary_used.is_none());
        assert_eq!(h.simulation.output_audit().2, 1);
        h.close();
    }
}
