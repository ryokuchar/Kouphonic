//! Blocking idle mailbox retains explicit close/failure and original joins.
use super::*;

fn until(mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "owner fence timed out"
        );
        thread::yield_now();
    }
}

#[test]
fn idle_importer_has_no_periodic_receives_and_repeated_scan_close_joins() {
    let sandbox = Sandbox::new("idle-importer-round4");
    let empty = sandbox.paths.root().join("generated-empty");
    std::fs::create_dir(&empty).unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    until(|| worker.control.imports.idle_counts() == (1, 0));
    // This quiet observation distinguishes the removed 20 ms timeout; it is
    // not a CPU benchmark or a completion fence.
    thread::sleep(Duration::from_millis(100));
    assert_eq!(worker.control.imports.idle_counts(), (1, 0));
    for cycle in 1..=32 {
        let id = worker.try_import(&empty).unwrap();
        if cycle % 2 == 0 {
            worker.cancel_import();
        }
        until(|| worker.import_progress().request_id == id && worker.import_progress().finished());
        until(|| !worker.control.imports.busy_for_test());
        until(|| worker.control.imports.idle_counts() == (cycle + 1, cycle));
        assert!(matches!(
            worker.import_progress().status,
            crate::import::ImportStatus::Completed
                | crate::import::ImportStatus::Cancelled
                | crate::import::ImportStatus::ReconciliationCancelled
        ));
    }
    println!(
        "importer: 32 distinct terminal scans, receives={}, jobs={}",
        worker.control.imports.idle_counts().0,
        worker.control.imports.idle_counts().1
    );
    worker.request_shutdown();
    until(|| worker.shutdown_ready());
    worker.shutdown().unwrap();
}

#[test]
fn importer_idle_drop_failure_and_queued_shutdown_do_not_lose_wake() {
    let sandbox = Sandbox::new("import-close-races-round4");
    for cycle in 0..24 {
        let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        until(|| worker.control.imports.idle_counts().0 == 1);
        match cycle % 3 {
            0 => {
                worker.request_shutdown();
                worker.request_shutdown();
                until(|| worker.shutdown_ready());
                worker.finish_shutdown().unwrap();
            }
            1 => {
                worker.control.terminate(&LibraryError::WorkerPanicked);
                until(|| worker.shutdown_ready());
                assert!(worker.finish_shutdown().is_err());
            }
            _ => {
                // Queue/start versus close is allowed to choose either side;
                // the original importer and DB owners must both retire.
                let _ = worker.try_import(sandbox.paths.root());
                worker.request_shutdown();
                until(|| worker.shutdown_ready());
                worker.finish_shutdown().unwrap();
            }
        }
        assert_eq!(worker.metrics().open_files, 0);
        drop(worker);
    }
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    until(|| worker.control.imports.idle_counts().0 == 1);
    drop(worker); // Drop owns the explicit wake and both joins.
}

#[test]
fn full_scan_mailbox_itself_supplies_shutdown_wake() {
    let sandbox = Sandbox::new("import-full-close-round4");
    let empty = sandbox.paths.root().join("generated-empty");
    std::fs::create_dir(&empty).unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    until(|| worker.control.imports.idle_counts() == (1, 0));
    let gate = worker.control.imports.idle_gate();
    // Hold is declared after worker, so unwind releases before owner join.
    let hold = gate.arm();
    let first = worker.try_import(&empty).unwrap();
    until(|| gate.reached.load(Ordering::Acquire));
    assert_eq!(worker.import_progress().request_id, first);
    assert!(worker.import_progress().finished());
    assert!(!worker.control.imports.busy_for_test());
    let _second = worker.try_import(&empty).unwrap();
    assert!(matches!(
        worker.control.import_wake.try_send(ImportJob::Shutdown),
        Err(TrySendError::Full(_))
    ));
    worker.request_shutdown();
    drop(hold);
    until(|| worker.shutdown_ready());
    assert_eq!(worker.control.imports.idle_counts().1, 2);
    assert!(worker.import_progress().finished());
    assert_eq!(
        worker.import_progress().status,
        crate::import::ImportStatus::Cancelled
    );
    assert!(!worker.import_progress().completion_fence);
    assert!(!worker.control.imports.busy_for_test());
    worker.shutdown().unwrap();
}
