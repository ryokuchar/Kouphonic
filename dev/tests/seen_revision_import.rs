//! Staged worker publication controls; only generated existing WAV fixtures.
use super::*;

#[track_caller]
fn wait_revision(worker: &LibraryWorker, expected: u64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let current = worker.database_generation();
        if current == expected {
            break;
        }
        assert!(
            current < expected,
            "unexpected revision advance: current={current}, expected={expected}"
        );
        assert!(
            Instant::now() < deadline,
            "expected committed revision was not published: current={current}, expected={expected}"
        );
        thread::yield_now();
    }
}
fn wait_before_finalize(worker: &LibraryWorker, control: &ImportControl, request: u64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !control.source_finalize_gate.reached.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "scanner did not reach finalization"
        );
        thread::yield_now();
    }
    let progress = worker.import_progress();
    assert_eq!(progress.request_id, request);
    assert_eq!(progress.status, ImportStatus::Reconciling);
    assert!(progress.completion_fence && !progress.reconciliation_complete);
}

fn generated(worker: &LibraryWorker, root: &Path) {
    for index in 0..65 {
        tagged_wav(
            &root.join(format!("{index:03}.wav")),
            &format!("Title {index:03}"),
        );
    }
    let progress = add(worker, root);
    assert_eq!((progress.committed, progress.errors), (65, 0));
    assert_eq!(progress.status, ImportStatus::Completed);
}

#[test]
fn seen_worker_bookkeeping_keeps_pending_count_current_until_complete_boundary() {
    let sandbox = Sandbox::new("seen-worker-publication");
    let root = music(&sandbox);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    generated(&worker, &root);
    let token = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    let old = worker.database_generation();
    let completed = worker.metrics().completed_requests;
    worker.try_count(&token).unwrap();
    await_completions(&worker, completed + 1, false);
    let mut hold = ReconciliationHold::new(&root, ReconciliationBoundary::AfterBeginQueued);
    let request = worker.try_import(&root).unwrap();
    assert_eq!(hold.reached().request_id, request);
    wait_revision(&worker, old + 1);
    // Begin still invalidates an old pending Count. A later unexpected old Count
    // is also rejected by the Page match below, not silently consumed.
    assert!(worker.try_result().is_none());
    worker.try_page(&token, 0).unwrap();
    let LibraryResult::Page(page) = receive(&worker) else {
        panic!("current Page at Begin");
    };
    assert_eq!(page.stamp().db_generation, old + 1);
    let completed = worker.metrics().completed_requests;
    worker.try_count(&token).unwrap();
    await_completions(&worker, completed + 1, false);
    hold.advance(ReconciliationBoundary::BeforeCompletion);
    let progress = hold.reached();
    assert_eq!(
        (progress.request_id, progress.unchanged, progress.committed),
        (request, 65, 0)
    );
    wait_revision(&worker, old + 1);
    assert!(
        matches!(receive(&worker), LibraryResult::Count { count:65, db_generation, .. } if db_generation == old + 1)
    );
    assert_eq!(page.stamp().db_generation, worker.database_generation());
    // Keep a real pre-Complete Count pending. The original scanner must publish
    // Complete's revision and retire that result before Finalize is admitted.
    let completed = worker.metrics().completed_requests;
    worker.try_count(&token).unwrap();
    await_completions(&worker, completed + 1, false);
    let (_, control) = worker.import_test_owners();
    let finalization = control.source_finalize_gate.arm();
    drop(hold);
    wait_before_finalize(&worker, &control, request);
    wait_revision(&worker, old + 2);
    assert!(
        worker.try_result().is_none(),
        "Complete must retire old Count"
    );
    assert_ne!(page.stamp().db_generation, worker.database_generation());
    worker.try_count(&token).unwrap();
    assert!(
        matches!(receive(&worker), LibraryResult::Count { count:65, db_generation, .. } if db_generation == old + 2)
    );
    drop(finalization);
    let progress = finish(&worker, request);
    assert!(progress.retired && progress.completion_fence && progress.reconciliation_complete);
    assert_eq!(progress.status, ImportStatus::Completed);
    // Begin, Complete and Finalize each advance once. Retirement acknowledges
    // the Ready status already committed by Finalize, so it adds no revision.
    wait_revision(&worker, old + 3);
    assert_eq!(worker.database_generation() - old, 3);
    println!("SEEN_REVISION bookkeeping Begin=1 Seen=0 Complete=1 Finalize=1 Ready_ack=0 total=3");
    drop(page);
    worker.try_count(&token).unwrap();
    assert!(
        matches!(receive(&worker), LibraryResult::Count { count:65, db_generation, .. } if db_generation == old + 3)
    );
    worker.shutdown().unwrap();
}

