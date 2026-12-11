//! Disposable subprocess fixtures; no personal library or user process is used.
use super::*;
use crate::{query::Direction, test_support::Sandbox};
use std::{fs, process::Command};

#[path = "../../dev/tests/field_recovery_admission.rs"]
mod field_provenance_tests;

fn fixture(paths: &AppPaths, scenario: &str) {
    let installation = Arc::new(InstallationGuard::acquire(paths).unwrap());
    if scenario == "initial-commit-write" {
        Database::open_owned(paths.clone(), installation).unwrap();
        panic!("The owned initial-commit write fence did not exit");
    }
    if scenario.starts_with("initial") {
        let db = Database::connect(
            paths,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .unwrap();
        db.configure_runtime().unwrap();
        if scenario == "initial-wal-committed" {
            db.c().pragma_update(None, "journal_mode", "WAL").unwrap();
            create_schema(db.c()).unwrap();
        } else {
            db.c().execute_batch("BEGIN IMMEDIATE").unwrap();
            for object in &SCHEMA_OBJECTS {
                if !object.name.starts_with("sqlite_") {
                    db.c()
                        .execute_batch(if object.name == "tracks" {
                            INDEXED_TRACKS_SQL
                        } else {
                            object.sql.unwrap()
                        })
                        .unwrap();
                }
            }
            db.c()
                .execute("INSERT INTO library_state VALUES(1,0)", [])
                .unwrap();
            db.c()
                .execute("INSERT INTO collection_state VALUES(1,0,0,0,NULL,0)", [])
                .unwrap();
        }
        std::process::exit(80);
    }
    let db = Database::open_owned(paths.clone(), Arc::clone(&installation)).unwrap();
    if scenario.contains("mirror") || scenario.contains("field-origin") {
        let settings = crate::settings::Settings::default();
        crate::settings::save_settings_owned(paths, &settings, &installation).unwrap();
        db.install_field_registry(&settings).unwrap();
        if scenario == "journal-old-mirror" {
            replace_mirror(&db, false);
        }
    }
    if scenario != "wal-perf" {
        tests::seed(&db, 30).unwrap();
    }
    field_provenance_tests::prepare(&db, scenario);
    db.close().unwrap();
    let db = Database::connect(paths, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
    db.configure_runtime().unwrap();
    if scenario.starts_with("wal") {
        db.c()
            .execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA wal_autocheckpoint=0;",
            )
            .unwrap();
        db.c().execute_batch(if scenario.contains("field-origin") {
            "BEGIN IMMEDIATE; UPDATE library_state SET revision=9; COMMIT"
        } else {
            "BEGIN IMMEDIATE; UPDATE library_state SET revision=9; UPDATE tracks SET title='committed'; COMMIT"
        }).unwrap();
        match scenario {
            "wal-uncommitted" => {
                db.c().execute_batch("PRAGMA cache_size=2; BEGIN IMMEDIATE; UPDATE library_state SET revision=99; UPDATE tracks SET title=printf('%06000d',id)").unwrap();
            }
            "wal-old" => db.c().pragma_update(None, "user_version", SCHEMA_VERSION - 1).unwrap(),
            "wal-future" => db.c().pragma_update(None, "user_version", 99).unwrap(),
            "wal-old-mirror" => replace_mirror(&db, false),
            "wal-invalid-mirror" => replace_mirror(&db, true),
            "wal-field-origin-invalid" => field_provenance_tests::corrupt(&db),
            "wal-foreign" => db.c().pragma_update(None, "application_id", 7).unwrap(),
            "wal-invalid" => db
                .c()
                .execute_batch("DROP INDEX tracks_visible_sort")
                .unwrap(),
            _ => (),
        }
    } else {
        db.c().execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; PRAGMA cache_size=2; BEGIN IMMEDIATE; UPDATE library_state SET revision=99; UPDATE tracks SET title=printf('%06000d',id)").unwrap();
    }
    std::process::exit(80);
}

#[test]
#[ignore = "Only a parent test launches this process with an explicit disposable fixture"]
fn recovery_process_fixture() {
    let executable = std::env::var_os("KOUPHONIC_RECOVERY_TEST_EXE").expect("parent fixture path");
    let paths = AppPaths::from_executable(std::path::Path::new(&executable)).unwrap();
    let scenario = std::env::var("KOUPHONIC_RECOVERY_TEST_SCENARIO").unwrap();
    if scenario == "recover" {
        Database::open(paths).unwrap().close().unwrap();
        return;
    }
    fixture(&paths, &scenario);
}

fn child(paths: &AppPaths, scenario: &str, phase: Option<&str>, original_write: bool) -> i32 {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "database::recovery_tests::recovery_process_fixture",
            "--ignored",
            "--nocapture",
        ])
        .env(
            "KOUPHONIC_RECOVERY_TEST_EXE",
            paths.root().join("Kouphonic-test.exe"),
        )
        .env("KOUPHONIC_RECOVERY_TEST_SCENARIO", scenario);
    if let Some(phase) = phase {
        command.env("KOUPHONIC_RECOVERY_TEST_PHASE", phase);
    }
    if original_write {
        command.env("KOUPHONIC_RECOVERY_TEST_ORIGINAL_WRITE", "1");
    }
    let output = command.output().unwrap();
    if !matches!(output.status.code(), Some(0 | 80 | 81 | 82)) {
        panic!(
            "owned fixture failed: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    output.status.code().unwrap()
}

fn replace_mirror(db: &Database, invalid: bool) {
    let mut document = serde_json::to_value(crate::settings::Settings::default()).unwrap();
    if invalid {
        document["metadata"]["fields"][5]["split_values"] = true.into();
    } else {
        document["schema_version"] = (crate::settings::SETTINGS_SCHEMA_VERSION - 1).into();
    }
    db.c().execute("UPDATE field_registry SET document=?1", [serde_json::to_vec(&document).unwrap()]).unwrap();
}

fn snapshot(paths: &AppPaths) -> Vec<(String, Vec<u8>)> {
    ["", "-wal", "-journal", "-shm"]
        .iter()
        .filter_map(|suffix| {
            let path = paths.data_dir().join(format!("library.db{suffix}"));
            path.exists()
                .then(|| (suffix.to_string(), fs::read(path).unwrap()))
        })
        .collect()
}

fn assert_state(paths: &AppPaths, revision: u64, title: &str, count: u64) {
    let db = Database::open(paths.clone()).unwrap();
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(
        db.count(&Query::new("", Direction::Ascending).unwrap())
            .unwrap(),
        count
    );
    if count != 0 {
        let first: String = db
            .c()
            .query_row("SELECT title FROM tracks WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(first, title);
    }
    let mode: String = db
        .c()
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "delete");
    db.close().unwrap();
    assert!(!paths.data_dir().join("library.db-wal").exists());
    assert!(!paths.data_dir().join("library.db-journal").exists());
    assert_eq!(fs::read_dir(paths.sqlite_temp_dir()).unwrap().count(), 0);
}

#[test]
fn genuine_committed_uncommitted_and_initial_exit_recovery() {
    for scenario in [
        "wal-committed",
        "wal-uncommitted",
        "journal-uncommitted",
        "initial-uncommitted",
        "initial-wal-committed",
    ] {
        let sandbox = Sandbox::new(scenario);
        assert_eq!(child(&sandbox.paths, scenario, None, false), 80);
        match scenario {
            "wal-committed" | "wal-uncommitted" => assert_state(&sandbox.paths, 9, "committed", 30),
            "journal-uncommitted" => assert_state(&sandbox.paths, 1, "曲00000000", 30),
            _ => assert_state(&sandbox.paths, 0, "", 0),
        }
        println!(
            "M1A_RECOVERY_CASE {}",
            serde_json::json!({"scenario":scenario,"passed":true,"scope":"own abrupt-exit fixture, not power loss"})
        );
    }
}

#[test]
fn interrupted_initial_commit_recovers_empty_pretransaction_state() {
    let sandbox = Sandbox::new("initial-commit-write");
    assert_eq!(
        child(&sandbox.paths, "initial-commit-write", None, true),
        82
    );
    assert_state(&sandbox.paths, 0, "", 0);
}

#[test]
fn incompatible_logical_wals_and_corrupt_companions_preserve_all_original_bytes() {
    for scenario in [
        "wal-old",
        "wal-future",
        "wal-foreign",
        "wal-invalid",
        "wal-corrupt",
        "journal-corrupt",
    ] {
        let sandbox = Sandbox::new(scenario);
        let fixture = if scenario == "journal-corrupt" {
            "journal-uncommitted"
        } else {
            scenario
        };
        assert_eq!(child(&sandbox.paths, fixture, None, false), 80);
        if scenario.ends_with("corrupt") {
            let suffix = if scenario.starts_with("wal") {
                "-wal"
            } else {
                "-journal"
            };
            let path = sandbox.paths.data_dir().join(format!("library.db{suffix}"));
            let mut bytes = fs::read(&path).unwrap();
            // WAL header checksum / journal sector-size corruption is deterministic.
            bytes[24] ^= 0x40;
            fs::write(path, bytes).unwrap();
        }
        let before = snapshot(&sandbox.paths);
        assert!(Database::open(sandbox.paths.clone()).is_err(), "{scenario}");
        assert_eq!(snapshot(&sandbox.paths), before, "{scenario}");
        assert_eq!(
            fs::read_dir(sandbox.paths.sqlite_temp_dir())
                .unwrap()
                .count(),
            0
        );
        println!(
            "M1A_RECOVERY_CASE {}",
            serde_json::json!({"scenario":scenario,"passed":true,"originals_whole_bytes_preserved":true})
        );
    }
}

#[test]
fn db15_recovered_old_and_invalid_mirrors_preserve_originals() {
    for scenario in ["wal-old-mirror", "wal-invalid-mirror", "journal-old-mirror", "wal-current-mirror"] {
        let sandbox = Sandbox::new(scenario);
        assert_eq!(child(&sandbox.paths, scenario, None, false), 80);
        let settings = fs::read(sandbox.paths.settings_path()).unwrap();
        let artifacts = snapshot(&sandbox.paths);
        if scenario.starts_with("wal") {
            assert!(artifacts.iter().any(|(suffix, _)| suffix == "-wal"));
            // The existing fixture ingests no shared-memory contents during replay.
            // Supply a stale derived cache to verify refusal preserves it too.
            let shm = sandbox.paths.data_dir().join("library.db-shm");
            if !shm.exists() {
                fs::write(shm, [0; 32768]).unwrap();
            }
        } else {
            assert!(artifacts.iter().any(|(suffix, _)| suffix == "-journal"));
        }
        let artifacts = snapshot(&sandbox.paths);
        if scenario == "wal-current-mirror" {
            assert_state(&sandbox.paths, 9, "committed", 30);
        } else {
            assert!(Database::open(sandbox.paths.clone()).is_err(), "{scenario}");
            assert_eq!(snapshot(&sandbox.paths), artifacts, "{scenario}");
        }
        assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), settings, "{scenario}");
    }
}

