//! Generated database fixtures; no GUI, personal audio or runtime playback.
use super::*;
use crate::{database::tests::seed, page::PageBudget, test_support::Sandbox};
fn track(id: i64) -> TrackId {
    TrackId::new(id).unwrap()
}
fn songs() -> Source {
    Source::Songs(Query::new("", Direction::Ascending).unwrap())
}

#[test]
fn selection_capture_efficiency_prepares_once_per_chunk() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

    let mut observations = Vec::new();
    for count in [24, 128, 260] {
        let sandbox = Sandbox::new("capture-insert-preparation");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        seed(&db, count).unwrap();
        let scope = ready(&db, songs());
        assert_eq!(apply_all(&db, &scope, true, None), count as u64);
        let capture = db.begin_selection_capture(&scope, None).unwrap();
        let compilations = Arc::new(AtomicUsize::new(0));
        let counter = compilations.clone();
        db.c().flush_prepared_statement_cache();
        db.c().authorizer(Some(move |context: AuthContext<'_>| {
            if matches!(context.action, AuthAction::Insert { table_name: "selection_rows" }) {
                counter.fetch_add(1, Ordering::Relaxed);
            }
            Authorization::Allow
        }));
        let mut chunks = Vec::new();
        loop {
            let before = compilations.load(Ordering::Relaxed);
            let progress = db.step_selection_capture(&scope, capture).unwrap();
            assert!(progress.inspected <= SELECTION_BATCH);
            chunks.push((progress.inspected, compilations.load(Ordering::Relaxed) - before));
            if progress.complete { break; }
        }
        db.c().authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        let expected: Vec<_> = (1..=count as i64).map(track).collect();
        assert_eq!(captured(&db, &scope, capture), expected);
        db.validate_selection_scratch().unwrap();
        println!("capture INSERT compilations: rows={count} chunks={chunks:?}");
        observations.extend(chunks);
        db.close().unwrap();
    }
    for (inspected, compiled) in observations {
        assert!(compiled <= 1, "{inspected} inspected rows caused {compiled} INSERT compilations");
    }
}

#[test]
fn selection_capture_efficiency_unchanged_checks_skip_row_writes() {
    use rusqlite::hooks::Action;
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

    let sandbox = Sandbox::new("selection-noop-freeze");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 260).unwrap();
    let scope = ready(&db, songs());
    for id in 1..=128 { db.set_selection_checked(&scope, track(id), true, None).unwrap(); }
    let capture = db.begin_selection_capture(&scope, None).unwrap();
    let updates = Arc::new(AtomicUsize::new(0));
    let counter = updates.clone();
    db.c().update_hook(Some(move |action, _: &str, table: &str, _: i64| {
        if action == Action::SQLITE_UPDATE && table == "selection_rows" {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }));
    assert_eq!(db.step_selection_all(&scope, 0, true, Some(capture)).unwrap(), (128, 128, 128, 260));
    db.click_selection(&scope, track(1), true, false, Some(capture)).unwrap();
    let mut range = db.click_selection(&scope, track(128), true, true, Some(capture)).unwrap().unwrap();
    assert!(db.step_selection_range(&scope, &mut range, Some(capture)).unwrap());
    db.c().update_hook(None::<fn(Action, &str, &str, i64)>);
    let writes = updates.load(Ordering::Relaxed);
    println!("unchanged checking: bulk=128 point=1 range=128 actual_row_updates={writes}");

    // The first real change, even after repeated no-ops, freezes the opening
    // value. A second change must not overwrite it, nor freeze new checks in.
    db.set_selection_checked(&scope, track(1), false, Some(capture)).unwrap();
    db.set_selection_checked(&scope, track(1), true, Some(capture)).unwrap();
    db.set_selection_checked(&scope, track(129), true, Some(capture)).unwrap();
    assert_eq!(captured(&db, &scope, capture), (1..=128).map(track).collect::<Vec<_>>());
    db.retire_selection_set(capture).unwrap();
    while db.cleanup_selection_chunk().unwrap().pending {}
    let next = db.begin_selection_capture(&scope, None).unwrap();
    db.set_selection_checked(&scope, track(1), true, Some(next)).unwrap();
    db.set_selection_checked(&scope, track(1), false, Some(next)).unwrap();
    assert_eq!(captured(&db, &scope, next), (1..=129).map(track).collect::<Vec<_>>());
    assert_eq!(db.selection_progress(scope.id, 0).unwrap().checked, 128);
    db.validate_selection_scratch().unwrap();
    db.close().unwrap();
    assert_eq!(writes, 0, "Unchanged checking still writes physical rows");
}

#[test]
fn selection_capture_efficiency_late_insert_failure_keeps_committed_prefix() {
    let sandbox = Sandbox::new("capture-chunk-insert-rollback");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 260).unwrap();
    let scope = ready(&db, songs());
    assert_eq!(apply_all(&db, &scope, true, None), 260);
    let capture = db.begin_selection_capture(&scope, None).unwrap();
    let prefix = db.step_selection_capture(&scope, capture).unwrap();
    assert_eq!((prefix.rows, prefix.checked, prefix.inspected, prefix.complete), (128, 128, 128, false));
    db.c().execute_batch(&format!("CREATE TEMP TRIGGER fail_capture_chunk BEFORE INSERT ON selection_rows WHEN new.set_id={capture} AND new.track_id=255 BEGIN SELECT RAISE(ABORT,'generated late capture insert failure'); END")).unwrap();
    assert!(db.step_selection_capture(&scope, capture).is_err());
    let after = db.selection_progress(capture, 0).unwrap();
    assert_eq!((after.rows, after.checked, after.complete), (128, 128, false));
    assert_eq!(db.c().query_row("SELECT scan_after FROM selection_sets WHERE id=?1", [capture], |r| r.get::<_, i64>(0)).unwrap(), 128);
    assert_eq!(db.c().query_row("SELECT count(*) FROM selection_rows WHERE set_id=?1", [capture], |r| r.get::<_, i64>(0)).unwrap(), 128);
    db.validate_selection_scratch().unwrap();
    db.c().execute_batch("DROP TRIGGER temp.fail_capture_chunk").unwrap();
    let retry = db.step_selection_capture(&scope, capture).unwrap();
    assert_eq!((retry.rows, retry.inspected, retry.complete), (256, 128, false));
    assert_eq!(captured(&db, &scope, capture), (1..=260).map(track).collect::<Vec<_>>());
    db.validate_selection_scratch().unwrap();
    db.close().unwrap();
}