#[test]
fn seen_worker_unchanged_metadata_restoration_still_advances_revision_and_membership() {
    let sandbox = Sandbox::new("seen-worker-restore");
    let root = music(&sandbox);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    generated(&worker, &root);
    let token = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    worker.try_page(&token, 0).unwrap();
    let LibraryResult::Page(page) = receive(&worker) else {
        panic!("fixture Page");
    };
    let id = page.rows()[0].id();
    drop(page);
    worker.shutdown().unwrap();
    // Establish a missing row through existing DB methods with native source
    // bytes/size/mtime unchanged, so the following scanner takes Seen, not Batch.
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.hide_track_for_test(id);
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(count(&worker), 64);
    let before = worker.database_generation();
    let token = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    let mut hold = ReconciliationHold::new(&root, ReconciliationBoundary::AfterBeginQueued);
    let request = worker.try_import(&root).unwrap();
    assert_eq!(hold.reached().request_id, request);
    wait_revision(&worker, before + 1);
    worker.try_page(&token, 0).unwrap();
    let LibraryResult::Page(begin_page) = receive(&worker) else {
        panic!("current missing-member Page after Begin");
    };
    assert_eq!(begin_page.rows().len(), 64);
    assert_eq!(begin_page.stamp().db_generation, before + 1);
    worker.try_count(&token).unwrap();
    let LibraryResult::Count {
        count: begin_count,
        query_generation,
        db_generation,
    } = receive(&worker)
    else {
        panic!("current missing-member Count after Begin");
    };
    let count_stamp = crate::page::PageStamp {
        query_generation,
        db_generation,
    };
    assert_eq!(begin_count, 64);
    assert_eq!(count_stamp, begin_page.stamp());
    // Keep a Count completed at Begin pending across Seen, so restoration must
    // retire an actual old result as well as invalidate the captured stamps.
    let completed = worker.metrics().completed_requests;
    worker.try_count(&token).unwrap();
    await_completions(&worker, completed + 1, false);
    hold.advance(ReconciliationBoundary::BeforeCompletion);
    let reached = hold.reached();
    assert_eq!(reached.request_id, request);
    assert!(!reached.completion_fence, "Complete has not been called");
    assert_eq!((reached.unchanged, reached.committed), (65, 0));
    let restored_revision = before + 2;
    wait_revision(&worker, restored_revision);
    assert_ne!(begin_page.stamp().db_generation, restored_revision);
    assert_ne!(count_stamp.db_generation, restored_revision);
    assert!(
        worker.try_result().is_none(),
        "old Count must retire before Complete"
    );
    worker.try_page(&token, 0).unwrap();
    let LibraryResult::Page(restored_page) = receive(&worker) else {
        panic!("restored Page before Complete");
    };
    assert_eq!(restored_page.rows().len(), 65);
    assert_eq!(restored_page.stamp().db_generation, restored_revision);
    worker.try_count(&token).unwrap();
    assert!(
        matches!(receive(&worker), LibraryResult::Count { count:65, db_generation, .. } if db_generation == restored_revision)
    );
    let completed = worker.metrics().completed_requests;
    worker.try_count(&token).unwrap();
    await_completions(&worker, completed + 1, false);
    let (_, control) = worker.import_test_owners();
    let finalization = control.source_finalize_gate.arm();
    drop(hold);
    wait_before_finalize(&worker, &control, request);
    wait_revision(&worker, restored_revision + 1);
    assert!(
        worker.try_result().is_none(),
        "Complete must retire restored Count"
    );
    assert_ne!(
        restored_page.stamp().db_generation,
        worker.database_generation()
    );
    worker.try_count(&token).unwrap();
    assert!(
        matches!(receive(&worker), LibraryResult::Count { count:65, db_generation, .. } if db_generation == restored_revision + 1)
    );
    drop(finalization);
    let progress = finish(&worker, request);
    assert_eq!(
        (
            progress.unchanged,
            progress.committed,
            progress.marked_missing,
            progress.errors
        ),
        (65, 0, 0, 0)
    );
    assert!(progress.completion_fence && progress.reconciliation_complete);
    // Restoration adds one visible revision to the same three scan boundaries;
    // retirement's unchanged Ready acknowledgment remains a no-op.
    wait_revision(&worker, restored_revision + 2);
    assert_ne!(
        restored_page.stamp().db_generation,
        worker.database_generation(),
        "Complete remains a separate invalidation"
    );
    assert_eq!(worker.database_generation() - before, 4);
    assert!(progress.retired);
    println!("SEEN_REVISION restoration Begin=1 Seen=1 Complete=1 Finalize=1 Ready_ack=0 total=4");
    assert_eq!(count(&worker), 65);
    drop((begin_page, restored_page));
    assert_eq!(worker.page_metrics().used_slots, 0);
    worker.shutdown().unwrap();
}