#[test]
fn recovery_crash_fences_and_first_original_write_are_restartable() {
    for scenario in ["wal-committed", "journal-uncommitted"] {
        for phase in [
            "snapshot",
            "validated-copy",
            "before-original",
            "recovered-original",
            "original-write",
        ] {
            let sandbox = Sandbox::new("recovery-crash");
            assert_eq!(child(&sandbox.paths, scenario, None, false), 80);
            let before = snapshot(&sandbox.paths);
            let code = child(
                &sandbox.paths,
                "recover",
                (phase != "original-write").then_some(phase),
                phase == "original-write",
            );
            assert_eq!(
                code,
                if phase == "original-write" { 82 } else { 81 },
                "{scenario}/{phase}"
            );
            if matches!(phase, "snapshot" | "validated-copy" | "before-original") {
                assert_eq!(snapshot(&sandbox.paths), before);
            }
            if scenario.starts_with("wal") {
                assert_state(&sandbox.paths, 9, "committed", 30);
            } else {
                assert_state(&sandbox.paths, 1, "曲00000000", 30);
            }
            println!(
                "M1A_RECOVERY_CASE {}",
                serde_json::json!({"scenario":scenario,"phase":phase,"passed":true})
            );
        }
    }
}

#[test]
fn readonly_recovery_and_denied_scratch_preserve_originals() {
    for readonly in [true, false] {
        let sandbox = Sandbox::new("denied-recovery");
        assert_eq!(child(&sandbox.paths, "wal-committed", None, false), 80);
        let before = snapshot(&sandbox.paths);
        if readonly {
            let path = sandbox.paths.database_path();
            let original = fs::metadata(path).unwrap().permissions();
            let mut denied = original.clone();
            denied.set_readonly(true);
            fs::set_permissions(path, denied).unwrap();
            let result = Database::open(sandbox.paths.clone());
            fs::set_permissions(path, original).unwrap();
            assert!(matches!(result, Err(LibraryError::ReadOnlyStorage)));
        } else {
            fs::write(
                sandbox.paths.sqlite_temp_dir().join("kp-recovery"),
                b"occupied scratch",
            )
            .unwrap();
            assert!(Database::open(sandbox.paths.clone()).is_err());
        }
        assert_eq!(snapshot(&sandbox.paths), before);
    }
}

