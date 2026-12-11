// GPL-3.0-only. Accepted logical position versus consumed cursor at real SQL ACK.
use super::*;
use crate::import::tests::{ReconciliationBoundary, ReconciliationHold};

fn paused() -> (Harness, QueueId) {
    let mut h = Harness::new();
    let id = h.create("Paused checkpoint", Some(1));
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        (h.state().played_position_frames > 0).then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    h.send(Command::Pause);
    until(|| {
        h.tick();
        let s = h.state();
        (s.state == DeviceState::Paused && s.worker_completed && s.output_stop_acknowledged)
            .then_some(())
    });
    h.settle();
    (h, id)
}

fn seek(h: &mut Harness, frame: u64) -> DeviceSnapshot {
    let before = h.state();
    h.send(Command::Seek {
        seconds: frame as f64 / 48000.0,
        track: h.owner.view.playing.unwrap(),
        generation: before.generation,
        source_session: before.source_session,
    });
    let s = h.state();
    assert!(h.owner.pending_seek.is_none());
    assert_eq!(s.state, DeviceState::Paused);
    assert!(s.worker_completed && s.output_stop_acknowledged);
    assert_eq!(s.requested_position_frames, Some(frame));
    assert_eq!(s.played_position_frames, before.played_position_frames);
    assert_eq!(h.simulation.output_audit().2, 1);
    s
}

fn stored(h: &mut Harness, stamp: CollectionStamp) -> Option<u64> {
    h.sql(R::Cursor(stamp), |r| match r {
        S::Cursor(value) => value.as_ref().map(|c| c.consumed_frames),
        _ => panic!("real Queue cursor read required"),
    })
}

fn verify_reply(h: &mut Harness) -> w::Reply {
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, p)| p == Phase::VerifySource)
            .then_some(())
    });
    let id = h.owner.queues.waiting.unwrap().0;
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), id);
    assert!(matches!(reply.result().unwrap(), S::Done));
    reply
}

fn renewal(h: &mut Harness) -> (u64, ReconciliationHold) {
    h.owner.queues.checkpoint_at = Instant::now();
    h.owner.queues.checkpoint_due = false;
    let folder = h._root.paths.root().join("checkpoint-empty-renewal");
    fs::create_dir(&folder).unwrap();
    let hold = ReconciliationHold::new(&folder, ReconciliationBoundary::BeforeEnumeration);
    let request = h.owner.library.try_import(&folder).unwrap();
    hold.reached();
    h.owner.queue_library_changed();
    (request, hold)
}

fn finish_renewal(h: &mut Harness, request: u64, hold: ReconciliationHold) {
    drop(hold);
    until(|| {
        h.tick();
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(())
    });
    h.settle();
}

#[test]
fn checkpoint_position_live_verification_persists_accepted_paused_seek_before_later_checkpoint() {
    for target in [24000, 0, 48000] {
        let (mut h, id) = paused();
        let snapshot = seek(&mut h, target);
        assert_ne!(snapshot.position_frames, target);
        // A real library currency renewal with the same member/source. Hold the
        // scanner so this one VerifySource ACK cannot become stale after enumeration.
        let (request, hold) = renewal(&mut h);
        let reply = verify_reply(&mut h);
        let fresh = h.owner.queues.job.as_ref().unwrap().destination.unwrap();
        let captured = h
            .owner
            .queues
            .job
            .as_ref()
            .unwrap()
            .old
            .as_ref()
            .unwrap()
            .consumed_frames;
        assert_eq!(h.state().generation, snapshot.generation);
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
        // Read immediately after that exact durable Checkpoint ACK, before Reload,
        // periodic checkpoint, output retirement or final Close can mask it.
        let durable = stored(&mut h, fresh);
        eprintln!(
            "CHECKPOINT_POSITION control={} consumed={} request={:?} captured={captured} durable={durable:?}",
            snapshot.position_frames,
            snapshot.played_position_frames,
            snapshot.requested_position_frames
        );
        assert_eq!(h.owner.queues.active, Some(fresh));
        assert!(!h.owner.queues.library_dirty);
        assert_eq!(h.simulation.output_audit().2, 1);
        finish_renewal(&mut h, request, hold);
        // Finish original owners before the red assertion as well.
        let root = h.preserve();
        assert_eq!(captured, target);
        assert_eq!(durable, Some(target));
        let mut restored = Harness::reopen(root);
        let stamp = restored.stamp(id);
        assert_eq!(stored(&mut restored, stamp), Some(target));
        restored.close();
    }
}

