//! Synthetic structural-admission fixtures. writable_schema and raw edits are
//! restricted to newly created Sandbox databases; no application data is used.

use super::*;
use crate::test_support::Sandbox;
use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    sync::atomic::Ordering,
    time::Instant,
};

const SNAPSHOT_BYTES: usize = 64 * 1024;
const MAX_COMPLETE_SNAPSHOT_BYTES: u64 = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
struct FileSnapshot {
    length: u64,
    complete: bool,
    prefix: Vec<u8>,
}

fn snapshot(path: &std::path::Path) -> FileSnapshot {
    let mut file = File::open(path).unwrap();
    let length = file.metadata().unwrap().len();
    // All ordinary corruption, native-owner and genuine-companion fixtures
    // receive exact whole-file comparison, bounded to 1MiB per file. Only
    // explicitly padded large-limit fixtures use a 64KiB prefix plus length.
    let complete = length <= MAX_COMPLETE_SNAPSHOT_BYTES;
    let snapshot_length = if complete {
        length
    } else {
        SNAPSHOT_BYTES as u64
    };
    let mut prefix = vec![0; snapshot_length as usize];
    file.read_exact(&mut prefix).unwrap();
    FileSnapshot {
        length,
        complete,
        prefix,
    }
}

fn directory_snapshot(paths: &AppPaths) -> (Vec<OsString>, Vec<(OsString, FileSnapshot)>) {
    let mut names = Vec::new();
    let mut contents = Vec::new();
    for entry in fs::read_dir(paths.data_dir()).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if entry.file_type().unwrap().is_file() {
            contents.push((name.clone(), snapshot(&entry.path())));
        }
        names.push(name);
    }
    names.sort();
    contents.sort_by(|a, b| a.0.cmp(&b.0));
    (names, contents)
}

fn canonical_fixture(label: &str, populated: bool) -> Sandbox {
    let sandbox = Sandbox::new(label);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    if populated {
        db.c().execute_batch("INSERT INTO sources(path_key,original_path,kind,completed_generation) VALUES(x'1000',x'1000',0,7),(x'1001',x'1001',0,9)").unwrap();
        super::tests::seed(&db, 32).unwrap();
        // Different ASC/DESC index records are necessary to exercise physical
        // swaps; constant-key twin indexes would be semantically identical.
        db.c().execute_batch("UPDATE tracks SET artist=printf('Artist-%02d',id%7),album=printf('Album-%02d',id%11);INSERT INTO track_dates SELECT id,printf('Date-%02d',id%13) FROM tracks").unwrap();
        db.c().execute_batch("INSERT INTO source_memberships SELECT CASE WHEN id%2=0 THEN 1 ELSE 2 END,id,original_path,id%3+1,0 FROM tracks; UPDATE tracks SET missing=CASE WHEN id%4=0 THEN 1 ELSE 0 END").unwrap();
    }
    db.close().unwrap();
    assert!(
        fs::metadata(sandbox.paths.database_path()).unwrap().len() <= MAX_COMPLETE_SNAPSHOT_BYTES
    );
    sandbox
}

fn schema_roots(paths: &AppPaths) -> [i64; SCHEMA_OBJECTS.len()] {
    let c = Connection::open(paths.database_path()).unwrap();
    super::sort_keys::register(&c).unwrap();
    let mut roots = [0; SCHEMA_OBJECTS.len()];
    for (index, object) in SCHEMA_OBJECTS.iter().enumerate() {
        roots[index] = c
            .query_row(
                "SELECT rootpage FROM sqlite_schema WHERE name=?1",
                [object.name],
                |r| r.get(0),
            )
            .unwrap();
    }
    c.close().unwrap();
    roots
}

fn edit_schema_roots(paths: &AppPaths, changes: &[(usize, i64)]) {
    let c = Connection::open(paths.database_path()).unwrap();
    super::sort_keys::register(&c).unwrap();
    c.execute_batch("PRAGMA writable_schema=ON").unwrap();
    for &(index, root) in changes {
        c.execute(
            "UPDATE sqlite_schema SET rootpage=?1 WHERE name=?2",
            params![root, SCHEMA_OBJECTS[index].name],
        )
        .unwrap();
    }
    c.close().unwrap();
}

fn edit_bytes(paths: &AppPaths, offset: u64, bytes: &[u8]) {
    let mut file = OpenOptions::new()
        .write(true)
        .open(paths.database_path())
        .unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    file.write_all(bytes).unwrap();
    file.sync_all().unwrap();
}

fn required_roots() -> impl Iterator<Item = usize> {
    SCHEMA_OBJECTS
        .iter()
        .enumerate()
        .filter_map(|(index, object)| matches!(object.kind, "table" | "index").then_some(index))
}

