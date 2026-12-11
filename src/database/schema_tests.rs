use super::*;
use crate::{query::Direction, test_support::Sandbox, worker::LibraryWorker};
use std::fs;

fn altered_schema(paths: &AppPaths, change: impl Fn(&str) -> String) {
    let c = Connection::open(paths.database_path()).unwrap();
    super::sort_keys::register(&c).unwrap();
    for object in &SCHEMA_OBJECTS {
        if !object.name.starts_with("sqlite_") {
            c.execute_batch(&change(if object.name == "tracks" {
                INDEXED_TRACKS_SQL
            } else {
                object.sql.unwrap()
            }))
            .unwrap();
        }
    }
    c.execute("INSERT INTO library_state VALUES(1,0)", [])
        .unwrap();
    c.execute("INSERT INTO collection_state VALUES(1,0,0,0,NULL,0)", [])
        .unwrap();
    c.pragma_update(None, "application_id", APPLICATION_ID)
        .unwrap();
    c.pragma_update(None, "user_version", SCHEMA_VERSION)
        .unwrap();
    c.close().unwrap();
}

fn files(paths: &AppPaths) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(paths.data_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn matching_ids_do_not_admit_altered_logical_schema_or_modify_bytes() {
    let changes = [
        ("missing-column", " modified_ns INTEGER,", ""),
        (
            "removed-unique",
            "path_key BLOB NOT NULL UNIQUE",
            "path_key BLOB NOT NULL",
        ),
        (
            "removed-bound",
            " CHECK(length(CAST(title AS BLOB))<=65536)",
            "",
        ),
        ("removed-autoincrement", " AUTOINCREMENT", ""),
        ("removed-strict", " STRICT", ""),
        (
            "changed-collation",
            "sort_key TEXT NOT NULL",
            "sort_key TEXT COLLATE NOCASE NOT NULL",
        ),
        (
            "removed-foreign-key",
            " REFERENCES sources(id) ON DELETE CASCADE",
            "",
        ),
        (
            "changed-type",
            "duration_frames INTEGER",
            "duration_frames TEXT",
        ),
    ];
    for (label, from, to) in changes {
        let sandbox = Sandbox::new(label);
        altered_schema(&sandbox.paths, |sql| sql.replace(from, to));
        assert_schema_rejected(&sandbox.paths);
    }
}

#[test]
fn missing_tables_indexes_state_and_unrecognized_objects_are_preserved() {
    for sql in [
        "DROP TABLE sources",
        "DROP TABLE tracks",
        "DROP TABLE library_state",
        "DROP INDEX tracks_visible_sort",
        "DROP INDEX memberships_scan",
        "DELETE FROM library_state",
        "CREATE TABLE unrecognized(value TEXT)",
        "CREATE TRIGGER unrecognized AFTER INSERT ON tracks BEGIN SELECT 1; END",
    ] {
        let sandbox = Sandbox::new("schema-object");
        altered_schema(&sandbox.paths, str::to_owned);
        let c = Connection::open(sandbox.paths.database_path()).unwrap();
        super::sort_keys::register(&c).unwrap();
        c.execute_batch(sql).unwrap();
        c.close().unwrap();
        assert_schema_rejected(&sandbox.paths);
    }
}

#[test]
fn altered_genuine_wal_schema_is_rejected_without_new_companions() {
    for sql in [
        "DROP TABLE sources",
        "DROP INDEX tracks_visible_sort",
        "DROP INDEX memberships_scan",
    ] {
        let sandbox = Sandbox::new("altered-wal");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        db.c().execute_batch(sql).unwrap();
        db.close().unwrap();
        assert_schema_rejected(&sandbox.paths);
    }
}

fn assert_schema_rejected(paths: &AppPaths) {
    let before = fs::read(paths.database_path()).unwrap();
    let before_files = files(paths);
    let validation = Database::connect(paths, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let metrics = validation.vfs_metrics();
    validation.configure_runtime().unwrap();
    assert!(validation.c().is_readonly("main").unwrap());
    assert!(matches!(
        validation.validate_schema(),
        Err(LibraryError::InvalidSchema)
    ));
    validation.close().unwrap();
    assert_eq!(
        metrics
            .open_files
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    assert_eq!(
        metrics
            .factory_names
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    assert!(matches!(
        Database::open(paths.clone()),
        Err(LibraryError::InvalidSchema)
    ));
    assert_eq!(fs::read(paths.database_path()).unwrap(), before);
    assert_eq!(files(paths), before_files);
}

#[test]
fn original_canonical_schema_read_only_validation_and_writable_reopen_succeed() {
    let sandbox = Sandbox::new("schema-valid-#%-曲");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    super::tests::seed(&db, 3).unwrap();
    db.close().unwrap();
    let before = fs::read(sandbox.paths.database_path()).unwrap();
    let before_files = files(&sandbox.paths);
    let validation = Database::connect(&sandbox.paths, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    validation.configure_runtime().unwrap();
    assert!(validation.c().is_readonly("main").unwrap());
    validation.validate_schema().unwrap();
    validation.close().unwrap();
    assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
    assert_eq!(files(&sandbox.paths), before_files);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert!(!db.c().is_readonly("main").unwrap());
    assert_eq!(
        db.count(&Query::new("", Direction::Ascending).unwrap())
            .unwrap(),
        3
    );
    db.close().unwrap();
}

#[cfg(windows)]
#[test]
#[allow(clippy::permissions_set_readonly_false)] // Windows attribute restoration, not Unix mode widening.
fn actual_read_only_fallback_fails_visibly_preserves_files_and_closes_native_owners() {
    let sandbox = Sandbox::new("readonly-database");
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    let before = fs::read(sandbox.paths.database_path()).unwrap();
    let before_files = files(&sandbox.paths);
    let mut permissions = fs::metadata(sandbox.paths.database_path())
        .unwrap()
        .permissions();
    permissions.set_readonly(true);
    fs::set_permissions(sandbox.paths.database_path(), permissions.clone()).unwrap();
    let fallback = Database::connect(&sandbox.paths, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
    fallback.configure_runtime().unwrap();
    let metrics = fallback.vfs_metrics();
    assert!(fallback.c().is_readonly("main").unwrap());
    fallback.close().unwrap();
    assert_eq!(
        metrics
            .open_files
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    assert_eq!(
        metrics
            .factory_names
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    assert!(matches!(
        Database::open(sandbox.paths.clone()),
        Err(LibraryError::ReadOnlyStorage)
    ));
    assert!(matches!(
        LibraryWorker::start(sandbox.paths.clone()),
        Err(LibraryError::ReadOnlyStorage)
    ));
    assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
    assert_eq!(files(&sandbox.paths), before_files);
    permissions.set_readonly(false);
    fs::set_permissions(sandbox.paths.database_path(), permissions).unwrap();
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
}
