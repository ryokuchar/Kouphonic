//! Generated connection-lifetime and transaction controls. No worker or media I/O.
use super::*;
use crate::test_support::Sandbox;
use rusqlite::{ffi, hooks::{AuthAction, AuthContext, Authorization, TransactionOperation}};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn statement_memory(db: &Database) -> (usize, i32) {
    let mut bytes = 0;
    let mut high = 0;
    let mut count = 0;
    // Test-only observation on the sole owning thread. No statement is executed,
    // finalized or allowed to escape while these native pointers are borrowed.
    unsafe {
        assert_eq!(ffi::sqlite3_db_status(db.c().handle(), ffi::SQLITE_DBSTATUS_STMT_USED,
            &mut bytes, &mut high, 0), ffi::SQLITE_OK);
        let mut statement = ffi::sqlite3_next_stmt(db.c().handle(), std::ptr::null_mut());
        while !statement.is_null() {
            count += 1;
            assert_eq!(ffi::sqlite3_stmt_busy(statement), 0);
            statement = ffi::sqlite3_next_stmt(db.c().handle(), statement);
        }
    }
    (count, bytes)
}

fn cache_status(db: &Database, operation: i32) -> i32 {
    let mut current = 0;
    let mut high = 0;
    // The original connection remains exclusively owned by this test thread.
    assert_eq!(unsafe {
        ffi::sqlite3_db_status(db.c().handle(), operation, &mut current, &mut high, 0)
    }, ffi::SQLITE_OK);
    current
}

#[test]
fn connection_cache_ready_releases_validation_pages_but_preserves_warm_runtime_cache() {
    const TRACKS: usize = 20_000;
    let sandbox = Sandbox::new("connection-cache-validation-pages");
    let seed = Database::open(sandbox.paths.clone()).unwrap();
    tests::seed(&seed, TRACKS).unwrap();
    seed.close().unwrap();
    let mut db = Database::open(sandbox.paths.clone()).unwrap();
    db.install_field_registry(&crate::settings::Settings::default()).unwrap();
    db.maintenance_view().unwrap();
    let image = std::fs::read(db.paths.database_path()).unwrap();
    let metrics = db.vfs_metrics();
    let files = metrics.open_files.load(Ordering::Relaxed);
    let before = cache_status(&db, ffi::SQLITE_DBSTATUS_CACHE_USED);
    db.finish_startup();
    let ready = cache_status(&db, ffi::SQLITE_DBSTATUS_CACHE_USED);
    assert!(db.c().is_autocommit());
    assert_eq!(std::fs::read(db.paths.database_path()).unwrap(), image);
    assert_eq!(metrics.open_files.load(Ordering::Relaxed), files);
    assert!(InstallationGuard::acquire(&sandbox.paths).is_err());
    // Follow the production worker's startup scratch retirement, then warm an
    // ordinary query. Runtime pages and compiled SQL must survive repeated Ready.
    db.abandon_membership_draft().unwrap();
    db.abandon_selection_scratch().unwrap();
    db.abandon_playlist_scratch().unwrap();
    let query = Query::new("", Direction::Ascending).unwrap();
    assert_eq!(db.count(&query).unwrap(), TRACKS as u64);
    let warm = cache_status(&db, ffi::SQLITE_DBSTATUS_CACHE_USED);
    let statements = statement_memory(&db);
    let misses = cache_status(&db, ffi::SQLITE_DBSTATUS_CACHE_MISS);
    db.finish_startup();
    assert_eq!(cache_status(&db, ffi::SQLITE_DBSTATUS_CACHE_USED), warm);
    assert_eq!(statement_memory(&db), statements);
    assert_eq!(db.count(&query).unwrap(), TRACKS as u64);
    assert_eq!(cache_status(&db, ffi::SQLITE_DBSTATUS_CACHE_MISS), misses);
    println!("CONNECTION_CACHE_PAGES tracks={TRACKS} before={before} ready={ready} warm={warm} warm_repeat_misses=0");
    db.close().unwrap();
    assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
    assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
    assert!(before > 512 * 1024, "fixture must actually populate admission's cache");
    assert!(ready < before / 2, "Ready must release validation-only pages");
}