fn assert_readonly_rejection_preserves(paths: &AppPaths) {
    let before = directory_snapshot(paths);
    // Root fixtures retain legal headers. Connect itself may reject a malformed
    // native schema; otherwise explicitly verify immutable read-only admission,
    // rejection and final native owner closure before checking public startup.
    if let Ok(validation) = Database::connect(paths, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        let metrics = validation.vfs_metrics();
        assert!(validation.c().is_readonly("main").unwrap());
        let result = validation
            .configure_runtime()
            .and_then(|()| validation.validate_schema());
        assert!(result.is_err(), "damaged structure admitted");
        validation.close().unwrap();
        assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
        assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
    }
    assert_eq!(directory_snapshot(paths), before);
    assert!(Database::open(paths.clone()).is_err());
    assert_eq!(directory_snapshot(paths), before);
    assert_eq!(fs::read_dir(paths.sqlite_temp_dir()).unwrap().count(), 0);
}

#[test]
fn all_ordered_required_root_aliases_reject_and_preserve() {
    let mut cases = 0;
    for target in required_roots() {
        for source in required_roots() {
            if target == source {
                continue;
            }
            let sandbox = canonical_fixture("root-alias", false);
            let roots = schema_roots(&sandbox.paths);
            edit_schema_roots(&sandbox.paths, &[(target, roots[source])]);
            assert_readonly_rejection_preserves(&sandbox.paths);
            cases += 1;
        }
    }
    let root_count = required_roots().count();
    assert_eq!(cases, root_count * (root_count - 1));
    println!(
        "M1A_STRUCTURE_CASE {{\"scenario\":\"ordered_root_aliases\",\"cases\":{cases},\"preserved\":true}}"
    );
}

#[test]
fn zero_reserved_and_out_of_range_required_roots_reject_and_preserve() {
    let mut cases = 0;
    for target in required_roots() {
        for root in [0, 1, i64::from(i32::MAX)] {
            let sandbox = canonical_fixture("illegal-root", false);
            edit_schema_roots(&sandbox.paths, &[(target, root)]);
            assert_readonly_rejection_preserves(&sandbox.paths);
            cases += 1;
        }
    }
    assert_eq!(cases, required_roots().count() * 3);
    println!(
        "M1A_STRUCTURE_CASE {{\"scenario\":\"illegal_root_numbers\",\"cases\":{cases},\"preserved\":true}}"
    );
}

#[test]
fn populated_distinct_same_kind_root_swaps_reject_and_preserve() {
    // Each pair has distinguishable records in canonical_fixture. Exchanging
    // two empty roots leaves equivalent database contents.
    for (target_name, source_name) in [
        ("tracks", "track_dates"),
        ("sources", "library_state"),
        ("tracks_visible_artist_asc", "tracks_visible_artist_desc"),
        ("tracks_visible_album_asc", "tracks_visible_album_desc"),
    ] {
        let target = required_roots().find(|&i| SCHEMA_OBJECTS[i].name == target_name).unwrap();
        let source = required_roots().find(|&i| SCHEMA_OBJECTS[i].name == source_name).unwrap();
        let sandbox = canonical_fixture("root-swap", true);
        let roots = schema_roots(&sandbox.paths);
        assert_ne!(roots[target], roots[source]);
        edit_schema_roots(
            &sandbox.paths,
            &[(target, roots[source]), (source, roots[target])],
        );
        let observed = schema_roots(&sandbox.paths);
        assert_eq!(observed[target], roots[source]);
        assert_eq!(observed[source], roots[target]);
        assert_readonly_rejection_preserves(&sandbox.paths);
    }
}

#[test]
fn cross_kind_and_unsupported_root_page_headers_reject_and_preserve() {
    let mut cases = 0;
    for target in required_roots() {
        for marker in [
            0,
            1,
            if SCHEMA_OBJECTS[target].kind == "table" {
                0x0a
            } else {
                0x0d
            },
        ] {
            let sandbox = canonical_fixture("root-page-kind", true);
            let roots = schema_roots(&sandbox.paths);
            let header = snapshot(sandbox.paths.database_path());
            let encoded_page_size = u16::from_be_bytes(header.prefix[16..18].try_into().unwrap());
            let page_size = if encoded_page_size == 1 {
                65_536
            } else {
                u64::from(encoded_page_size)
            };
            edit_bytes(
                &sandbox.paths,
                (roots[target] as u64 - 1) * page_size,
                &[marker],
            );
            assert_readonly_rejection_preserves(&sandbox.paths);
            cases += 1;
        }
    }
    assert_eq!(cases, required_roots().count() * 3);
    println!(
        "M1A_STRUCTURE_CASE {{\"scenario\":\"root_header_kinds\",\"cases\":{cases},\"preserved\":true}}"
    );
}