#[test]
fn checkpoint_position_newer_seek_rejects_stale_ack_then_durably_revalidates_new_origin() {
    let (mut h, _) = paused();
    let first = seek(&mut h, 24000);
    let (request, hold) = renewal(&mut h);
    let original = h.owner.queues.active;
    let reply = verify_reply(&mut h);
    let fresh = h.owner.queues.job.as_ref().unwrap().destination.unwrap();
    let latest = seek(&mut h, 12000);
    assert!(latest.generation > first.generation);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(
        h.owner.queues.active, original,
        "stale successful SQL reply cannot promote current proof"
    );
    assert!(h.owner.queues.library_dirty);
    // The old SQL operation actually committed; rejecting its ACK is not rollback.
    assert_eq!(stored(&mut h, fresh), Some(24000));
    h.settle();
    let fresh = h.owner.queues.active.unwrap();
    assert_eq!(stored(&mut h, fresh), Some(12000));
    assert_eq!(h.state().generation, latest.generation);
    assert_eq!(h.simulation.output_audit().2, 1);
    finish_renewal(&mut h, request, hold);
    h.close();
}

#[test]
fn checkpoint_position_newer_stop_wins_over_stale_durable_seek_ack() {
    let (mut h, _) = paused();
    seek(&mut h, 24000);
    let (request, hold) = renewal(&mut h);
    let original = h.owner.queues.active;
    let reply = verify_reply(&mut h);
    h.send(Command::Stop);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(h.owner.queues.active, original);
    assert!(h.owner.queues.library_dirty);
    h.settle();
    let snapshot = h.state();
    assert_eq!(snapshot.state, DeviceState::Stopped);
    assert_eq!(snapshot.position_frames, 0);
    let fresh = h.owner.queues.active.unwrap();
    assert_eq!(stored(&mut h, fresh), Some(0));
    assert_eq!(h.simulation.output_audit().2, 1);
    finish_renewal(&mut h, request, hold);
    h.close();
}

#[test]
fn checkpoint_position_new_queue_identity_cannot_adopt_old_verification_ack() {
    let (mut h, a) = paused();
    let b = h.create("Replacement checkpoint", Some(2));
    let before = seek(&mut h, 24000);
    let (request, hold) = renewal(&mut h);
    let original = h.owner.queues.active;
    let reply = verify_reply(&mut h);
    h.send(Command::Queue(QueueCommand::Select(b)));
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(h.owner.queues.active, original);
    assert!(h.owner.queues.library_dirty);
    h.settle();
    let after = h.state();
    assert_eq!(h.owner.queues.active.unwrap().id, CollectionId::Queue(b));
    assert_ne!(after.source_session, before.source_session);
    assert_eq!(after.state, DeviceState::Paused);
    let stamp = h.stamp(a);
    assert_eq!(stored(&mut h, stamp), Some(24000));
    assert!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .settled_checkpoint_origin(&before)
            .is_none()
    );
    assert_eq!(h.simulation.output_audit().2, 1);
    finish_renewal(&mut h, request, hold);
    h.close();
}

#[test]
fn checkpoint_position_close_rejects_live_ack_then_final_checkpoint_keeps_accepted_target() {
    let (mut h, id) = paused();
    seek(&mut h, 24000);
    let (request, hold) = renewal(&mut h);
    let original = h.owner.queues.active;
    let reply = verify_reply(&mut h);
    h.owner.shared.closing.store(true, Ordering::Release);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(h.owner.queues.active, original);
    assert!(h.owner.queues.library_dirty);
    // Closing does not run the normal live-revalidation settle loop. Release
    // the existing scanner and enter the original Owner::run shutdown path.
    drop(hold);
    until(|| {
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(())
    });
    let root = h.preserve();
    let mut restored = Harness::reopen(root);
    let stamp = restored.stamp(id);
    assert_eq!(stored(&mut restored, stamp), Some(24000));
    restored.close();
}

