//! GPL-3.0-only. Matched product SQLite recovery on fresh generated storage.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

thread_local! {
    static RESTORE_INTERRUPTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static RESTORE_METRICS: std::cell::RefCell<Option<Arc<crate::sqlite_vfs::VfsMetrics>>> = const { std::cell::RefCell::new(None) };
}

struct RestoreFaultScope;
impl Drop for RestoreFaultScope {
    fn drop(&mut self) {
        RESTORE_INTERRUPTS.with(|slot| slot.set(0));
        RESTORE_METRICS.with(|slot| slot.borrow_mut().take());
    }
}

pub(super) fn inject_restore_interruption_if_armed(db: &Database) {
    let mut remaining = RESTORE_INTERRUPTS.with(|slot| slot.replace(0));
    if remaining == 0 {
        return;
    }
    RESTORE_METRICS.with(|slot| *slot.borrow_mut() = Some(db.vfs_metrics()));
    // Actual SQLite VM interruption, not a fabricated Rust error. A second
    // requested interruption challenges the original rollback cleanup as well.
    db.c().progress_handler(
        1,
        Some(move || {
            let interrupt = remaining != 0;
            remaining = remaining.saturating_sub(1);
            interrupt
        }),
    );
}

pub(super) fn assert_other_sqlite_owner_excluded(paths: &AppPaths) {
    let other = rusqlite::Connection::open(paths.database_path()).unwrap();
    other.busy_timeout(std::time::Duration::ZERO).unwrap();
    let error = other.execute_batch("BEGIN IMMEDIATE").unwrap_err();
    assert!(
        matches!(error,
            rusqlite::Error::SqliteFailure(ref code, _)
                if matches!(code.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        ),
        "the explicit original EXCLUSIVE transaction must exclude another owner: {error:?}"
    );
    other.close().unwrap();
}

#[test]
fn startup_empty_journal_native_recovery_leaves_an_admissible_unchanged_image() {
    let sb = crate::test_support::Sandbox::new("startup-empty-journal-replay");
    Database::open(sb.paths.clone()).unwrap().close().unwrap();
    let original = fs::read(sb.paths.database_path()).unwrap();
    let journal = artifact(&sb.paths, "-journal");
    fs::write(&journal, []).unwrap();
    let installation = Arc::new(InstallationGuard::acquire(&sb.paths).unwrap());
    let startup = StartupControl::new(Arc::new(std::sync::atomic::AtomicBool::new(false)));
    recover_if_needed_cancellable(&sb.paths, &installation, &startup).unwrap();
    assert_eq!(fs::read(sb.paths.database_path()).unwrap(), original);
    let admitted = preflight(&sb.paths);
    eprintln!(
        "matched recovery completed: journal_exists={}, preflight={admitted:?}",
        journal.exists()
    );
    assert!(
        admitted.is_ok(),
        "native recovery left a residual empty companion"
    );
}

#[test]
fn startup_empty_journal_cancellation_restores_exclusion_and_preserves_originals() {
    for (target, occurrence) in [
        ("empty-journal-normal-held", 1),
        ("empty-journal-normal-held", 2),
        ("empty-journal-before-exclusive-restore", 1),
    ] {
        let sb = crate::test_support::Sandbox::new("startup-empty-journal-cancel");
        Database::open(sb.paths.clone()).unwrap().close().unwrap();
        let original = fs::read(sb.paths.database_path()).unwrap();
        let journal = artifact(&sb.paths, "-journal");
        fs::write(&journal, []).unwrap();
        let installation = Arc::new(InstallationGuard::acquire(&sb.paths).unwrap());
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let startup = StartupControl::new(cancel.clone());
        let visits = Arc::new(AtomicUsize::new(0));
        let observed = visits.clone();
        *startup.hook.lock().unwrap() = Some(Box::new(move |phase| {
            if phase == target && observed.fetch_add(1, Ordering::SeqCst) + 1 == occurrence {
                cancel.store(true, Ordering::SeqCst);
            }
        }));
        let result = recover_if_needed_cancellable(&sb.paths, &installation, &startup);
        assert!(
            matches!(result, Err(LibraryError::Closed)),
            "{target}/{occurrence}: {result:?}"
        );
        assert_eq!(visits.load(Ordering::SeqCst), occurrence);
        assert_eq!(fs::read(sb.paths.database_path()).unwrap(), original);
        assert_eq!(fs::read(&journal).unwrap(), b"");
        // A fresh original control succeeds after the interrupted owner's real
        // close. Do not reset/reuse the cancelled control or strip companions.
        let retry = StartupControl::new(Arc::new(std::sync::atomic::AtomicBool::new(false)));
        recover_if_needed_cancellable(&sb.paths, &installation, &retry).unwrap();
        assert!(!journal.exists());
        assert_eq!(fs::read(sb.paths.database_path()).unwrap(), original);
    }
}

#[test]
fn startup_empty_journal_real_restore_and_rollback_interruptions_keep_first_errors() {
    for interruptions in [1, 2] {
        let _scope = RestoreFaultScope;
        RESTORE_INTERRUPTS.with(|slot| slot.set(interruptions));
        let sb = crate::test_support::Sandbox::new("startup-empty-journal-native-fault");
        Database::open(sb.paths.clone()).unwrap().close().unwrap();
        let original = fs::read(sb.paths.database_path()).unwrap();
        let journal = artifact(&sb.paths, "-journal");
        fs::write(&journal, []).unwrap();
        let installation = Arc::new(InstallationGuard::acquire(&sb.paths).unwrap());
        let startup = StartupControl::new(Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let result = recover_if_needed_cancellable(&sb.paths, &installation, &startup);
        match result {
            Err(LibraryError::Sql(rusqlite::Error::SqliteFailure(code, _)))
                if interruptions == 1 =>
            {
                assert_eq!(code.code, rusqlite::ErrorCode::OperationInterrupted);
            }
            Err(LibraryError::StartupCleanup(error)) if interruptions == 2 => {
                assert!(
                    matches!(error.primary.as_deref(), Some(LibraryError::Sql(rusqlite::Error::SqliteFailure(code, _))) if code.code == rusqlite::ErrorCode::OperationInterrupted)
                );
                assert!(
                    matches!(error.cleanup, rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::OperationInterrupted)
                );
            }
            other => panic!("expected actual SQLite interruption/cleanup cause: {other:?}"),
        }
        let metrics = RESTORE_METRICS.with(|slot| slot.borrow().as_ref().unwrap().clone());
        assert_eq!(metrics.open_files.load(Ordering::SeqCst), 0);
        assert_eq!(metrics.factory_names.load(Ordering::SeqCst), 0);
        assert_eq!(fs::read(sb.paths.database_path()).unwrap(), original);
        assert_eq!(fs::read(&journal).unwrap(), b"");
        let retry = StartupControl::new(Arc::new(std::sync::atomic::AtomicBool::new(false)));
        recover_if_needed_cancellable(&sb.paths, &installation, &retry).unwrap();
        assert!(!journal.exists());
        assert_eq!(fs::read(sb.paths.database_path()).unwrap(), original);
    }
}

#[test]
fn startup_empty_journal_malformed_companion_still_preserves_all_original_bytes() {
    let sb = crate::test_support::Sandbox::new("startup-invalid-journal-preserved");
    Database::open(sb.paths.clone()).unwrap().close().unwrap();
    let original = fs::read(sb.paths.database_path()).unwrap();
    let journal = artifact(&sb.paths, "-journal");
    let invalid = b"preserved invalid generated journal";
    fs::write(&journal, invalid).unwrap();
    assert!(matches!(
        Database::open(sb.paths.clone()),
        Err(LibraryError::RecoveryRequired)
    ));
    assert_eq!(fs::read(sb.paths.database_path()).unwrap(), original);
    assert_eq!(fs::read(journal).unwrap(), invalid);
}
