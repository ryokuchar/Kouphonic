//! GPL-3.0-only. Snapshot-only admitted-request panic and genuine SQL denial.
use super::*;
static FAIL_NEXT: AtomicBool = AtomicBool::new(false);
static DENY_NEXT: AtomicBool = AtomicBool::new(false);
static SQL_ERROR: AtomicBool = AtomicBool::new(false);
pub(crate) fn arm_failure() {
    FAIL_NEXT.store(true, Ordering::Release);
}
pub(crate) fn arm_sql_error() {
    SQL_ERROR.store(false, Ordering::Release);
    DENY_NEXT.store(true, Ordering::Release);
}
pub(crate) fn sql_error_seen() -> bool {
    SQL_ERROR.load(Ordering::Acquire)
}
pub(super) fn before_take(mailbox: &DetailsMailbox) {
    let pending = mailbox.state.lock().unwrap().request.is_some();
    if pending && FAIL_NEXT.swap(false, Ordering::AcqRel) {
        panic!("Generated unanswered metadata request owner failure");
    }
}
pub(crate) fn before_query(db: &crate::database::Database) {
    if !DENY_NEXT.swap(false, Ordering::AcqRel) {
        return;
    }
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let once = AtomicBool::new(false);
    db.integration_closing_connection()
        .authorizer(Some(move |context: AuthContext<'_>| {
            if matches!(
                context.action,
                AuthAction::Read {
                    table_name: "track_metadata",
                    ..
                }
            ) && !once.swap(true, Ordering::AcqRel)
            {
                SQL_ERROR.store(true, Ordering::Release);
                Authorization::Deny
            } else {
                Authorization::Allow
            }
        }));
}
pub(crate) fn ready(worker: &LibraryWorker) -> bool {
    worker
        .control
        .details
        .state
        .lock()
        .unwrap()
        .result
        .is_some()
}
pub(crate) fn reserved(worker: &LibraryWorker) -> bool {
    worker.control.details.state.lock().unwrap().reserved
}