#[test]
fn checkpoint_position_unaccepted_and_foreign_requests_do_not_grant_cursor() {
    let (mut h, _) = paused();
    let snapshot = seek(&mut h, 24000);
    let player = h.owner.playback.as_ref().unwrap();
    assert_eq!(
        player.settled_checkpoint_origin(&snapshot).unwrap().frame,
        24000
    );
    for field in ["generation", "source", "frame", "ack", "worker", "opening"] {
        let mut foreign = snapshot.clone();
        match field {
            "generation" => foreign.generation += 1,
            "source" => foreign.source_session += 1,
            "frame" => foreign.requested_position_frames = Some(12000),
            "ack" => foreign.output_stop_acknowledged = false,
            "worker" => foreign.worker_completed = false,
            "opening" => foreign.state = DeviceState::Opening,
            _ => unreachable!(),
        }
        assert!(
            player.settled_checkpoint_origin(&foreign).is_none(),
            "{field}"
        );
        assert!(
            h.owner.queue_checkpoint_cursor(&foreign).is_none(),
            "{field}"
        );
    }
    h.send(Command::Stop);
    let stopped = h.state();
    assert!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .settled_checkpoint_origin(&snapshot)
            .is_none()
    );
    assert_eq!(
        h.owner
            .queue_checkpoint_cursor(&stopped)
            .unwrap()
            .consumed_frames,
        0
    );
    h.close();

    // An actual accepted Application Seek is still pending while the old
    // output's original halt is held. It is not yet a facade control origin.
    let mut h = Harness::new();
    h.row(1);
    let halt = h.simulation.halt_gate.arm();
    h.send(Command::Pause);
    let stopping = h.state();
    h.send(Command::Seek {
        seconds: 0.5,
        track: h.owner.view.playing.unwrap(),
        generation: stopping.generation,
        source_session: stopping.source_session,
    });
    assert!(h.owner.pending_seek.is_some());
    let stopping = h.state();
    assert!(h.owner.queue_checkpoint_cursor(&stopping).is_none());
    drop(halt);
    until(|| {
        h.tick();
        h.owner.pending_seek.is_none().then_some(())
    });
    let accepted = h.state();
    assert_eq!(accepted.requested_position_frames, Some(24000));
    assert_eq!(
        h.owner
            .queue_checkpoint_cursor(&accepted)
            .unwrap()
            .consumed_frames,
        24000
    );
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
}

#[test]
fn checkpoint_position_plain_pause_revalidates_actual_consumed_cursor() {
    let (mut h, _) = paused();
    let snapshot = h.state();
    assert!(snapshot.played_position_frames > 0);
    assert!(snapshot.requested_position_frames.is_none());
    let (request, hold) = renewal(&mut h);
    let reply = verify_reply(&mut h);
    let fresh = h.owner.queues.job.as_ref().unwrap().destination.unwrap();
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(stored(&mut h, fresh), Some(snapshot.played_position_frames));
    assert_eq!(h.simulation.output_audit().2, 1);
    finish_renewal(&mut h, request, hold);
    h.close();
}

#[test]
fn checkpoint_position_periodic_path_keeps_the_same_settled_logical_origin() {
    let (mut h, _) = paused();
    seek(&mut h, 24000);
    h.owner.queues.checkpoint_due = true;
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, p)| p == Phase::Checkpoint)
            .then_some(())
    });
    let stamp = h.owner.queues.active.unwrap();
    assert_eq!(
        h.owner
            .queues
            .job
            .as_ref()
            .unwrap()
            .old
            .as_ref()
            .unwrap()
            .consumed_frames,
        24000
    );
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(reply.result().unwrap(), S::Done));
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(stored(&mut h, stamp), Some(24000));
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
}

fn position_publication(h: &mut Harness) -> ApplicationSnapshot {
    h.owner.publish();
    h.owner.shared.snapshot.lock().unwrap().clone()
}

