//! GPL-3.0-only. Snapshot-only existing SQL-authorizer/reply boundaries.
use super::*;
use std::sync::{OnceLock, atomic::AtomicU8};

static MODE: AtomicU8 = AtomicU8::new(0);
static ERROR_SEEN: AtomicBool = AtomicBool::new(false);
static GATE: OnceLock<Arc<crate::playback::device::DeviceTestGate>> = OnceLock::new();
pub(crate) fn gate() -> Arc<crate::playback::device::DeviceTestGate> {
    GATE.get_or_init(Arc::default).clone()
}
pub(crate) fn configure(mode: u8) {
    ERROR_SEEN.store(false, Ordering::Release);
    MODE.store(mode, Ordering::Release);
}
pub(crate) fn error_seen() -> bool {
    ERROR_SEEN.load(Ordering::Acquire)
}
pub(super) fn before_execute(db: &Database, command: &ImportCommand) {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let mode = MODE.load(Ordering::Acquire);
    let selected = match mode {
        1 => matches!(command.action, Action::RefreshCommit { .. }),
        2 => matches!(command.action, Action::RefreshFinish(_)),
        _ => false,
    };
    if !selected { return; }
    MODE.store(0, Ordering::Release);
    let held = gate();
    let once = AtomicBool::new(false);
    db.integration_closing_connection().authorizer(Some(move |context: AuthContext<'_>| {
        let selected = matches!(context.action, AuthAction::Update { table_name: "track_metadata", .. }) && mode == 1
            || matches!(context.action, AuthAction::Update { table_name: "metadata_job", .. }) && mode == 2;
        if selected && !once.swap(true, Ordering::AcqRel) {
            held.pass();
            Authorization::Deny
        } else { Authorization::Allow }
    }));
}
pub(super) fn before_reply(reply: &ImportReply) {
    if let Err(LibraryError::Sql(error)) = &reply.result {
        assert_eq!(error.sqlite_error_code(), Some(rusqlite::ErrorCode::AuthorizationForStatementDenied));
        ERROR_SEEN.store(true, Ordering::Release);
        println!("IN01 actual SQL error before reply: {error:?}");
    }
    if matches!(&reply.result, Ok(Reply::Done(1)))
        && MODE.compare_exchange(3, 0, Ordering::AcqRel, Ordering::Acquire).is_ok()
    {
        gate().pass();
    }
}
