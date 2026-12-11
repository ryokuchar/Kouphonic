//! Count correctness and query-plan regression, plus an opt-in Release diagnostic.
//! Fixtures contain synthetic metadata only and are inserted one row at a time.

use super::*;
use crate::test_support::Sandbox;
use std::{fs, time::Instant};

const FORCED_COUNT_SQL: &str =
    "SELECT count(*) FROM tracks NOT INDEXED WHERE missing=0 AND instr(search_key,?1)>0";
const MATCH_FILTER: &str = "NEEDLE%_曲'";
const ABSENT_FILTER: &str = "absent-xyz";
const OBSERVATIONS: usize = 50;

#[derive(Clone, Copy)]
struct Fixture {
    rows: usize,
    visible_percent: usize,
    key_bytes: usize,
}

#[derive(Debug)]
struct Selectivity {
    visible: u64,
    matches_all: u64,
    matches_visible: u64,
}

fn seed_count_fixture(db: &Database, fixture: Fixture) -> rusqlite::Result<Selectivity> {
    assert!(fixture.rows > 0 && fixture.visible_percent <= 100);
    assert!((64..=98_304).contains(&fixture.key_bytes));
    let tx = db.c().unchecked_transaction()?;
    let mut selectivity = Selectivity {
        visible: 0,
        matches_all: 0,
        matches_visible: 0,
    };
    {
        let mut statement = tx.prepare(
            "INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key,missing) VALUES(?1,?1,'Synthetic','','',?2,?3,?4)",
        )?;
        for row in 0..fixture.rows {
            // Each 100-row group has the stated visible fraction. The match
            // pattern shifts between groups, so sparse membership is not
            // perfectly correlated with matching metadata.
            let visible = row % 100 < fixture.visible_percent;
            let matches = (row / 100 + row % 100).is_multiple_of(4);
            let suffix = if matches {
                ";needle%_曲'"
            } else {
                ";other-text"
            };
            // Place the marker at the end to exercise full-length substring
            // work. At most one bounded row key exists in the seeding loop.
            let mut key = "x".repeat(fixture.key_bytes - suffix.len());
            key.push_str(suffix);
            let path = format!("synthetic-count-{row}");
            // Permute sort order relative to insertion order (37 is coprime
            // with the 200/1k/10k fixture sizes), without adding an extra index.
            let sort = format!("{:08}", row * 37 % fixture.rows);
            statement.execute(params![path.as_bytes(), sort, key, i64::from(!visible)])?;
            selectivity.visible += u64::from(visible);
            selectivity.matches_all += u64::from(matches);
            selectivity.matches_visible += u64::from(visible && matches);
        }
    }
    tx.execute("UPDATE library_state SET revision=revision+1", [])?;
    tx.commit()?;
    Ok(selectivity)
}

