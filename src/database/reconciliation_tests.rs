use super::*;
use crate::test_support::Sandbox;
use std::{
    sync::{Arc, atomic::AtomicU64},
    time::Instant,
};

fn path(value: &str) -> Vec<u8> {
    value.encode_utf16().flat_map(u16::to_le_bytes).collect()
}
fn row(index: usize) -> ImportRow {
    ImportRow {
        path_key: format!("reconcile-{index}").into_bytes(),
        original_path: path(&format!("D:\\Synthetic\\曲{index}.wav")),
        title: format!("Synthetic {index}"),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: format!("{index:08}"),
        search_key: format!("synthetic {index}"),
        duration_frames: Some(1),
        sample_rate: Some(44100),
        channels: Some(2),
        file_bytes: Some(48),
        modified_ns: Some(1),
    }
}
fn plan(db: &Database, scan: RootScan, cursor: i64) -> Vec<String> {
    let mut statement = db
        .c()
        .prepare(&format!("EXPLAIN QUERY PLAN {MISSING_CANDIDATES_SQL}"))
        .unwrap();
    let mut rows = statement
        .query(params![scan.id, scan.generation, MAX_MISSING_CANDIDATES, cursor])
        .unwrap();
    let mut result = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        result.push(row.get(3).unwrap());
    }
    result
}

