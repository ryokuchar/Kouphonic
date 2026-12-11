//! Bounded real-SQLite startup cleanup failures; no endpoint or user data.
use super::*;
use crate::test_support::Sandbox;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
use std::{
    error::Error,
    fs,
    sync::atomic::{AtomicBool, Ordering},
};

fn deny_rollback(c: &Connection) {
    c.authorizer(Some(|context: AuthContext<'_>| match context.action {
        AuthAction::Transaction {
            operation: TransactionOperation::Rollback,
        } => Authorization::Deny,
        _ => Authorization::Allow,
    }));
}

#[test]
fn startup_review_schema_creation_does_not_retry_a_refused_rollback() {
    use std::sync::atomic::AtomicUsize;
    let sandbox = Sandbox::new("startup-review-schema-rollback");
    let db = Database::connect(
        &sandbox.paths,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )
    .unwrap();
    db.configure_runtime().unwrap();
    let before = fs::read(sandbox.paths.database_path()).unwrap();
    let metrics = db.vfs_metrics();
    let rollbacks = Arc::new(AtomicUsize::new(0));
    let observed = rollbacks.clone();
    db.c()
        .authorizer(Some(move |context: AuthContext<'_>| match context.action {
            AuthAction::CreateTable { .. } => Authorization::Deny,
            AuthAction::Transaction {
                operation: TransactionOperation::Rollback,
            } => {
                observed.fetch_add(1, Ordering::Relaxed);
                Authorization::Deny
            }
            _ => Authorization::Allow,
        }));
    let error = create_schema(db.c()).unwrap_err();
    let attempts = rollbacks.load(Ordering::Relaxed);
    assert!(
        !db.c().is_autocommit(),
        "refused cleanup remains owned until close"
    );
    db.close().unwrap();
    assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
    assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
    assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
    assert_pair(&error, error.source().unwrap().to_string().as_str());
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    assert_eq!(attempts, 1, "a consumed rollback must not retry in Drop");
}

fn assert_pair(error: &LibraryError, expected_primary: &str) {
    let LibraryError::StartupCleanup(failure) = error else {
        panic!("expected retained startup cleanup failure: {error:?}");
    };
    let primary = failure.primary.as_ref().expect("original operation cause");
    assert_eq!(primary.to_string(), expected_primary);
    assert!(error.to_string().contains(expected_primary));
    assert!(error.to_string().contains(&failure.cleanup.to_string()));
    assert_eq!(error.source().unwrap().to_string(), expected_primary);
    assert!(matches!(
        failure.cleanup,
        rusqlite::Error::SqliteFailure(..)
    ));
}

#[test]
fn admission_and_rollback_failures_survive_cancellation_and_close() {
    for cancelled in [false, true] {
        let sandbox = Sandbox::new("startup-cleanup-pair");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        db.c().pragma_update(None, "user_version", 99).unwrap();
        let before = fs::read(sandbox.paths.database_path()).unwrap();
        let metrics = db.vfs.as_ref().unwrap().metrics();
        db.c().execute_batch("BEGIN EXCLUSIVE").unwrap();
        let primary = db.validate_schema().unwrap_err();
        assert!(matches!(primary, LibraryError::InvalidSchema));
        let text = primary.to_string();
        deny_rollback(db.c());
        let startup = StartupControl::new(Arc::new(AtomicBool::new(cancelled)));
        let error = db
            .reject_startup_validation(primary, &startup)
            .normalize_startup_cancellation(cancelled);
        assert_pair(&error, &text);
        assert!(!db.c().is_autocommit(), "rollback really was refused");
        db.close().unwrap();
        assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
        assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
        assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
        // Original ownership and connection/VFS teardown completed, even though
        // the still-unsupported schema remains refused on the next admission.
        let guard = InstallationGuard::acquire(&sandbox.paths).unwrap();
        drop(guard);
        assert!(matches!(
            Database::open(sandbox.paths.clone()),
            Err(LibraryError::InvalidSchema)
        ));
        assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
    }
}

#[test]
fn successful_admission_rollback_keeps_existing_cancellation_normalization() {
    for cancelled in [false, true] {
        let sandbox = Sandbox::new("startup-cleanup-success");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        db.c().execute_batch("BEGIN EXCLUSIVE").unwrap();
        let startup = StartupControl::new(Arc::new(AtomicBool::new(cancelled)));
        let error = db.reject_startup_validation(LibraryError::InvalidSchema, &startup);
        assert!(db.c().is_autocommit());
        assert!(if cancelled {
            matches!(error, LibraryError::Closed)
        } else {
            matches!(error, LibraryError::InvalidSchema)
        });
        assert!(matches!(
            LibraryError::InvalidSchema.normalize_startup_cancellation(true),
            LibraryError::Closed
        ));
        db.close().unwrap();
    }
}

#[test]
fn existing_admission_operation_and_rollback_failure_keep_both_causes() {
    let sandbox = Sandbox::new("startup-operation-cleanup");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let before = fs::read(sandbox.paths.database_path()).unwrap();
    db.c().execute_batch("BEGIN EXCLUSIVE").unwrap();
    deny_rollback(db.c());
    let control = StartupControl::new(Arc::new(AtomicBool::new(false)));
    let primary = LibraryError::Io(std::io::Error::other(
        "Injected admission operation failure",
    ));
    let text = primary.to_string();
    let error = db.reject_startup_validation(primary, &control);
    assert_pair(&error, &text);
    db.close().unwrap();
    assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
}
#[test]
fn schema_creation_failure_pair_and_commit_only_cause_are_distinct() {
    for deny_create in [true, false] {
        let sandbox = Sandbox::new("startup-create-cleanup");
        let db = Database::connect(
            &sandbox.paths,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .unwrap();
        db.vfs.as_ref().unwrap().admit();
        db.configure_runtime().unwrap();
        db.c()
            .authorizer(Some(move |context: AuthContext<'_>| match context.action {
                AuthAction::CreateTable { .. } if deny_create => Authorization::Deny,
                AuthAction::Transaction {
                    operation: TransactionOperation::Rollback,
                } if deny_create => Authorization::Deny,
                // Pinned rusqlite 0.37 exposes SQLite COMMIT as Unknown.
                AuthAction::Transaction {
                    operation: TransactionOperation::Unknown,
                } if !deny_create => Authorization::Deny,
                _ => Authorization::Allow,
            }));
        let error = create_schema(db.c())
            .unwrap_err()
            .normalize_startup_cancellation(true);
        let LibraryError::StartupCleanup(failure) = &error else {
            panic!("{error:?}");
        };
        if deny_create {
            let text = failure.primary.as_ref().unwrap().to_string();
            assert_pair(&error, &text);
        } else {
            assert!(failure.primary.is_none());
            assert_eq!(
                error.source().unwrap().to_string(),
                failure.cleanup.to_string()
            );
        }
        db.close().unwrap();
        Database::open(sandbox.paths.clone())
            .unwrap()
            .close()
            .unwrap();
    }
}
