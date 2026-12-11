// GPL-3.0-only. Exact reviewer lifecycle controls plus author r2 ordering controls.
use super::*;

#[test]
fn shutdown_r2_owner_records_failure_without_changing_reply_or_counts() {
    let s = Sandbox::new("shutdown-r2-owner-result");
    let db = Database::open(s.paths.clone()).unwrap();
    let control = ImportControl::new();
    let id = control.begin().unwrap();
    let progress = ImportProgress {
        request_id: id,
        metadata_refresh: true,
        status: ImportStatus::Scanning,
        processed: 1,
        committed: 1,
        ..Default::default()
    };
    control.publish(progress);
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    db.shutdown_repair_connection()
        .authorizer(Some(|context: AuthContext<'_>| {
            if matches!(
                context.action,
                AuthAction::Insert {
                    table_name: "metadata_job"
                }
            ) {
                Authorization::Deny
            } else {
                Authorization::Allow
            }
        }));
    let (sender, receiver) = mpsc::sync_channel(1);
    let response = execute(
        &db,
        ImportCommand {
            action: Action::RefreshBegin { job: 1, mapping: 2 },
            reply: sender,
        },
        &control,
    )
    .checked_cleanup()
    .unwrap();
    let Err(LibraryError::Sql(error)) = &response.result else {
        panic!("Actual SQLite error required")
    };
    let code = error.sqlite_error_code();
    assert_eq!(
        code,
        Some(rusqlite::ErrorCode::AuthorizationForStatementDenied)
    );
    let recorded = control.progress();
    assert_eq!(
        (
            recorded.status,
            recorded.errors,
            recorded.processed,
            recorded.committed
        ),
        (ImportStatus::Failed, 1, 1, 1)
    );
    assert!(control.busy_for_test());
    assert!(!recorded.retired);
    control.cancel();
    control.publish(ImportProgress {
        status: ImportStatus::Cancelled,
        retired: true,
        ..progress
    });
    assert_eq!(control.progress().status, ImportStatus::Failed);
    response.deliver(&AtomicU64::new(0), db.revision().unwrap());
    let Err(LibraryError::Sql(delivered)) = receiver.recv().unwrap() else {
        panic!("Original error must survive delivery")
    };
    assert_eq!(delivered.sqlite_error_code(), code);
    // A late owner failure may update a retired current request, but cannot
    // change a newer job or release its admission reservation.
    control.record_sql_failure(id);
    assert!(control.progress().retired);
    assert_eq!(control.progress().errors, 2);
    control.abandon();
    let newer = control.begin().unwrap();
    assert!(newer > id);
    control.record_sql_failure(id);
    assert_eq!(
        (
            control.progress().request_id,
            control.progress().status,
            control.progress().errors
        ),
        (newer, ImportStatus::Queued, 0)
    );
    assert!(control.busy_for_test());
    control.abandon();
    db.shutdown_repair_connection()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    db.close().unwrap();
    println!(
        "OWNER_FAILURE original SQLite cause preserved; zero fabricated acknowledgments; late/current and stale/new request fences verified"
    );
}

