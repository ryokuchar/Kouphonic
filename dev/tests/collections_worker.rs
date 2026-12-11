//! Stage2a headless protocol/ownership tests. Generated identities only.
use super::*;
#[path = "queue_sql_owners.rs"]
mod sql_owners;
use crate::{database, test_support::Sandbox};
use std::{
    thread,
    time::{Duration, Instant},
};

fn track(value: i64) -> TrackId {
    TrackId::new(value).unwrap()
}

fn rich_members_queue(worker: &LibraryWorker, count: i64) -> CollectionStamp {
    let token = begin(worker, SnapshotDestination::CreateQueue(name("Rich queue")));
    prepare(worker, token, &(1..=count).map(track).collect::<Vec<_>>());
    call(worker, Request::Seal(token)).result().unwrap();
    let stamp = stamp(worker, Request::Publish(token));
    retire(worker, token);
    stamp
}
#[test]
fn rich_members_scope_coexistence_titles_reservations_and_exact_eof() {
    let (_sandbox, worker) = fixture("rich-members-owner", 128);
    let stamp = rich_members_queue(&worker, 128);
    let scope = match call(
        &worker,
        Request::Selection(selection::Request::OpenScope {
            source: selection::Source::Songs(
                Query::new("", crate::query::Direction::Ascending).unwrap(),
            ),
            query_epoch: 17,
            display_epoch: 19,
        }),
    )
    .result()
    .unwrap()
    {
        Response::Selection(selection::Response::Scope { token, .. }) => *token,
        other => panic!("{other:?}"),
    };
    let held: Vec<_> = (0..4).map(|_| worker.budget.reserve().unwrap()).collect();
    assert_eq!(
        worker.try_collection(
            8,
            Request::RichMembers { stamp, after: None },
            Cancellation::default()
        ),
        Err(Admission::PageBudgetExhausted)
    );
    drop(held);
    let reply = call(&worker, Request::RichMembers { stamp, after: None });
    let Response::Members(page) = reply.result().unwrap() else {
        panic!()
    };
    assert_eq!(
        (page.inspected(), page.rows().len(), page.next_after()),
        (128, 128, Some(127))
    );
    let row = page.rich_rows().unwrap().next().unwrap();
    assert_eq!(
        (row.track(), row.ordinal(), row.title()),
        (track(1), 0, "曲00000000")
    );
    assert_eq!(worker.page_metrics().used_slots, 1);
    assert_eq!(
        worker.page_metrics().external_payload_bytes,
        128 * std::mem::size_of::<CollectionMember>()
    );
    assert!(worker.page_metrics().actual_string_bytes > 0);
    assert_eq!(
        worker.try_collection(8, Request::State, Cancellation::default()),
        Err(Admission::QueueFull)
    );
    drop(reply);
    assert_eq!(worker.page_metrics().used_slots, 0);
    let reply = call(
        &worker,
        Request::RichMembers {
            stamp,
            after: Some(127),
        },
    );
    let Response::Members(page) = reply.result().unwrap() else {
        panic!()
    };
    assert_eq!(
        (
            page.inspected(),
            page.rich_rows().unwrap().len(),
            page.next_after()
        ),
        (0, 0, None)
    );
    drop(reply);
    // RichMembers did not replace the registered Songs scope.
    assert!(
        call(
            &worker,
            Request::Selection(selection::Request::Summary(scope))
        )
        .result()
        .is_ok()
    );
    let primitive = call(&worker, Request::Members { stamp, after: None });
    let Response::Members(page) = primitive.result().unwrap() else {
        panic!()
    };
    assert!(page.rich_rows().is_none());
    drop(primitive);
    call(
        &worker,
        Request::Selection(selection::Request::RetireScope(scope)),
    )
    .result()
    .unwrap();
    worker.shutdown().unwrap();
}