#[test]
fn selection_rank_releases_keys_in_bounded_chunks_preserving_order_and_capture() {
    for direction in [Direction::Ascending, Direction::Descending] {
        let sandbox = Sandbox::new("selection-rank-key-release");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        seed(&db, 270).unwrap();
        let mut expected = Vec::new();
        for id in 1..=270i64 {
            // Long Unicode keys with ties and nonphysical order, generated here.
            let key = format!("{}{:03}", "演奏".repeat(150), (271 - id) / 3);
            db.c().execute("UPDATE tracks SET sort_key=?2 WHERE id=?1", params![id, key]).unwrap();
            expected.push((key, id));
        }
        expected.sort();
        if direction == Direction::Descending { expected.reverse(); }
        let expected: Vec<_> = expected.into_iter().map(|(_, id)| track(id)).collect();
        let scope = db.begin_selection_scope(Source::Songs(Query::new("", direction).unwrap())).unwrap();
        while db.c().query_row("SELECT state FROM selection_sets WHERE id=?1", [scope.id], |r| r.get::<_, i64>(0)).unwrap() == 0 {
            assert!(db.step_selection_scope(&scope).unwrap().inspected <= SELECTION_BATCH);
        }
        let key_bytes = || db.c().query_row("SELECT coalesce(sum(length(sort_key)),0) FROM selection_rows WHERE set_id=?1", [scope.id], |r| r.get::<_, u64>(0)).unwrap();
        let original_bytes = key_bytes();
        assert!(original_bytes > 200_000);
        loop {
            let progress = db.step_selection_scope(&scope).unwrap();
            assert!(progress.inspected <= SELECTION_BATCH);
            let retained_ranked: u64 = db.c().query_row("SELECT coalesce(sum(length(sort_key)),0) FROM selection_rows WHERE set_id=?1 AND ranked=1", [scope.id], |r| r.get(0)).unwrap();
            assert_eq!(retained_ranked, 0, "Ranked rows retained obsolete key payload");
            if progress.complete { break; }
        }
        eprintln!("rank_key_payload: direction={direction:?} rows=270 before={original_bytes} after={}", key_bytes());
        assert_eq!(key_bytes(), 0);
        let mut statement = db.c().prepare("SELECT track_id FROM selection_rows WHERE set_id=?1 ORDER BY ordinal").unwrap();
        let actual = statement.query_map([scope.id], |r| Ok(track(r.get(0)?))).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(actual, expected);
        drop(statement);
        let chosen = [track(1), track(128), track(270)];
        for id in chosen { db.set_selection_checked(&scope, id, true, None).unwrap(); }
        let capture = db.begin_selection_capture(&scope, None).unwrap();
        db.set_selection_checked(&scope, track(128), false, Some(capture)).unwrap();
        let frozen: Vec<_> = expected.into_iter().filter(|id| chosen.contains(id)).collect();
        assert_eq!(captured(&db, &scope, capture), frozen);
        assert!(!db.selection_point(&scope, track(128)).unwrap().checked);
        assert_eq!(key_bytes(), 0, "Checkbox/capture work rehydrated retired keys");
        db.validate_selection_scratch().unwrap();
        db.close().unwrap();
    }
}

#[test]
fn selection_execution_preparations_are_bounded_per_chunk() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let mut measurements = Vec::new();
    for count in [24, 128] {
        let sandbox = Sandbox::new("selection-execution-preparations");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        seed(&db, count).unwrap();
        let scope = db.begin_selection_scope(songs()).unwrap();
        while db
            .c()
            .query_row(
                "SELECT state FROM selection_sets WHERE id=?1",
                [scope.id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
            == 0
        {
            assert!(db.step_selection_scope(&scope).unwrap().inspected <= SELECTION_BATCH);
        }
        let rank = Arc::new(AtomicUsize::new(0));
        let checked = Arc::new(AtomicUsize::new(0));
        let attach = || {
            db.c().flush_prepared_statement_cache();
            let rank = rank.clone();
            let checked = checked.clone();
            db.c().authorizer(Some(move |context: AuthContext<'_>| {
                match context.action {
                    AuthAction::Update {
                        table_name: "selection_rows",
                        column_name: "ordinal",
                    } => {
                        rank.fetch_add(1, Ordering::Relaxed);
                    }
                    AuthAction::Update {
                        table_name: "selection_rows",
                        column_name: "checked",
                    } => {
                        checked.fetch_add(1, Ordering::Relaxed);
                    }
                    _ => {}
                }
                Authorization::Allow
            }));
        };
        attach();
        let progress = db.step_selection_scope(&scope).unwrap();
        assert_eq!(progress.inspected, count);
        db.c()
            .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        while !db.step_selection_scope(&scope).unwrap().complete {}
        attach();
        let (after, inspected, selected, total) =
            db.step_selection_all(&scope, 0, true, None).unwrap();
        db.c()
            .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        assert_eq!(
            (after, inspected, selected, total),
            (count as i64, count, count as u64, count as u64)
        );
        assert_eq!(apply_all(&db, &scope, false, None), 0);
        db.validate_selection_scratch().unwrap();
        let counts = (
            count,
            rank.load(Ordering::Relaxed),
            checked.load(Ordering::Relaxed),
        );
        println!(
            "selection execution: rows={}, rank UPDATE preparations={}, checked UPDATE preparations={}",
            counts.0, counts.1, counts.2
        );
        measurements.push(counts);
        db.close().unwrap();
    }
    // One authorizer event for the named updated column per SQL compilation.
    // Keep the same cold-cache bound for a short and a full physical chunk.
    for (rows, rank, checked) in measurements {
        assert_eq!((rank, checked), (1, 1), "{rows} rows");
    }
}

