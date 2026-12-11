// GPL-3.0-only. Independent lifecycle counterexamples in the frozen author graph.
use super::*;

#[test]
fn shutdown_review_second_commit_unacknowledged_keeps_acknowledged_prefix() {
    for stopping in [false, true] {
        let (sandbox, mut worker, _) = setup("review-second-commit");
        let (_, control) = worker.import_test_owners();
        let first_gate = control.hold_refresh_for_test(1);
        let first_hold = first_gate.arm();
        let id = refresh(&worker);
        wait(|| first_gate.reached.load(Ordering::Acquire));
        assert_eq!((worker.metadata_refresh_progress().processed, worker.metadata_refresh_progress().committed), (1,1));
        let reply_gate = gate();
        let reply_hold = reply_gate.arm();
        REPLY_KIND.store(1, Ordering::Release);
        drop(first_hold);
        wait(|| reply_gate.reached.load(Ordering::Acquire));
        if stopping {
            worker.request_shutdown();
            wait(|| worker.metadata_refresh_progress().retired);
        } else {
            assert!(worker.cancel_metadata_refresh(id));
            assert!(!worker.metadata_refresh_progress().retired);
        }
        drop(reply_hold);
        let terminal = retire(&worker, id);
        join(&mut worker);
        persisted(&sandbox, if stopping {4} else {2}, 2, 2, [2,2]);
        let acknowledged = if stopping {1} else {2};
        assert_eq!((terminal.status,terminal.processed,terminal.committed,terminal.errors,terminal.last_issue),
                   (ImportStatus::Cancelled,acknowledged,acknowledged,0,ImportIssue::None));
        println!("INDEPENDENT_SECOND_COMMIT stopping={stopping}: live={terminal:?}; durable=2/2, original joins successful");
    }
}

#[test]
fn shutdown_review_cancel_after_summary_commit_preserves_completed_work() {
    let (sandbox, mut worker, _) = setup("review-summary-late-cancel");
    let reply_gate = gate();
    let held = reply_gate.arm();
    REPLY_KIND.store(2, Ordering::Release);
    let id = refresh(&worker);
    wait(|| reply_gate.reached.load(Ordering::Acquire));
    assert!(worker.cancel_metadata_refresh(id));
    assert!(!worker.metadata_refresh_progress().retired);
    drop(held);
    let terminal = retire(&worker, id);
    assert!(!worker.cancel_metadata_refresh(id));
    assert!(!worker.import_test_owners().1.busy_for_test());
    join(&mut worker);
    persisted(&sandbox,1,2,2,[2,2]);
    assert_eq!((terminal.status,terminal.processed,terminal.committed,terminal.errors,terminal.last_issue),
               (ImportStatus::Completed,2,2,0,ImportIssue::None));
    println!("INDEPENDENT_LATE_CANCEL {terminal:?}; complete durable summary, no premature retirement");
}

#[test]
fn shutdown_review_real_sql_error_before_reply_must_survive_stop() {
    let mut failures = vec![];
    for summary in [false,true] {
        for stopping in [false,true] {
            let (sandbox,mut worker,_) = setup("review-error-reply-stop");
            let reply_gate = gate();
            let held = reply_gate.arm();
            REPLY_KIND.store(3,Ordering::Release);
            SQL_FAULT.store(if summary {2} else {1},Ordering::Release);
            let id = refresh(&worker);
            wait(|| reply_gate.reached.load(Ordering::Acquire));
            // The additional test-only kind-3 gate matches a real Sql error
            // after rollback/cleanup, before revision/reply delivery.
            if stopping {
                worker.request_shutdown();
                wait(|| worker.metadata_refresh_progress().retired);
            } else {
                assert!(worker.cancel_metadata_refresh(id));
                assert!(!worker.metadata_refresh_progress().retired);
            }
            drop(held);
            let terminal = retire(&worker,id);
            assert!(worker.try_terminal().is_none(),"ConstraintViolation is nonfatal to the SQL owner");
            join(&mut worker);
            let count = if summary {2} else {0};
            persisted(&sandbox,if stopping || summary {4} else {3},count,count,if summary {[2,2]} else {[1,1]});
            assert_eq!((terminal.processed,terminal.committed),(count,count));
            println!("INDEPENDENT_SQL_ERROR summary={summary} stopping={stopping}: {terminal:?}; actual error withheld at reply, durable rollback/prefix verified, joins successful");
            if terminal.status != ImportStatus::Failed || terminal.last_issue != ImportIssue::Database || terminal.errors == 0 {
                failures.push((summary,stopping,terminal));
            }
        }
    }
    assert!(failures.is_empty(),"Real completed SQL errors lost to requested stop: {failures:?}");
}

#[test]
fn shutdown_review_fatal_with_occupied_mailboxes_preserves_terminal_authority() {
    let (sandbox,mut worker,_) = setup("review-fatal-mailboxes");
    let (_,control) = worker.import_test_owners();
    let held = control.result_gate.arm();
    let id = refresh(&worker);
    wait(|| control.result_gate.reached.load(Ordering::Acquire));
    let token=worker.select_query(crate::query::Query::new("",crate::query::Direction::Ascending).unwrap()).unwrap();
    let completed=worker.metrics().completed_requests;
    for n in 0..5 {
        worker.try_count(&token).unwrap();
        wait(||worker.metrics().completed_requests >= completed+n+1);
    }
    wait(||worker.metrics().waiting_for_result);
    worker.try_metadata_refresh_summary(901).unwrap();
    wait(||crate::worker::metadata::shutdown_repair_details_ready(&worker));
    worker.inject_fault(4);
    wait(||worker.status()==WorkerStatus::Failed);
    worker.request_shutdown();
    drop(held);
    let terminal=retire(&worker,id);
    assert_eq!((terminal.status,terminal.processed,terminal.committed,terminal.last_issue),(ImportStatus::Failed,2,2,ImportIssue::Database));
    assert!(terminal.errors>=1);
    assert!(worker.try_terminal().unwrap().contains("schema"));
    assert!(worker.try_terminal().is_none());
    assert!(worker.try_result().is_none());
    assert_eq!(worker.try_metadata_refresh_summary(902),Err(Admission::Closed));
    assert!(matches!(worker.finish_shutdown(),Err(LibraryError::InvalidSchema)));
    assert_eq!(worker.metrics().open_files,0);
    assert_eq!(worker.metrics().factory_filenames,0);
    persisted(&sandbox,4,2,2,[2,2]);
    println!("INDEPENDENT_FATAL_MAILBOXES {terminal:?}; dedicated fatal delivered once despite occupied ordinary/dedicated results; admissions closed; original InvalidSchema join retained");
}