fn rich_members_rank(
    worker: &LibraryWorker,
    stamp: CollectionStamp,
    current: TrackId,
) -> ScanToken {
    match call(
        worker,
        Request::BeginRank {
            stamp,
            track: current,
        },
    )
    .result()
    .unwrap()
    {
        Response::Scan(Some(token)) => *token,
        other => panic!("{other:?}"),
    }
}
fn rich_members_rank_count(worker: &LibraryWorker, mut token: ScanToken) -> u64 {
    loop {
        let reply = call(worker, Request::Scan(token));
        let Response::ScanProgress {
            token: next,
            progress,
        } = reply.result().unwrap()
        else {
            panic!()
        };
        assert_eq!(next.rank_track(), token.rank_track());
        assert_eq!(next.stamp(), token.stamp());
        assert!(progress.inspected <= 128);
        if progress.complete {
            return progress.count;
        }
        token = *next;
    }
}
#[test]
fn rich_members_live_ranks_bind_consumed_identity_across_ordinal_gaps() {
    let (_sandbox, worker) = fixture("rich-members-rank", 300);
    let mut stamp = rich_members_queue(&worker, 300);
    for id in [2, 3, 129, 260] {
        stamp = self::stamp(
            &worker,
            Request::RemoveOne {
                stamp,
                track: track(id),
            },
        );
    }
    let old_current = rich_members_rank(&worker, stamp, track(259));
    let new_current = rich_members_rank(&worker, stamp, track(261));
    assert_eq!(old_current.stamp(), stamp);
    assert_eq!(old_current.rank_track(), Some(track(259)));
    // A delayed rank remains explicitly about its requested old identity. The
    // application must reject it after consumed current changes to track261.
    assert_ne!(old_current.rank_track(), new_current.rank_track());
    let old_rank = rich_members_rank_count(&worker, old_current);
    let current_rank = rich_members_rank_count(&worker, new_current);
    assert_eq!((old_rank, current_rank), (255, 256));
    assert_eq!(old_rank as i64 - current_rank as i64, -1); // physical delta is -2
    assert!(matches!(
        call(
            &worker,
            Request::BeginRank {
                stamp,
                track: track(260)
            }
        )
        .result(),
        Ok(Response::Scan(None))
    ));
    let changed = self::stamp(
        &worker,
        Request::RemoveOne {
            stamp,
            track: track(261),
        },
    );
    assert!(call(&worker, Request::Scan(new_current)).result().is_err());
    assert!(
        call(&worker, Request::RichMembers { stamp, after: None })
            .result()
            .is_err()
    );
    assert!(matches!(
        call(
            &worker,
            Request::BeginRank {
                stamp: changed,
                track: track(261)
            }
        )
        .result(),
        Ok(Response::Scan(None))
    ));
    worker.shutdown().unwrap();
}
#[test]
fn rich_members_cancel_before_start_and_completion_wins_release_owner() {
    let (_sandbox, worker) = fixture("rich-members-cancel", 1);
    let stamp = rich_members_queue(&worker, 1);
    let cancel = Cancellation::default();
    cancel.cancel();
    worker
        .try_collection(81, Request::RichMembers { stamp, after: None }, cancel)
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert_eq!(reply.as_ref().unwrap().request_id(), 81);
    assert!(matches!(
        reply.as_ref().unwrap().result(),
        Err(LibraryError::CollectionCancelled)
    ));
    assert_eq!(worker.page_metrics().used_slots, 1);
    drop(reply);
    assert_eq!(worker.page_metrics().used_slots, 0);
    let gate = &worker.control.collections.step_gate;
    let hold = gate.arm();
    let cancel = Cancellation::default();
    worker
        .try_collection(
            82,
            Request::RichMembers { stamp, after: None },
            cancel.clone(),
        )
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    cancel.cancel(); // SQL already completed; the original successful result wins.
    drop(hold);
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert_eq!(reply.as_ref().unwrap().request_id(), 82);
    assert!(
        matches!(reply.as_ref().unwrap().result(), Ok(Response::Members(page)) if page.rich_rows().unwrap().len()==1)
    );
    drop(reply);
    assert_eq!(worker.page_metrics().used_slots, 0);
    worker.shutdown().unwrap();
}

