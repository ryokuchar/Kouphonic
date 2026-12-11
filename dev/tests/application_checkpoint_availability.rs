// GPL-3.0-only. Actual Queue/SQL/provider and MainWindow availability projection.
// Generated media, fake output and software component only; no native window.
use super::*;
use crate::collections::CollectionError;

fn ended() -> Harness {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    h.row(1);
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.state().state == DeviceState::Ended).then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    h.settle();
    h
}

fn publication(h: &mut Harness) -> ApplicationSnapshot {
    // Harness::tick services the original Queue lanes but omits run()'s
    // database-generation publication. Read the real SQL owner's current stamp,
    // as the ordinary run loop does before its final publication.
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.publish();
    h.app.snapshot().unwrap()
}

#[test]
fn checkpoint_footer_original_ended_publications_keep_play_available() {
    let view = crate::ui::checkpoint_test_window();
    let mut h = ended();
    let settled = publication(&mut h);
    assert!(settled.queues.selected.is_some());
    crate::ui::checkpoint_test_present(&view, &settled);
    assert!(view.get_can_play() && view.get_dock_play_enabled());
    h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
    let original = until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, p)| *p == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    let busy = publication(&mut h);
    assert!(busy.queues.busy && busy.queues.checkpoint_allows_play);
    assert!(!busy.transport_stoppable);
    assert_eq!(busy.playback.as_ref().unwrap().state, DeviceState::Ended);
    crate::ui::checkpoint_test_present(&view, &busy);
    assert!(view.get_can_play() && view.get_dock_play_enabled());
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.settle();
    for _ in 0..2 {
        h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
        h.tick();
        let unchanged = publication(&mut h);
        assert_eq!(unchanged.queues.operation, busy.queues.operation);
        assert!(!unchanged.queues.busy);
        crate::ui::checkpoint_test_present(&view, &unchanged);
        assert!(view.get_can_play() && view.get_dock_play_enabled());
    }
    h.close();
    drop(view);
}

#[test]
fn checkpoint_footer_play_admits_once_behind_original_checkpoint() {
    let mut h = ended();
    h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
    let original = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, p)| *p == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    let before = publication(&mut h);
    let old = before.playback.as_ref().unwrap().clone();
    let opens = h.simulation.output_audit().0;
    let starts = h.simulation.output_audit().2;
    let ticket = h
        .app
        .try_play_pause(false, before.transport_epoch, None)
        .unwrap();
    h.drain_commands();
    assert!(h.owner.view.transport_settled(ticket));
    assert_eq!(
        h.owner.view.transport_ack.unwrap().outcome,
        TransportOutcome::Accepted
    );
    assert_eq!(h.owner.queues.waiting, Some(original));
    assert_eq!(
        h.simulation.output_audit().0,
        opens,
        "queued Play cannot bypass original SQL completion"
    );
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.settle();
    let resumed = h.state();
    assert_eq!(resumed.state, DeviceState::Playing);
    assert!(resumed.generation > old.generation);
    assert_eq!(resumed.source_session, old.source_session);
    // Existing exhausted Resume first validates the saved EOF target, then
    // restarts it under the same operation. Only the latter may Start output.
    assert_eq!(h.simulation.output_audit().0, opens + 2);
    assert_eq!(h.simulation.output_audit().2, starts + 1);
    assert_eq!(h.owner.view.queues.target, before.queues.target);
    assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
    h.close();
}

#[test]
fn checkpoint_footer_preserves_membership_and_transport_availability_guards() {
    let view = crate::ui::checkpoint_test_window();
    let mut h = ended();
    h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
    let original = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, p)| *p == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    let healthy = publication(&mut h);
    assert!(healthy.queues.busy && healthy.queues.checkpoint_allows_play);
    crate::ui::checkpoint_test_present_pending(&view, &healthy, true);
    assert!(!view.get_can_play() && !view.get_dock_play_enabled());
    for count in [None, Some(0)] {
        let mut empty = healthy.clone();
        let selected = empty.queues.selected.unwrap();
        Arc::make_mut(&mut empty.queues.rows)
            .iter_mut()
            .find(|r| r.stamp.id == CollectionId::Queue(selected))
            .unwrap()
            .count = count;
        crate::ui::checkpoint_test_present(&view, &empty);
        assert!(!view.get_can_play() && !view.get_dock_play_enabled());
    }
    let mut stale = healthy.clone();
    stale.database_generation += 1;
    crate::ui::checkpoint_test_present(&view, &stale);
    assert!(!view.get_can_play() && !view.get_dock_play_enabled());
    let mut missing = healthy.clone();
    missing.queues.rows = Arc::from([]);
    crate::ui::checkpoint_test_present(&view, &missing);
    assert!(!view.get_can_play() && !view.get_dock_play_enabled());
    let mut removal = healthy.clone();
    removal.sources.removing = true;
    crate::ui::checkpoint_test_present(&view, &removal);
    assert!(!view.get_dock_play_enabled());
    let mut failed = healthy.clone();
    failed.state = ApplicationState::Error;
    crate::ui::checkpoint_test_present(&view, &failed);
    assert!(!view.get_can_play() && !view.get_dock_play_enabled());
    crate::ui::checkpoint_test_present(&view, &healthy);
    view.set_closing(true);
    assert!(!view.get_dock_play_enabled());
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.settle();
    h.close();
}