#[test]
fn page_admission_rolls_back_full_transaction_and_keeps_previous_commit_reopenable() {
    let sandbox = Sandbox::new("growth-limit");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    tests::seed(&db, 1).unwrap();
    let pages: u32 = db
        .c()
        .pragma_query_value(None, "page_count", |r| r.get(0))
        .unwrap();
    let runtime_limit: u32 = db
        .c()
        .pragma_query_value(None, "max_page_count", |r| r.get(0))
        .unwrap();
    assert_eq!(runtime_limit, MAX_STARTUP_DATABASE_PAGES);
    db.c()
        .pragma_update(None, "max_page_count", pages + 2)
        .unwrap();
    db.c()
        .execute_batch("BEGIN IMMEDIATE; UPDATE library_state SET revision=88")
        .unwrap();
    let error = db.c().execute("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key) VALUES(x'ff',x'ff',?1,'','','','')", ["x".repeat(65000)]).unwrap_err();
    assert!(
        matches!(error, rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::DiskFull)
    );
    // SQLITE_FULL may already roll back the complete transaction.
    if !db.c().is_autocommit() {
        db.c().execute_batch("ROLLBACK").unwrap();
    }
    assert_eq!(db.revision().unwrap(), 1);
    db.close().unwrap();
    assert_state(&sandbox.paths, 1, "曲00000000", 1);
}