#[test]
fn rich_members_replaced_generation_library_loss_and_foreign_worker_rank_are_stale() {
    let (sandbox, worker) = fixture("rich-members-stale", 3);
    let old = rich_members_queue(&worker, 3);
    let rank = rich_members_rank(&worker, old, track(2));
    let token = begin(&worker, SnapshotDestination::Replace(old));
    prepare(&worker, token, &[track(3), track(2)]);
    call(&worker, Request::Seal(token)).result().unwrap();
    let fresh = stamp(&worker, Request::Publish(token));
    retire(&worker, token);
    assert_ne!(old.generation, fresh.generation);
    assert!(call(&worker, Request::Scan(rank)).result().is_err());
    assert!(
        call(
            &worker,
            Request::RichMembers {
                stamp: old,
                after: None
            }
        )
        .result()
        .is_err()
    );
    assert_eq!(worker.page_metrics().used_slots, 0);
    let rank = rich_members_rank(&worker, fresh, track(2));
    assert_eq!(rich_members_rank_count(&worker, rank), 1);
    worker.shutdown().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    assert!(call(&worker, Request::Scan(rank)).result().is_err());
    let rank = rich_members_rank(&worker, fresh, track(2));
    worker
        .try_remove_source(SourceId::new(1).unwrap(), None, 93)
        .unwrap();
    let mut removed = None;
    wait(|| {
        removed = worker.poll_source_result();
        removed.is_some()
    });
    assert!(removed.unwrap().result.is_ok());
    assert!(call(&worker, Request::Scan(rank)).result().is_err());
    assert!(
        call(
            &worker,
            Request::RichMembers {
                stamp: fresh,
                after: None
            }
        )
        .result()
        .is_err()
    );
    assert_eq!(worker.page_metrics().used_slots, 0);
    worker.shutdown().unwrap();
}
fn name(value: &str) -> CollectionName {
    CollectionName::new(value).unwrap()
}
fn wait(mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::yield_now();
    }
}
fn fixture(label: &str, count: usize) -> (Sandbox, LibraryWorker) {
    let sandbox = Sandbox::new(label);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    database::tests::seed(&db, count).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    (sandbox, worker)
}
fn call(worker: &LibraryWorker, request: Request) -> Reply {
    worker
        .try_collection(7, request, Cancellation::default())
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    let reply = reply.unwrap();
    assert_eq!(reply.request_id(), 7);
    reply
}
fn stamp(worker: &LibraryWorker, request: Request) -> CollectionStamp {
    match call(worker, request).result().unwrap() {
        Response::Stamp(stamp) => *stamp,
        other => panic!("{other:?}"),
    }
}
fn begin(worker: &LibraryWorker, destination: SnapshotDestination) -> DraftToken {
    match call(worker, Request::Begin(destination)).result().unwrap() {
        Response::Draft(token) => *token,
        other => panic!("{other:?}"),
    }
}
fn prepare(worker: &LibraryWorker, token: DraftToken, ids: &[TrackId]) {
    for chunk in ids.chunks(MAX_MEMBERSHIP_BATCH) {
        assert!(
            call(
                worker,
                Request::Prepare {
                    token,
                    tracks: TrackBatch::new(chunk).unwrap()
                }
            )
            .result()
            .is_ok()
        );
    }
}
fn retire(worker: &LibraryWorker, token: DraftToken) -> SnapshotOutcome {
    match call(worker, Request::RetireDraft(token)).result().unwrap() {
        Response::Outcome(outcome) => *outcome,
        other => panic!("{other:?}"),
    }
}

#[test]
fn collection_protocol_one_result_owner_and_shared_page_reservations() {
    let (_sandbox, worker) = fixture("collection-protocol-reservation", 0);
    worker
        .try_collection(
            19,
            Request::Playlists { after: None },
            Cancellation::default(),
        )
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    let reply = reply.unwrap();
    assert_eq!(reply.request_id(), 19);
    assert_eq!(worker.page_metrics().used_slots, 1);
    assert_eq!(
        worker.page_metrics().external_payload_bytes,
        129 * (512 + std::mem::size_of::<CollectionSummary>())
    );
    assert_eq!(
        worker.try_collection(20, Request::State, Cancellation::default()),
        Err(Admission::QueueFull)
    );
    drop(reply);
    assert_eq!(worker.page_metrics().used_slots, 0);
    let pages: Vec<_> = (0..4).map(|_| worker.budget.reserve().unwrap()).collect();
    assert_eq!(
        worker.try_collection(21, Request::Queues, Cancellation::default()),
        Err(Admission::PageBudgetExhausted)
    );
    // Scalar transport/checkpoint requests do not need a UI page reservation.
    assert!(call(&worker, Request::State).result().is_ok());
    drop(pages);
    assert!(call(&worker, Request::Queues).result().is_ok());
    worker.shutdown().unwrap();
}