#[test]
fn unsupported_layout_and_bounded_file_admission_reject_before_sqlite() {
    let mut cases = 0;
    for (offset, bytes) in [
        (52, vec![0, 0, 0, 1]), // auto-vacuum largest root
        (64, vec![0, 0, 0, 1]), // incremental auto-vacuum
        (20, vec![1]),          // reserved bytes unsupported by this pre-release format
        (16, vec![0, 3]),       // illegal page size
        (28, vec![0, 0, 0, 1]), // header page count differs from actual file
        (92, vec![0, 0, 0, 0]), // version-valid-for differs from change counter
    ] {
        let sandbox = canonical_fixture("unsupported-layout", false);
        edit_bytes(&sandbox.paths, offset, &bytes);
        let before = directory_snapshot(&sandbox.paths);
        assert!(preflight(&sandbox.paths).is_err());
        assert!(Database::open(sandbox.paths.clone()).is_err());
        assert_eq!(directory_snapshot(&sandbox.paths), before);
        cases += 1;
    }
    for scenario in ["unaligned", "byte-limit", "page-limit"] {
        let sandbox = canonical_fixture(scenario, false);
        let file = OpenOptions::new()
            .write(true)
            .open(sandbox.paths.database_path())
            .unwrap();
        let result_length = match scenario {
            "unaligned" => file.metadata().unwrap().len() + 1,
            "byte-limit" => MAX_STARTUP_DATABASE_BYTES + 4096,
            "page-limit" => {
                // Keep bytes below 256MiB while exceeding the physical-page
                // cap, so this exercises a separate metadata limit. Padding
                // uses set_len and is never materialized in a Rust Vec.
                edit_bytes(&sandbox.paths, 16, &512u16.to_be_bytes());
                edit_bytes(
                    &sandbox.paths,
                    28,
                    &(MAX_STARTUP_DATABASE_PAGES + 1).to_be_bytes(),
                );
                u64::from(MAX_STARTUP_DATABASE_PAGES + 1) * 512
            }
            _ => unreachable!(),
        };
        file.set_len(result_length).unwrap();
        file.sync_all().unwrap();
        drop(file);
        let before = directory_snapshot(&sandbox.paths);
        let error = preflight(&sandbox.paths).unwrap_err();
        if scenario != "unaligned" {
            assert!(matches!(error, LibraryError::ValidationLimit));
        }
        assert!(Database::open(sandbox.paths.clone()).is_err());
        assert_eq!(directory_snapshot(&sandbox.paths), before);
        cases += 1;
    }
    assert_eq!(cases, 9);
    println!(
        "M1A_STRUCTURE_CASE {{\"scenario\":\"header_and_size_admission\",\"cases\":{cases},\"preserved\":true,\"large_file_snapshot\":\"first64KiB_and_exact_length\"}}"
    );
}

