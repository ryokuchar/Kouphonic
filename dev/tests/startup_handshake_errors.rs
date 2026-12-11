// GPL-3.0-only. Real worker startup/owner/join boundary; generated installations.
use super::*;
use crate::test_support::Sandbox;

#[test]
fn startup_handshake_returned_sql_error_is_not_reported_as_panic() {
    let sandbox = Sandbox::new("startup-handshake-returned");
    let installation = Arc::new(InstallationGuard::acquire(&sandbox.paths).unwrap());
    let observer = Arc::downgrade(&installation);
    let caller = thread::current().id();
    let hook_entered = Arc::new(AtomicBool::new(false));
    let entered = hook_entered.clone();
    let result = LibraryWorker::start_owned_cancellable_inner(
        sandbox.paths.clone(),
        installation,
        Arc::new(AtomicBool::new(false)),
        move || {
            assert_ne!(thread::current().id(), caller);
            entered.store(true, Ordering::Release);
            Err(LibraryError::Sql(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR_READ),
                Some("Generated pre-reply revision read failure".into()),
            )))
        },
    );
    let Err(LibraryError::Sql(rusqlite::Error::SqliteFailure(code, message))) = result else {
        panic!("Expected original returned SQL error, not WorkerPanicked");
    };
    assert!(hook_entered.load(Ordering::Acquire));
    assert_eq!(code.extended_code, rusqlite::ffi::SQLITE_IOERR_READ);
    assert_eq!(
        message.as_deref(),
        Some("Generated pre-reply revision read failure")
    );
    assert!(
        observer.upgrade().is_none(),
        "original installation owner released"
    );
    LibraryWorker::start(sandbox.paths.clone())
        .unwrap()
        .shutdown()
        .unwrap();
}

#[test]
fn startup_handshake_actual_owner_panic_remains_worker_panicked() {
    let sandbox = Sandbox::new("startup-handshake-panic");
    let installation = Arc::new(InstallationGuard::acquire(&sandbox.paths).unwrap());
    let observer = Arc::downgrade(&installation);
    let result = LibraryWorker::start_owned_cancellable_inner(
        sandbox.paths.clone(),
        installation,
        Arc::new(AtomicBool::new(false)),
        || panic!("Generated actual pre-reply worker panic"),
    );
    assert!(matches!(result, Err(LibraryError::WorkerPanicked)));
    assert!(
        observer.upgrade().is_none(),
        "unwound installation owner released"
    );
    LibraryWorker::start(sandbox.paths.clone())
        .unwrap()
        .shutdown()
        .unwrap();
}

#[test]
fn startup_handshake_returned_cleanup_error_keeps_primary_and_rollback_causes() {
    let sandbox = Sandbox::new("startup-handshake-cleanup");
    let installation = Arc::new(InstallationGuard::acquire(&sandbox.paths).unwrap());
    let result = LibraryWorker::start_owned_cancellable_inner(
        sandbox.paths.clone(),
        installation,
        Arc::new(AtomicBool::new(false)),
        || {
            Err(LibraryError::StartupCleanup(StartupCleanupError {
                primary: Some(Box::new(LibraryError::InvalidSchema)),
                cleanup: rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_AUTH),
                    Some("Generated refused rollback".into()),
                ),
            }))
        },
    );
    let Err(error @ LibraryError::StartupCleanup(_)) = result else {
        panic!("Expected retained startup cleanup error");
    };
    let LibraryError::StartupCleanup(failure) = &error else {
        unreachable!()
    };
    assert!(matches!(
        failure.primary.as_deref(),
        Some(LibraryError::InvalidSchema)
    ));
    assert!(
        error
            .to_string()
            .contains(&LibraryError::InvalidSchema.to_string())
    );
    assert!(error.to_string().contains("Generated refused rollback"));
    assert!(matches!(
        &failure.cleanup,
        rusqlite::Error::SqliteFailure(code, _) if code.extended_code == rusqlite::ffi::SQLITE_AUTH
    ));
    LibraryWorker::start(sandbox.paths.clone())
        .unwrap()
        .shutdown()
        .unwrap();
}