#[test]
fn selection_execution_rank_failure_rolls_back_receipt_and_retries() {
    let sandbox = Sandbox::new("selection-execution-rank-rollback");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 129).unwrap();
    let scope = db.begin_selection_scope(songs()).unwrap();
    while db
        .c()
        .query_row(
            "SELECT state FROM selection_sets WHERE id=?1",
            [scope.id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
        == 0
    {
        db.step_selection_scope(&scope).unwrap();
    }
    let before = db.selection_progress(scope.id, 0).unwrap();
    let before_keys: u64 = db.c().query_row("SELECT sum(length(sort_key)) FROM selection_rows WHERE set_id=?1", [scope.id], |r| r.get(0)).unwrap();
    db.c().execute_batch("CREATE TEMP TRIGGER fail_rank BEFORE UPDATE OF ordinal ON selection_rows WHEN new.ordinal=64 BEGIN SELECT RAISE(ABORT,'generated rank failure'); END").unwrap();
    assert!(db.step_selection_scope(&scope).is_err());
    assert!(db.c().is_autocommit());
    let failed_keys: u64 = db.c().query_row("SELECT sum(length(sort_key)) FROM selection_rows WHERE set_id=?1", [scope.id], |r| r.get(0)).unwrap();
    assert_eq!(failed_keys, before_keys, "Failed ranking retired retry keys");
    let after = db.selection_progress(scope.id, 0).unwrap();
    assert_eq!(
        (before.rows, before.checked, before.complete),
        (after.rows, after.checked, after.complete)
    );
    assert_eq!(
        db.c()
            .query_row(
                "SELECT count(*) FROM selection_rows WHERE set_id=?1 AND ranked=1",
                [scope.id],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    assert_eq!(
        db.c()
            .query_row(
                "SELECT rank_count FROM selection_sets WHERE id=?1",
                [scope.id],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    db.c().execute_batch("DROP TRIGGER temp.fail_rank").unwrap();
    assert_eq!(db.step_selection_scope(&scope).unwrap().inspected, 128);
    assert!(db.step_selection_scope(&scope).unwrap().complete);
    let mut statement = db
        .c()
        .prepare("SELECT ordinal FROM selection_rows WHERE set_id=?1 ORDER BY ordinal")
        .unwrap();
    let ordinals = statement
        .query_map([scope.id], |r| r.get::<_, i64>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(ordinals, (0..129).collect::<Vec<_>>());
    drop(statement);
    db.validate_selection_scratch().unwrap();
    db.close().unwrap();
}

fn ready(db: &Database, source: Source) -> Scope {
    let scope = db.begin_selection_scope(source).unwrap();
    for _ in 0..100 {
        let progress = db.step_selection_scope(&scope).unwrap();
        assert!(progress.inspected <= 128);
        if progress.complete {
            return scope;
        }
    }
    panic!("scope did not finish")
}
fn captured(db: &Database, scope: &Scope, id: i64) -> Vec<TrackId> {
    loop {
        if db.step_selection_capture(scope, id).unwrap().complete {
            break;
        }
    }
    let mut after = None;
    let mut result = Vec::new();
    loop {
        let page = db.selection_page(scope, id, after).unwrap();
        result.extend(page.rows().map(|r| r.track()));
        after = page.next_after();
        if after.is_none() {
            break;
        }
    }
    result
}
#[test]
fn selection_display_order_matches_all_table_orders_and_filter() {
    let sandbox = Sandbox::new("selection-orders");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 407).unwrap();
    db.c().execute("UPDATE tracks SET artist=CASE WHEN id%3=0 THEN '' WHEN id%3=1 THEN 'B' ELSE 'A' END,album=CASE WHEN id%2=0 THEN 'same' ELSE '' END",[]).unwrap();
    db.c().execute("INSERT INTO track_dates SELECT id,CASE WHEN id%3=0 THEN '' WHEN id%3=1 THEN '2026' ELSE '2025' END FROM tracks",[]).unwrap();
    for column in [
        SortColumn::Title,
        SortColumn::Artist,
        SortColumn::Album,
        SortColumn::Date,
    ] {
        for direction in [Direction::Ascending, Direction::Descending] {
            for search in ["", "0000001", "no-match"] {
                let query = Query::ordered(search, column, direction).unwrap();
                let scope = ready(&db, Source::Songs(query.clone()));
                let mut actual = Vec::new();
                let mut after = None;
                loop {
                    let page = db.selection_page(&scope, scope.id, after).unwrap();
                    actual.extend(page.rows().map(|r| r.track()));
                    after = page.next_after();
                    if after.is_none() {
                        break;
                    }
                }
                let mut expected = Vec::new();
                let budget = PageBudget::new();
                for offset in (0..512).step_by(128) {
                    let page = db
                        .page(&query, offset, budget.reserve().unwrap(), 1)
                        .unwrap();
                    expected.extend(page.rows().iter().map(|r| r.id()));
                    if page.rows().len() < 128 {
                        break;
                    }
                }
                assert_eq!(actual, expected, "{column:?}/{direction:?}/{search}");
                db.retire_selection_set(scope.id).unwrap();
                while db.cleanup_selection_chunk().unwrap().pending {}
            }
        }
    }
}
#[test]
fn selection_offscreen_range_and_capture_first_write_freeze() {
    let sandbox = Sandbox::new("selection-range-freeze");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 420).unwrap();
    let scope = ready(&db, songs());
    assert!(
        db.click_selection(&scope, track(11), true, false, None)
            .unwrap()
            .is_none()
    );
    let mut range = db
        .click_selection(&scope, track(400), true, true, None)
        .unwrap()
        .unwrap();
    let mut steps = 0;
    while !db.step_selection_range(&scope, &mut range, None).unwrap() {
        steps += 1;
    }
    assert_eq!(steps, 3);
    let capture = db.begin_selection_capture(&scope, None).unwrap();
    // Toggle both ahead of and behind the later physical copy cursor.
    db.set_selection_checked(&scope, track(12), false, Some(capture))
        .unwrap();
    db.set_selection_checked(&scope, track(1), true, Some(capture))
        .unwrap();
    assert!(!db.step_selection_capture(&scope, capture).unwrap().complete);
    db.set_selection_checked(&scope, track(12), true, Some(capture))
        .unwrap();
    db.set_selection_checked(&scope, track(12), false, Some(capture))
        .unwrap();
    db.set_selection_checked(&scope, track(399), false, Some(capture))
        .unwrap();
    db.set_selection_checked(&scope, track(420), true, Some(capture))
        .unwrap();
    assert_eq!(
        captured(&db, &scope, capture),
        (11..=400).map(track).collect::<Vec<_>>()
    );
    let row = db
        .begin_selection_capture(&scope, Some(track(419)))
        .unwrap();
    assert_eq!(captured(&db, &scope, row), [track(419)]);
    db.validate_selection_scratch().unwrap();
}
#[test]
fn selection_stale_library_membership_head_and_source_loss_reject_access() {
    let sandbox = Sandbox::new("selection-stale");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 3).unwrap();
    let base = db
        .create_playlist(CollectionName::new("Source").unwrap())
        .unwrap();
    let base = db.append_member(base, track(1)).unwrap();
    let scope = ready(
        &db,
        Source::Members {
            order: MemberOrder::Sorted,
            stamp: base,
            query: Query::new("", Direction::Ascending).unwrap(),
        },
    );
    let pin = db.pin_collection_generation(base).unwrap();
    let capture = db.begin_selection_capture(&scope, Some(track(1))).unwrap();
    let next = db.remove_member(base, track(1)).unwrap();
    assert!(db.check_capture_ready(&scope, capture).is_err());
    db.retire_selection_set(scope.id).unwrap();
    db.retire_selection_set(capture).unwrap();
    db.release_collection_generation(pin).unwrap();
    while db.cleanup_selection_chunk().unwrap().pending {}
    let scope = ready(
        &db,
        Source::Members {
            order: MemberOrder::Sorted,
            stamp: next,
            query: Query::new("", Direction::Ascending).unwrap(),
        },
    );
    let capture = db.begin_selection_capture(&scope, None).unwrap();
    let pin = db.pin_collection_generation(next).unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::Replace(next))
        .unwrap();
    db.stage_membership_chunk(draft, &[track(3)]).unwrap();
    db.seal_membership_snapshot(draft).unwrap();
    let next = db.publish_membership_snapshot(draft).unwrap();
    assert!(db.check_capture_ready(&scope, capture).is_err());
    db.retire_selection_set(scope.id).unwrap();
    db.retire_selection_set(capture).unwrap();
    db.release_collection_generation(pin).unwrap();
    while db.cleanup_selection_chunk().unwrap().pending {}
    let scope = ready(&db, songs());
    let capture = db.begin_selection_capture(&scope, Some(track(2))).unwrap();
    db.c()
        .execute("UPDATE tracks SET missing=1 WHERE id=2", [])
        .unwrap();
    db.c()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    assert!(db.selection_page(&scope, capture, None).is_err());
    db.retire_selection_set(scope.id).unwrap();
    db.retire_selection_set(capture).unwrap();
    while db.cleanup_selection_chunk().unwrap().pending {}
    let current = db.collection_summary(next.id).unwrap().stamp;
    let scope = ready(
        &db,
        Source::Members {
            order: MemberOrder::Sorted,
            stamp: current,
            query: Query::new("", Direction::Ascending).unwrap(),
        },
    );
    db.delete_collection(current, db.collection_state().unwrap())
        .unwrap();
    assert!(db.check_selection_scope(&scope).is_err());
}
#[test]
fn selection_cleanup_reopen_resume_backpressure_and_strict_previous_schema() {
    let sandbox = Sandbox::new("selection-cleanup");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 420).unwrap();
    let scope = ready(&db, songs());
    db.click_selection(&scope, track(1), true, false, None)
        .unwrap();
    let cap = db.begin_selection_capture(&scope, None).unwrap();
    db.step_selection_capture(&scope, cap).unwrap();
    // Four physical scratch owners are the hard admission cap, not just a Vec cap.
    db.new_selection_set(1).unwrap();
    db.new_selection_set(1).unwrap();
    assert!(db.new_selection_set(1).is_err());
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.abandon_selection_scratch().unwrap();
    let first = db.cleanup_selection_chunk().unwrap();
    assert_eq!(first.removed_rows, 128);
    assert!(first.pending);
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let mut steps = 0;
    loop {
        let cleanup = db.cleanup_selection_chunk().unwrap();
        assert!(cleanup.removed_rows <= 128);
        steps += 1;
        if !cleanup.pending {
            break;
        }
    }
    assert!(steps >= 5);
    db.validate_selection_scratch().unwrap();
    db.c().pragma_update(None, "user_version", 9).unwrap();
    db.close().unwrap();
    let before = std::fs::read(sandbox.paths.database_path()).unwrap();
    assert!(matches!(
        Database::open(sandbox.paths.clone()),
        Err(LibraryError::InvalidSchema)
    ));
    assert_eq!(
        before,
        std::fs::read(sandbox.paths.database_path()).unwrap()
    );
}
#[test]
fn selection_order_and_continuation_queries_use_bounded_indices() {
    let sandbox = Sandbox::new("selection-plans");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 500).unwrap();
    for sql in [
        "SELECT track_id FROM selection_rows INDEXED BY selection_order_asc WHERE set_id=1 AND ranked=0 ORDER BY blank,sort_key,tie LIMIT 128",
        "SELECT track_id FROM selection_rows INDEXED BY selection_order_desc WHERE set_id=1 AND ranked=0 ORDER BY blank,sort_key DESC,tie LIMIT 128",
        "SELECT track_id FROM selection_rows WHERE set_id=1 AND ordinal>100 AND ordinal<=400 ORDER BY ordinal LIMIT 128",
        "SELECT track_id FROM selection_rows WHERE set_id=1 AND track_id>100 ORDER BY track_id LIMIT 128",
    ] {
        let plans: Vec<String> = db
            .c()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map([], |r| r.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(plans.iter().any(|p| p.contains("SEARCH")), "{plans:?}");
        assert!(
            !plans
                .iter()
                .any(|p| p.contains("TEMP B-TREE") || p.contains("SCAN")),
            "{plans:?}"
        );
    }
}

#[test]
fn selection_chunk_failures_roll_back_order_range_capture_and_receipts() {
    let sandbox = Sandbox::new("selection-rollback");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 100).unwrap();
    let scope = db.begin_selection_scope(songs()).unwrap();
    db.c().execute_batch("CREATE TEMP TRIGGER fail_scope BEFORE INSERT ON selection_rows WHEN new.track_id=3 BEGIN SELECT RAISE(ABORT,'generated scope failure'); END").unwrap();
    assert!(db.step_selection_scope(&scope).is_err());
    assert_eq!(db.selection_progress(scope.id, 0).unwrap().rows, 0);
    db.c()
        .execute_batch("DROP TRIGGER temp.fail_scope")
        .unwrap();
    while !db.step_selection_scope(&scope).unwrap().complete {}
    db.click_selection(&scope, track(1), true, false, None)
        .unwrap();
    let mut range = db
        .click_selection(&scope, track(100), true, true, None)
        .unwrap()
        .unwrap();
    let capture = db.begin_selection_capture(&scope, None).unwrap();
    db.c().execute_batch("CREATE TEMP TRIGGER fail_range BEFORE UPDATE OF checked ON selection_rows WHEN new.track_id=3 BEGIN SELECT RAISE(ABORT,'generated range failure'); END").unwrap();
    let after = range.after;
    assert!(
        db.step_selection_range(&scope, &mut range, Some(capture))
            .is_err()
    );
    assert_eq!(range.after, after);
    assert_eq!(db.selection_progress(scope.id, 0).unwrap().checked, 1);
    db.c()
        .execute_batch("DROP TRIGGER temp.fail_range")
        .unwrap();
    assert!(
        db.step_selection_range(&scope, &mut range, Some(capture))
            .unwrap()
    );
    assert_eq!(captured(&db, &scope, capture), [track(1)]);
    let before: i64 = db
        .c()
        .query_row("SELECT count(*) FROM selection_sets", [], |r| r.get(0))
        .unwrap();
    db.c().execute_batch("CREATE TEMP TRIGGER fail_capture BEFORE INSERT ON selection_rows BEGIN SELECT RAISE(ABORT,'generated capture failure'); END").unwrap();
    assert!(db.begin_selection_capture(&scope, Some(track(3))).is_err());
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM selection_sets", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        before
    );
    db.c()
        .execute_batch("DROP TRIGGER temp.fail_capture")
        .unwrap();
    db.validate_selection_scratch().unwrap();
}