#[test]
fn collection_protocol_rejects_excess_cursor_capacity_before_mailbox_ownership() {
    let (_sandbox, worker) = fixture("collection-protocol-cursor-capacity", 0);
    let queue = stamp(&worker, Request::CreateQueue(name("Capacity")));
    for object_key in [true, false] {
        let mut key = Vec::with_capacity(if object_key { 32_769 } else { 1 });
        key.push(1);
        let mut fingerprint = Vec::with_capacity(if object_key { 1 } else { 2049 });
        fingerprint.push(1);
        let cursor = QueueCursor {
            track: track(1),
            consumed_frames: 0,
            sample_rate: 48_000,
            channels: 2,
            total_frames: None,
            object_key: key,
            file_bytes: 1,
            modified_ns: 0,
            stream_fingerprint: fingerprint,
        };
        cursor.validate().unwrap();
        assert_eq!(
            worker.try_collection(
                1,
                Request::Checkpoint {
                    stamp: queue,
                    cursor: Some(cursor)
                },
                Cancellation::default()
            ),
            Err(Admission::InvalidOffset)
        );
        assert!(!worker.control.collections.reserved.load(Ordering::Acquire));
    }
    worker.shutdown().unwrap();
}

#[test]
fn collection_protocol_batches_dedup_order_stale_and_late_cancel_readback() {
    let (_sandbox, worker) = fixture("collection-protocol-generation", 300);
    assert!(TrackBatch::new(&vec![track(1); 129]).is_err());
    let token = begin(
        &worker,
        SnapshotDestination::CreatePlaylist(name("Ordered")),
    );
    assert!(
        call(
            &worker,
            Request::Begin(SnapshotDestination::CreatePlaylist(name("Busy")))
        )
        .result()
        .is_err()
    );
    let ids: Vec<_> = (1..=300).map(track).collect();
    prepare(&worker, token, &ids);
    prepare(&worker, token, &[track(2), track(1)]);
    assert!(call(&worker, Request::Seal(token)).result().is_ok());
    let published = stamp(&worker, Request::Publish(token));
    let outcome = call(&worker, Request::Outcome(token));
    assert!(
        matches!(outcome.result(), Ok(Response::Outcome(SnapshotOutcome::Published(id))) if *id == published.id)
    );
    drop(outcome);
    assert_eq!(
        retire(&worker, token),
        SnapshotOutcome::Published(published.id)
    );
    let mut after = None;
    let mut actual = Vec::new();
    loop {
        let reply = call(
            &worker,
            Request::Members {
                stamp: published,
                after,
            },
        );
        let Response::Members(page) = reply.result().unwrap() else {
            panic!()
        };
        assert!(page.inspected() <= 128);
        actual.extend(page.rows().map(|v| v.track()));
        after = page.next_after();
        if after.is_none() {
            break;
        }
    }
    assert_eq!(actual, ids);
    let changed = stamp(
        &worker,
        Request::RemoveOne {
            stamp: published,
            track: track(1),
        },
    );
    assert!(
        call(
            &worker,
            Request::Members {
                stamp: published,
                after: None
            }
        )
        .result()
        .is_err()
    );
    // A one-row command stays one row and a duplicate append stays a no-op.
    assert_eq!(
        stamp(
            &worker,
            Request::AppendOne {
                stamp: changed,
                track: track(2)
            }
        ),
        changed
    );
    let token = begin(&worker, SnapshotDestination::Replace(changed));
    prepare(&worker, token, &[track(3)]);
    assert_eq!(retire(&worker, token), SnapshotOutcome::Retired(None));
    assert!(call(&worker, Request::Publish(token)).result().is_err());
    worker.shutdown().unwrap();
}

