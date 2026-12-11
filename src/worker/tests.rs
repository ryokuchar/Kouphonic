use super::*;
use crate::{
    query::{Direction, TrackId},
    test_support::Sandbox,
};
use std::time::{Duration, Instant};

#[path = "../../dev/tests/import_wake_round4.rs"]
mod import_wake_round4;

fn receive(worker: &LibraryWorker) -> LibraryResult {
    let start = Instant::now();
    loop {
        if let Some(result) = worker.try_result() {
            return result;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "Worker response timed out"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn query() -> Query {
    Query::new("", Direction::Ascending).unwrap()
}

#[test]
fn scanner_panic_publishes_terminal_finishes_import_and_releases_owners() {
    let sandbox = Sandbox::new("scanner-panic");
    let source = sandbox.paths.root().join("generated.wav");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::r1_settle_registry_fixture(&db);
    db.close().unwrap();
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let before = std::fs::read(sandbox.paths.database_path()).unwrap();
    worker.control.imports.panic_next_scan();
    let id = worker.try_import(&source).unwrap();
    let start = Instant::now();
    while !worker.importer.as_ref().unwrap().is_finished() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    assert_eq!(worker.status(), WorkerStatus::Failed);
    let progress = worker.import_progress();
    assert_eq!(progress.request_id, id);
    assert_eq!(progress.status, crate::import::ImportStatus::Failed);
    assert!(progress.finished());
    assert!(progress.errors >= 1);
    assert!(!progress.completion_fence);
    assert!(!worker.control.imports.busy_for_test());
    assert!(matches!(
        worker.try_result(),
        Some(LibraryResult::Terminated(_))
    ));
    assert!(worker.try_result().is_none());
    assert_eq!(worker.try_import(&source), Err(Admission::Closed));
    assert_eq!(worker.admit_playback(|| 7), Err(WorkerStatus::Failed));
    assert!(worker.finish_shutdown().is_err());
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
    drop(worker); // The facade retains the installation guard for artwork clients.
    assert_eq!(
        std::fs::read(sandbox.paths.database_path()).unwrap(),
        before
    );
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.close().unwrap();
}

#[test]
fn stale_navigation_failures_are_not_delivered_as_current_errors() {
    let result = LibraryResult::Failure {
        query_generation: 0,
        db_generation: 3,
        request_id: Some(17),
        error: LibraryError::InvalidOffset,
    };
    assert!(matches!(
        result.current_or_retired(7),
        Some(LibraryResult::NavigationRetired {
            request_id: 17,
            db_generation: 3,
            current_db_generation: 7,
        })
    ));
    let result = LibraryResult::Failure {
        query_generation: 2,
        db_generation: 3,
        request_id: None,
        error: LibraryError::InvalidOffset,
    };
    assert!(result.current_or_retired(7).is_none());
    let current = LibraryResult::Failure {
        query_generation: 0,
        db_generation: 7,
        request_id: Some(17),
        error: LibraryError::InvalidOffset,
    };
    assert!(matches!(
        current.current_or_retired(7),
        Some(LibraryResult::Failure {
            request_id: Some(17),
            ..
        })
    ));
}

#[test]
fn parity_r5_worker_page_error_has_offset_stamp_and_releases_reservation() {
    let sandbox = Sandbox::new("r5-worker-page-failure");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(query()).unwrap();
    // Fault injection at the bounded builder boundary, using the real worker
    // SQL/result path. This is not a claim of a physical storage failure.
    let mut builder = worker.budget.reserve().unwrap();
    for _ in 0..crate::page::MAX_PAGE_ROWS {
        builder
            .push_projection(TrackId::new(1).unwrap(), "Generated", "", "")
            .unwrap();
    }
    worker
        .enqueue(Command::Page {
            token: token.clone(),
            offset: 0,
            builder,
            scope: worker.control.latest_page.load(Ordering::Acquire),
        })
        .unwrap();
    let LibraryResult::PageFailure {
        stamp,
        offset,
        error,
    } = receive(&worker)
    else {
        panic!("Expected attributed page failure")
    };
    assert_eq!(stamp.query_generation, token.generation());
    assert_eq!(stamp.db_generation, 1);
    assert_eq!(offset, 0);
    assert!(matches!(error, LibraryError::Page(_)));
    assert_eq!(worker.page_metrics().used_slots, 0);
    assert!(
        LibraryResult::PageFailure {
            stamp,
            offset,
            error: LibraryError::InvalidOffset
        }
        .current_or_retired(2)
        .is_none()
    );
    worker.try_count(&token).unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Count { count: 1, .. }
    ));
    worker.shutdown().unwrap();
}

#[test]
fn worker_page_stamp_navigation_and_idle_shutdown() {
    let sandbox = Sandbox::new("worker");
    {
        let db = Database::open(sandbox.paths.clone()).unwrap();
        crate::database::tests::seed(&db, 10).unwrap();
    }
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(query()).unwrap();
    worker.try_page(&token, 0).unwrap();
    let LibraryResult::Page(page) = receive(&worker) else {
        panic!("Expected page")
    };
    assert_eq!(page.rows().len(), 10);
    assert_eq!(page.stamp().db_generation, 1);
    let clone = Arc::clone(&page);
    drop(page);
    assert_eq!(worker.page_metrics().used_slots, 1);
    drop(clone);
    assert_eq!(worker.page_metrics().used_slots, 0);
    let captured = Anchor::new("曲00000000", TrackId::new(1).unwrap()).unwrap();
    worker
        .try_neighbor(token.query(), &captured, Navigation::Next, 42)
        .unwrap();
    let _new_query = worker
        .select_query(Query::new("unrelated", Direction::Descending).unwrap())
        .unwrap();
    let LibraryResult::Neighbor {
        request_id, anchor, ..
    } = receive(&worker)
    else {
        panic!("Expected frozen navigation result")
    };
    assert_eq!(request_id, 42);
    assert_eq!(anchor.unwrap().id().get(), 2);
    worker.shutdown().unwrap();
}

#[test]
fn shared_budget_exhaustion_and_stale_retirement() {
    let sandbox = Sandbox::new("retirement");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(query()).unwrap();
    let mut pages = Vec::new();
    for offset in 0..4 {
        worker.try_page(&token, offset).unwrap();
        let LibraryResult::Page(page) = receive(&worker) else {
            panic!("Expected page")
        };
        pages.push(page);
    }
    assert_eq!(
        worker.try_page(&token, 10),
        Err(Admission::PageBudgetExhausted)
    );
    assert_eq!(worker.page_metrics().used_slots, 4);
    drop(pages);
    let old = worker.select_query(query()).unwrap();
    for offset in 0..4 {
        worker.try_page(&old, offset).unwrap();
    }
    let current = worker.select_query(query()).unwrap();
    assert_eq!(worker.try_count(&old), Err(Admission::StaleQuery));
    let start = Instant::now();
    loop {
        let _ = worker.try_result();
        if worker.page_metrics().used_slots == 0 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    worker.try_count(&current).unwrap();
    let LibraryResult::Count {
        query_generation,
        count,
        ..
    } = receive(&worker)
    else {
        panic!("Expected count")
    };
    assert_eq!(count, 0);
    assert_eq!(query_generation, current.generation());
    worker.shutdown().unwrap();
}

#[test]
fn shutdown_wakes_full_results_and_command_waits() {
    let sandbox = Sandbox::new("shutdown");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(query()).unwrap();
    // Observe an actual failed result push and Condvar wait under its mutex.
    let start = Instant::now();
    while !worker.metrics().waiting_for_result {
        let _ = worker.try_count(&token);
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    let fence = worker.control.gate.lock().unwrap();
    assert!(worker.metrics().waiting_for_result);
    drop(fence);
    // Once the producer is held at a full result queue, the command queue is
    // necessarily bounded too. Additional demand receives immediate backpressure.
    let mut saw_full = false;
    for _ in 0..=COMMAND_CAPACITY {
        if worker.try_count(&token) == Err(Admission::QueueFull) {
            saw_full = true;
        }
    }
    assert!(saw_full);
    let start = Instant::now();
    worker.shutdown().unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn query_tokens_cannot_cross_worker_owners() {
    let a = Sandbox::new("token-a");
    let b = Sandbox::new("token-b");
    let first = LibraryWorker::start(a.paths.clone()).unwrap();
    let second = LibraryWorker::start(b.paths.clone()).unwrap();
    let token = first.select_query(query()).unwrap();
    let _ = second.select_query(query()).unwrap();
    assert_eq!(second.try_page(&token, 0), Err(Admission::StaleQuery));
    assert_eq!(second.page_metrics().used_slots, 0);
    let large = Query::new(
        &"x".repeat(crate::query::MAX_QUERY_BYTES),
        Direction::Ascending,
    )
    .unwrap();
    let anchor = Anchor::new("a", TrackId::new(1).unwrap()).unwrap();
    assert_eq!(
        second.try_neighbor(&large, &anchor, Navigation::Next, 1),
        Err(Admission::QueryTooLarge)
    );
}

#[test]
fn failed_startup_does_not_detach_an_owner() {
    let sandbox = Sandbox::new("failed-start");
    std::fs::write(sandbox.paths.database_path(), b"corrupt").unwrap();
    assert!(LibraryWorker::start(sandbox.paths.clone()).is_err());
    std::fs::remove_file(sandbox.paths.database_path()).unwrap();
    LibraryWorker::start(sandbox.paths.clone())
        .unwrap()
        .shutdown()
        .unwrap();
}

#[test]
fn active_sql_query_cancel_is_observed_before_a_new_generation() {
    let sandbox = Sandbox::new("active-cancel");
    {
        let db = Database::open(sandbox.paths.clone()).unwrap();
        crate::database::tests::seed(&db, 1000).unwrap();
        crate::database::tests::r1_settle_registry_fixture(&db);
    }
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.count_test_control().hold_sql(true);
    let old = worker
        .select_query(Query::new("absent", Direction::Ascending).unwrap())
        .unwrap();
    worker.try_count(&old).unwrap();
    let start = Instant::now();
    while !worker.control.holding_progress.load(Ordering::Acquire) {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    let fence = worker.control.gate.lock().unwrap();
    assert!(worker.control.holding_progress.load(Ordering::Acquire));
    assert_eq!(worker.control.active_query.load(Ordering::Acquire), old.generation());
    assert!(worker.control.count_active.load(Ordering::Acquire));
    drop(fence);
    let new = worker.select_query(query()).unwrap();
    while worker.metrics().cancelled_sql_queries == 0 {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(worker.metrics().cancelled_sql_queries, 1);
    worker.count_test_control().hold_sql(false);
    worker.try_count(&new).unwrap();
    let LibraryResult::Count {
        query_generation,
        count,
        ..
    } = receive(&worker)
    else {
        panic!("Expected current count")
    };
    assert_eq!(count, 1000);
    assert_eq!(query_generation, new.generation());
    assert!(worker.metrics().discarded_requests >= 1);
    worker.shutdown().unwrap();
}

#[test]
fn parity_r6_revision_failure_before_page_completion_is_terminal_once() {
    let sandbox = Sandbox::new("r6-revision-page");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 300).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(query()).unwrap();
    assert_eq!(worker.status(), WorkerStatus::Running);
    assert!(worker.try_result().is_none()); // empty/alive
    worker.inject_fault(1);
    worker.try_page(&token, 128).unwrap();
    let LibraryResult::Terminated(error) = receive(&worker) else {
        panic!("missing terminal");
    };
    assert!(error.contains("Library database failed"));
    assert!(error.len() <= 2048);
    assert_eq!(worker.status(), WorkerStatus::Failed);
    let metrics = worker.metrics();
    for _ in 0..1000 {
        assert!(worker.try_result().is_none());
        assert_eq!(worker.try_page(&token, 256), Err(Admission::Closed));
        assert_eq!(worker.try_count(&token), Err(Admission::Closed));
        assert_eq!(
            worker.try_source(TrackId::new(1).unwrap(), 99),
            Err(Admission::Closed)
        );
    }
    assert_eq!(
        worker.metrics().completed_requests,
        metrics.completed_requests
    );
    assert_eq!(worker.page_metrics().used_slots, 0);
    assert!(worker.shutdown().is_err());
}

#[test]
fn parity_r6_full_results_do_not_block_panic_error_or_disconnect() {
    for fault in [2, 3, 4] {
        let sandbox = Sandbox::new("r6-full-result");
        let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        let token = worker.select_query(query()).unwrap();
        for _ in 0..RESULT_CAPACITY + 1 {
            loop {
                match worker.try_count(&token) {
                    Ok(()) => break,
                    Err(Admission::QueueFull) => thread::yield_now(),
                    result => panic!("{result:?}"),
                }
            }
        }
        let start = Instant::now();
        while !worker.metrics().waiting_for_result {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        // All accepted kinds can be queued behind the blocked ordinary result.
        worker.try_page(&token, 0).unwrap();
        worker.try_source(TrackId::new(1).unwrap(), 9).unwrap();
        worker
            .try_neighbor(
                &query(),
                &Anchor::new("x", TrackId::new(1).unwrap()).unwrap(),
                Navigation::Next,
                10,
            )
            .unwrap();
        worker.try_count(&token).unwrap();
        worker.inject_fault(fault);
        let start = Instant::now();
        while worker.status() != WorkerStatus::Failed {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        assert!(matches!(
            worker.try_result(),
            Some(LibraryResult::Terminated(_))
        ));
        assert!(!worker.metrics().waiting_for_result);
        assert_eq!(worker.page_metrics().used_slots, 0);
        for _ in 0..1000 {
            assert!(worker.try_result().is_none());
        }
        let metrics = worker.vfs_metrics.clone();
        assert!(worker.shutdown().is_err());
        assert_eq!(metrics.open_files.load(Ordering::Acquire), 0);
        assert_eq!(metrics.factory_names.load(Ordering::Acquire), 0);
    }
}

#[test]
fn parity_r6_normal_close_has_no_false_terminal() {
    let sandbox = Sandbox::new("r6-normal-close");
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.request_shutdown();
    worker.finish_shutdown().unwrap();
    assert!(worker.try_result().is_none());
    assert_eq!(worker.status(), WorkerStatus::Stopping);
}

#[test]
fn parity_r6_unexpected_result_disconnect_is_not_empty_alive() {
    let sandbox = Sandbox::new("r6-channel-disconnect");
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let (tx, disconnected) = mpsc::sync_channel(RESULT_CAPACITY);
    drop(tx);
    // Test-only lost receiver/producer boundary; production owns both normally.
    worker.results = disconnected;
    assert!(matches!(
        worker.try_result(),
        Some(LibraryResult::Terminated(_))
    ));
    assert_eq!(worker.status(), WorkerStatus::Failed);
    assert!(worker.try_result().is_none());
    assert!(worker.shutdown().is_err());
}

#[test]
fn parity_r6_terminal_detail_is_utf8_capped_and_published_once() {
    let sandbox = Sandbox::new("r6-terminal-bound");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .control
        .terminate(&LibraryError::Sql(rusqlite::Error::InvalidParameterName(
            "音".repeat(4096),
        )));
    let first = worker.control.terminal.lock().unwrap().clone().unwrap();
    worker.control.terminate(&LibraryError::WorkerPanicked);
    assert!(Arc::ptr_eq(
        &first,
        worker.control.terminal.lock().unwrap().as_ref().unwrap()
    ));
    assert!(first.len() <= 2048);
    assert!(first.contains("Close and restart"));
    assert!(matches!(
        worker.try_result(),
        Some(LibraryResult::Terminated(_))
    ));
    assert!(worker.shutdown().is_err());
}

#[test]
fn parity_r6_original_internal_revision_fault_reproduction() {
    let sandbox = Sandbox::new("review-r5-internal-revision-fault");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 300).unwrap();
    let revision = db.revision().unwrap();
    // Artificial fault inside this test's database owner, on disposable data.
    // No production hook and no second connection bypassing SQLite locking.
    crate::database::tests::r6_remove_revision_table(&db);
    let control = Arc::new(Control {
        artwork_paths: Some(sandbox.paths.clone()),
        artwork_installation: None,
        proof: playback_authority::Mailbox::default(),
        boundaries: Arc::default(),
        artwork: artwork_authority::Mailbox::default(),
        fields: fields::Mailbox::default(),
        fields_admitted: Mutex::new(None),
        lyrics: lyrics_authority::Mailbox::default(),
        collections: collections::Mailbox::default(),
        import_wake: mpsc::sync_channel(1).0,
        stop: AtomicBool::new(false),
        failed: AtomicBool::new(false),
        terminal: Mutex::new(None),
        fault: std::sync::atomic::AtomicU8::new(0),
        library_exit_gate: Arc::default(),
        importer_exit_gate: Arc::default(),
        fail_library_exit: AtomicBool::new(false),
        latest_query: AtomicU64::new(1),
        active_query: AtomicU64::new(0),
        latest_page: AtomicU64::new(1),
        active_page: AtomicU64::new(0),
        latest_navigation: AtomicU64::new(1),
        active_navigation: AtomicU64::new(0),
        gate: Mutex::new(()),
        wake: Condvar::new(),
        identity: 7,
        waiting_for_result: AtomicBool::new(false),
        completed: AtomicU64::new(0),
        discarded: AtomicU64::new(0),
        cancelled_sql: AtomicU64::new(0),
        imports: Arc::new(ImportControl::new()),
        sources: sources::SourceMailbox::default(),
        details: metadata::DetailsMailbox::default(),
        active_import: AtomicBool::new(false),
        db_generation: AtomicU64::new(revision),
        hold_progress: std::sync::atomic::AtomicU8::new(SqlProgressHold::None as u8),
        active_source_removal: AtomicBool::new(false),
        holding_progress: AtomicBool::new(false),
        count_sql_executions: AtomicU64::new(0),
        count_active: AtomicBool::new(false),
        fail_count_sql: AtomicBool::new(false),
        revision_queries: Arc::default(),
    });
    let (commands, rx) = mpsc::sync_channel(4);
    let (tx, results) = mpsc::sync_channel(4);
    let (_import_tx, imports) = mpsc::sync_channel(1);
    let budget = PageBudget::new();
    let token = QueryToken {
        query: query(),
        generation: 1,
        owner: 7,
    };
    commands
        .try_send(Command::Page {
            token,
            offset: 128,
            builder: budget.reserve().unwrap(),
            scope: 1,
        })
        .unwrap();
    let ended = run(db, rx, tx, imports, Arc::clone(&control));
    let terminal = control.terminal.lock().unwrap().clone();
    assert!(results.try_recv().is_err());
    println!(
        "INDEPENDENT_R6 accepted_page=128 completed={} run={ended:?} terminal={terminal:?} reservation_slots={}",
        control.completed.load(Ordering::Acquire),
        budget.metrics().used_slots
    );
    assert!(ended.is_err());
    assert_eq!(budget.metrics().used_slots, 0);
    assert!(
        terminal.is_some(),
        "Accepted page lost terminal status when revision read failed; receiver disconnected instead"
    );
}

#[test]
fn parity_r6_import_roundtrip_failure_finishes_progress_and_joins() {
    let sandbox = Sandbox::new("r6-import-fault");
    let path = sandbox.paths.root().join("generated.wav");
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&68u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&44100u32.to_le_bytes());
    bytes.extend_from_slice(&88200u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&32u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 32]);
    std::fs::write(&path, bytes).unwrap();
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.inject_fault(5);
    let id = worker.try_import(&path).unwrap();
    assert!(matches!(receive(&worker), LibraryResult::Terminated(_)));
    assert!(worker.finish_shutdown().is_err());
    let progress = worker.import_progress();
    assert_eq!(progress.request_id, id);
    assert_eq!(progress.status, crate::import::ImportStatus::Failed);
    assert_eq!(progress.last_issue, crate::import::ImportIssue::Database);
    assert!(progress.errors >= 1);
    assert!(!worker.control.imports.progress().reconciliation_complete);
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
}

#[test]
fn import_admitted_before_fatal_is_finalized_and_rejected_after_fatal() {
    let sandbox = Sandbox::new("import-admission-fatal-orders");
    let path = sandbox.paths.root().join("generated.wav");
    std::fs::write(&path, b"generated admission-only source").unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let control = worker.control.clone();
    let gate = control.gate.lock().unwrap();
    let admission_path = path.clone();
    let admission = thread::spawn(move || {
        let result = worker.try_import(&admission_path);
        (worker, result)
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while control.imports.progress().request_id == 0 {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    let id = control.imports.progress().request_id;
    let failed_control = control.clone();
    let fatal = thread::spawn(move || failed_control.terminate(&LibraryError::InvalidSchema));
    while control.imports.progress().status != crate::import::ImportStatus::Failed {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    // Both notify calls are waiting on the gate. Fatal publication completing
    // here proves import admission released terminal before trying that gate.
    drop(gate);
    fatal.join().unwrap();
    let (mut worker, result) = admission.join().unwrap();
    assert_eq!(result, Ok(id));
    assert_eq!(worker.try_import(&path), Err(Admission::Closed));
    assert!(worker.finish_shutdown().is_err());
    let progress = worker.import_progress();
    assert_eq!(progress.request_id, id);
    assert_eq!(progress.status, crate::import::ImportStatus::Failed);
    assert_eq!(progress.last_issue, crate::import::ImportIssue::Database);
    assert_eq!(progress.errors, 1);
    assert!(matches!(
        worker.try_result(),
        Some(LibraryResult::Terminated(_))
    ));
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
}
#[test]
fn parity_r6b_terminal_orders_playback_admission_and_rejects_late_commands() {
    let sandbox = Sandbox::new("r6b-admission-order");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let control = worker.control.clone();
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let rendezvous = barrier.clone();
    let terminator = thread::spawn(move || {
        rendezvous.wait();
        control.terminate(&LibraryError::WorkerPanicked);
    });
    let admitted = worker.admit_playback(|| {
        assert!(worker.control.terminal.try_lock().is_err());
        barrier.wait();
        // The competitor cannot publish while this admission owns the gate.
        assert_eq!(worker.status(), WorkerStatus::Running);
        7
    });
    assert_eq!(admitted, Ok(7));
    terminator.join().unwrap();
    assert_eq!(worker.status(), WorkerStatus::Failed);
    for _ in 0..1000 {
        assert_eq!(
            worker.admit_playback(|| panic!("post-terminal playback admitted")),
            Err::<(), _>(WorkerStatus::Failed)
        );
    }
    assert!(matches!(
        worker.try_result(),
        Some(LibraryResult::Terminated(_))
    ));
    assert!(worker.try_result().is_none());
    assert!(worker.shutdown().is_err());
}

#[test]
fn parity_r6b_requested_shutdown_rejects_playback_without_fatal_status() {
    let sandbox = Sandbox::new("r6b-admission-close");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.request_shutdown();
    assert_eq!(worker.admit_playback(|| 7), Err(WorkerStatus::Stopping));
    assert!(worker.try_result().is_none());
    worker.shutdown().unwrap();
}

#[test]
fn parity_r6b_terminal_does_not_claim_unverified_data_preservation() {
    let sandbox = Sandbox::new("r6b-preservation-message");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 300).unwrap();
    db.close().unwrap();
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(query()).unwrap();
    let before = std::fs::read(sandbox.paths.database_path()).unwrap();
    worker.inject_fault(1);
    worker.try_page(&token, 128).unwrap();
    let LibraryResult::Terminated(message) = receive(&worker) else {
        panic!("expected real library fatal outcome");
    };
    assert!(worker.finish_shutdown().is_err());
    let after = std::fs::read(sandbox.paths.database_path()).unwrap();
    // The owning test's induced mutation is not a physical storage failure.
    assert_ne!(before, after);
    assert!(!message.contains("existing data was preserved"));
    assert!(message.contains("No automatic library reset or recovery was attempted"));
    assert!(message.contains("Close and restart"));
}

#[test]
fn parity_table_r1_same_query_page_cancels_without_retiring_count_or_navigation() {
    let sandbox = Sandbox::new("table-r1-cancel");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2048).unwrap();
    crate::database::tests::r1_seed_playable_source(&db);
    crate::database::tests::r1_settle_registry_fixture(&db);
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(query()).unwrap();
    worker.count_test_control().hold_sql(true);
    worker.try_page(&token, 1920).unwrap();
    let start = Instant::now();
    while !worker.control.holding_progress.load(Ordering::Acquire) {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    let cancelled = Instant::now();
    assert_eq!(worker.control.active_query.load(Ordering::Acquire), token.generation());
    assert_eq!(worker.control.active_page.load(Ordering::Acquire), worker.page_scope());
    worker.retire_pages().unwrap();
    let LibraryResult::PageRetired { stamp, offset, .. } = receive(&worker) else {
        panic!("Expected page retirement");
    };
    assert_eq!(stamp.query_generation, token.generation());
    assert_eq!(offset, 1920);
    assert!(cancelled.elapsed() < Duration::from_secs(1));
    assert!(worker.metrics().cancelled_sql_queries > 0);
    worker.count_test_control().hold_sql(false);
    worker.try_page(&token, 0).unwrap();
    assert!(
        matches!(receive(&worker),LibraryResult::Page(page) if page.offset()==0 && page.stamp().query_generation==token.generation())
    );
    worker.try_count(&token).unwrap();
    worker.retire_pages().unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Count { count: 2048, .. }
    ));
    let anchor = Anchor::new("title 000001", TrackId::new(1).unwrap()).unwrap();
    worker
        .try_neighbor(&token.query, &anchor, Navigation::Next, 71)
        .unwrap();
    worker.retire_pages().unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Neighbor { request_id: 71, .. }
    ));
    worker.try_source(TrackId::new(1).unwrap(), 72).unwrap();
    worker.retire_pages().unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Source { request_id: 72, .. }
    ));
    assert_eq!(worker.page_metrics().used_slots, 0);
    worker.shutdown().unwrap();
}
#[test]
fn parity_table_r1_queued_and_completed_pages_retire_without_rows_or_errors() {
    let s = Sandbox::new("table-r1-complete-retire");
    let db = Database::open(s.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 256).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(s.paths.clone()).unwrap();
    let token = worker.select_query(query()).unwrap();
    worker.try_page(&token, 0).unwrap();
    let start = Instant::now();
    while worker.metrics().completed_requests == 0 {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    worker.retire_pages().unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::PageRetired { offset: 0, .. }
    ));
    assert_eq!(worker.page_metrics().used_slots, 0);
    worker.shutdown().unwrap();
}