#[test]
fn selection_unbuilt_point_actions_do_not_prepare_unrelated_rows() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let mut observations = Vec::new();
    for size in [10, 100_000] {
        let sandbox = Sandbox::new("selection-unbuilt-points");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        seed(&db, size).unwrap();
        let scope = db.begin_selection_scope(songs()).unwrap();
        let target = track(size as i64);
        let counter = Arc::new(AtomicUsize::new(0));
        let calls = counter.clone();
        db.c().progress_handler(
            1,
            Some(move || {
                calls.fetch_add(1, Ordering::Relaxed);
                false
            }),
        );
        assert!(!db.selection_point(&scope, target).unwrap().checked);
        db.click_selection(&scope, target, true, false, None)
            .unwrap();
        let capture = db.begin_selection_capture(&scope, Some(target)).unwrap();
        db.check_capture_ready(&scope, capture).unwrap();
        db.click_selection(&scope, target, false, false, Some(capture))
            .unwrap();
        let page = db.selection_page(&scope, capture, None).unwrap();
        let row = page.rows().next().unwrap();
        assert_eq!(row.track(), target);
        assert_eq!(row.ordinal(), 0);
        assert!(row.checked());
        let instructions = counter.load(Ordering::Relaxed);
        db.c().progress_handler(0, None::<fn() -> bool>);
        let progress = db.selection_progress(scope.id, 0).unwrap();
        assert!(!progress.complete);
        assert_eq!(progress.rows, 1);
        assert_eq!(progress.checked, 0);
        let (cursor, ranks): (i64, i64) = db
            .c()
            .query_row(
                "SELECT scan_after,rank_count FROM selection_sets WHERE id=?1",
                [scope.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((cursor, ranks), (0, 0));
        assert!(instructions < 5000, "unexpected point scan: {instructions}");
        db.validate_selection_scratch().unwrap();
        observations.push(instructions);
        println!(
            "unbuilt point sequence: source_rows={size}, VM_callbacks={instructions}, source_rows_staged=1, BuildScope_calls=0"
        );
    }
    assert!(
        observations[1] <= observations[0] + 100,
        "unrelated rows expanded point VM work: {observations:?}"
    );
}

#[test]
fn selection_point_validation_rejects_filter_availability_membership_and_stale_scope() {
    let sandbox = Sandbox::new("selection-point-guards");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 12).unwrap();
    let scope = db
        .begin_selection_scope(Source::Songs(
            Query::new("no-match", Direction::Ascending).unwrap(),
        ))
        .unwrap();
    assert!(db.begin_selection_capture(&scope, Some(track(1))).is_err());
    assert!(
        db.click_selection(&scope, track(1), true, false, None)
            .is_err()
    );
    db.retire_selection_set(scope.id).unwrap();
    while db.cleanup_selection_chunk().unwrap().pending {}
    let scope = db.begin_selection_scope(songs()).unwrap();
    db.c()
        .execute("UPDATE tracks SET missing=1 WHERE id=2", [])
        .unwrap();
    db.c()
        .execute("DELETE FROM source_memberships WHERE track_id=3", [])
        .unwrap();
    for target in [track(2), track(3), track(100)] {
        assert!(db.selection_point(&scope, target).is_err());
        assert!(db.begin_selection_capture(&scope, Some(target)).is_err());
    }
    db.c()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    assert!(db.begin_selection_capture(&scope, Some(track(1))).is_err());
    db.retire_selection_set(scope.id).unwrap();
    while db.cleanup_selection_chunk().unwrap().pending {}
    let stamp = db
        .create_playlist(CollectionName::new("Point members").unwrap())
        .unwrap();
    let stamp = db.append_member(stamp, track(1)).unwrap();
    let scope = db
        .begin_selection_scope(Source::Members {
            stamp,
            query: Query::new("", Direction::Ascending).unwrap(),
            order: MemberOrder::Stored,
        })
        .unwrap();
    assert!(db.begin_selection_capture(&scope, Some(track(4))).is_err());
    assert!(!db.selection_point(&scope, track(1)).unwrap().checked);
    db.remove_member(stamp, track(1)).unwrap();
    assert!(db.selection_point(&scope, track(1)).is_err());
}

