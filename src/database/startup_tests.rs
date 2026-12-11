use super::*;
use crate::test_support::Sandbox;
use std::{
    fs,
    sync::atomic::{AtomicBool, Ordering},
};
fn current_schema(paths: &AppPaths) {
    let db = Database::open(paths.clone()).unwrap();
    super::tests::seed(&db, 128).unwrap();
    db.c()
        .execute("UPDATE tracks SET artist=?1,album=?1", ["😀".repeat(256)])
        .unwrap();
    db.close().unwrap();
}
#[test]
fn parity_table_r2_startup_cancel_at_admission_and_transaction_phases_preserves_then_restarts() {
    for phase in [
        "before-paths",
        "before-admission",
        "admission",
        "integrity",
        "initialize",
    ] {
        let fixture = Sandbox::new("r2-startup-cancel");
        current_schema(&fixture.paths);
        let before = fs::read(fixture.paths.database_path()).unwrap();
        let cancel = StartupControl::new(Arc::new(AtomicBool::new(false)));
        let flag = cancel.cancelled.clone();
        let expected = phase.to_owned();
        *cancel.hook.lock().unwrap() = Some(Box::new(move |name| {
            if name == expected {
                flag.store(true, Ordering::Release);
            }
        }));
        let installation = Arc::new(InstallationGuard::acquire(&fixture.paths).unwrap());
        assert!(
            matches!(
                Database::open_owned_cancellable(fixture.paths.clone(), installation, cancel),
                Err(LibraryError::Closed)
            ),
            "{phase}"
        );
        assert_eq!(
            fs::read(fixture.paths.database_path()).unwrap(),
            before,
            "{phase}"
        );
        let db = Database::open(fixture.paths.clone()).unwrap();
        assert_eq!(
            db.c()
                .pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(
            db.count(&Query::new("", Direction::Ascending).unwrap())
                .unwrap(),
            128
        );
        db.close().unwrap();
        Database::open(fixture.paths.clone())
            .unwrap()
            .close()
            .unwrap();
    }
}
#[test]
fn parity_table_r2_native_integrity_read_cancel_is_observed_and_owners_release() {
    let fixture = Sandbox::new("r2-native-integrity-cancel");
    let db = Database::open(fixture.paths.clone()).unwrap();
    super::tests::seed(&db, 4096).unwrap();
    db.c()
        .execute(
            "UPDATE tracks SET title=?1,artist=?2",
            params!["a".repeat(2000), "😀".repeat(250)],
        )
        .unwrap();
    db.close().unwrap();
    let before = fs::read(fixture.paths.database_path()).unwrap();
    let cancel = StartupControl::new(Arc::new(AtomicBool::new(false)));
    let flag = cancel.cancelled.clone();
    let armed = AtomicBool::new(false);
    let observed = Arc::new(AtomicBool::new(false));
    let read_seen = observed.clone();
    *cancel.hook.lock().unwrap() = Some(Box::new(move |phase| {
        if phase == "integrity" {
            armed.store(true, Ordering::Release);
        } else if phase == "startup-read" && armed.load(Ordering::Acquire) {
            read_seen.store(true, Ordering::Release);
            flag.store(true, Ordering::Release);
        }
    }));
    let t = std::time::Instant::now();
    let ownership = Arc::new(InstallationGuard::acquire(&fixture.paths).unwrap());
    assert!(matches!(
        Database::open_owned_cancellable(fixture.paths.clone(), ownership, cancel),
        Err(LibraryError::Closed)
    ));
    assert!(observed.load(Ordering::Acquire));
    assert!(t.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(fs::read(fixture.paths.database_path()).unwrap(), before);
    Database::open(fixture.paths.clone())
        .unwrap()
        .close()
        .unwrap();
}
#[test]
fn parity_table_r2_admission_gate_forbids_native_writes_truncation_preallocation_and_sql() {
    let fixture = Sandbox::new("r2-write-gate");
    Database::open(fixture.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    let before = fs::read(fixture.paths.database_path()).unwrap();
    let cancel = StartupControl::new(Arc::new(AtomicBool::new(false)));
    let db = Database::connect_startup(&fixture.paths, OpenFlags::SQLITE_OPEN_READ_WRITE, cancel)
        .unwrap();
    db.configure_runtime().unwrap();
    assert!(db.c().execute_batch("PRAGMA user_version=99").is_err());
    assert!(db.c().execute_batch("CREATE TABLE forbidden(x)").is_err());
    unsafe {
        let mut file: *mut rusqlite::ffi::sqlite3_file = std::ptr::null_mut();
        assert_eq!(
            rusqlite::ffi::sqlite3_file_control(
                db.c().handle(),
                c"main".as_ptr(),
                rusqlite::ffi::SQLITE_FCNTL_FILE_POINTER,
                (&mut file as *mut *mut rusqlite::ffi::sqlite3_file).cast()
            ),
            rusqlite::ffi::SQLITE_OK
        );
        let methods = &*(*file).pMethods;
        let bytes = [0u8; 16];
        assert_eq!(
            methods.xWrite.unwrap()(file, bytes.as_ptr().cast(), 16, 0),
            rusqlite::ffi::SQLITE_READONLY
        );
        assert_eq!(
            methods.xTruncate.unwrap()(file, 0),
            rusqlite::ffi::SQLITE_READONLY
        );
        let mut hint = 1_000_000i64;
        assert_eq!(
            rusqlite::ffi::sqlite3_file_control(
                db.c().handle(),
                c"main".as_ptr(),
                rusqlite::ffi::SQLITE_FCNTL_SIZE_HINT,
                (&mut hint as *mut i64).cast()
            ),
            rusqlite::ffi::SQLITE_READONLY
        );
    }
    let metrics = db.vfs_metrics();
    db.close().unwrap();
    assert_eq!(metrics.open_files.load(Ordering::Acquire), 0);
    assert_eq!(metrics.factory_names.load(Ordering::Acquire), 0);
    assert_eq!(fs::read(fixture.paths.database_path()).unwrap(), before);
    Database::open(fixture.paths.clone())
        .unwrap()
        .close()
        .unwrap();
}
#[test]
fn parity_table_r2_admission_exclusive_handle_blocks_raw_writers_and_replacement() {
    let fixture = Sandbox::new("r2-admission-pin");
    Database::open(fixture.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    let before = fs::read(fixture.paths.database_path()).unwrap();
    let cancel = StartupControl::new(Arc::new(AtomicBool::new(false)));
    let path = fixture.paths.database_path().to_owned();
    let observed = Arc::new(AtomicBool::new(false));
    let seen = observed.clone();
    *cancel.hook.lock().unwrap() = Some(Box::new(move |phase| {
        if phase == "admission" {
            let raw = Connection::open(&path).unwrap();
            sort_keys::register(&raw).unwrap();
            raw.busy_timeout(std::time::Duration::ZERO).unwrap();
            assert!(
                matches!(raw.execute_batch("BEGIN IMMEDIATE"),Err(rusqlite::Error::SqliteFailure(code,_)) if matches!(code.code,rusqlite::ErrorCode::DatabaseBusy|rusqlite::ErrorCode::DatabaseLocked))
            );
            let error = fs::rename(&path, path.with_extension("replacement")).unwrap_err();
            assert_eq!(error.raw_os_error(), Some(32));
            seen.store(true, Ordering::Release);
        }
    }));
    let ownership = Arc::new(InstallationGuard::acquire(&fixture.paths).unwrap());
    let db = Database::open_owned_cancellable(fixture.paths.clone(), ownership, cancel).unwrap();
    db.close().unwrap();
    assert!(observed.load(Ordering::Acquire));
    assert_eq!(fs::read(fixture.paths.database_path()).unwrap(), before);
}

#[test]
fn parity_table_r2_empty_create_cancellation_rolls_back_and_restarts() {
    for expected in ["create-schema", "create-before-commit"] {
        let fixture = Sandbox::new("r2-create-cancel");
        let cancel = StartupControl::new(Arc::new(AtomicBool::new(false)));
        let flag = cancel.cancelled.clone();
        *cancel.hook.lock().unwrap() = Some(Box::new(move |name| {
            if name == expected {
                flag.store(true, Ordering::Release);
            }
        }));
        let owner = Arc::new(InstallationGuard::acquire(&fixture.paths).unwrap());
        assert!(matches!(
            Database::open_owned_cancellable(fixture.paths.clone(), owner, cancel),
            Err(LibraryError::Closed)
        ));
        assert_eq!(
            fs::metadata(fixture.paths.database_path()).unwrap().len(),
            0
        );
        Database::open(fixture.paths.clone())
            .unwrap()
            .close()
            .unwrap();
    }
}
#[test]
fn parity_table_r2_clean_wal_header_remains_admissible_without_stale_companions() {
    let fixture = Sandbox::new("r2-clean-wal");
    Database::open(fixture.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    let c = Connection::open(fixture.paths.database_path()).unwrap();
    let mode: String = c
        .pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    drop(c);
    let bytes = fs::read(fixture.paths.database_path()).unwrap();
    assert_eq!(&bytes[18..20], &[2, 2]);
    Database::open(fixture.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    let bytes = fs::read(fixture.paths.database_path()).unwrap();
    assert_eq!(&bytes[18..20], &[1, 1]);
}

#[test]
fn current_existing_schema_has_no_migration_phases() {
    let fixture = Sandbox::new("no-migration-phases");
    current_schema(&fixture.paths);
    let control = StartupControl::new(Arc::new(AtomicBool::new(false)));
    *control.hook.lock().unwrap() = Some(Box::new(|phase| assert!(!phase.contains("migration"))));
    let owner = Arc::new(InstallationGuard::acquire(&fixture.paths).unwrap());
    Database::open_owned_cancellable(fixture.paths.clone(), owner, control)
        .unwrap()
        .close()
        .unwrap();
}