#[test]
fn integrity_vm_budget_rejection_removes_hook_preserves_and_closes() {
    let sandbox = Sandbox::new("integrity-budget");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    super::tests::seed(&db, 1000).unwrap();
    db.close().unwrap();
    let before = directory_snapshot(&sandbox.paths);
    assert!(before.1.iter().all(|(_, file)| file.complete));
    let validation = Database::connect(&sandbox.paths, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    validation.configure_runtime().unwrap();
    let metrics = validation.vfs_metrics();
    assert!(matches!(
        validation.check_integrity_with_budget(1),
        Err(LibraryError::ValidationLimit)
    ));
    // Exercise an ordinary query before another integrity check can replace the
    // failed hook. Its 1k visible-row index count exceeds one callback interval;
    // leaving the exhausted hook installed would interrupt it again.
    assert_eq!(
        validation
            .count(&Query::new("", Direction::Ascending).unwrap())
            .unwrap(),
        1000
    );
    validation.validate_schema().unwrap();
    validation.close().unwrap();
    assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
    assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
    assert_eq!(directory_snapshot(&sandbox.paths), before);
    Database::open(sandbox.paths.clone())
        .unwrap()
        .close()
        .unwrap();
    println!(
        "M1A_STRUCTURE_CASE {{\"scenario\":\"vm_budget_and_hook_cleanup\",\"cases\":1,\"tracks\":1000,\"callback_limit\":1,\"preserved\":true}}"
    );
}

#[test]
fn genuine_active_wal_and_journal_keep_recovery_required_and_exact_bytes() {
    for mode in ["WAL", "DELETE"] {
        let sandbox = canonical_fixture("genuine-companion", false);
        let c = Connection::open(sandbox.paths.database_path()).unwrap();
        super::sort_keys::register(&c).unwrap();
        c.pragma_update(None, "journal_mode", mode).unwrap();
        c.execute_batch(
            "PRAGMA wal_autocheckpoint=0;BEGIN IMMEDIATE;UPDATE library_state SET revision=11",
        )
        .unwrap();
        if mode == "WAL" {
            c.execute_batch("COMMIT").unwrap();
        }
        let suffix = if mode == "WAL" { "-wal" } else { "-journal" };
        let companion = sandbox.paths.data_dir().join(format!("library.db{suffix}"));
        assert!(fs::metadata(companion).unwrap().len() > 0);
        let before = directory_snapshot(&sandbox.paths);
        assert!(before.1.iter().all(|(_, file)| file.complete));
        assert!(matches!(
            Database::open(sandbox.paths.clone()),
            Err(LibraryError::RecoveryRequired)
        ));
        assert_eq!(directory_snapshot(&sandbox.paths), before);
        if mode == "DELETE" {
            c.execute_batch("ROLLBACK").unwrap();
        }
        c.close().unwrap();
    }
    println!(
        "M1A_STRUCTURE_CASE {{\"scenario\":\"genuine_active_companions\",\"cases\":2,\"preserved\":true,\"scope\":\"fail_closed_not_crash_recovery_or_instance_coordination\"}}"
    );
}

fn startup_distribution(values: &[f64]) -> serde_json::Value {
    assert_eq!(values.len(), 10);
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    serde_json::json!({"samples":10,"median_ms":(sorted[4]+sorted[5])/2.,"p95_ms":sorted[9],"max_ms":sorted[9],"observations_ms":values})
}

#[test]
#[ignore = "Release-only startup validation cost diagnostic; explicit synthetic 1k/10k/100k run"]
fn synthetic_startup_structure_validation_diagnostic() {
    if cfg!(debug_assertions) {
        panic!("Run the startup diagnostic with --release");
    }
    for tracks in [1000, 10_000, 100_000] {
        let sandbox = Sandbox::new("startup-structure");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        super::tests::seed(&db, tracks).unwrap();
        db.close().unwrap();
        let db_bytes = fs::metadata(sandbox.paths.database_path()).unwrap().len();
        let mut validation_ms = Vec::with_capacity(10);
        let mut reopen_ms = Vec::with_capacity(10);
        for observation in 0..10 {
            let run_readonly = || {
                let start = Instant::now();
                assert!(preflight(&sandbox.paths).unwrap());
                let validation =
                    Database::connect(&sandbox.paths, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
                validation.configure_runtime().unwrap();
                validation.validate_schema().unwrap();
                validation.close().unwrap();
                start.elapsed().as_secs_f64() * 1000.
            };
            let run_reopen = || {
                let start = Instant::now();
                let db = Database::open(sandbox.paths.clone()).unwrap();
                let elapsed = start.elapsed().as_secs_f64() * 1000.;
                assert_eq!(
                    db.count(&Query::new("", Direction::Ascending).unwrap())
                        .unwrap(),
                    tracks as u64
                );
                db.close().unwrap();
                elapsed
            };
            if observation % 2 == 0 {
                validation_ms.push(run_readonly());
                reopen_ms.push(run_reopen());
            } else {
                reopen_ms.push(run_reopen());
                validation_ms.push(run_readonly());
            }
        }
        println!(
            "M1A_STARTUP_VALIDATION {}",
            serde_json::json!({
                "tracks":tracks,"expected_visible_count":tracks,"db_bytes":db_bytes,
                "readonly_validation":startup_distribution(&validation_ms),"full_reopen":startup_distribution(&reopen_ms),
                "method":"10 alternating-order observations each; warm host caches/no explicit flush; readonly preflight+connect+runtime+schema+integrity+close; full Database::open through successful initialization excludes post-open correctness count and close; median average central pair, nearest-rank p95 equals max for n10",
                "fixture":"existing short Unicode synthetic seed, one-row-at-a-time transaction; no scanner/parser/media/UI/audio",
                "scope":"isolated startup validation costs, background uncontrolled, no wall-clock acceptance or power-loss recovery guarantee",
            })
        );
    }
}

#[test]
fn parity_table_r1_trigger_roots_must_be_zero_and_definitions_are_required() {
    for (target, object) in SCHEMA_OBJECTS
        .iter()
        .enumerate()
        .filter(|(_, object)| object.kind == "trigger")
    {
        for root in [1, 2, -1] {
            let s = canonical_fixture("table-r1-trigger-root", true);
            edit_schema_roots(&s.paths, &[(target, root)]);
            assert_readonly_rejection_preserves(&s.paths);
        }
        let s = canonical_fixture("table-r1-trigger-missing", true);
        let c = Connection::open(s.paths.database_path()).unwrap();
        super::sort_keys::register(&c).unwrap();
        c.execute_batch(&format!("DROP TRIGGER {}", object.name))
            .unwrap();
        c.close().unwrap();
        assert_readonly_rejection_preserves(&s.paths);
    }
}
