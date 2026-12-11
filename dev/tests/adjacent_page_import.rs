//! Reuse import fixtures/RPC holds; no additional fixture or production state.
use super::*;
use crate::worker::RESULT_CAPACITY;

fn warm(worker: &LibraryWorker) -> crate::worker::QueryToken {
    let token = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    for offset in [512, 640] {
        worker.try_page(&token, offset).unwrap();
        let LibraryResult::Page(page) = receive(worker) else {
            panic!("warm page");
        };
        assert_eq!(page.offset(), offset);
        assert_eq!(page.rows().len(), 128);
    }
    assert_eq!(worker.page_metrics().used_slots, 0);
    token
}
fn current_pages(worker: &LibraryWorker, token: &crate::worker::QueryToken, revision: u64) {
    // Aardvark sorts ahead of every generated 曲 key, shifting old ranks by one.
    // The first request must rebase; the next can use the new valid descriptor.
    for offset in [768, 896] {
        worker.try_page(token, offset).unwrap();
        let LibraryResult::Page(page) = receive(worker) else {
            panic!("current page");
        };
        assert_eq!(page.stamp().query_generation, token.generation());
        assert_eq!(page.stamp().db_generation, revision);
        assert_eq!(page.offset(), offset);
        assert_eq!(page.rows().first().unwrap().id().get(), offset as i64);
        assert_eq!(page.rows().last().unwrap().id().get(), offset as i64 + 127);
    }
    worker.try_count(token).unwrap();
    assert!(
        matches!(receive(worker), LibraryResult::Count { count: 2049, db_generation, .. } if db_generation == revision)
    );
    assert_eq!(worker.page_metrics().used_slots, 0);
}
fn close(mut worker: LibraryWorker) {
    worker.request_shutdown();
    worker.finish_shutdown().unwrap();
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
    assert_eq!(worker.page_metrics().used_slots, 0);
}

#[test]
fn adjacent_page_import_commit_before_dispatch_rebases_positions_without_query_replacement() {
    let sandbox = Sandbox::new("adjacent-import-before-page");
    let root = music(&sandbox);
    tagged_wav(&root.join("a.wav"), "Aardvark");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2048).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let token = warm(&worker);
    let old = worker.database_generation();
    let completed = add(&worker, &root);
    assert_eq!(completed.status, ImportStatus::Completed);
    assert!(completed.completion_fence && completed.reconciliation_complete);
    assert_eq!(
        (completed.discovered, completed.committed, completed.errors),
        (1, 1, 0)
    );
    let current = worker.database_generation();
    assert!(current > old);
    current_pages(&worker, &token, current);
    close(worker);
}

#[test]
fn adjacent_page_queued_import_cannot_interleave_held_sql_and_retires_pending_publication() {
    let sandbox = Sandbox::new("adjacent-import-pending-page");
    let root = music(&sandbox);
    tagged_wav(&root.join("a.wav"), "Aardvark");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2048).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let token = warm(&worker);
    let old = worker.database_generation();
    let mut completed = worker.metrics().completed_requests;
    // Original mailbox owners make the next Page a pending publication, not
    // an observation-timing race. These Counts all carry the old revision.
    for index in 0..=RESULT_CAPACITY {
        worker.try_count(&token).unwrap();
        completed += 1;
        await_completions(&worker, completed, index == RESULT_CAPACITY);
    }
    let control = worker.count_test_control();
    control.hold_sql(true);
    worker.try_page(&token, 768).unwrap();
    // Fifth Count is already pending after its SQL and revision read. Consume
    // exactly one original Count so it fills that slot without further SQL.
    // The only next SQL operation can now be the queued continuation Page.
    assert!(
        matches!(receive(&worker), LibraryResult::Count { count: 2048, db_generation, .. } if db_generation == old)
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !control.sql_held() {
        assert!(Instant::now() < deadline, "Page did not enter SQLite hold");
        thread::yield_now();
    }
    // Existing RAII root hold now fences exact successful Begin RPC enqueue.
    // Unlike a Scanning label, this proves the import command was accepted.
    let hold = ReconciliationHold::new(&root, ReconciliationBoundary::AfterBeginQueued);
    let id = worker.try_import(&root).unwrap();
    let queued = hold.reached();
    assert_eq!(queued.request_id, id);
    assert_eq!(queued.status, ImportStatus::Scanning);
    assert_eq!((queued.committed, queued.parsed), (0, 0));
    assert!(!queued.completion_fence);
    assert!(control.sql_held());
    assert_eq!(worker.database_generation(), old);
    assert_eq!(worker.metrics().completed_requests, completed);

    // Release only the original SQL callback. The accepted Begin can commit
    // after Page completion, while all four mailbox entries still own capacity.
    // The scanner remains fenced before receiving that RPC reply/reading tags.
    control.hold_sql(false);
    let deadline = Instant::now() + Duration::from_secs(5);
    while worker.database_generation() == old
        || worker.page_metrics().used_slots != 0
        || worker.metrics().waiting_for_result
    {
        assert!(
            Instant::now() < deadline,
            "Committed Begin did not retire pending Page"
        );
        thread::yield_now();
    }
    assert_eq!(worker.metrics().completed_requests, completed + 1);
    assert!(!worker.metrics().waiting_for_result);
    assert_eq!(worker.import_progress().committed, 0);
    // Every old Count and the never-published Page is fenced by actual revision;
    // draining can never produce an obsolete Page eligible for the viewport.
    assert!(worker.try_result().is_none());
    drop(hold);
    let finished = finish(&worker, id);
    assert_eq!(finished.request_id, id);
    assert_eq!(finished.status, ImportStatus::Completed);
    assert!(finished.completion_fence && finished.reconciliation_complete);
    assert_eq!((finished.committed, finished.errors), (1, 0));
    current_pages(&worker, &token, worker.database_generation());
    close(worker);
}