#[test]
fn collection_protocol_cancelled_before_start_and_restart_abandonment() {
    let (sandbox, worker) = fixture("collection-protocol-restart", 256);
    let cancelled = Cancellation::default();
    cancelled.cancel();
    worker
        .try_collection(1, Request::CreatePlaylist(name("Cancelled")), cancelled)
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert!(matches!(
        reply.as_ref().unwrap().result(),
        Err(LibraryError::CollectionCancelled)
    ));
    drop(reply);
    let token = begin(
        &worker,
        SnapshotDestination::CreatePlaylist(name("Abandoned")),
    );
    prepare(&worker, token, &(1..=256).map(track).collect::<Vec<_>>());
    worker.shutdown().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    assert!(call(&worker, Request::Outcome(token)).result().is_err());
    assert!(matches!(
        call(&worker, Request::RecoverOutcome(token.receipt())).result(),
        Ok(Response::Outcome(SnapshotOutcome::Retired(None)))
    ));
    assert!(matches!(
        call(&worker, Request::PlaylistCount).result(),
        Ok(Response::Number(0))
    ));
    for expected in [false, true] {
        let reply = call(&worker, Request::Reclaim);
        let Response::Reclaimed(cleanup) = reply.result().unwrap() else {
            panic!()
        };
        assert_eq!(cleanup.removed_members, 128);
        assert_eq!(cleanup.removed_generation, expected);
    }
    let next = begin(&worker, SnapshotDestination::CreatePlaylist(name("New")));
    retire(&worker, next);
    worker.shutdown().unwrap();
}

#[test]
fn collection_protocol_unobserved_publication_has_indexed_readback_after_reopen() {
    let (sandbox, worker) = fixture("collection-protocol-readback", 1);
    let token = begin(
        &worker,
        SnapshotDestination::CreatePlaylist(name("Readback")),
    );
    prepare(&worker, token, &[track(1)]);
    call(&worker, Request::Seal(token)).result().unwrap();
    // Drop the terminal reply without consuming its mutation outcome. Recovery
    // must inspect the operation, never blindly submit Prepare/Publish again.
    drop(call(&worker, Request::Publish(token)));
    worker.shutdown().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    assert!(matches!(
        call(&worker, Request::RecoverOutcome(token.receipt())).result(),
        Ok(Response::Outcome(SnapshotOutcome::Published(_)))
    ));
    assert!(matches!(
        call(&worker, Request::PlaylistCount).result(),
        Ok(Response::Number(1))
    ));
    worker.shutdown().unwrap();
}

#[test]
fn collection_protocol_empty_physical_continuations_and_stale_scans_are_not_eof() {
    let (_sandbox, worker) = fixture("collection-protocol-live-scan", 300);
    let token = begin(
        &worker,
        SnapshotDestination::CreatePlaylist(name("Unavailable")),
    );
    prepare(&worker, token, &(1..=300).map(track).collect::<Vec<_>>());
    call(&worker, Request::Seal(token)).result().unwrap();
    let published = stamp(&worker, Request::Publish(token));
    retire(&worker, token);
    let scan = match call(&worker, Request::BeginCount(published))
        .result()
        .unwrap()
    {
        Response::Scan(Some(scan)) => *scan,
        _ => panic!(),
    };
    worker
        .try_remove_source(SourceId::new(1).unwrap(), None, 91)
        .unwrap();
    let mut removed = None;
    wait(|| {
        removed = worker.poll_source_result();
        removed.is_some()
    });
    assert!(removed.unwrap().result.is_ok());
    assert!(call(&worker, Request::Scan(scan)).result().is_err());
    assert!(
        call(
            &worker,
            Request::Members {
                stamp: published,
                after: None
            }
        )
        .result()
        .is_err()
    );
    let current = match call(&worker, Request::Summary(published.id))
        .result()
        .unwrap()
    {
        Response::Summary(summary) => summary.view().stamp(),
        _ => panic!(),
    };
    let mut after = None;
    for complete in [false, false, true] {
        let reply = call(
            &worker,
            Request::Members {
                stamp: current,
                after,
            },
        );
        let Response::Members(page) = reply.result().unwrap() else {
            panic!()
        };
        assert!(page.rows().len() == 0);
        assert!(page.inspected() <= 128);
        after = page.next_after();
        assert_eq!(after.is_none(), complete);
    }
    let mut scan = match call(&worker, Request::BeginCount(current))
        .result()
        .unwrap()
    {
        Response::Scan(Some(scan)) => *scan,
        _ => panic!(),
    };
    for complete in [false, false, true] {
        let reply = call(&worker, Request::Scan(scan));
        let Response::ScanProgress { token, progress } = reply.result().unwrap() else {
            panic!()
        };
        assert_eq!(progress.count, 0);
        assert!(progress.inspected <= 128);
        assert_eq!(progress.complete, complete);
        scan = *token;
    }
    worker.shutdown().unwrap();
}