#[test]
fn shutdown_r2_actual_interrupt_is_cancelled_but_real_error_after_cancel_is_failed() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    for real_error in [false, true] {
        let s = Sandbox::new("shutdown-r2-cancel-error-order");
        let db = Database::open(s.paths.clone()).unwrap();
        let control = Arc::new(ImportControl::new());
        let id = control.begin().unwrap();
        control.publish(ImportProgress {
            request_id: id,
            status: ImportStatus::Scanning,
            metadata_refresh: true,
            ..Default::default()
        });
        let cancelled = control.clone();
        if real_error {
            db.shutdown_repair_connection()
                .authorizer(Some(move |context: AuthContext<'_>| {
                    if matches!(
                        context.action,
                        AuthAction::Insert {
                            table_name: "metadata_job"
                        }
                    ) {
                        cancelled.cancel();
                        Authorization::Deny
                    } else {
                        Authorization::Allow
                    }
                }));
        } else {
            let once = AtomicBool::new(false);
            db.shutdown_repair_connection().progress_handler(
                1,
                Some(move || {
                    if !once.swap(true, Ordering::AcqRel) {
                        cancelled.cancel();
                        true
                    } else {
                        false
                    }
                }),
            );
        }
        let (sender, _receiver) = mpsc::sync_channel(1);
        let response = execute(
            &db,
            ImportCommand {
                action: Action::RefreshBegin { job: 1, mapping: 2 },
                reply: sender,
            },
            &control,
        )
        .checked_cleanup()
        .unwrap();
        let Err(LibraryError::Sql(error)) = &response.result else {
            panic!("Real SQLite error required")
        };
        assert_eq!(
            error.sqlite_error_code(),
            Some(if real_error {
                rusqlite::ErrorCode::AuthorizationForStatementDenied
            } else {
                rusqlite::ErrorCode::OperationInterrupted
            })
        );
        assert!(control.cancelled_for_sql());
        let recorded = control.progress();
        assert_eq!(
            (recorded.status, recorded.errors),
            if real_error {
                (ImportStatus::Failed, 1)
            } else {
                (ImportStatus::Scanning, 0)
            }
        );
        assert_eq!((recorded.processed, recorded.committed), (0, 0));
        assert!(control.busy_for_test());
        db.shutdown_repair_connection()
            .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        db.shutdown_repair_connection()
            .progress_handler(0, None::<fn() -> bool>);
        assert!(db.shutdown_repair_connection().is_autocommit());
        db.close().unwrap();
        println!(
            "CANCEL_SQL real_error={real_error}: actual {error:?}; owner disposition={recorded:?}; no acknowledgment/admission fabricated"
        );
    }
}

#[test]
fn shutdown_r2_stop_or_cancel_before_commit_dispatch_keeps_last_good() {
    for stopping in [false, true] {
        let (s, mut worker, _) = setup("shutdown-r2-before-commit");
        let (_, control) = worker.import_test_owners();
        let held = control.refresh_commit_gate.arm();
        let id = refresh(&worker);
        wait(|| control.refresh_commit_gate.reached.load(Ordering::Acquire));
        if stopping {
            worker.request_shutdown();
        } else {
            assert!(worker.cancel_metadata_refresh(id));
        }
        drop(held);
        let terminal = retire(&worker, id);
        join(&mut worker);
        assert_eq!(
            (
                terminal.status,
                terminal.errors,
                terminal.last_issue,
                terminal.processed,
                terminal.committed
            ),
            (ImportStatus::Cancelled, 0, ImportIssue::None, 0, 0)
        );
        persisted(&s, if stopping { 4 } else { 2 }, 0, 0, [1, 1]);
        println!(
            "PRE_DISPATCH stopping={stopping}: {terminal:?}; no track transaction committed, last-good data preserved"
        );
    }
}