#[test]
fn connection_cache_ready_preserves_temporary_file_and_preexisting_transaction_owners() {
    for active in [false, true] {
        let sandbox = Sandbox::new("connection-cache-temp-owner");
        let mut db = Database::open(sandbox.paths.clone()).unwrap();
        let metrics = db.vfs_metrics();
        let text = "曲😀".repeat(256);
        db.c().execute_batch("CREATE TEMP TABLE cache_lifetime(id INTEGER PRIMARY KEY, value TEXT NOT NULL)").unwrap();
        db.c().execute("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<2048) INSERT INTO cache_lifetime SELECT i,?1 FROM n", [&text]).unwrap();
        let files = metrics.open_files.load(Ordering::Relaxed);
        let names = metrics.factory_names.load(Ordering::Relaxed);
        assert!(names > 0, "fixture must exercise a real VFS temporary filename");
        let revision = db.revision().unwrap();
        let image = std::fs::read(db.paths.database_path()).unwrap();
        if active {
            db.c().execute_batch("BEGIN; UPDATE library_state SET revision=revision+1 WHERE singleton=1").unwrap();
        }
        let before = cache_status(&db, ffi::SQLITE_DBSTATUS_CACHE_USED);
        db.finish_startup();
        let ready = cache_status(&db, ffi::SQLITE_DBSTATUS_CACHE_USED);
        assert_eq!(db.c().is_autocommit(), !active);
        if active {
            assert_eq!(ready, before, "an existing transaction must skip allocation retirement");
        }
        assert_eq!(metrics.open_files.load(Ordering::Relaxed), files);
        assert_eq!(metrics.factory_names.load(Ordering::Relaxed), names);
        let rows: (i64, i64) = db.c().query_row("SELECT count(*),sum(length(CAST(value AS BLOB))) FROM cache_lifetime", [], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(rows, (2048, (2048 * text.len()) as i64));
        {
            let mut statement = db.c().prepare("SELECT id,value FROM cache_lifetime ORDER BY id").unwrap();
            let mut values = statement.query([]).unwrap();
            for expected_id in 1_i64..=2048 {
                let row = values.next().unwrap().expect("every original temporary row must remain");
                assert_eq!(row.get::<_, i64>(0).unwrap(), expected_id);
                assert_eq!(row.get_ref(1).unwrap(), ValueRef::Text(text.as_bytes()));
            }
            assert!(values.next().unwrap().is_none(), "no additional temporary rows may appear");
        }
        assert_eq!(db.revision().unwrap(), revision + u64::from(active));
        if active { db.c().execute_batch("ROLLBACK").unwrap(); }
        assert!(db.c().is_autocommit());
        assert_eq!(db.revision().unwrap(), revision);
        assert_eq!(std::fs::read(db.paths.database_path()).unwrap(), image);
        println!("CONNECTION_CACHE_TEMP active={active} before={before} ready={ready} retained_names={names} preserved_rows={} exact_ordered_id_value_checks=2048", rows.0);
        db.close().unwrap();
        assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
        assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
        assert_eq!(std::fs::read_dir(sandbox.paths.sqlite_temp_dir()).unwrap().count(), 0);
    }
}

#[test]
fn connection_cache_ready_releases_admission_statements_and_original_startup_owner() {
    let mut observations = Vec::new();
    // Both newly initialized and existing DB14 owners follow the actual Ready
    // sequence: mirror install, maintenance view, finish_startup.
    for populated in [false, true] {
        let sandbox = Sandbox::new("connection-cache-ready");
        if populated {
            use crate::library_fields::{FieldRegistry, FieldSnapshot, SelectedField};
            let db = Database::open(sandbox.paths.clone()).unwrap();
            tests::seed(&db, 1).unwrap();
            db.c().execute("UPDATE tracks SET file_bytes=1,modified_ns=1", []).unwrap();
            db.install_field_registry(&crate::settings::Settings::default()).unwrap();
            db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) VALUES(1,1,1,2)", []).unwrap();
            let mapping = FieldRegistry::default();
            let snapshot = FieldSnapshot {
                fields: mapping.fields.iter().map(|f| SelectedField { id: f.id, values: Vec::new() }).collect(),
                mapping: mapping.clone(), adapter: "connection-cache/1".into(),
            };
            db.runtime_transaction(|tx| fields::replace_snapshot(tx, TrackId::new(1)?, &snapshot,
                &serde_json::to_vec(&mapping).unwrap())).unwrap();
            db.close().unwrap();
        }
        let mut db = Database::open(sandbox.paths.clone()).unwrap();
        db.install_field_registry(&crate::settings::Settings::default()).unwrap();
        db.maintenance_view().unwrap();
        let startup = Arc::downgrade(db.startup.as_ref().unwrap());
        let metrics = db.vfs_metrics();
        let files = metrics.open_files.load(Ordering::Relaxed);
        let names = metrics.factory_names.load(Ordering::Relaxed);
        let image = std::fs::read(db.paths.database_path()).unwrap();
        let before = statement_memory(&db);
        if populated { assert!(before.0 > 0 && before.1 > 0); }
        db.finish_startup();
        let after = statement_memory(&db);
        let startup_alive = startup.upgrade().is_some();
        println!("CONNECTION_CACHE_READY populated={populated} before={before:?} after={after:?} startup_alive={startup_alive}");
        observations.push((after, startup_alive));
        assert!(db.c().is_autocommit());
        assert_eq!(std::fs::read(db.paths.database_path()).unwrap(), image);
        assert_eq!(metrics.open_files.load(Ordering::Relaxed), files);
        assert_eq!(metrics.factory_names.load(Ordering::Relaxed), names);
        assert!(InstallationGuard::acquire(&sandbox.paths).is_err());
        db.close().unwrap();
        assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
        assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
        drop(InstallationGuard::acquire(&sandbox.paths).unwrap());
    }
    for (after, startup_alive) in observations {
        assert_eq!(after, (0, 0), "admission SQL must not occupy the runtime cache");
        assert!(!startup_alive, "the old progress closure must release its owner at Ready");
    }
}