#[test]
fn ordered_candidate_cursor_covers_mixed_roots_generations_and_presence_without_skips() {
    let sandbox = Sandbox::new("reconciliation-cursor");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let cancel = AtomicBool::new(false);
    let a = db.begin_root(b"a", &path("D:\\SyntheticA")).unwrap();
    let b = db.begin_root(b"b", &path("D:\\SyntheticB")).unwrap();
    for start in (0..480).step_by(16) {
        let rows: Vec<_> = (start..start + 16).map(row).collect();
        db.apply_batch(
            &rows,
            Some(if (start / 16) % 2 == 0 { a } else { b }),
            &cancel,
        )
        .unwrap();
    }
    db.complete_root(a).unwrap();
    db.complete_root(b).unwrap();
    let scan = db.begin_root(b"a", &path("D:\\SyntheticA")).unwrap();
    for start in (0..480).step_by(32) {
        let keys: Vec<_> = (start..start + 16)
            .filter(|index| index % 3 == 0)
            .map(|index| row(index).path_key)
            .collect();
        db.touch_seen_batch(&keys, Some(scan), &cancel).unwrap();
    }
    db.complete_root(scan).unwrap();
    db.mark_missing_ids(scan, &[2, 3], &cancel).unwrap();
    let expected: usize = db
        .c()
        .query_row(
            "SELECT count(*) FROM source_memberships WHERE source_id=?1 AND scan_generation<>?2 AND pending_missing_generation<>?2",
            params![scan.id, scan.generation],
            |r| r.get(0),
        )
        .unwrap();
    let access_plan = plan(&db, scan, 0);
    assert!(
        access_plan.iter().any(|p| p.contains("source_memberships")
            || p.contains("sqlite_autoindex_source_memberships")),
        "{access_plan:?}"
    );
    assert!(
        !access_plan
            .iter()
            .any(|p| p.contains("TEMP B-TREE") || p.contains("tracks_root_generation"))
    );
    let mut cursor = 0;
    let mut visited = 0;
    loop {
        let candidates = db.missing_candidates_after(scan, cursor).unwrap();
        if candidates.is_empty() {
            break;
        }
        assert!(candidates.len() <= 4);
        let mut absent = Vec::with_capacity(4);
        let mut present = Vec::with_capacity(4);
        for candidate in candidates {
            assert!(candidate.id > cursor);
            cursor = candidate.id;
            visited += 1;
            if candidate.id % 7 == 0 {
                present.push(candidate.key);
            } else {
                absent.push(candidate.id);
            }
        }
        db.touch_seen_batch(&present, Some(scan), &cancel).unwrap();
        db.mark_missing_ids(scan, &absent, &cancel).unwrap();
    }
    assert_eq!(visited, expected);
    assert!(db.missing_candidates_after(scan, 0).unwrap().is_empty());
    db.finalize_source(scan, &cancel).unwrap();
    let other_visible: usize = db
        .c()
        .query_row(
            "SELECT count(*) FROM source_memberships WHERE source_id=?1",
            [b.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(other_visible, 240);
    assert!(db.missing_candidates_after(scan, -1).is_err());
}

fn query_work(db: &Database, scan: RootScan, after_id: i64) -> serde_json::Value {
    let counter = Arc::new(AtomicU64::new(0));
    let callback = Arc::clone(&counter);
    db.c().progress_handler(
        100,
        Some(move || {
            callback.fetch_add(100, Ordering::Relaxed);
            false
        }),
    );
    let started = Instant::now();
    for _ in 0..16 {
        let mut statement = db.c().prepare_cached(MISSING_CANDIDATES_SQL).unwrap();
        let mut rows = statement
            .query(params![scan.id, scan.generation, MAX_MISSING_CANDIDATES, after_id])
            .unwrap();
        assert!(rows.next().unwrap().is_none());
    }
    let wall_ms = started.elapsed().as_secs_f64() * 1000.0;
    db.c().progress_handler(0, None::<fn() -> bool>);
    serde_json::json!({"queries":16,"vm_steps_approx":counter.load(Ordering::Relaxed),"progress_quantum":100,"wall_ms":wall_ms,"plan":plan(db, scan, after_id)})
}

#[cfg(windows)]
#[test]
#[ignore = "Release-only missing-heavy fake-row DB reconciliation diagnostic; no file/parser verification"]
fn missing_heavy_reconciliation_diagnostic() {
    if cfg!(debug_assertions) {
        panic!("Run with --release");
    }
    const MARKER: &str = "M1B_MISSING_HEAVY ";
    let Some(requested) = std::env::var_os("KOUPHONIC_MISSING_DIAGNOSTIC_ROWS") else {
        for tracks in [1000, 10000, 100000] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "database::import::reconciliation_tests::missing_heavy_reconciliation_diagnostic", "--ignored", "--nocapture", "--test-threads=1"])
                .env("KOUPHONIC_MISSING_DIAGNOSTIC_ROWS", tracks.to_string()).output().unwrap();
            assert!(
                output.status.success(),
                "{} {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let stdout = String::from_utf8(output.stdout).unwrap();
            let json = stdout
                .lines()
                .find_map(|line| line.split_once(MARKER).map(|(_, json)| json))
                .unwrap();
            println!("{MARKER}{json}");
        }
        return;
    };
    let tracks: usize = requested.to_str().unwrap().parse().unwrap();
    assert!([1000, 10000, 100000].contains(&tracks));
    let sandbox = Sandbox::new("missing-heavy-diagnostic");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let cancel = AtomicBool::new(false);
    let first = db.begin_root(b"root", &path("D:\\Synthetic")).unwrap();
    for start in (0..tracks).step_by(32) {
        let rows: Vec<_> = (start..(start + 32).min(tracks)).map(row).collect();
        db.apply_batch(&rows, Some(first), &cancel).unwrap();
    }
    db.complete_root(first).unwrap();
    let scan = db.begin_root(b"root", &path("D:\\Synthetic")).unwrap();
    db.complete_root(scan).unwrap();
    let (before, cpu_before) = super::tests::process_observation();
    let started = Instant::now();
    let mut cursor = 0;
    let mut marked = 0;
    let mut groups = 0;
    loop {
        let candidates = db.missing_candidates_after(scan, cursor).unwrap();
        if candidates.is_empty() {
            break;
        }
        let next = candidates.last().unwrap().id;
        let ids: Vec<_> = candidates.iter().map(|candidate| candidate.id).collect();
        assert!(ids.len() <= 4);
        marked += db.mark_missing_ids(scan, &ids, &cancel).unwrap();
        cursor = next;
        groups += 1;
    }
    let wall_ms = started.elapsed().as_secs_f64() * 1000.0;
    let (after, cpu_after) = super::tests::process_observation();
    assert_eq!(marked, tracks);
    assert_eq!(groups, tracks.div_ceil(MAX_MISSING_CANDIDATES));
    let cursor_empty = query_work(&db, scan, cursor);
    assert!(cursor_empty["vm_steps_approx"].as_u64().unwrap() < 5000);
    assert_eq!(db.finalize_source(scan, &cancel).unwrap(), tracks);
    let db_bytes = std::fs::metadata(sandbox.paths.database_path())
        .unwrap()
        .len();
    let sqlite: String = db
        .c()
        .query_row("SELECT sqlite_version()", [], |r| r.get(0))
        .unwrap();
    db.close().unwrap();
    let (after_close, _) = super::tests::process_observation();
    println!(
        "{MARKER}{}",
        serde_json::json!({"tracks":tracks,"groups":groups,"marked":marked,"last_id":cursor,"wall_ms":wall_ms,"process_cpu_ms":(cpu_after-cpu_before) as f64/10000.0,"before":before,"after":after,"after_close":after_close,"db_bytes":db_bytes,"sqlite":sqlite,"cursor_empty_16":cursor_empty,"scope":"Fresh Release child; original synthetic short-tag/path identities; bounded four-ID DB candidate and mark transactions after explicit completion; finalized membership removal verified after measurements; wall/CPU excludes seed and finalization; lifetime peaks include setup"})
    );
}
