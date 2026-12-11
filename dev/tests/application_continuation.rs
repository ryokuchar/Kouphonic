// GPL-3.0-only. Original Application/SQL/decoder/fake-output regressions.
// Exact Owner::run publication traces are retained separately in the repair
// packet; these maintained tests use the existing application Harness tick.
use super::*;
#[path = "application_terminal_checkpoint.rs"]
mod terminal_checkpoint;
#[path = "application_terminal_publication.rs"]
mod terminal_publication;

fn present(h: &mut Harness) -> ApplicationSnapshot {
    h.drain_commands();
    h.tick();
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.publish();
    h.app.snapshot().unwrap()
}
fn pair(third: bool) -> Harness {
    let mut h = Harness::with_passthrough_frames(48017);
    let folder = h._root.paths.root().join("short-source");
    fs::create_dir(&folder).unwrap();
    wave(&folder.join("short-generated.wav"), 1);
    let request = h.owner.library.try_import(&folder).unwrap();
    until(|| {
        h.tick();
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(())
    });
    // The original fixture has IDs1..3. Import assigns the new generated ID4.
    let id = h.create("Consumed terminal source", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(4).unwrap(),
    });
    if third {
        h.queue(QueueCommand::Append {
            stamp: h.stamp(id),
            track: TrackId::new(3).unwrap(),
        });
    }
    h.owner.enable_queue_boundary_runtime();
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.tick();
        h.owner.successor_projection.as_ref().map(|_| ())
    });
    let successor = h.owner.successor_projection.as_ref().unwrap().session;
    let boundary = h.owner.playback.as_ref().unwrap().boundary_handle().unwrap();
    // Drive the real Ready and DSP owners until B has reached the render
    // authorization check. The following observation deliberately skips A.
    let hold = boundary.successor_commit_test_gate.arm();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        h.owner.eq_candidate_cleanup_test_contexts()[1].filter(|context| {
            context.0.source_generation == successor
                && boundary.successor_commit_test_gate.reached.load(Ordering::Acquire)
        })
    });
    h.simulation.credit.store(0, Ordering::Release);
    drop(hold);
    h
}
fn terminal_before_owner(h: &mut Harness) -> DeviceSnapshot {
    let cached = h.owner.view.playback.as_ref().unwrap().source_session;
    let deadline = Instant::now() + Duration::from_secs(10);
    let terminal = loop {
        h.simulation.credit.store(128, Ordering::Release);
        let playback = h.owner.playback.as_ref().unwrap();
        let s = playback.snapshot();
        assert!(s.failure.is_none(), "{s:?} {:?}", playback.terminal_failure());
        if s.state == DeviceState::Ended && s.worker_completed {
            break s;
        }
        assert!(Instant::now() < deadline, "{}", h.owner.queue_boundary_wait_diagnostic());
        std::thread::sleep(Duration::from_millis(1));
    };
    h.simulation.credit.store(0, Ordering::Release);
    assert_ne!(cached, terminal.source_session);
    assert_eq!(
        h.owner.view.playback.as_ref().unwrap().source_session,
        cached,
        "the Application has not yet observed consumed B"
    );
    terminal
}
#[test]
fn continuation_owner_early_no_next_is_not_early_stop() {
    use crate::playback::typed_transport::boundary::State;

    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    h.row(1);
    until(|| {
        let s = present(&mut h);
        let observed = h.owner.queue_continuation_test_observation();
        (observed.is_some_and(|p| p.3 == "no-next-known")
            && s.playback.as_ref().unwrap().state == DeviceState::Playing)
            .then_some(())
    });
    assert!(h.app.snapshot().unwrap().transport_stoppable);
    let original = h.owner.queue_continuation_test_observation().unwrap();
    let boundary = h.owner.playback.as_ref().unwrap().boundary_handle().unwrap();
    let authorization = boundary.gate.snapshot().authorization();
    // Give the renderer enough credit to submit the tail, but keep one frame
    // unconsumed so the owner must see the drain before terminal publication.
    h.simulation.consumption_target.store(47_999, Ordering::Release);
    until(|| {
        let s = present(&mut h);
        let output = s.playback.unwrap();
        (output.played_position_frames == 47_999 && output.submitted_content_frames == 48_000)
            .then_some(())
    });
    // A fully submitted Shared tail can go straight to the terminal CAS.
    // With the last frame held, exercise the alternate drain CAS explicitly
    // if the renderer did not choose it itself.
    let gate = boundary.gate.snapshot();
    if gate.state() != State::PolicyDraining {
        let _ = boundary.gate.try_policy_drain(gate);
    }
    let draining = boundary.gate.snapshot();
    assert_eq!(draining.state(), State::PolicyDraining);
    assert_eq!(draining.authorization(), authorization);
    let snapshot = present(&mut h);
    assert_eq!(h.owner.queue_continuation_test_observation(), Some(original));
    assert!(snapshot.transport_stoppable);
    let halt = h.simulation.halt_gate.arm();
    h.simulation.consumption_target.store(48_000, Ordering::Release);
    until(|| {
        present(&mut h);
        h.simulation
            .halt_gate
            .reached
            .load(Ordering::Acquire)
            .then_some(())
    });
    h.simulation.consumption_target.store(0, Ordering::Release);
    for _ in 0..4 {
        let s = present(&mut h);
        assert!(s.transport_stoppable);
        assert_eq!(
            h.owner.queue_continuation_test_observation(),
            Some(original),
            "the original physical terminal cut does not invalidate a matching complete no-next proof"
        );
    }
    drop(halt);
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        let s = present(&mut h);
        if s.playback.as_ref().unwrap().state == DeviceState::Ended {
            assert!(
                !s.transport_stoppable,
                "a previously proved exhausted boundary settles directly on Play"
            );
        }
        (s.playback.as_ref().unwrap().state == DeviceState::Ended).then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    for _ in 0..3 {
        h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
        h.settle();
        let s = present(&mut h);
        assert!(!s.transport_stoppable);
        assert_eq!(s.queues.current.unwrap().track, TrackId::new(1).unwrap());
        assert_eq!(s.playback.unwrap().played_position_frames, 48000);
    }
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
}
#[test]
fn continuation_owner_terminal_only_b_advances_to_c() {
    let mut h = pair(true);
    let b = terminal_before_owner(&mut h);
    let s = present(&mut h);
    let key = h.owner.queue_continuation_test_observation().unwrap();
    assert_eq!(
        (key.0, key.1, key.2.track),
        (b.generation, b.source_session, TrackId::new(4).unwrap())
    );
    assert!(s.transport_stoppable);
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        let s = present(&mut h);
        assert!(s.transport_stoppable);
        (s.playing == Some(TrackId::new(3).unwrap())
            && s.playback.as_ref().unwrap().played_position_frames > 0)
            .then_some(())
    });
    assert_eq!(h.simulation.output_audit().2, 2);
    h.close();
}
#[test]
fn continuation_owner_terminal_only_final_b_preserves_consumption() {
    let mut h = pair(false);
    let b = terminal_before_owner(&mut h);
    until(|| {
        let s = present(&mut h);
        (h.owner
            .queue_continuation_test_observation()
            .is_some_and(|p| p.3 == "exhausted")
            && !s.transport_stoppable
            && h.owner.queues.phase == Phase::Idle)
            .then_some(())
    });
    for _ in 0..3 {
        h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
        h.settle();
        let s = present(&mut h);
        let p = s.playback.unwrap();
        assert!(!s.transport_stoppable);
        assert_eq!(p.source_session, b.source_session);
        assert_eq!(p.state, DeviceState::Ended);
        assert_eq!(p.played_position_frames, 1);
        assert_eq!(s.queues.current.unwrap().track, TrackId::new(4).unwrap());
        assert_eq!(
            h.owner.selected_source.as_ref().unwrap().0.anchor.id(),
            TrackId::new(4).unwrap()
        );
    }
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
}
#[test]
fn continuation_owner_close_after_terminal_only_b_cannot_restart() {
    let mut h = pair(true);
    terminal_before_owner(&mut h);
    h.app.shared.closing.store(true, Ordering::Release);
    let s = present(&mut h);
    assert!(!s.transport_stoppable);
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
}
#[test]
fn continuation_owner_new_generation_replaces_terminal_only_b() {
    let mut h = pair(true);
    terminal_before_owner(&mut h);
    present(&mut h);
    let id = h.owner.view.queues.selected.unwrap();
    h.app
        .try_command(Command::Queue(QueueCommand::PlayMember {
            stamp: h.stamp(id),
            member: CollectionMember {
                track: TrackId::new(1).unwrap(),
                ordinal: 0,
            },
        }))
        .unwrap();
    until(|| {
        let s = present(&mut h);
        (s.playing == Some(TrackId::new(1).unwrap())
            && s.playback.as_ref().unwrap().state == DeviceState::Playing)
            .then_some(())
    });
    for _ in 0..40 {
        let s = present(&mut h);
        assert_eq!(s.playing, Some(TrackId::new(1).unwrap()));
        assert!(s.transport_stoppable);
    }
    assert_eq!(h.simulation.output_audit().2, 2);
    h.close();
}
#[test]
fn continuation_owner_bookkeeping_renewal_retains_terminal_obligation() {
    let mut h = pair(true);
    terminal_before_owner(&mut h);
    let old_revision = h.owner.library.database_generation();
    let folder = h._root.paths.root().join("unrelated-empty-renewal");
    fs::create_dir(&folder).unwrap();
    let request = h.owner.library.try_import(&folder).unwrap();
    until(|| {
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(())
    });
    assert!(h.owner.library.database_generation() > old_revision);
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        let s = present(&mut h);
        assert!(
            s.transport_stoppable,
            "bookkeeping renewal cannot cancel the current continuation: {:?}",
            s.error
        );
        (s.playing == Some(TrackId::new(3).unwrap())
            && s.playback.as_ref().unwrap().played_position_frames > 0)
            .then_some(())
    });
    assert_eq!(h.simulation.output_audit().2, 2);
    h.close();
}
#[cfg(not(feature = "application-queue-tests"))]
#[test]
fn continuation_owner_actual_central_pause_wins_at_transfers() {
    use std::rc::Rc;
    let view = crate::ui::checkpoint_test_window();
    for stage in 0..4 {
        let mut h = pair(true);
        terminal_before_owner(&mut h);
        present(&mut h);
        let setup_hold = (stage == 3).then(|| h.simulation.setup_gate.arm());
        let mut retained = None;
        if stage == 1 {
            let waiting = until(|| {
                h.tick();
                h.owner
                    .queues
                    .waiting
                    .filter(|(_, p)| *p == Phase::Neighbor)
            });
            let reply = until(|| h.owner.library.poll_collection());
            assert_eq!(reply.request_id(), waiting.0);
            retained = Some(reply);
        } else if stage == 2 {
            until(|| {
                h.tick();
                (h.owner.queues.phase == Phase::Admit).then_some(())
            });
        } else if stage == 3 {
            until(|| {
                h.tick();
                h.simulation
                    .setup_gate
                    .reached
                    .load(Ordering::Acquire)
                    .then_some(())
            });
        }
        h.owner.publish();
        let before = h.app.snapshot().unwrap();
        crate::ui::checkpoint_test_present(&view, &before);
        assert!(view.get_transport_stoppable());
        let facade = Rc::new(Application {
            shared: h.owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        });
        crate::ui::checkpoint_test_callbacks(&view, facade.clone());
        if stage == 0 {
            let guard = h.owner.shared.commands.lock().unwrap();
            view.invoke_play_pause();
            assert!(
                view.get_transport_stoppable(),
                "Busy refuses the click without losing pending Pause"
            );
            drop(guard);
            for _ in 0..ACTION_CAPACITY {
                h.app.try_queue_command(QueueCommand::Refresh).unwrap();
            }
            view.invoke_play_pause();
            assert!(
                view.get_transport_stoppable(),
                "Full must preserve the pending control"
            );
            h.drain_commands();
        }
        let old = h.owner.shared.latest_action.load(Ordering::Acquire);
        view.invoke_play_pause();
        assert!(!view.get_transport_stoppable());
        h.drain_commands();
        let ack = h.owner.view.transport_ack.unwrap();
        assert!(ack.ticket.0 > old);
        assert_eq!(ack.outcome, TransportOutcome::Accepted);
        if let Some(reply) = retained {
            assert!(h.owner.queue_consume_collection_reply(&reply));
            drop(reply);
        }
        drop(setup_hold);
        for _ in 0..100 {
            h.simulation.credit.store(128, Ordering::Release);
            present(&mut h);
            thread::sleep(Duration::from_millis(1));
        }
        assert!(!h.app.snapshot().unwrap().transport_stoppable);
        assert_eq!(
            h.simulation.output_audit().2,
            1,
            "stage={stage}: no cancelled C output Start"
        );
        drop(facade);
        h.close();
    }
}
