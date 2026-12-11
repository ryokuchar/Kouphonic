//! Real SQLite startup work accounting on generated installation-local data.
use super::*;
use crate::test_support::Sandbox;

fn integrity_case(action: impl FnOnce(&Database, &Arc<StartupControl>)) {
    let sandbox = Sandbox::new("startup-review-integrity");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    super::super::tests::seed(&db, 1000).unwrap();
    db.close().unwrap();
    let before = std::fs::read(sandbox.paths.database_path()).unwrap();
    let startup = StartupControl::new(Arc::new(AtomicBool::new(false)));
    let db = Database::connect_startup(
        &sandbox.paths,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
        startup.clone(),
    )
    .unwrap();
    db.configure_runtime().unwrap();
    let metrics = db.vfs_metrics();
    action(&db, &startup);
    db.close().unwrap();
    assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
    assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
    assert_eq!(
        std::fs::read(sandbox.paths.database_path()).unwrap(),
        before
    );
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    assert_eq!(
        std::fs::read(sandbox.paths.database_path()).unwrap(),
        before
    );
}

#[test]
fn startup_review_integrity_charges_the_shared_startup_budget() {
    integrity_case(|db, startup| {
        startup
            .callbacks
            .store(MAX_STARTUP_PROGRESS_CALLBACKS - 1, Ordering::Relaxed);
        let result = db.check_integrity_with_budget(MAX_STARTUP_PROGRESS_CALLBACKS);
        assert!(
            matches!(result, Err(LibraryError::ValidationLimit)),
            "{result:?}"
        );
        assert_eq!(
            startup.callbacks.load(Ordering::Relaxed),
            MAX_STARTUP_PROGRESS_CALLBACKS
        );
        assert!(!startup.cancelled.load(Ordering::Acquire));
    });
}

#[test]
fn startup_review_integrity_preserves_the_shared_limit_error() {
    integrity_case(|db, startup| {
        let owner = Arc::downgrade(startup);
        *startup.hook.lock().unwrap() = Some(Box::new(move |phase| {
            if phase == "integrity-progress" {
                owner
                    .upgrade()
                    .unwrap()
                    .callbacks
                    .store(MAX_STARTUP_PROGRESS_CALLBACKS, Ordering::Relaxed);
            }
        }));
        let result = db.check_integrity_with_budget(MAX_STARTUP_PROGRESS_CALLBACKS);
        assert!(
            matches!(result, Err(LibraryError::ValidationLimit)),
            "{result:?}"
        );
        assert!(!startup.cancelled.load(Ordering::Acquire));
    });
}

#[test]
fn startup_review_integrity_restores_the_shared_hook_after_a_local_limit() {
    integrity_case(|db, startup| {
        let before = startup.callbacks.load(Ordering::Relaxed);
        assert!(matches!(
            db.check_integrity_with_budget(1),
            Err(LibraryError::ValidationLimit)
        ));
        assert_eq!(startup.callbacks.load(Ordering::Relaxed), before + 1);
        startup
            .callbacks
            .store(MAX_STARTUP_PROGRESS_CALLBACKS - 1, Ordering::Relaxed);
        // This ordinary SQL must use the restored startup callback, with the
        // same cumulative counter and original limit cause.
        assert!(
            db.count(&Query::new("", Direction::Ascending).unwrap())
                .is_err()
        );
        assert!(matches!(
            startup.check(),
            Err(LibraryError::ValidationLimit)
        ));
    });
}

#[test]
fn startup_review_integrity_cancellation_keeps_precedence_over_the_budget() {
    integrity_case(|db, startup| {
        startup
            .callbacks
            .store(MAX_STARTUP_PROGRESS_CALLBACKS - 1, Ordering::Relaxed);
        let cancel = startup.cancelled.clone();
        *startup.hook.lock().unwrap() = Some(Box::new(move |phase| {
            if phase == "integrity-progress" {
                cancel.store(true, Ordering::Release);
            }
        }));
        assert!(matches!(
            db.check_integrity_with_budget(MAX_STARTUP_PROGRESS_CALLBACKS),
            Err(LibraryError::Closed)
        ));
    });
}
