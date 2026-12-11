use super::*;
use crate::test_support::Sandbox;
use std::{fs, io::Write, sync::atomic::Ordering};

fn set_header_hint(paths: &AppPaths, hint: i32) {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .open(paths.database_path())
        .unwrap();
    file.seek(SeekFrom::Start(48)).unwrap();
    file.write_all(&hint.to_be_bytes()).unwrap();
    file.sync_all().unwrap();
}

fn validation_cache(db: &Database) -> serde_json::Value {
    let target: i64 = db
        .c()
        .pragma_query_value(None, "cache_size", |r| r.get(0))
        .unwrap();
    let mut current = 0;
    let mut high = 0;
    // The connection is alive and owned by this thread; output pointers are valid.
    let result = unsafe {
        rusqlite::ffi::sqlite3_db_status(
            db.c().handle(),
            rusqlite::ffi::SQLITE_DBSTATUS_CACHE_USED,
            &mut current,
            &mut high,
            0,
        )
    };
    assert_eq!(result, rusqlite::ffi::SQLITE_OK);
    serde_json::json!({"actual_cache_size":target,"retained_native_cache_bytes":current,
        "native_cache_highwater":high,"highwater_note":"SQLite CACHE_USED highwater is always zero; this is retained cache, not native peak"})
}

#[test]
fn persisted_large_cache_hint_cannot_enlarge_readonly_validation_cache() {
    const MARKER: &str = "M1A_STARTUP_CACHE_CHILD ";
    if let Some(executable) = std::env::var_os("KOUPHONIC_CACHE_REGRESSION_FIXTURE_EXE") {
        // Fresh child has no concurrent test connections sharing SQLite's
        // PGroup cache pressure. It performs the real immutable validation path.
        let paths = AppPaths::from_executable(std::path::Path::new(&executable)).unwrap();
        assert!(preflight(&paths).unwrap());
        let validation = Database::connect(&paths, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        validation.configure_runtime().unwrap();
        validation.validate_schema().unwrap();
        let cache = validation_cache(&validation);
        assert_eq!(cache["actual_cache_size"], -2048);
        // Generous scoped regression threshold for this pinned 4KiB-page fixture;
        // not SQLite's hard cap or a product/process memory budget. The old
        // large header hint retains 18.6MB and fails this isolated expectation.
        assert!(cache["retained_native_cache_bytes"].as_u64().unwrap() < 4 * 1024 * 1024);
        let metrics = validation.vfs_metrics();
        validation.close().unwrap();
        assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
        assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
        println!("{MARKER}{cache}");
        return;
    }
    let sandbox = Sandbox::new("startup-cache-hint");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    super::tests::seed(&db, 100_000).unwrap();
    db.close().unwrap();
    let mut ordinary_used = None;
    for hint in [0, 65_536] {
        set_header_hint(&sandbox.paths, hint);
        let before = fs::read(sandbox.paths.database_path()).unwrap();
        assert_eq!(i32::from_be_bytes(before[48..52].try_into().unwrap()), hint);
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "database::startup_memory_tests::persisted_large_cache_hint_cannot_enlarge_readonly_validation_cache", "--nocapture", "--test-threads=1"])
            .env("KOUPHONIC_CACHE_REGRESSION_FIXTURE_EXE", sandbox.paths.root().join("Kouphonic-test.exe"))
            .output().unwrap();
        assert!(
            output.status.success(),
            "cache child failed: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        let json = stdout
            .lines()
            .find_map(|line| line.split_once(MARKER).map(|(_, json)| json))
            .expect("cache child result");
        let cache: serde_json::Value = serde_json::from_str(json).unwrap();
        let used = cache["retained_native_cache_bytes"].as_u64().unwrap();
        // Isolation removes other connections' advisory-cache variability.
        if let Some(ordinary) = ordinary_used {
            assert_eq!(used, ordinary);
        } else {
            ordinary_used = Some(used);
        }
        assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
        println!(
            "M1A_STARTUP_CACHE_REGRESSION {}",
            serde_json::json!({
                "tracks":100_000,"persisted_hint":hint,"db_bytes":before.len(),
                "cache":cache,"exact_bytes_preserved":true,"native_owners_after_close":0,
                "isolation":"Two fresh child validation processes; fixture seed and exact-byte comparison only in parent; cache target is advisory",
            })
        );
    }
}
#[cfg(windows)]
fn process_memory() -> serde_json::Value {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    counters.cb = std::mem::size_of_val(&counters) as u32;
    // Current-process pseudo handle and correctly sized writable counters.
    assert_ne!(
        unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                counters.cb,
            )
        },
        0
    );
    serde_json::json!({"private_bytes":counters.PrivateUsage,
        "peak_pagefile_usage_bytes":counters.PeakPagefileUsage,
        "working_set_bytes":counters.WorkingSetSize,
        "peak_working_set_bytes":counters.PeakWorkingSetSize})
}