#[test]
fn collection_protocol_pins_block_reclaim_replacements_remain_bounded() {
    let (_sandbox, worker) = fixture("collection-protocol-pins", 200);
    let token = begin(&worker, SnapshotDestination::CreatePlaylist(name("Pinned")));
    prepare(&worker, token, &(1..=200).map(track).collect::<Vec<_>>());
    call(&worker, Request::Seal(token)).result().unwrap();
    let mut current = stamp(&worker, Request::Publish(token));
    retire(&worker, token);
    let pin = match call(&worker, Request::Pin(current)).result().unwrap() {
        Response::Pin(pin) => *pin,
        _ => panic!(),
    };
    let token = begin(&worker, SnapshotDestination::Replace(current));
    prepare(&worker, token, &[track(2)]);
    call(&worker, Request::Seal(token)).result().unwrap();
    current = stamp(&worker, Request::Publish(token));
    retire(&worker, token);
    assert!(matches!(
        call(&worker, Request::Reclaim).result(),
        Ok(Response::Reclaimed(CollectionCleanup {
            removed_members: 0,
            removed_generation: false
        }))
    ));
    call(&worker, Request::Release(pin)).result().unwrap();
    for expected in [128, 72] {
        assert!(
            matches!(call(&worker, Request::Reclaim).result(), Ok(Response::Reclaimed(cleanup)) if cleanup.removed_members == expected)
        );
    }
    for _ in 0..12 {
        let token = begin(&worker, SnapshotDestination::Replace(current));
        prepare(&worker, token, &[track(2)]);
        call(&worker, Request::Seal(token)).result().unwrap();
        current = stamp(&worker, Request::Publish(token));
        retire(&worker, token);
        assert!(matches!(
            call(&worker, Request::Reclaim).result(),
            Ok(Response::Reclaimed(CollectionCleanup {
                removed_members: 1,
                removed_generation: true
            }))
        ));
    }
    worker.shutdown().unwrap();
}