#[test]
fn selection_checked_freeze_precedes_lazy_sorted_preparation_and_sparse_merging() {
    let sandbox = Sandbox::new("selection-lazy-freeze");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 400).unwrap();
    let scope = db
        .begin_selection_scope(Source::Songs(
            Query::new("", Direction::Descending).unwrap(),
        ))
        .unwrap();
    for target in [track(2), track(300)] {
        db.click_selection(&scope, target, true, false, None)
            .unwrap();
    }
    assert_eq!(db.selection_progress(scope.id, 0).unwrap().rows, 2);
    let capture = db.begin_selection_capture(&scope, None).unwrap();
    db.set_selection_checked(&scope, track(2), false, Some(capture))
        .unwrap();
    db.set_selection_checked(&scope, track(1), true, Some(capture))
        .unwrap();
    assert!(!db.step_selection_capture(&scope, capture).unwrap().complete);
    db.set_selection_checked(&scope, track(399), true, Some(capture))
        .unwrap();
    db.set_selection_checked(&scope, track(300), false, Some(capture))
        .unwrap();
    assert_eq!(captured(&db, &scope, capture), [track(300), track(2)]);
    let progress = db.selection_progress(scope.id, 0).unwrap();
    assert!(progress.complete);
    assert_eq!((progress.rows, progress.checked), (400, 2));
    db.validate_selection_scratch().unwrap();
}

