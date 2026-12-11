//! File-backed scope storage, indexed paging, replay and optional-failure controls.
use super::*;
use crate::test_support::Sandbox;
use std::sync::atomic::Ordering;
use std::os::windows::ffi::OsStrExt;

fn record(db: &Database, control: &Control, source: i64, ceiling: i64, request: u64) {
    control.reserve(request);
    db.thumbnail_fill_enqueue(Scope { source, ceiling, after: 0 }, request, control.reservation(request).unwrap()).unwrap();
    control.retired_add(request, Scope { source, ceiling, after: 0 });
}
fn grant(db: &Database, control: &Control, generation: u64) -> Option<Token> {
    loop {
    let (token, _) = control.next(generation, db.revision().unwrap())?;
    if token.cleanup_only {
        let more = db.thumbnail_fill_cleanup(token.cohort).unwrap();
        control.cleanup_finished(token, more); continue;
    }
    let (scope, cleanup) = db.thumbnail_fill_pending(token).unwrap();
    return if let Some((scope, request)) = scope { control.bind(token, scope, request) }
    else { assert!(!cleanup); control.idle(token); None };
    }
}
#[test]
fn thumbnail_scope_ledger_spills_and_retains_thousands_without_main_schema_changes() {
    let sandbox = Sandbox::new("thumbnail-scope-ledger-spill");
    let db = Database::open(sandbox.paths.clone()).unwrap(); let control = Control::default();
    let revision = db.revision().unwrap();
    db.thumbnail_fill_ledger_init().unwrap();
    db.runtime_transaction(|_| {
        for source in 1..=4096 { record(&db, &control, source, 1, source as u64); }
        Ok(())
    }).unwrap();
    assert_eq!(db.c().query_row("SELECT count(*) FROM temp.thumbnail_fill_scopes", [], |r| r.get::<_, i64>(0)).unwrap(), 4096);
    assert_eq!(db.c().query_row("PRAGMA temp.cache_size", [], |r| r.get::<_, i64>(0)).unwrap(), -64);
    assert!(db.vfs_metrics().temp_attempts.load(Ordering::Acquire) > 0, "actual FILE TEMP spill");
    assert_eq!(db.c().query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 15);
    assert_eq!(db.c().query_row("SELECT count(*) FROM sqlite_schema WHERE name LIKE 'thumbnail_fill_%'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    let mut seen = std::collections::BTreeSet::new();
    while let Some(token) = grant(&db, &control, 2) {
        assert!(seen.insert(token.scope.source));
        assert!(db.thumbnail_fill_ack(token, 1, false).unwrap()); control.finished(token);
    }
    assert_eq!(seen.len(), 4096); assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(db.c().query_row("SELECT count(*) FROM temp.thumbnail_fill_scopes WHERE done=1", [], |r| r.get::<_, i64>(0)).unwrap(), 4096);
    let metrics = db.vfs_metrics(); db.close().unwrap();
    assert_eq!(metrics.open_files.load(Ordering::Acquire), 0);
    assert_eq!(metrics.factory_names.load(Ordering::Acquire), 0);
}
#[test]
fn thumbnail_scope_ledger_readd_replay_and_clear_keep_exact_cohort_authority() {
    let sandbox = Sandbox::new("thumbnail-scope-ledger-replay");
    let db = Database::open(sandbox.paths.clone()).unwrap(); let control = Control::default();
    for source in 1..=300 { record(&db, &control, source, 8, source as u64); }
    record(&db, &control, 1, 9, 301);
    assert_eq!(db.c().query_row("SELECT count(*) FROM temp.thumbnail_fill_scopes", [], |r| r.get::<_, i64>(0)).unwrap(), 300);
    let first = grant(&db, &control, 2).unwrap(); assert_eq!((first.scope.source, first.scope.ceiling), (1, 9));
    assert!(db.thumbnail_fill_ack(first, 9, false).unwrap()); control.finished(first);
    while let Some(token) = grant(&db, &control, 2) {
        assert!(db.thumbnail_fill_ack(token, token.scope.ceiling, false).unwrap()); control.finished(token);
    }
    let replay = grant(&db, &control, 4).unwrap();
    assert_eq!(replay.scope.after, 0, "completed scopes replay after global invalidation");
    control.reserve(400); let old_cohort = control.reservation(400).unwrap(); control.clear();
    db.thumbnail_fill_enqueue(Scope { source: 400, ceiling: 1, after: 0 }, 400, old_cohort).unwrap();
    control.retired_add(400, Scope { source: 400, ceiling: 1, after: 0 });
    loop {
        let (token, _) = control.next(4, db.revision().unwrap()).unwrap();
        assert!(token.cleanup_only);
        let more = db.thumbnail_fill_cleanup(token.cohort).unwrap();
        control.cleanup_finished(token, more); if !more { break; }
    }
    assert_eq!(db.c().query_row("SELECT count(*) FROM temp.thumbnail_fill_scopes", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    record(&db, &control, 1, 2, 401);
    assert_eq!(grant(&db, &control, 4).unwrap().scope.ceiling, 2, "old cancelled ceiling cannot return");
    control.preferences(false); control.preferences(true);
    assert!(grant(&db, &control, 4).is_none(), "reenabling performs no media backfill");
    db.close().unwrap();
}
#[test]
fn thumbnail_scope_ledger_full_reports_failure_without_changing_library_result() {
    let sandbox = Sandbox::new("thumbnail-scope-ledger-full"); let db = Database::open(sandbox.paths.clone()).unwrap();
    let control = Control::default(); db.thumbnail_fill_ledger_init().unwrap();
    let pages: i64 = db.c().query_row("PRAGMA temp.page_count", [], |r| r.get(0)).unwrap();
    db.c().execute_batch(&format!("PRAGMA temp.max_page_count={pages}")).unwrap();
    let mut full = false;
    for source in 10_000..20_000 {
        if db.thumbnail_fill_enqueue(Scope { source, ceiling: 1, after: 0 }, source as u64, 1).is_err() { full = true; break; }
    }
    assert!(full, "real SQLite TEMP page quota must refuse another row");
    let path: Vec<u8> = sandbox.paths.root().as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect();
    let prior: Vec<u8> = sandbox.paths.root().join("prior").as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect();
    db.begin_source(crate::worker::SourceKind::Folder, b"prior", &prior).unwrap();
    db.c().execute("UPDATE sqlite_sequence SET seq=1000000000 WHERE name='sources'", []).unwrap();
    let scan = db.begin_source(crate::worker::SourceKind::Folder, b"synthetic", &path).unwrap();
    let revision = db.revision().unwrap(); control.reserve(1_000_000_000);
    assert!(db.thumbnail_fill_record(scan, 1_000_000_000, &control).unwrap().is_none());
    assert!(control.error().unwrap().contains("bookkeeping incomplete"));
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(db.c().query_row("SELECT count(*) FROM sources WHERE id=?1", [scan.id], |r| r.get::<_, i64>(0)).unwrap(), 1);
    db.close().unwrap();
}
#[test]
fn thumbnail_scope_ledger_shares_existing_file_temp_policy_in_both_initialization_orders() {
    for ledger_first in [true, false] {
        let sandbox = Sandbox::new(if ledger_first { "thumbnail-ledger-before-groups" } else { "thumbnail-ledger-after-groups" });
        let db = Database::open(sandbox.paths.clone()).unwrap();
        if ledger_first { db.thumbnail_fill_ledger_init().unwrap(); }
        let policy = db.group_scratch_init().unwrap();
        db.thumbnail_fill_ledger_init().unwrap();
        assert_eq!(policy.max_pages * policy.page_size, MAX_STARTUP_DATABASE_BYTES);
        assert_eq!(db.c().query_row("PRAGMA temp.cache_size", [], |r| r.get::<_, i64>(0)).unwrap(), -64);
        assert_eq!(db.c().query_row("SELECT count(*) FROM sqlite_temp_schema WHERE name IN('bulk_group_sets','thumbnail_fill_scopes')", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
        db.close().unwrap();
    }
}
#[test]
fn thumbnail_scope_cleanup_disabled_batches_and_empty_first_insert_use_no_media() {
    let sandbox = Sandbox::new("thumbnail-ledger-sql-only-cleanup");
    let db = Database::open(sandbox.paths.clone()).unwrap(); let control = Control::default();
    control.reserve(1); let first_cohort = control.reservation(1).unwrap(); control.clear();
    let empty = control.next_for(2, db.revision().unwrap(), false).unwrap().0;
    assert!(empty.cleanup_only); assert!(!db.thumbnail_fill_cleanup(empty.cohort).unwrap());
    control.cleanup_finished(empty, false);
    assert_eq!(db.c().query_row("SELECT count(*) FROM sqlite_temp_schema WHERE name='thumbnail_fill_scopes'", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "empty cleanup creates no ledger");
    // The first receipt is inserted after that empty sweep using its captured
    // old cohort. Its completion must independently wake another cleanup.
    db.thumbnail_fill_enqueue(Scope { source: 1, ceiling: 100, after: 0 }, 1, first_cohort).unwrap();
    control.recorded(first_cohort);
    let late = control.next_for(2, db.revision().unwrap(), false).unwrap().0;
    assert!(!db.thumbnail_fill_cleanup(late.cohort).unwrap()); control.cleanup_finished(late, false);
    for source in 1..=70 { record(&db, &control, source, 100, source as u64 + 1); }
    control.preferences(false);
    let mut batches = 0;
    while let Some((token, _)) = control.next_for(2, db.revision().unwrap(), false) {
        assert!(token.cleanup_only); assert!(control.current(token));
        let before: i64 = db.c().query_row("SELECT count(*) FROM temp.thumbnail_fill_scopes", [], |r| r.get(0)).unwrap();
        let more = db.thumbnail_fill_cleanup(token.cohort).unwrap();
        let after: i64 = db.c().query_row("SELECT count(*) FROM temp.thumbnail_fill_scopes", [], |r| r.get(0)).unwrap();
        assert!((0..=32).contains(&(before - after))); batches += 1;
        control.cleanup_finished(token, more);
    }
    assert_eq!(batches, 3);
    assert_eq!(db.c().query_row("SELECT count(*) FROM temp.thumbnail_fill_scopes", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    assert_eq!(db.c().query_row("SELECT count(*) FROM tracks", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    db.close().unwrap();
}