#[test]
fn collection_protocol_reserved_playback_is_serviced_after_each_store_step() {
    let (_sandbox, worker) = fixture("collection-protocol-fairness", 1);
    let initial = begin(&worker, SnapshotDestination::CreatePlaylist(name("Fair")));
    prepare(&worker, initial, &[track(1)]);
    call(&worker, Request::Seal(initial)).result().unwrap();
    let base = stamp(&worker, Request::Publish(initial));
    retire(&worker, initial);
    let token = begin(&worker, SnapshotDestination::Replace(base));
    let path = _sandbox.paths.root().join("fixture.wav");
    crate::import::tests::tagged_wav(&path, "Generated");
    let source = crate::import_source::identify(&path).unwrap();
    let inspection = crate::decoder_provider::inspect(
        source.clone(),
        crate::decoder_core::Cancellation::default(),
    )
    .unwrap();
    let facts =
        crate::metadata::technical::Facts::from_symphonia(&source, inspection.technical().unwrap())
            .unwrap();
    let query = worker
        .select_query(Query::new("", crate::query::Direction::Ascending).unwrap())
        .unwrap();
    for _ in 0..5 {
        wait(|| worker.try_count(&query).is_ok());
    }
    wait(|| worker.metrics().waiting_for_result);
    for (index, request) in [
        Request::Prepare {
            token,
            tracks: TrackBatch::new(&[track(1)]).unwrap(),
        },
        Request::Seal(token),
        Request::Publish(token),
        Request::Reclaim,
    ]
    .into_iter()
    .enumerate()
    {
        let gate = &worker.control.collections.step_gate;
        let hold = gate.arm();
        worker
            .try_collection(41, request, Cancellation::default())
            .unwrap();
        wait(|| gate.reached.load(Ordering::Acquire));
        let client = worker.playback_authority();
        let before = client.proof_queries();
        let (reply, result) = mpsc::sync_channel(1);
        let proof = if index % 2 == 0 {
            playback_authority::ProofReply::Check(reply)
        } else {
            // Separate typed receiver for setup capture below.
            drop(reply);
            let (capture, rx) = mpsc::sync_channel(1);
            worker
                .control
                .proof
                .install_test_work(playback_authority::Work {
                    track: track(1),
                    facts: facts.clone(),
                    reply: playback_authority::ProofReply::Capture(capture),
                });
            drop(hold);
            // Facts deliberately describe a different object. The real SQL
            // owner must service and reject it, never fabricate a success.
            assert!(matches!(
                rx.recv_timeout(Duration::from_secs(10)).unwrap(),
                Err(LibraryError::InvalidSource)
            ));
            wait(|| client.proof_queries() == before + 1);
            let mut completed = None;
            wait(|| {
                completed = worker.poll_collection();
                completed.is_some()
            });
            let completed = completed.unwrap();
            assert!(completed.result().is_ok());
            if index == 3 {
                assert!(matches!(
                    completed.result(),
                    Ok(Response::Reclaimed(CollectionCleanup {
                        removed_members: 1,
                        removed_generation: true
                    }))
                ));
            }
            continue;
        };
        worker
            .control
            .proof
            .install_test_work(playback_authority::Work {
                track: track(1),
                facts: facts.clone(),
                reply: proof,
            });
        drop(hold);
        assert!(matches!(
            result.recv_timeout(Duration::from_secs(10)).unwrap(),
            Err(LibraryError::InvalidSource)
        ));
        assert_eq!(client.proof_queries(), before + 1);
        let mut completed = None;
        wait(|| {
            completed = worker.poll_collection();
            completed.is_some()
        });
        assert!(completed.unwrap().result().is_ok());
    }
    retire(&worker, token);
    worker.shutdown().unwrap();
}

#[test]
fn collection_protocol_rotation_offers_queued_playback_source_before_next_step() {
    let (_sandbox, worker) = fixture("collection-protocol-rotation", 1);
    let mailbox = &worker.control.collections;
    let hold = mailbox.step_gate.arm();
    worker
        .try_collection(1, Request::State, Cancellation::default())
        .unwrap();
    wait(|| mailbox.step_gate.reached.load(Ordering::Acquire));
    // Hold only the loop wake gate, after the SQL step. Let its result finish
    // and retire its unique owner; install the next bounded request before the
    // owner can choose between that work and an ordinary playback command.
    let loop_gate = worker.control.gate.lock().unwrap();
    drop(hold);
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    drop(reply);
    assert!(!mailbox.reserved.swap(true, Ordering::AcqRel));
    mailbox.state.lock().unwrap().0 = Some(Work {
        request_id: 2,
        request: Request::State,
        cancel: Cancellation::default(),
        payload: None,
        field_payload: None,
        reservation: Reservation(mailbox.reserved.clone()),
    });
    worker
        .commands
        .try_send(Command::Source {
            column: crate::query::SortColumn::Title,
            track: track(1),
            request_id: 3,
            scope: 0,
        })
        .unwrap();
    drop(loop_gate);
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert_eq!(reply.as_ref().unwrap().request_id(), 2);
    assert_eq!(mailbox.ordinary_at_step.load(Ordering::Acquire), 1);
    drop(reply);
    worker.shutdown().unwrap();
}
