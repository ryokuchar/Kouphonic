// GPL-3.0-only. Actual serial scanner/SQLite completion and admission boundaries.
use super::*;
use crate::playback::device::DeviceTestGate;

fn reached(gate: &DeviceTestGate) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "scanner gate was not reached");
        thread::yield_now();
    }
}

#[test]
fn control_flow_import_finished_publication_allows_immediate_next_scan() {
    let sandbox = Sandbox::new("control-flow-import-admission");
    let root = music(&sandbox);
    wav(&root.join("generated.wav"));
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let (_, control) = worker.import_test_owners();
    let hold = control.terminal_after_gate.arm();
    let first = worker.try_import(&root).unwrap();
    reached(&control.terminal_after_gate);
    let progress = worker.import_progress();
    let next = worker.try_import(&root);
    drop(hold);
    if let Ok(next) = next {
        assert!(next > first);
        assert_eq!(finish(&worker, next).status, ImportStatus::Completed);
    }
    worker.shutdown().unwrap();
    assert_eq!(progress.request_id, first);
    assert_eq!(progress.status, ImportStatus::Completed);
    assert!(
        next.is_ok(),
        "terminal progress still rejected next scan: {next:?}"
    );
}

#[test]
fn control_flow_import_late_old_publication_keeps_new_request_and_busy_owner() {
    let sandbox = Sandbox::new("control-flow-import-old-publication");
    let root = music(&sandbox);
    wav(&root.join("generated.wav"));
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let (_, control) = worker.import_test_owners();
    let before = control.terminal_before_gate.arm();
    let after = control.terminal_after_gate.arm();
    let first = worker.try_import(&root).unwrap();
    reached(&control.terminal_before_gate);
    let next = worker.try_import(&root);
    let queued = worker.import_progress();
    drop(before);
    reached(&control.terminal_after_gate);
    let late = worker.import_progress();
    let third = worker.try_import(&root);
    drop(after);
    if let Ok(next) = next {
        finish(&worker, next);
    }
    worker.shutdown().unwrap();
    assert!(
        next.is_ok(),
        "completed scan retained admission at publication boundary"
    );
    let next = next.unwrap();
    assert!(next > first);
    assert_eq!((queued.request_id, late.request_id), (next, next));
    assert_eq!(
        (queued.status, late.status),
        (ImportStatus::Queued, ImportStatus::Queued)
    );
    assert_eq!(
        third,
        Err(Admission::ImportBusy),
        "old tail released the new owner"
    );
}

#[test]
fn control_flow_import_late_cancel_preserves_real_sqlite_full_and_committed_rows() {
    let sandbox = Sandbox::new("control-flow-import-late-cancel-full");
    let root = music(&sandbox);
    tagged_wav(&root.join("retained.wav"), "Retained generated row");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).committed, 1);
    let (_, control) = worker.import_test_owners();
    // The existing schema/row fits. New admitted original tags exceed only
    // this connection's test ceiling; no real disk/permission setting changes.
    for index in 0..16 {
        tagged_wav(
            &root.join(format!("large-{index}.wav")),
            &"generated".repeat(440),
        );
    }
    control.batch_page_limit.store(true, Ordering::Release);
    let hold = control.result_gate.arm();
    let id = worker.try_import(&root).unwrap();
    reached(&control.result_gate);
    let error = *control.scan_sql_error.lock().unwrap();
    let preserved = count(&worker);
    worker.cancel_import();
    drop(hold);
    let failed = finish(&worker, id);
    println!("late-cancel raw_sql={error:?} terminal={failed:?}");
    let status = worker.status();
    worker.shutdown().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let reopened = db
        .count(&Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    db.close().unwrap();
    assert_eq!(
        error,
        Some(rusqlite::ErrorCode::DiskFull),
        "must exercise a real SQLite failure"
    );
    assert_eq!((preserved, reopened), (1, 1), "failed batch must roll back");
    assert_eq!(status, crate::worker::WorkerStatus::Running);
    assert_eq!(
        failed.status,
        ImportStatus::Failed,
        "late cancel relabeled database failure"
    );
    assert_eq!(failed.last_issue, ImportIssue::Database);
    assert!(failed.errors > 0);
}

#[test]
fn control_flow_import_actual_sql_interrupt_remains_cancellation() {
    let sandbox = Sandbox::new("control-flow-import-interrupt");
    let root = music(&sandbox);
    for index in 0..32 {
        tagged_wav(
            &root.join(format!("generated-{index}.wav")),
            &"generated".repeat(440),
        );
    }
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let (_, control) = worker.import_test_owners();
    let hold = control.result_gate.arm();
    let sql = worker.count_test_control();
    sql.hold_import_sql(true);
    let id = worker.try_import(&root).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !sql.sql_held() {
        assert!(
            Instant::now() < deadline,
            "real import SQL did not reach progress gate"
        );
        thread::yield_now();
    }
    worker.cancel_import();
    sql.hold_import_sql(false);
    reached(&control.result_gate);
    let error = *control.scan_sql_error.lock().unwrap();
    drop(hold);
    let cancelled = finish(&worker, id);
    worker.shutdown().unwrap();
    assert_eq!(error, Some(rusqlite::ErrorCode::OperationInterrupted));
    assert_eq!(cancelled.status, ImportStatus::Cancelled);
    assert_eq!(cancelled.last_issue, ImportIssue::None);
    assert_eq!(cancelled.errors, 0);
}

#[test]
fn control_flow_import_success_and_worker_failure_keep_terminal_precedence() {
    for disposition in 0..3 {
        let sandbox = Sandbox::new("control-flow-import-terminal-precedence");
        let root = music(&sandbox);
        wav(&root.join("generated.wav"));
        let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        worker
            .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
            .unwrap();
        let (_, control) = worker.import_test_owners();
        let hold = control.result_gate.arm();
        let id = worker.try_import(&root).unwrap();
        reached(&control.result_gate);
        match disposition {
            0 => worker.cancel_import(),
            1 => worker.request_shutdown(),
            _ => {
                worker.inject_fault(2);
                let deadline = Instant::now() + Duration::from_secs(10);
                // Failed worker state precedes request-specific sticky import
                // publication. Wait for that acknowledgment before releasing.
                while worker.import_progress().status != ImportStatus::Failed {
                    assert!(Instant::now() < deadline);
                    thread::yield_now();
                }
            }
        }
        let admission = (disposition != 0).then(|| worker.try_import(&root));
        drop(hold);
        let terminal = finish(&worker, id);
        let joined = worker.shutdown();
        if disposition == 2 {
            assert_eq!(terminal.status, ImportStatus::Failed);
            assert_eq!(terminal.last_issue, ImportIssue::Database);
            assert!(terminal.errors > 0);
            assert!(joined.is_err());
        } else {
            assert_eq!(
                terminal.status,
                ImportStatus::Completed,
                "success wins late cancellation/stop"
            );
            joined.unwrap();
        }
        if let Some(admission) = admission {
            assert_eq!(admission, Err(Admission::Closed));
        }
    }
}