#[test]
fn connection_cache_commit_compiles_once_and_ready_is_idempotent_for_runtime_owners() {
    let sandbox = Sandbox::new("connection-cache-commit");
    let mut db = Database::open(sandbox.paths.clone()).unwrap();
    db.finish_startup();
    db.c().flush_prepared_statement_cache();
    let commits = Arc::new(AtomicUsize::new(0));
    let count = commits.clone();
    db.c().authorizer(Some(move |context: AuthContext<'_>| {
        if matches!(context.action, AuthAction::Transaction { operation: TransactionOperation::Unknown }) {
            count.fetch_add(1, Ordering::Relaxed);
        }
        Authorization::Allow
    }));
    let original = db.revision().unwrap();
    for _ in 0..32 {
        db.runtime_transaction(|tx| {
            tx.execute("UPDATE library_state SET revision=revision+1 WHERE singleton=1", [])?;
            Ok(())
        }).unwrap();
    }
    let compiled = commits.load(Ordering::Relaxed);
    println!("CONNECTION_CACHE_COMMIT transactions=32 commit_compilations={compiled} retained={:?}", statement_memory(&db));
    assert_eq!(compiled, 1, "the same transaction-control SQL should be reused");
    assert_eq!(db.revision().unwrap(), original + 32);
    let before = statement_memory(&db);
    let callbacks = Arc::new(AtomicUsize::new(0));
    let called = callbacks.clone();
    db.set_cancellation(move || { called.fetch_add(1, Ordering::Relaxed); false });
    db.finish_startup();
    assert_eq!(statement_memory(&db), before, "repeated Ready must preserve runtime cache");
    let sum: i64 = db.c().query_row("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<2000) SELECT sum(x) FROM n", [], |r| r.get(0)).unwrap();
    assert_eq!(sum, 2_001_000);
    assert!(callbacks.load(Ordering::Relaxed) > 0, "repeated Ready must preserve runtime cancellation");
    db.c().authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    db.close().unwrap();
    let reopened = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(reopened.revision().unwrap(), original + 32);
    reopened.close().unwrap();
}