#[test]
fn selection_stored_and_sorted_modes_drive_lazy_shift_and_capture_in_actual_display_order() {
    let sandbox = Sandbox::new("selection-member-orders");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 5).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Order modes").unwrap())
        .unwrap();
    for id in [3, 5, 1, 2, 4] {
        stamp = db.append_member(stamp, track(id)).unwrap();
    }
    stamp = db.remove_member(stamp, track(5)).unwrap();
    assert_eq!(MemberOrder::default(), MemberOrder::Stored);
    for order in [MemberOrder::Stored, MemberOrder::Sorted] {
        let scope = db
            .begin_selection_scope(Source::Members {
                stamp,
                query: Query::new("", Direction::Ascending).unwrap(),
                order,
            })
            .unwrap();
        db.click_selection(&scope, track(3), true, false, None)
            .unwrap();
        let mut range = db
            .click_selection(&scope, track(2), true, true, None)
            .unwrap()
            .unwrap();
        let mut steps = 0;
        while !db.step_selection_range(&scope, &mut range, None).unwrap() {
            steps += 1;
            assert!(steps < 10);
        }
        let page = db.selection_page(&scope, scope.id, None).unwrap();
        let rows: Vec<_> = page
            .rows()
            .map(|r| (r.track().get(), r.ordinal()))
            .collect();
        let expected = if order == MemberOrder::Stored {
            vec![(3, 0), (1, 2), (2, 3), (4, 4)]
        } else {
            vec![(1, 0), (2, 1), (3, 2), (4, 3)]
        };
        assert_eq!(rows, expected);
        let capture = db.begin_selection_capture(&scope, None).unwrap();
        let expected = if order == MemberOrder::Stored {
            vec![track(3), track(1), track(2)]
        } else {
            vec![track(2), track(3)]
        };
        assert_eq!(captured(&db, &scope, capture), expected);
        db.validate_selection_scratch().unwrap();
        db.retire_selection_set(scope.id).unwrap();
        db.retire_selection_set(capture).unwrap();
        while db.cleanup_selection_chunk().unwrap().pending {}
    }
}