#[test]
fn shutdown_review_second_commit_unacknowledged_keeps_acknowledged_prefix() {
    for stopping in [false, true] {
        let (sandbox, mut worker, _) = setup("review-second-commit");
        let (_, control) = worker.import_test_owners();
        let first_gate = control.hold_refresh_for_test(1);
        let first_hold = first_gate.arm();
        let id = refresh(&worker);
        wait(|| first_gate.reached.load(Ordering::Acquire));
        assert_eq!(
            (
                worker.metadata_refresh_progress().processed,
                worker.metadata_refresh_progress().committed
            ),
            (1, 1)
        );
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
        persisted(&sandbox, if stopping { 4 } else { 2 }, 2, 2, [2, 2]);
        let acknowledged = if stopping { 1 } else { 2 };
        assert_eq!(
            (
                terminal.status,
                terminal.processed,
                terminal.committed,
                terminal.errors,
                terminal.last_issue
            ),
            (
                ImportStatus::Cancelled,
                acknowledged,
                acknowledged,
                0,
                ImportIssue::None
            )
        );
        println!(
            "INDEPENDENT_SECOND_COMMIT stopping={stopping}: live={terminal:?}; durable=2/2, original joins successful"
        );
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
    persisted(&sandbox, 1, 2, 2, [2, 2]);
    assert_eq!(
        (
            terminal.status,
            terminal.processed,
            terminal.committed,
            terminal.errors,
            terminal.last_issue
        ),
        (ImportStatus::Completed, 2, 2, 0, ImportIssue::None)
    );
    println!(
        "INDEPENDENT_LATE_CANCEL {terminal:?}; complete durable summary, no premature retirement"
    );
}

#[test]
fn shutdown_review_real_sql_error_before_reply_must_survive_stop() {
    let mut failures = vec![];
    for summary in [false, true] {
        for stopping in [false, true] {
            let (sandbox, mut worker, _) = setup("review-error-reply-stop");
            let reply_gate = gate();
            let held = reply_gate.arm();
            REPLY_KIND.store(3, Ordering::Release);
            SQL_FAULT.store(if summary { 2 } else { 1 }, Ordering::Release);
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
            let terminal = retire(&worker, id);
            assert!(
                worker.try_terminal().is_none(),
                "ConstraintViolation is nonfatal to the SQL owner"
            );
            join(&mut worker);
            let count = if summary { 2 } else { 0 };
            persisted(
                &sandbox,
                if stopping || summary { 4 } else { 3 },
                count,
                count,
                if summary { [2, 2] } else { [1, 1] },
            );
            assert_eq!((terminal.processed, terminal.committed), (count, count));
            println!(
                "INDEPENDENT_SQL_ERROR summary={summary} stopping={stopping}: {terminal:?}; actual error withheld at reply, durable rollback/prefix verified, joins successful"
            );
            if terminal.status != ImportStatus::Failed
                || terminal.last_issue != ImportIssue::Database
                || terminal.errors == 0
            {
                failures.push((summary, stopping, terminal));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "Real completed SQL errors lost to requested stop: {failures:?}"
    );
}

#[test]
fn shutdown_review_fatal_with_occupied_mailboxes_preserves_terminal_authority() {
    let (sandbox, mut worker, _) = setup("review-fatal-mailboxes");
    let (_, control) = worker.import_test_owners();
    let held = control.result_gate.arm();
    let id = refresh(&worker);
    wait(|| control.result_gate.reached.load(Ordering::Acquire));
    let token = worker
        .select_query(crate::query::Query::new("", crate::query::Direction::Ascending).unwrap())
        .unwrap();
    let completed = worker.metrics().completed_requests;
    for n in 0..5 {
        worker.try_count(&token).unwrap();
        wait(|| worker.metrics().completed_requests >= completed + n + 1);
    }
    wait(|| worker.metrics().waiting_for_result);
    worker.try_metadata_refresh_summary(901).unwrap();
    wait(|| crate::worker::metadata::shutdown_repair_details_ready(&worker));
    worker.inject_fault(4);
    wait(|| worker.status() == WorkerStatus::Failed);
    worker.request_shutdown();
    drop(held);
    let terminal = retire(&worker, id);
    assert_eq!(
        (
            terminal.status,
            terminal.processed,
            terminal.committed,
            terminal.last_issue
        ),
        (ImportStatus::Failed, 2, 2, ImportIssue::Database)
    );
    assert!(terminal.errors >= 1);
    assert!(worker.try_terminal().unwrap().contains("schema"));
    assert!(worker.try_terminal().is_none());
    assert!(worker.try_result().is_none());
    assert_eq!(
        worker.try_metadata_refresh_summary(902),
        Err(Admission::Closed)
    );
    assert!(matches!(
        worker.finish_shutdown(),
        Err(LibraryError::InvalidSchema)
    ));
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
    persisted(&sandbox, 4, 2, 2, [2, 2]);
    println!(
        "INDEPENDENT_FATAL_MAILBOXES {terminal:?}; dedicated fatal delivered once despite occupied ordinary/dedicated results; admissions closed; original InvalidSchema join retained"
    );
}