fn count_plan(db: &Database, sql: &str, search: &str) -> Vec<String> {
    let mut statement = db
        .c()
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    statement
        .query_map([search], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn count_with_sql(db: &Database, sql: &str, search: &str) -> u64 {
    db.c()
        .prepare_cached(sql)
        .unwrap()
        .query_row([search], |row| row.get(0))
        .unwrap()
}

#[test]
fn count_correctness_dense_partial_sparse_short_and_long_keys() {
    for visible_percent in [100, 50, 1] {
        for key_bytes in [64, 32_000] {
            let sandbox = Sandbox::new("count-correctness");
            let db = Database::open(sandbox.paths.clone()).unwrap();
            let fixture = Fixture {
                rows: 200,
                visible_percent,
                key_bytes,
            };
            let expected = seed_count_fixture(&db, fixture).unwrap();
            assert_eq!(expected.visible, (2 * visible_percent) as u64);
            assert_eq!(expected.matches_all, 50);
            assert_eq!(
                expected.matches_visible,
                match visible_percent {
                    100 => 50,
                    50 => 25,
                    1 => 1,
                    _ => unreachable!(),
                }
            );
            for direction in [Direction::Ascending, Direction::Descending] {
                for (filter, count) in [
                    ("", expected.visible),
                    (MATCH_FILTER, expected.matches_visible),
                    (ABSENT_FILTER, 0),
                    (";", expected.visible),
                ] {
                    let query = Query::new(filter, direction).unwrap();
                    assert_eq!(
                        db.count(&query).unwrap(),
                        count,
                        "{fixture_rows}/{visible_percent}/{key_bytes}/{filter}",
                        fixture_rows = fixture.rows
                    );
                    if !filter.is_empty() {
                        assert_eq!(
                            count_with_sql(&db, FILTERED_COUNT_SQL, query.search()),
                            count
                        );
                        assert_eq!(count_with_sql(&db, FORCED_COUNT_SQL, query.search()), count);
                    }
                }
            }
            // Cached counts must observe live membership changes on the same
            // owning connection; no all-row or historical count cache is used.
            db.c()
                .execute("UPDATE tracks SET missing=1 WHERE id=1", [])
                .unwrap();
            let query = Query::new(MATCH_FILTER, Direction::Ascending).unwrap();
            assert_eq!(db.count(&query).unwrap(), expected.matches_visible - 1);
            db.c()
                .execute("UPDATE tracks SET missing=0 WHERE id=1", [])
                .unwrap();
            assert_eq!(db.count(&query).unwrap(), expected.matches_visible);
        }
    }
}

#[test]
fn filtered_count_keeps_sparse_partial_index_plan_available() {
    let sandbox = Sandbox::new("count-plan");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed_count_fixture(
        &db,
        Fixture {
            rows: 200,
            visible_percent: 1,
            key_bytes: 64,
        },
    )
    .unwrap();
    // Assert the required object is available to the pinned planner, without
    // matching unstable EXPLAIN wording or imposing a wall-clock threshold.
    // FILTERED_COUNT_SQL is the same constant used by Database::count.
    let plan = count_plan(&db, FILTERED_COUNT_SQL, ABSENT_FILTER);
    assert!(
        plan.iter()
            .any(|detail| detail.contains("tracks_visible_sort")),
        "{plan:?}"
    );
    let forced = count_plan(&db, FORCED_COUNT_SQL, ABSENT_FILTER);
    assert!(
        !forced
            .iter()
            .any(|detail| detail.contains("tracks_visible_sort")),
        "{forced:?}"
    );
}

fn distribution(values: &[f64]) -> serde_json::Value {
    assert_eq!(values.len(), OBSERVATIONS);
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    serde_json::json!({
        "samples": sorted.len(),
        "median_ms": (sorted[24] + sorted[25]) / 2.,
        "p95_ms": sorted[47],
        "max_ms": sorted[49],
        "observations_ms": values,
    })
}

#[test]
#[ignore = "Release-only mixed-membership count diagnostic; explicitly run with --release --ignored --nocapture"]
fn synthetic_mixed_membership_count_diagnostic() {
    if cfg!(debug_assertions) {
        panic!("Run this diagnostic with cargo test --release");
    }
    for (rows, key_bytes) in [(1000, 64), (10_000, 64), (1000, 32_000)] {
        for visible_percent in [100, 50, 1] {
            let sandbox = Sandbox::new("count-diagnostic");
            let db = Database::open(sandbox.paths.clone()).unwrap();
            let fixture = Fixture {
                rows,
                visible_percent,
                key_bytes,
            };
            let selectivity = seed_count_fixture(&db, fixture).unwrap();
            db.c()
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
                .unwrap();
            let db_bytes = fs::metadata(sandbox.paths.database_path()).unwrap().len();
            for (filter, expected_count) in [
                (MATCH_FILTER, selectivity.matches_visible),
                (ABSENT_FILTER, 0),
            ] {
                let query = Query::new(filter, Direction::Ascending).unwrap();
                let search = query.search();
                let planner_plan = count_plan(&db, FILTERED_COUNT_SQL, search);
                let forced_plan = count_plan(&db, FORCED_COUNT_SQL, search);
                // Exclude prepare/first-use costs, and use identical cached
                // statement APIs in both timed alternatives. Host filesystem
                // caches are warm; no flush or global configuration is used.
                for _ in 0..3 {
                    assert_eq!(
                        count_with_sql(&db, FILTERED_COUNT_SQL, search),
                        expected_count
                    );
                    assert_eq!(
                        count_with_sql(&db, FORCED_COUNT_SQL, search),
                        expected_count
                    );
                    assert_eq!(db.count(&query).unwrap(), expected_count);
                }
                let mut planner_ms = Vec::with_capacity(OBSERVATIONS);
                let mut forced_ms = Vec::with_capacity(OBSERVATIONS);
                for observation in 0..OBSERVATIONS {
                    let alternatives = if observation.is_multiple_of(2) {
                        [
                            (FILTERED_COUNT_SQL, &mut planner_ms),
                            (FORCED_COUNT_SQL, &mut forced_ms),
                        ]
                    } else {
                        [
                            (FORCED_COUNT_SQL, &mut forced_ms),
                            (FILTERED_COUNT_SQL, &mut planner_ms),
                        ]
                    };
                    for (sql, samples) in alternatives {
                        let start = Instant::now();
                        let count = count_with_sql(&db, sql, search);
                        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.;
                        assert_eq!(count, expected_count);
                        samples.push(elapsed_ms);
                    }
                }
                println!(
                    "M1A_COUNT_COMPARISON {}",
                    serde_json::json!({
                        "rows": rows,
                        "visible_rows": selectivity.visible,
                        "missing_rows": rows as u64 - selectivity.visible,
                        "visible_percent": visible_percent,
                        "matching_rows_all": if filter == MATCH_FILTER { selectivity.matches_all } else { 0 },
                        "expected_count": expected_count,
                        "visible_match_fraction": {"numerator": expected_count, "denominator": selectivity.visible},
                        "search_key_bytes_per_row": key_bytes,
                        "total_search_key_bytes": rows * key_bytes,
                        "db_bytes": db_bytes,
                        "filter": search,
                        "planner_sql": FILTERED_COUNT_SQL,
                        "forced_sql": FORCED_COUNT_SQL,
                        "planner_plan": planner_plan,
                        "forced_plan": forced_plan,
                        "planner_selected": distribution(&planner_ms),
                        "forced_table_scan": distribution(&forced_ms),
                        "method": "three untimed warm-up pairs; 50 timed observations per alternative; planner first on even pairs, forced first on odd; cached statements; average central pair median; nearest-rank p95 index47",
                        "fixture": "synthetic only; one-row-at-a-time transaction seed; visible row%100<percent; match (row/100+row%100)%4=0; permuted binary sort keys; marker at end of exact-byte search key; no ANALYZE, scanner, media, UI or audio",
                        "scope": "isolated owning SQLite connection, warm host caches, background work uncontrolled; no latency acceptance, adaptive strategy or whole-player resource claim",
                    })
                );
            }
        }
    }
}