#[test]
fn native06_retired_capture_limit_is_exact_and_reclaim_preserves_live_scope() {
    let sandbox = Sandbox::new("native06-selection-cap-proof");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 300).unwrap();
    let scope = ready(&db, songs());
    // Three transferred captures were later marked retired by the action owner.
    // Keep a large first capture to distinguish bounded chunks from whole-set deletion.
    for index in 0..3 {
        let id = db
            .begin_selection_capture(&scope, (index != 0).then_some(track(1)))
            .unwrap();
        if index == 0 {
            for row in 1..=300 {
                db.click_selection(&scope, track(row), true, false, None)
                    .unwrap();
            }
            captured(&db, &scope, id);
        }
        db.retire_selection_set(id).unwrap();
    }
    let sets: Vec<(i64, i64, i64)> = db
        .c()
        .prepare("SELECT kind,state,row_count FROM selection_sets ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    println!("native06 physical selection sets (kind,state,rows): {sets:?}");
    assert_eq!(sets, vec![(0, 2, 300), (1, 3, 300), (1, 3, 1), (1, 3, 1)]);
    let error = db
        .begin_selection_capture(&scope, Some(track(2)))
        .unwrap_err();
    let LibraryError::Io(io) = &error else {
        panic!("unexpected error {error:?}")
    };
    assert_eq!(io.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(io.raw_os_error(), None);
    assert_eq!(
        io.get_ref().unwrap().downcast_ref::<CollectionError>(),
        Some(&CollectionError::Busy)
    );
    println!(
        "native06 exact refusal: {error:?}; OS code={:?}; no SQLite failure",
        io.raw_os_error()
    );
    let mut chunks = Vec::new();
    loop {
        let p = db.cleanup_selection_chunk().unwrap();
        chunks.push((p.removed_rows, p.removed_set, p.pending));
        assert!(p.removed_rows <= 128);
        if !p.pending {
            break;
        }
        assert!(chunks.len() < 8);
    }
    println!("native06 bounded reclamation: {chunks:?}");
    assert_eq!(
        chunks,
        vec![
            (128, false, true),
            (128, false, true),
            (44, true, true),
            (1, true, true),
            (1, true, false)
        ]
    );
    assert_eq!(db.selection_progress(scope.id, 0).unwrap().checked, 300);
    let next = db.begin_selection_capture(&scope, Some(track(2))).unwrap();
    assert_eq!(
        db.selection_page(&scope, next, None)
            .unwrap()
            .rows()
            .next()
            .unwrap()
            .track(),
        track(2)
    );
    db.retire_selection_set(next).unwrap();
    db.retire_selection_set(scope.id).unwrap();
    while db.cleanup_selection_chunk().unwrap().pending {}
    db.close().unwrap();
}

fn apply_all(db: &Database, scope: &Scope, checked: bool, capture: Option<i64>) -> u64 {
    let mut after = 0;
    loop {
        let (next, inspected, count, _) = db
            .step_selection_all(scope, after, checked, capture)
            .unwrap();
        assert!(inspected <= 128);
        after = next;
        if inspected < 128 {
            return count;
        }
    }
}
#[test]
fn selection_all_sizes_offscreen_counts_clear_and_indexed_prefixes() {
    for count in [0, 1, 127, 128, 129, 10_000] {
        let sandbox = Sandbox::new(&format!("selection-all-{count}"));
        let db = Database::open(sandbox.paths.clone()).unwrap();
        seed(&db, count).unwrap();
        let scope = db.begin_selection_scope(songs()).unwrap();
        loop {
            let p = db.step_selection_scope(&scope).unwrap();
            assert!(p.inspected <= 128);
            if p.complete {
                break;
            }
        }
        assert_eq!(apply_all(&db, &scope, true, None), count as u64);
        for id in [1, count / 2, count] {
            if id > 0 && id <= count {
                assert!(
                    db.selection_point(&scope, track(id as i64))
                        .unwrap()
                        .checked
                );
            }
        }
        assert_eq!(apply_all(&db, &scope, false, None), 0);
        assert_eq!(db.selection_progress(scope.id, 0).unwrap().checked, 0);
        db.validate_selection_scratch().unwrap();
        println!(
            "All-selection size {count}: exact full count, offscreen points, clear and scratch validation passed"
        );
    }
}
#[test]
fn selection_all_preserves_building_capture_and_explicit_shift_anchor() {
    let sandbox = Sandbox::new("selection-all-freeze-anchor");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 300).unwrap();
    let scope = ready(&db, songs());
    db.click_selection(&scope, track(10), true, false, None)
        .unwrap();
    let capture = db.begin_selection_capture(&scope, None).unwrap();
    assert_eq!(apply_all(&db, &scope, true, Some(capture)), 300);
    assert_eq!(captured(&db, &scope, capture), vec![track(10)]);
    let mut range = db
        .click_selection(&scope, track(140), false, true, Some(capture))
        .unwrap()
        .unwrap();
    while !db
        .step_selection_range(&scope, &mut range, Some(capture))
        .unwrap()
    {}
    assert!(db.selection_point(&scope, track(9)).unwrap().checked);
    assert!(!db.selection_point(&scope, track(10)).unwrap().checked);
    assert!(!db.selection_point(&scope, track(140)).unwrap().checked);
    assert!(db.selection_point(&scope, track(141)).unwrap().checked);
    let single = db
        .begin_selection_capture(&scope, Some(track(200)))
        .unwrap();
    assert_eq!(captured(&db, &scope, single), vec![track(200)]);
}
#[test]
fn selection_all_filtered_detail_gaps_and_chunk_failure_preserve_prefix() {
    let sandbox = Sandbox::new("selection-all-detail-filter");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 300).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Generated detail").unwrap())
        .unwrap();
    for id in [1, 10, 129, 140, 299] {
        stamp = db.append_member(stamp, track(id)).unwrap();
    }
    stamp = db.remove_member(stamp, track(10)).unwrap();
    for order in [MemberOrder::Stored, MemberOrder::Sorted] {
        let scope = ready(
            &db,
            Source::Members {
                stamp,
                query: Query::new("", Direction::Descending).unwrap(),
                order,
            },
        );
        assert_eq!(apply_all(&db, &scope, true, None), 4);
        let c = db.begin_selection_capture(&scope, None).unwrap();
        let ids = captured(&db, &scope, c);
        assert_eq!(ids.len(), 4);
        assert!(!ids.contains(&track(10)));
        db.retire_selection_set(c).unwrap();
        db.retire_selection_set(scope.id).unwrap();
        while db.cleanup_selection_chunk().unwrap().pending {}
    }
    let scope = ready(
        &db,
        Source::Songs(Query::new("0000001", Direction::Ascending).unwrap()),
    );
    // The substring matches title number1 and10..19, each repeated10 times.
    assert_eq!(apply_all(&db, &scope, true, None), 110);
    assert!(db.selection_point(&scope, track(1)).is_err());
    db.retire_selection_set(scope.id).unwrap();
    while db.cleanup_selection_chunk().unwrap().pending {}
    let scope = ready(&db, songs());
    let (after, n, count, _) = db.step_selection_all(&scope, 0, true, None).unwrap();
    assert_eq!((n, count), (128, 128));
    db.c().execute_batch("CREATE TEMP TRIGGER fail_all BEFORE UPDATE OF checked ON selection_rows WHEN new.track_id=140 BEGIN SELECT RAISE(ABORT,'generated all failure'); END").unwrap();
    assert!(db.step_selection_all(&scope, after, true, None).is_err());
    assert_eq!(db.selection_progress(scope.id, 0).unwrap().checked, 128);
    assert!(!db.selection_point(&scope, track(129)).unwrap().checked);
    db.validate_selection_scratch().unwrap();
}

