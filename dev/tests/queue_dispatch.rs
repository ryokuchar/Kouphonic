//! Rapid admission and dispatch controls using the original application/SQL owners.
use super::*;

#[test]
fn queue_dispatch_neutral_edits_keep_admission_order_after_later_transport() {
    let mut h = Harness::new();
    for name in ["First admitted", "Second admitted"] {
        h.app
            .try_queue_command(QueueCommand::Create(CollectionName::new(name).unwrap()))
            .unwrap();
    }
    h.app.try_command(Command::Pause).unwrap();
    h.drain_commands();
    h.settle();
    let rows = &h.owner.view.queues.rows;
    assert_eq!(rows.len(), 2);
    // Queue IDs reflect actual SQL creation order, independently of catalog sort.
    let first = rows
        .iter()
        .find(|row| row.name.as_ref() == "First admitted")
        .unwrap();
    let second = rows
        .iter()
        .find(|row| row.name.as_ref() == "Second admitted")
        .unwrap();
    let (CollectionId::Queue(first), CollectionId::Queue(second)) =
        (first.stamp.id, second.stamp.id)
    else {
        panic!("queue catalog expected");
    };
    assert!(
        first < second,
        "later transport reversed accepted SQL edits"
    );
    h.close();
}

#[test]
fn queue_dispatch_superseded_bare_row_needs_no_sql_or_operation() {
    let mut h = Harness::new();
    let ticket = h
        .app
        .try_queue_command(QueueCommand::PlayRow(TrackId::new(1).unwrap()))
        .unwrap();
    h.app.try_command(Command::Pause).unwrap();
    h.drain_commands();
    let operation = h.owner.queues.sequence;
    let request = h.owner.request;
    h.tick();
    assert_eq!(
        h.owner.queues.sequence, operation,
        "obsolete bare row acquired an operation"
    );
    assert_eq!(h.owner.request, request, "obsolete bare row dispatched SQL");
    assert!(h.owner.queues.job.is_none());
    assert!(h.owner.queues.waiting.is_none());
    assert_eq!(
        h.owner.view.queues.acknowledgment,
        Some(QueueAcknowledgment {
            ticket,
            operation: 0,
            outcome: QueueOutcome::Superseded,
        })
    );
    assert!(h.owner.view.queues.rows.is_empty());
    h.close();
}

#[test]
fn queue_dispatch_delayed_sql_reply_drains_before_stale_rows_are_retired() {
    let mut h = Harness::new();
    h.send(Command::Queue(QueueCommand::Refresh));
    let waiting = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, phase)| *phase == Phase::State)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), waiting.0);
    assert!(matches!(reply.result().unwrap(), S::State(_)));
    let operation = h.owner.queues.sequence;
    let first = h
        .app
        .try_queue_command(QueueCommand::PlayRow(TrackId::new(1).unwrap()))
        .unwrap();
    let second = h
        .app
        .try_queue_command(QueueCommand::PlayRow(TrackId::new(2).unwrap()))
        .unwrap();
    h.app.try_command(Command::Pause).unwrap();
    h.drain_commands();
    // Admission cannot consume or replace the outstanding original reply.
    assert_eq!(h.owner.queues.waiting, Some(waiting));
    assert_eq!(h.owner.queues.sequence, operation);
    assert!(h.owner.queue_consume_collection_reply(&reply));
    assert_eq!(h.owner.queues.phase, Phase::Catalog);
    // State is scalar and holds no page slot, but its original Reply still
    // occupies the worker's sole collection lane until actual release.
    assert_eq!(h.owner.library.page_metrics().used_slots, 0);
    assert_eq!(
        h.owner
            .library
            .try_collection(999_999, R::State, Default::default()),
        Err(Admission::QueueFull)
    );
    drop(reply);
    h.settle();
    assert_eq!(
        h.owner.queues.sequence, operation,
        "stale rows acquired SQL jobs after the delayed reply"
    );
    assert_eq!(
        h.owner.view.queues.acknowledgment,
        Some(QueueAcknowledgment {
            ticket: second,
            operation: 0,
            outcome: QueueOutcome::Superseded,
        })
    );
    assert!(second.0 > first.0);
    assert!(h.owner.view.queues.rows.is_empty());
    assert!(h.owner.queues.job.is_none());
    assert_eq!(h.owner.library.page_metrics().used_slots, 0);
    h.close();
}

#[test]
fn queue_dispatch_row_burst_starts_only_latest_job_in_same_owner_turn() {
    let mut h = Harness::new();
    let operation = h.owner.queues.sequence;
    let mut latest = QueueTicket(0);
    for id in 1..=3 {
        latest = h
            .app
            .try_queue_command(QueueCommand::PlayRow(TrackId::new(id).unwrap()))
            .unwrap();
    }
    h.drain_commands();
    h.tick();
    let job = h
        .owner
        .queues
        .job
        .as_ref()
        .expect("latest row must start in this turn");
    assert_eq!(job.ticket, latest);
    assert!(
        matches!(job.intent, Intent::Command(QueueCommand::PlayRow(track)) if track == TrackId::new(3).unwrap())
    );
    assert_eq!(h.owner.queues.sequence, operation + 1);
    h.settle();
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(3).unwrap()));
    assert_eq!(h.state().state, DeviceState::Playing);
    assert_eq!(h.owner.view.queues.rows.len(), 1);
    assert_eq!(h.owner.view.queues.rows[0].last_play_sequence, 1);
    h.close();
}