#[test]
fn connection_cache_warm_commit_refusal_and_operation_failure_preserve_original_transaction() {
    let sandbox = Sandbox::new("connection-cache-rollback");
    let mut db = Database::open(sandbox.paths.clone()).unwrap();
    db.finish_startup();
    let denied = Arc::new(AtomicBool::new(false));
    let deny = denied.clone();
    db.c().commit_hook(Some(move || deny.load(Ordering::Relaxed)));
    let update = |tx: &rusqlite::Transaction<'_>| -> Result<(), LibraryError> {
        tx.execute("UPDATE library_state SET revision=revision+1 WHERE singleton=1", [])?;
        Ok(())
    };
    db.runtime_transaction(update).unwrap();
    let revision = db.revision().unwrap();
    let image = std::fs::read(db.paths.database_path()).unwrap();
    denied.store(true, Ordering::Relaxed);
    assert!(matches!(db.runtime_transaction(update), Err(LibraryError::Sql(_))));
    assert!(db.c().is_autocommit());
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(std::fs::read(db.paths.database_path()).unwrap(), image);
    denied.store(false, Ordering::Relaxed);
    let result: Result<(), LibraryError> = db.runtime_transaction(|tx| {
        update(tx)?;
        Err(LibraryError::InvalidImport)
    });
    assert!(matches!(result, Err(LibraryError::InvalidImport)));
    assert!(db.c().is_autocommit());
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(std::fs::read(db.paths.database_path()).unwrap(), image);
    db.runtime_transaction(update).unwrap();
    assert_eq!(db.revision().unwrap(), revision + 1);
    let metrics = db.vfs_metrics();
    db.close().unwrap();
    assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
    assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
    let reopened = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(reopened.revision().unwrap(), revision + 1);
    reopened.close().unwrap();
}

#[test]
fn connection_cache_clears_bound_payloads_and_closes_with_cached_statements() {
    let sandbox = Sandbox::new("connection-cache-bindings");
    let mut db = Database::open(sandbox.paths.clone()).unwrap();
    db.finish_startup();
    let text = "曲😀".repeat(4096);
    let blob = vec![0xa5u8; 48 * 1024];
    let sizes: (usize, usize) = db.c().prepare_cached("SELECT length(CAST(?1 AS BLOB)),length(?2)").unwrap()
        .query_row(params![text, blob], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(sizes, (text.len(), blob.len()));
    // Inspect exact expanded SQL after the CachedStatement has returned. Values
    // must be unbound, independently of caller payload drop or cache eviction.
    unsafe {
        let statement = ffi::sqlite3_next_stmt(db.c().handle(), std::ptr::null_mut());
        assert!(!statement.is_null());
        assert_eq!(ffi::sqlite3_bind_parameter_count(statement), 2);
        let expanded = ffi::sqlite3_expanded_sql(statement);
        assert!(!expanded.is_null());
        let sql = std::ffi::CStr::from_ptr(expanded).to_bytes().to_vec();
        ffi::sqlite3_free(expanded.cast());
        assert_eq!(sql, b"SELECT length(CAST(NULL AS BLOB)),length(NULL)");
    }
    drop((text, blob));
    let metrics = db.vfs_metrics();
    assert!(statement_memory(&db).0 > 0);
    db.close().unwrap();
    assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
    assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
    Database::open(sandbox.paths.clone()).unwrap().close().unwrap();
}