#[test]
fn playlist_all_store_transactional_count_and_physical_index_are_bounded() {
    let sandbox = Sandbox::new("playlist-all-store-summary");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 1).unwrap();
    let mut ids = Vec::new();
    for _ in 0..270 {
        let p = db
            .create_playlist(CollectionName::new("Generated").unwrap())
            .unwrap();
        let CollectionId::Playlist(id) = p.id else {
            panic!()
        };
        ids.push(id);
    }
    let scope = db
        .playlist_open_scope(db.collection_state().unwrap().catalog_revision, false)
        .unwrap();
    let (after, inspected, _, count) = db.playlist_all_step(scope, 0, true).unwrap();
    assert_eq!(inspected, 128);
    assert_eq!(count, 128);
    db.c().execute_batch("CREATE TEMP TRIGGER fail_playlist_all BEFORE INSERT ON playlist_rows WHEN new.playlist_id=140 BEGIN SELECT RAISE(ABORT,'generated playlist all failure'); END").unwrap();
    assert!(db.playlist_all_step(scope, after, true).is_err());
    assert_eq!(db.playlist_checked_count(scope).unwrap(), 128);
    db.c()
        .execute_batch("DROP TRIGGER temp.fail_playlist_all")
        .unwrap();
    let mut after = after;
    loop {
        let (next, inspected, _, _) = db.playlist_all_step(scope, after, true).unwrap();
        after = next;
        if inspected < 128 {
            break;
        }
    }
    assert_eq!(db.playlist_checked_count(scope).unwrap(), 270);
    db.playlist_click(scope, ids[269], false).unwrap();
    assert_eq!(db.playlist_checked_count(scope).unwrap(), 269);
    let plans: Vec<String> = db
        .c()
        .prepare(
            "EXPLAIN QUERY PLAN SELECT id,kind FROM collections WHERE id>10 ORDER BY id LIMIT 128",
        )
        .unwrap()
        .query_map([], |r| r.get(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(plans.iter().any(|p| p.contains("SEARCH")));
    assert!(
        !plans
            .iter()
            .any(|p| p.contains("SCAN") || p.contains("TEMP B-TREE")),
        "{plans:?}"
    );
    db.validate_playlist_scratch().unwrap();
}