#[test]
fn checkpoint_footer_busy_and_full_do_not_change_optimistic_selector() {
    use std::rc::Rc;
    let view = crate::ui::checkpoint_test_window();
    let mut h = ended();
    h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
    let original = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, p)| *p == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    let before = publication(&mut h);
    crate::ui::checkpoint_test_present(&view, &before);
    let facade = Rc::new(Application {
        shared: h.owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    });
    crate::ui::checkpoint_test_callbacks(&view, facade.clone());
    let action = h.owner.shared.latest_action.load(Ordering::Acquire);
    {
        let guard = h.owner.shared.commands.lock().unwrap();
        assert_eq!(
            h.app.try_play_pause(false, before.transport_epoch, None),
            Err(CommandAdmission::Busy)
        );
        view.invoke_play_pause();
        assert!(
            !view.get_transport_stoppable(),
            "Busy must not adopt optimistic Pause"
        );
        drop(guard);
    }
    for _ in 0..ACTION_CAPACITY {
        h.app.try_queue_command(QueueCommand::Refresh).unwrap();
    }
    assert_eq!(
        h.app.try_play_pause(false, before.transport_epoch, None),
        Err(CommandAdmission::Full)
    );
    view.invoke_play_pause();
    assert!(
        !view.get_transport_stoppable(),
        "Full must not adopt optimistic Pause"
    );
    assert_eq!(h.owner.shared.latest_action.load(Ordering::Acquire), action);
    assert!(
        !publication(&mut h).queues.checkpoint_allows_play,
        "accepted external work is no longer just a checkpoint"
    );
    h.drain_commands();
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.settle();
    assert_eq!(h.state().state, DeviceState::Ended);
    h.close();
    drop(view);
    drop(facade);
}

#[test]
fn checkpoint_footer_reserved_preparation_and_reconciliation_are_not_background() {
    let mut h = ended();
    h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
    let original = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, p)| *p == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    assert!(publication(&mut h).queues.checkpoint_allows_play);
    let stamp = h.owner.queues.active.unwrap();
    let intent = h
        .app
        .begin_queue_preparation(PreparedDestination::Append(stamp))
        .unwrap();
    assert!(
        !publication(&mut h).queues.checkpoint_allows_play,
        "reservation precedes Owner command service"
    );
    h.drain_commands();
    assert!(!publication(&mut h).queues.checkpoint_allows_play);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.settle();
    h.app.finish_retired_queue_preparation(intent).unwrap();
    h.drain_commands();
    h.settle();
    h.owner.queue_start_job(h.owner.action, Intent::Reconcile);
    assert!(!publication(&mut h).queues.checkpoint_allows_play);
    h.settle();
    h.close();
}

#[test]
fn checkpoint_footer_library_revision_during_original_reply_blocks_stale_membership() {
    let view = crate::ui::checkpoint_test_window();
    let mut h = ended();
    h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
    let original = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, p)| *p == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    let before = publication(&mut h);
    let folder = h._root.paths.root().join("checkpoint-empty-revision");
    fs::create_dir(&folder).unwrap();
    let request = h.owner.library.try_import(&folder).unwrap();
    until(|| {
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then_some(())
    });
    let stale = publication(&mut h);
    assert!(stale.database_generation > before.database_generation);
    crate::ui::checkpoint_test_present(&view, &stale);
    assert!(!view.get_can_play() && !view.get_dock_play_enabled());
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.owner.queue_library_changed();
    h.settle();
    assert!(h.state().state != DeviceState::Playing);
    h.close();
}