#[test]
fn paused_position_publication_authenticates_same_snapshot_and_invalidates_stale_controls() {
    use crate::playback::device::{DeviceFailure, DevicePreparation, DeviceTeardownFailure, PreparationPhase};
    let (mut h, _) = paused();
    let original = seek(&mut h, 24000);
    let accepted = position_publication(&mut h);
    assert_eq!(accepted.settled_paused_position(), Some(24000));
    assert_eq!(h.owner.queue_checkpoint_cursor(&original).unwrap().consumed_frames, 24000);
    let mut stale = accepted.clone();
    stale.transport_epoch += 1;
    assert_eq!(stale.settled_paused_position(), None);
    stale = accepted.clone();
    stale.playing = Some(TrackId::new(2).unwrap());
    assert_eq!(stale.settled_paused_position(), None);
    for field in ["generation", "source", "frame", "ack", "worker", "preparation", "failure", "teardown"] {
        let mut foreign = original.clone();
        match field {
            "generation" => foreign.generation += 1,
            "source" => foreign.source_session += 1,
            "frame" => foreign.requested_position_frames = Some(12000),
            "ack" => foreign.output_stop_acknowledged = false,
            "worker" => foreign.worker_completed = false,
            "preparation" => foreign.preparation = Some(DevicePreparation {
                generation: foreign.generation, device_generation: foreign.device_generation,
                source_session: foreign.source_session, target_frame: 24000,
                phase: PreparationPhase::Positioning, prefix: None, io: Default::default(),
            }),
            "failure" => foreign.failure = Some(DeviceFailure::Transport),
            "teardown" => foreign.teardown_failure = Some(DeviceTeardownFailure {
                stream_generation: foreign.generation, halt_error: None, close_error: None,
                clock_error: Some(DeviceFailure::Transport),
            }),
            _ => unreachable!(),
        }
        h.owner.view.playback = Some(foreign.clone());
        assert_eq!(position_publication(&mut h).settled_paused_position(), None, "owner {field}");
        let mut stale = accepted.clone();
        stale.playback = Some(foreign);
        assert_eq!(stale.settled_paused_position(), None, "copied receipt {field}");
    }
    h.owner.view.playback = Some(original.clone());
    let playing = h.owner.view.playing;
    h.owner.view.playing = Some(TrackId::new(2).unwrap());
    assert_eq!(position_publication(&mut h).settled_paused_position(), None);
    h.owner.view.playing = playing;
    let source = h.owner.selected_source.take();
    assert_eq!(position_publication(&mut h).settled_paused_position(), None);
    h.owner.selected_source = source;
    h.owner.pending_seek = Some(PendingSeek {
        epoch: h.owner.epoch, track: playing.unwrap(), session: original.source_session,
        frame: 12000, resume: false,
    });
    assert_eq!(position_publication(&mut h).settled_paused_position(), None);
    h.owner.pending_seek = None;
    assert_eq!(position_publication(&mut h).settled_paused_position(), Some(24000));
    // Admission of a newer real request invalidates display authority even
    // before the owner consumes the command; the existing checkpoint is intact.
    h.app.admit_command(Command::Pause, true).unwrap();
    assert_eq!(position_publication(&mut h).settled_paused_position(), None);
    h.drain_commands();
    seek(&mut h, 48000);
    assert_eq!(position_publication(&mut h).settled_paused_position(), Some(48000));
    h.owner.view.playback = Some(original);
    assert_eq!(position_publication(&mut h).settled_paused_position(), None);
    h.state();
    h.send(Command::Stop);
    assert_eq!(position_publication(&mut h).settled_paused_position(), None);
    assert_eq!(h.state().position_frames, 0);
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
}

#[test]
fn paused_position_publication_waits_for_original_retirement_then_clears_on_close() {
    let mut h = Harness::new();
    h.row(1);
    let halt = h.simulation.halt_gate.arm();
    h.send(Command::Pause);
    let stopping = h.state();
    h.send(Command::Seek {
        seconds: 0.5, track: h.owner.view.playing.unwrap(),
        generation: stopping.generation, source_session: stopping.source_session,
    });
    assert!(h.owner.pending_seek.is_some());
    assert_eq!(position_publication(&mut h).settled_paused_position(), None);
    drop(halt);
    until(|| {
        h.tick();
        (h.owner.pending_seek.is_none() && position_publication(&mut h).settled_paused_position() == Some(24000))
            .then_some(())
    });
    let accepted = position_publication(&mut h);
    assert_eq!(accepted.playback.as_ref().unwrap().requested_position_frames, Some(24000));
    h.owner.shared.closing.store(true, Ordering::Release);
    assert_eq!(position_publication(&mut h).settled_paused_position(), None);
    h.close();
}
