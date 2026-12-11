// GPL-3.0-only. Actual Queue/SQL owners across a superseding Pause.
use super::*;

#[test]
fn play_pause_late_exhaustion_reply_does_not_publish_to_paused_output() {
    late_neighbor_reply(false);
}

#[test]
fn play_pause_late_member_reply_does_not_prepare_superseded_successor() {
    late_neighbor_reply(true);
}

fn late_neighbor_reply(has_next: bool) {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    if has_next {
        let id = h.create("Held next member", Some(1));
        h.queue(QueueCommand::Append {
            stamp: h.stamp(id),
            track: TrackId::new(2).unwrap(),
        });
        h.queue(QueueCommand::Select(id));
        h.send(Command::Play);
    } else {
        h.send(Command::Queue(QueueCommand::PlayRow(
            TrackId::new(1).unwrap(),
        )));
    }
    until(|| {
        h.tick();
        (h.owner
            .queues
            .waiting
            .is_some_and(|(_, phase)| phase == Phase::Neighbor)
            && h.owner
                .queues
                .job
                .as_ref()
                .is_some_and(|j| matches!(j.intent, Intent::Successor)))
        .then_some(())
    });
    let original = h.owner.queues.waiting.unwrap();
    let action = h.owner.queues.job.as_ref().unwrap().action;
    let a = h.state();
    assert_eq!(a.state, DeviceState::Playing);
    assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
    // Retain the real original reply; no synthetic neighbor or replayed query.
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    match reply.result() {
        Ok(S::Neighbor(step)) if has_next => {
            assert_eq!(step.member.unwrap().track, TrackId::new(2).unwrap())
        }
        Ok(S::Neighbor(step)) => assert!(step.member.is_none() && step.next_after.is_none()),
        other => panic!("Unexpected original neighbor response: {other:?}"),
    }
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.owner.refresh_playback_snapshot();
        (h.state().played_position_frames > 0).then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    let consumed_before_pause = h.state().played_position_frames;
    h.send(Command::Pause);
    assert_ne!(h.owner.shared.latest_action.load(Ordering::Acquire), action);
    assert_eq!(h.owner.playback_intent, PlaybackIntent::Paused);
    assert!(
        h.owner.view.error.is_none(),
        "Pause itself refused: {:?}",
        h.owner.view.error
    );
    assert_eq!(h.owner.queues.waiting, Some(original));
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert_eq!(h.owner.queues.phase, Phase::Done);
    assert!(
        h.owner.queues.waiting.is_none(),
        "the original SQL reply must be drained"
    );
    assert!(
        h.owner.view.error.is_none(),
        "late original exhaustion reply after accepted Pause: {:?}; {}",
        h.owner.view.error,
        h.owner.queue_boundary_wait_diagnostic()
    );
    h.settle();
    until(|| {
        h.tick();
        let s = h.state();
        (s.worker_completed && !h.owner.playback.as_ref().unwrap().eq_lifecycle_pending())
            .then_some(())
    });
    let paused = h.state();
    assert_eq!(paused.state, DeviceState::Paused);
    assert!(paused.output_stop_acknowledged);
    assert!(paused.played_position_frames >= consumed_before_pause);
    assert!(h.owner.successor_projection.is_none());
    assert!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_receipt()
            .is_none()
    );
    assert_eq!(h.state().source_session, a.source_session);
    assert!(
        matches!(
            h.owner
                .playback
                .as_ref()
                .unwrap()
                .queue_successor(None, 0, 0),
            Err(DeviceControlError::Exhausted)
        ),
        "the core must continue refusing publication to paused output"
    );
    h.send(Command::Play);
    h.settle();
    let resumed = h.state();
    assert_eq!(resumed.state, DeviceState::Playing);
    assert!(resumed.generation > paused.generation);
    assert_eq!(resumed.source_session, a.source_session);
    assert!(
        h.owner.view.error.is_none(),
        "Resume: {:?}",
        h.owner.view.error
    );
    h.close();
}

#[test]
fn play_pause_held_initial_output_setup_joins_original_before_paused_reconcile() {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    let gate = h.simulation.setup_gate.clone();
    let hold = gate.arm();
    h.send(Command::Queue(QueueCommand::PlayRow(
        TrackId::new(1).unwrap(),
    )));
    until(|| {
        h.tick();
        gate.reached.load(Ordering::Acquire).then_some(())
    });
    assert_eq!(h.owner.queues.phase, Phase::Target);
    let target = h.owner.queues.target.unwrap();
    let original = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    assert!(!original.enabled());
    h.send(Command::Pause);
    h.tick();
    assert!(
        !h.state().worker_completed,
        "held original setup cannot be declared joined"
    );
    assert!(h.owner.view.queues.last_retirement.is_none());
    assert!(
        h.owner.view.error.is_none(),
        "held setup Pause: {:?}",
        h.owner.view.error
    );
    assert_eq!(
        h.simulation.output_audit().0,
        0,
        "no replacement may acquire output before original setup returns"
    );
    drop(hold);
    h.settle();
    let receipt = h.owner.view.queues.last_retirement.unwrap();
    assert_eq!(receipt.retired_generation, target.generation);
    assert!(
        receipt.io_completed
            && receipt.output_owner_joined
            && receipt.reusable
            && receipt.notification_error.is_none(),
        "original unopened output/source owners must actually join: {receipt:?}"
    );
    assert!(
        !receipt.output_stop_acknowledged,
        "canceled pre-acquisition setup has no device Stop ACK: {receipt:?}"
    );
    assert_eq!(h.owner.playback_intent, PlaybackIntent::Paused);
    assert_eq!(h.state().state, DeviceState::Paused);
    assert!(!original.enabled());
    assert_eq!(
        h.simulation.output_audit().2,
        0,
        "neither original nor reconciled paused output may Start"
    );
    assert_eq!(h.simulation.output_audit().3, 0);
    assert!(
        h.owner.view.error.is_none(),
        "late setup completion: {:?}",
        h.owner.view.error
    );
    h.close();
}

#[test]
fn play_pause_late_initial_registration_preserves_pause_without_control_error() {
    let mut h = pending_initial();
    let target = h.owner.queues.target.unwrap();
    let original = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    assert!(!original.enabled());
    h.send(Command::Pause);
    assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
    h.settle();
    assert!(!original.enabled());
    assert_eq!(h.state().submitted_content_frames, 0);
    assert_eq!(h.owner.playback_intent, PlaybackIntent::Paused);
    assert!(
        h.owner.view.error.is_none(),
        "late initial registration: {:?}; original target={target:?}",
        h.owner.view.error
    );
    h.close();
}