#[test]
fn checkpoint_footer_original_sql_refusal_cannot_start_queued_play() {
    let mut h = ended();
    h.owner.queue_start_job(h.owner.action, Intent::Checkpoint);
    // An unrepresentable collection revision is a terminal write refusal.
    // Source-witness changes take the independent reconcile path.
    let stamp = h.owner.queues.active.unwrap();
    h.owner.queues.active = Some(CollectionStamp { revision: u64::MAX, ..stamp });
    h.owner.queues.phase = Phase::Checkpoint;
    let original = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, p)| *p == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    assert!(matches!(
        reply.result(),
        Err(crate::worker::LibraryError::Io(error)) if error.get_ref()
            .and_then(|cause| cause.downcast_ref::<CollectionError>())
            == Some(&CollectionError::Exhausted)
    ));
    h.owner.queues.active = Some(stamp);
    let before = publication(&mut h);
    let opens = h.simulation.output_audit().0;
    let ticket = h
        .app
        .try_play_pause(false, before.transport_epoch, None)
        .unwrap();
    h.drain_commands();
    assert_eq!(h.owner.view.transport_ack.unwrap().ticket, ticket);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert!(h.owner.queues.halted);
    assert!(h.owner.view.queues.persistence_error.is_some());
    assert!(!publication(&mut h).queues.checkpoint_allows_play);
    assert_eq!(h.simulation.output_audit().0, opens);
    let rejected = h.app.try_play_pause(false, h.owner.epoch, None).unwrap();
    h.drain_commands();
    assert_eq!(h.owner.view.transport_ack.unwrap().ticket, rejected);
    assert_eq!(
        h.owner.view.transport_ack.unwrap().outcome,
        TransportOutcome::Rejected(TransportRejection::Unavailable)
    );
    h.close();
}

#[test]
fn checkpoint_footer_close_drains_original_checkpoint_without_restart() {
    let mut h = ended();
    h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
    let original = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, p)| *p == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    let operation = h.owner.queues.job.as_ref().unwrap().operation;
    let shared = h.owner.shared.clone();
    let simulation = h.simulation.clone();
    let starts = simulation.output_audit().2;
    h.app.request_close();
    assert!(!publication(&mut h).queues.checkpoint_allows_play);
    assert_eq!(
        h.app.try_play_pause(false, h.owner.epoch, None),
        Err(CommandAdmission::Closed)
    );
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    let root = h.preserve();
    let snapshot = shared.snapshot.lock().unwrap();
    assert_eq!(snapshot.state, ApplicationState::Closed);
    assert!(snapshot.queues.completed >= operation);
    assert!(snapshot.shutdown_error.is_none());
    assert_eq!(simulation.output_audit().2, starts);
    drop(snapshot);
    drop(root);
}

#[test]
fn checkpoint_footer_conflicting_original_queue_select_remains_blocked() {
    let view = crate::ui::checkpoint_test_window();
    let mut h = ended();
    let destination = h.create("Conflicting destination", Some(2));
    h.send(Command::Queue(QueueCommand::Select(destination)));
    let original = until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, p)| *p == Phase::Inspect)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    let snapshot = publication(&mut h);
    assert!(snapshot.queues.busy && !snapshot.queues.checkpoint_allows_play);
    crate::ui::checkpoint_test_present(&view, &snapshot);
    assert!(!view.get_can_play() && !view.get_dock_play_enabled());
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.settle();
    h.close();
}

#[test]
fn checkpoint_footer_background_permission_preserves_stale_and_closed_admission() {
    let mut h = ended();
    h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
    let original = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, p)| *p == Phase::Checkpoint)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    let before = publication(&mut h);
    assert!(before.queues.checkpoint_allows_play);
    let opens = h.simulation.output_audit().0;
    let stale = h
        .app
        .try_play_pause(false, before.transport_epoch + 1, None)
        .unwrap();
    h.drain_commands();
    assert!(h.owner.view.transport_settled(stale));
    assert_eq!(
        h.owner.view.transport_ack.unwrap().outcome,
        TransportOutcome::Rejected(TransportRejection::Stale)
    );
    assert!(!publication(&mut h).queues.checkpoint_allows_play);
    assert_eq!(h.simulation.output_audit().0, opens);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.settle();
    assert_eq!(h.state().state, DeviceState::Ended);
    h.owner.view.sources.removing = true;
    let rejected = h.app.try_play_pause(false, h.owner.epoch, None).unwrap();
    h.drain_commands();
    assert_eq!(h.owner.view.transport_ack.unwrap().ticket, rejected);
    assert_eq!(
        h.owner.view.transport_ack.unwrap().outcome,
        TransportOutcome::Rejected(TransportRejection::Unavailable)
    );
    h.owner.view.sources.removing = false;
    assert_eq!(h.simulation.output_audit().0, opens);
    h.app.request_close();
    assert_eq!(
        h.app.try_play_pause(false, h.owner.epoch, None),
        Err(CommandAdmission::Closed)
    );
    h.close();
}