#[cfg(windows)]
#[test]
#[ignore = "Helper launched only by the isolated startup-memory diagnostic"]
fn startup_memory_child() {
    let executable =
        std::env::var_os("KOUPHONIC_STARTUP_FIXTURE_EXE").expect("fixture path required");
    let paths = AppPaths::from_executable(std::path::Path::new(&executable)).unwrap();
    let mode = std::env::var("KOUPHONIC_STARTUP_MEMORY_MODE").unwrap();
    let baseline = process_memory();
    let started = std::time::Instant::now();
    let db = if mode == "full-startup" {
        Database::open(paths).unwrap()
    } else {
        assert!(preflight(&paths).unwrap());
        let db = Database::connect(&paths, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        if mode == "configured-validation" {
            db.configure_runtime().unwrap();
        } else {
            assert_eq!(mode, "legacy-validation");
            // Indexed schema needs the pure key function even in this cache comparison.
            sort_keys::register(db.c()).unwrap();
            // Reproduce the reviewed pre-F2 configuration solely in a test.
            // Deliberately omit cache/temp/mmap controls until after validation.
            db.c().busy_timeout(std::time::Duration::ZERO).unwrap();
            db.c().set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0).unwrap();
            db.c()
                .set_limit(Limit::SQLITE_LIMIT_WORKER_THREADS, 0)
                .unwrap();
            db.c()
                .set_limit(Limit::SQLITE_LIMIT_LENGTH, 256 * 1024)
                .unwrap();
            db.c()
                .set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, 16 * 1024)
                .unwrap();
            db.c()
                .execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON;")
                .unwrap();
        }
        db.validate_schema().unwrap();
        db
    };
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
    let after_validation = process_memory();
    let cache = validation_cache(&db);
    let metrics = db.vfs_metrics();
    db.close().unwrap();
    let after_close = process_memory();
    assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
    assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
    println!(
        "M1A_STARTUP_MEMORY_CHILD {}",
        serde_json::json!({
            "mode":mode,"baseline":baseline,"after_validation":after_validation,
            "after_close":after_close,"cache":cache,"startup_ms":elapsed_ms,
            "native_owners_after_close":0,
            "collector":"K32GetProcessMemoryInfo PROCESS_MEMORY_COUNTERS_EX; PrivateUsage and lifetime PeakPagefileUsage; peak includes test harness startup",
            "isolation":"Fresh process per observation; no seed/insertion, complete DB read, byte comparison or fixture creation in child; post-validation sample precedes JSON construction",
        })
    );
}

#[cfg(windows)]
#[test]
#[ignore = "Release-only isolated startup Private Bytes/peak diagnostic; synthetic 100k fixture"]
fn synthetic_isolated_startup_memory_diagnostic() {
    if cfg!(debug_assertions) {
        panic!("Run with --release");
    }
    let sandbox = Sandbox::new("isolated-startup-memory");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    super::tests::seed(&db, 100_000).unwrap();
    db.close().unwrap();
    let test_exe = std::env::current_exe().unwrap();
    let fixture_exe = sandbox.paths.root().join("Kouphonic-test.exe");
    for observation in 0..3 {
        // Alternate hint order to avoid always assigning earlier warm-cache work
        // to the ordinary header. No cache flush or OS tuning is performed.
        let hints = if observation % 2 == 0 {
            [0, 65_536]
        } else {
            [65_536, 0]
        };
        for hint in hints {
            set_header_hint(&sandbox.paths, hint);
            let before = fs::read(sandbox.paths.database_path()).unwrap();
            let modes = if observation % 2 == 0 {
                ["configured-validation", "legacy-validation", "full-startup"]
            } else {
                ["full-startup", "legacy-validation", "configured-validation"]
            };
            for mode in modes {
                let output = std::process::Command::new(&test_exe)
                    .args([
                        "--exact",
                        "database::startup_memory_tests::startup_memory_child",
                        "--ignored",
                        "--nocapture",
                        "--test-threads=1",
                    ])
                    .env("KOUPHONIC_STARTUP_FIXTURE_EXE", &fixture_exe)
                    .env("KOUPHONIC_STARTUP_MEMORY_MODE", mode)
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "child failed: {} {}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                let stdout = String::from_utf8(output.stdout).unwrap();
                let json = stdout
                    .lines()
                    .find_map(|line| {
                        line.split_once("M1A_STARTUP_MEMORY_CHILD ")
                            .map(|(_, json)| json)
                    })
                    .expect("child result");
                let result: serde_json::Value = serde_json::from_str(json).unwrap();
                assert_eq!(fs::read(sandbox.paths.database_path()).unwrap(), before);
                if mode != "legacy-validation" {
                    assert_eq!(result["cache"]["actual_cache_size"], -2048);
                } else if hint == 65_536 {
                    assert_eq!(result["cache"]["actual_cache_size"], 65_536);
                    assert!(
                        result["cache"]["retained_native_cache_bytes"]
                            .as_u64()
                            .unwrap()
                            > 10 * 1024 * 1024
                    );
                }
                println!(
                    "M1A_STARTUP_MEMORY {}",
                    serde_json::json!({
                        "observation":observation,"persisted_hint":hint,"tracks":100_000,
                        "db_bytes":before.len(),"exact_bytes_preserved":true,"child":result,
                        "scope":"Same host Release component diagnostic; warm uncontrolled filesystem caches/background/power; no cold-storage, low-spec, sustained growth, player or total-memory-cap claim",
                    })
                );
            }
        }
    }
}