#[test]
fn another_owner_rejects_worker_and_settings_before_payload_changes() {
    let sandbox = Sandbox::new("owned-payload");
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    fs::write(sandbox.paths.settings_path(), b"preserve invalid settings").unwrap();
    let before = snapshot(&sandbox.paths);
    let owner = InstallationGuard::acquire(&sandbox.paths).unwrap();
    assert!(
        matches!(crate::worker::LibraryWorker::start(sandbox.paths.clone()), Err(LibraryError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock)
    );
    assert_eq!(
        crate::settings::save_settings(&sandbox.paths, &crate::settings::Settings::default())
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(snapshot(&sandbox.paths), before);
    assert_eq!(
        fs::read(sandbox.paths.settings_path()).unwrap(),
        b"preserve invalid settings"
    );
    drop(owner);
    // Releasing installation ownership does not authorize malformed-settings
    // recovery or replacement. Admission must still preserve the complete set.
    assert!(matches!(
        Database::open(sandbox.paths.clone()),
        Err(LibraryError::Io(error)) if error.kind() == std::io::ErrorKind::InvalidData
    ));
    assert_eq!(snapshot(&sandbox.paths), before);
}

#[test]
fn corrupt_shared_memory_is_reconstructed_only_after_valid_wal_admission() {
    let sandbox = Sandbox::new("derived-shm");
    assert_eq!(child(&sandbox.paths, "wal-committed", None, false), 80);
    let path = sandbox.paths.data_dir().join("library.db-shm");
    fs::write(path, vec![0xa5; 32768]).unwrap();
    assert_state(&sandbox.paths, 9, "committed", 30);
}

#[test]
fn interrupted_derived_cache_retirement_revalidates_main_before_cleanup() {
    let sandbox = Sandbox::new("shm-retirement");
    assert_eq!(child(&sandbox.paths, "wal-committed", None, false), 80);
    fs::write(
        sandbox.paths.data_dir().join("library.db-shm"),
        vec![0xa5; 32768],
    )
    .unwrap();
    assert_eq!(
        child(&sandbox.paths, "recover", Some("validated-original"), false),
        81
    );
    assert!(sandbox.paths.data_dir().join("library.db-shm").exists());
    assert!(!sandbox.paths.data_dir().join("library.db-wal").exists());
    assert_state(&sandbox.paths, 9, "committed", 30);
}

#[test]
#[ignore = "Release-only recovery timing diagnostic, 100k generated short tags"]
fn synthetic_recovery_startup_diagnostic() {
    if cfg!(debug_assertions) {
        panic!("Run with --release");
    }
    for observation in 0..5 {
        let sandbox = Sandbox::new("recovery-startup");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        tests::seed(&db, 100_000).unwrap();
        db.close().unwrap();
        let bytes = fs::metadata(sandbox.paths.database_path()).unwrap().len();
        let clean_start = std::time::Instant::now();
        Database::open(sandbox.paths.clone())
            .unwrap()
            .close()
            .unwrap();
        let clean_ms = clean_start.elapsed().as_secs_f64() * 1000.;
        assert_eq!(child(&sandbox.paths, "wal-perf", None, false), 80);
        let wal_bytes = fs::metadata(sandbox.paths.data_dir().join("library.db-wal"))
            .unwrap()
            .len();
        let start = std::time::Instant::now();
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let recovery_ms = start.elapsed().as_secs_f64() * 1000.;
        assert_eq!(db.revision().unwrap(), 9);
        assert_eq!(
            db.count(&Query::new("", Direction::Ascending).unwrap())
                .unwrap(),
            100_000
        );
        db.close().unwrap();
        println!(
            "M1A_RECOVERY_STARTUP {}",
            serde_json::json!({"tracks":100_000,"db_bytes":bytes,"wal_bytes":wal_bytes,"observation":observation,"clean_open_and_close_ms":clean_ms,"recovery_open_ms":recovery_ms,"method":"same-host warm uncontrolled caches; 5 observations; committed native WAL from actual abrupt-exit child; timings exclude seed/child preparation; no timing threshold"})
        );
    }
}

#[test]
fn vfs_growth_controls_reject_before_native_write_or_preallocation() {
    let sandbox = Sandbox::new("vfs-limit");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let before = fs::read(sandbox.paths.database_path()).unwrap();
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
        let byte = [0u8];
        assert_eq!(
            methods.xWrite.unwrap()(
                file,
                byte.as_ptr().cast(),
                1,
                MAX_STARTUP_DATABASE_BYTES as i64
            ),
            rusqlite::ffi::SQLITE_FULL
        );
        assert_eq!(
            methods.xTruncate.unwrap()(file, MAX_STARTUP_DATABASE_BYTES as i64 + 1),
            rusqlite::ffi::SQLITE_FULL
        );
        let mut hint = MAX_STARTUP_DATABASE_BYTES as i64 + 1;
        assert_eq!(
            methods.xFileControl.unwrap()(
                file,
                rusqlite::ffi::SQLITE_FCNTL_SIZE_HINT,
                (&mut hint as *mut i64).cast()
            ),
            rusqlite::ffi::SQLITE_FULL
        );
    }
    assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
    db.close().unwrap();
}
