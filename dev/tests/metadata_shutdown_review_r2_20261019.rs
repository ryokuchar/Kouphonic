// GPL-3.0-only. Independent close-first and reply-first ordering controls.
use super::*;

static STAGE: AtomicU8 = AtomicU8::new(0);
static SEEN_AUTH_ERROR: AtomicBool = AtomicBool::new(false);
static SQL_GATE: OnceLock<Arc<crate::playback::device::DeviceTestGate>> = OnceLock::new();
fn sql_gate() -> Arc<crate::playback::device::DeviceTestGate> {
    SQL_GATE.get_or_init(Arc::default).clone()
}
pub(super) fn before_execute(db: &Database, command: &ImportCommand) {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let stage = STAGE.load(Ordering::Acquire);
    let selected = match stage {
        1 | 3 => matches!(command.action, Action::RefreshCommit { .. }),
        2 => matches!(command.action, Action::RefreshFinish(_)),
        _ => false,
    };
    if !selected { return; }
    STAGE.store(0, Ordering::Release);
    let gate = sql_gate();
    let once = AtomicBool::new(false);
    db.shutdown_repair_connection().authorizer(Some(move |context: AuthContext<'_>| {
        let selected = matches!(context.action, AuthAction::Update { table_name: "track_metadata", .. }) && stage != 2
            || matches!(context.action, AuthAction::Update { table_name: "metadata_job", .. }) && stage == 2;
        if selected && !once.swap(true, Ordering::AcqRel) {
            if stage != 3 { gate.pass(); }
            Authorization::Deny
        } else {
            Authorization::Allow
        }
    }));
}
pub(super) fn observe_reply(reply: &ImportReply) {
    if let Err(LibraryError::Sql(error)) = &reply.result {
        assert_eq!(error.sqlite_error_code(), Some(rusqlite::ErrorCode::AuthorizationForStatementDenied));
        SEEN_AUTH_ERROR.store(true, Ordering::Release);
        println!("R2_INDEPENDENT_ACTUAL_ERROR {error:?}");
    }
}

#[test]
fn rereview_r2_close_retires_scanner_before_real_sql_failure_exists() {
    for summary in [false, true] {
        let (sandbox, mut worker, _) = setup("rereview-close-before-error");
        SEEN_AUTH_ERROR.store(false, Ordering::Release);
        let gate = sql_gate();
        let held = gate.arm();
        STAGE.store(if summary { 2 } else { 1 }, Ordering::Release);
        let id = refresh(&worker);
        wait(|| gate.reached.load(Ordering::Acquire));
        assert!(!SEEN_AUTH_ERROR.load(Ordering::Acquire));
        worker.request_shutdown();
        wait(|| worker.metadata_refresh_progress().retired);
        let before_error = worker.metadata_refresh_progress();
        let count = if summary { 2 } else { 0 };
        assert_eq!((before_error.processed,before_error.committed,before_error.errors,before_error.last_issue), (count,count,0,ImportIssue::None));
        assert_eq!(before_error.status, if summary { ImportStatus::Completed } else { ImportStatus::Cancelled });
        drop(held); // Only now does the actual authorizer return Deny.
        join(&mut worker);
        assert!(SEEN_AUTH_ERROR.load(Ordering::Acquire));
        let after_error = retire(&worker,id);
        assert_eq!((after_error.status,after_error.processed,after_error.committed,after_error.errors,after_error.last_issue),
                   (ImportStatus::Failed,count,count,1,ImportIssue::Database));
        assert!(after_error.retired);
        assert!(worker.try_terminal().is_none(),"Real authorization error remains nonfatal to the owner");
        persisted(&sandbox,4,count,count,if summary {[2,2]} else {[1,1]});
        println!("R2_INDEPENDENT_CLOSE_FIRST summary={summary}: before={before_error:?}; final={after_error:?}; original joins normal and durable prefix correct");
    }
}

#[test]
fn rereview_r2_received_error_then_stop_stays_failed_and_counted_once() {
    let (sandbox,mut worker,_) = setup("rereview-reply-before-stop");
    SEEN_AUTH_ERROR.store(false,Ordering::Release);
    let (_,control) = worker.import_test_owners();
    let held = control.result_gate.arm();
    STAGE.store(3,Ordering::Release);
    let id=refresh(&worker);
    wait(||control.result_gate.reached.load(Ordering::Acquire));
    assert!(SEEN_AUTH_ERROR.load(Ordering::Acquire));
    assert_eq!(*control.scan_sql_error.lock().unwrap(),Some(rusqlite::ErrorCode::AuthorizationForStatementDenied));
    let owner_state=worker.metadata_refresh_progress();
    assert_eq!((owner_state.status,owner_state.errors,owner_state.processed,owner_state.committed), (ImportStatus::Failed,1,0,0));
    assert!(!owner_state.retired);
    assert!(control.busy_for_test());
    worker.request_shutdown();
    drop(held);
    let terminal=retire(&worker,id);
    join(&mut worker);
    assert_eq!((terminal.status,terminal.errors,terminal.processed,terminal.committed,terminal.last_issue),
               (ImportStatus::Failed,1,0,0,ImportIssue::Database));
    persisted(&sandbox,4,0,0,[1,1]);
    println!("R2_INDEPENDENT_REPLY_FIRST owner={owner_state:?}; terminal={terminal:?}; no double count, fabricated acknowledgment or early admission release");
}