#[test]
fn parity_table_r1_full_page_mailbox_retirement_releases_bounded_slots() {
    let s = Sandbox::new("table-r1-full-mailbox");
    let db = Database::open(s.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 512).unwrap();
    db.close().unwrap();
    let w = LibraryWorker::start(s.paths.clone()).unwrap();
    let token = w.select_query(query()).unwrap();
    for offset in [0, 128, 256, 384] {
        w.try_page(&token, offset).unwrap();
    }
    assert_eq!(w.page_metrics().used_slots, 4);
    w.retire_pages().unwrap();
    for _ in 0..4 {
        assert!(matches!(receive(&w), LibraryResult::PageRetired { .. }));
    }
    assert_eq!(w.page_metrics().used_slots, 0);
    w.try_page(&token, 0).unwrap();
    assert!(matches!(receive(&w),LibraryResult::Page(page) if page.offset()==0));
    w.control.latest_page.store(u64::MAX, Ordering::Release);
    assert!(matches!(w.retire_pages(), Err(LibraryError::Closed)));
    assert_eq!(w.control.latest_page.load(Ordering::Acquire), u64::MAX);
    w.shutdown().unwrap();
}

#[test]
fn runtime_cleanup_worker_failure_is_terminal_before_revision_publication() {
    for fault in [6, 7] {
        let sandbox = Sandbox::new("worker-runtime-cleanup");
        let folder = sandbox.paths.root().join("empty-input");
        std::fs::create_dir(&folder).unwrap();
        let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        let before = worker.database_generation();
        let token = worker.select_query(query()).unwrap();
        worker.inject_fault(fault);
        let id = worker.try_import(&folder).unwrap();
        let LibraryResult::Terminated(error) = receive(&worker) else {
            panic!("expected terminal cleanup result");
        };
        assert!(error.contains("cleanup failed"), "{error}");
        assert!(error.contains("Operation failed"), "{error}");
        assert!(error.contains("Rollback failed"), "{error}");
        assert_eq!(
            worker.database_generation(),
            before,
            "pending revision must not be published"
        );
        assert_eq!(worker.try_count(&token), Err(Admission::Closed));
        assert_eq!(worker.try_import(&folder), Err(Admission::Closed));
        assert!(worker.try_result().is_none());
        let error = worker.finish_shutdown().unwrap_err();
        assert!(
            matches!(error, LibraryError::RuntimeCleanup { .. }),
            "{error:?}"
        );
        let progress = worker.import_progress();
        assert_eq!(progress.request_id, id);
        assert_eq!(progress.status, crate::import::ImportStatus::Failed);
        assert!(!progress.completion_fence);
        assert!(!progress.reconciliation_complete);
        assert_eq!(worker.metrics().open_files, 0);
        assert_eq!(worker.metrics().factory_filenames, 0);
        drop(worker);
        let db = Database::open(sandbox.paths.clone()).unwrap();
        assert_eq!(db.revision().unwrap(), before);
        db.close().unwrap();
    }
}
