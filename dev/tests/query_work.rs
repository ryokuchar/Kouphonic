//! Opt-in bounded SQL work experiment. Production query behavior is unchanged.
use super::*;
use crate::{query::SortColumn, test_support::Sandbox};
use rusqlite::{StatementStatus, types::Value};
use serde_json::{Value as Json, json};

#[derive(Default)]
struct Work {
    ids: Vec<i64>,
    steps: u64,
    full_scan: u64,
    sorts: u64,
    statements: usize,
    plans: Vec<Vec<String>>,
}
impl Work {
    fn add(&mut self, other: Self) {
        self.ids.extend(other.ids);
        self.steps += other.steps;
        self.full_scan += other.full_scan;
        self.sorts += other.sorts;
        self.statements += other.statements;
        self.plans.extend(other.plans);
    }
    fn report(&self) -> Json {
        json!({"vm_steps":self.steps,"full_scan_steps":self.full_scan,"sorts":self.sorts,"statements":self.statements,"rows":self.ids.len(),"plans":self.plans})
    }
}

fn measure(db: &Database, sql: &str, values: &[&dyn rusqlite::ToSql], id_column: usize) -> Work {
    let mut plan = db
        .c()
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let plans = plan
        .query_map(values, |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let mut statement = db.c().prepare_cached(sql).unwrap();
    for status in [
        StatementStatus::VmStep,
        StatementStatus::FullscanStep,
        StatementStatus::Sort,
    ] {
        statement.reset_status(status);
    }
    let mut ids = Vec::new();
    {
        let mut rows = statement.query(values).unwrap();
        while let Some(row) = rows.next().unwrap() {
            assert!(ids.len() < 128, "materialization remains one bounded page");
            ids.push(row.get(id_column).unwrap());
        }
    }
    Work {
        ids,
        steps: statement.get_status(StatementStatus::VmStep) as u64,
        full_scan: statement.get_status(StatementStatus::FullscanStep) as u64,
        sorts: statement.get_status(StatementStatus::Sort) as u64,
        statements: 1,
        plans: vec![plans],
    }
}

fn seed(db: &Database, count: usize) {
    let tx = db.c().unchecked_transaction().unwrap();
    {
        let mut tracks = tx.prepare("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key,missing,file_bytes,modified_ns,sample_rate,channels,duration_frames) VALUES(?1,?1,?2,?3,?4,?5,?6,?7,48,1,48000,2,1)").unwrap();
        let mut dates = tx
            .prepare("INSERT INTO track_dates(track_id,date) VALUES(?1,?2)")
            .unwrap();
        for i in 0..count {
            let path = format!("D:\\Synthetic\\{i}.wav")
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            let title = format!("Track {:05}", i * 37 % count);
            let artist = if i % 13 == 0 {
                String::new()
            } else if i % 17 == 0 {
                format!("{}suffix{i}", "😀".repeat(256))
            } else {
                format!(
                    "{} {:03}",
                    if i % 7 == 0 { "音楽" } else { "Artist" },
                    i * 31 % 97
                )
            };
            let album = if i % 11 == 0 {
                String::new()
            } else {
                format!("Album {:03}", i * 43 % 71)
            };
            let date = if i % 9 == 0 {
                String::new()
            } else {
                format!("20{:02}-{:02}", i % 27, i % 12 + 1)
            };
            let search = format!(
                "synthetic title artist album {}",
                if i % 4 == 0 { "needle%_曲'" } else { "other" }
            );
            tracks
                .execute(params![
                    path,
                    title,
                    artist,
                    album,
                    title.to_ascii_lowercase(),
                    search,
                    i64::from(i % 19 == 0)
                ])
                .unwrap();
            dates.execute(params![i as i64 + 1, date]).unwrap();
        }
    }
    tx.execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    tx.commit().unwrap();
}

fn ordering(query: &Query, navigation: Navigation) -> String {
    let forward = navigation == Navigation::Next;
    let key_asc = (query.direction() == Direction::Ascending) == forward;
    let key_dir = if key_asc { "ASC" } else { "DESC" };
    let id_dir = if query.column() == SortColumn::Title {
        key_dir
    } else if forward {
        "ASC"
    } else {
        "DESC"
    };
    let key = query.column().expression();
    if query.column() == SortColumn::Title {
        format!("{key} {key_dir},id {id_dir}")
    } else {
        format!(
            "({key}=x'') {},{key} {key_dir},id {id_dir}",
            if forward { "ASC" } else { "DESC" }
        )
    }
}

// Exact current production SQL shape, checked against Database::neighbor IDs.
fn baseline_neighbor_sql(query: &Query, navigation: Navigation) -> String {
    let ascending = (query.direction() == Direction::Ascending) == (navigation == Navigation::Next);
    let comparison = if ascending { ">" } else { "<" };
    let key = query.column().expression();
    let anchor_key = if query.column() == SortColumn::Title {
        "?2"
    } else {
        "kouphonic_order_key(?2)"
    };
    let predicate = if query.column() == SortColumn::Title {
        format!("({key},id){comparison}(?2,?3)")
    } else {
        let source_comparison = if navigation == Navigation::Next {
            ">"
        } else {
            "<"
        };
        format!(
            "(({key}=x''){source_comparison}({anchor_key}=x'') OR ({key}=x'')=({anchor_key}=x'') AND ({key}{comparison}{anchor_key} OR {key}={anchor_key} AND id{source_comparison}?3))"
        )
    };
    format!(
        "SELECT {key},id FROM tracks WHERE missing=0 AND id<>?3 AND (?1='' OR instr(search_key,?1)>0) AND {predicate} ORDER BY {} LIMIT 1",
        ordering(query, navigation)
    )
}

fn ranked_anchor(db: &Database, query: &Query, offset: u64) -> Anchor {
    let column = query.column();
    let sql = format!(
        "SELECT id, {} FROM tracks WHERE missing=0 AND (?1='' OR instr(search_key,?1)>0) ORDER BY {} LIMIT 1 OFFSET ?2",
        column.expression(),
        ordering(query, Navigation::Next)
    );
    // These rows model ordering only and lack a decoder-owned source receipt.
    let mut statement = db.c().prepare(&sql).unwrap();
    let mut rows = statement.query(params![query.search(), offset]).unwrap();
    let row = rows.next().unwrap().unwrap();
    let id = TrackId::new(row.get(0).unwrap()).unwrap();
    let key = if column == SortColumn::Title {
        row.get::<_, String>(1).unwrap()
    } else {
        sort_keys::decode_ordered(row.get_ref(1).unwrap().as_blob().unwrap()).unwrap()
    };
    Anchor::new(&key, id).unwrap()
}

fn staged(
    db: &Database,
    query: &Query,
    anchor: &Anchor,
    navigation: Navigation,
    projection: &str,
    id_column: usize,
    limit: usize,
) -> Work {
    let key = query.column().expression();
    let key_asc = (query.direction() == Direction::Ascending) == (navigation == Navigation::Next);
    let cmp = if key_asc { ">" } else { "<" };
    let key_dir = if key_asc { "ASC" } else { "DESC" };
    let id_cmp = if navigation == Navigation::Next {
        ">"
    } else {
        "<"
    };
    let id_dir = if navigation == Navigation::Next {
        "ASC"
    } else {
        "DESC"
    };
    let bound_key = if query.column() == SortColumn::Title {
        Value::Text(anchor.sort_key().into())
    } else {
        Value::Blob(sort_keys::ordered(anchor.sort_key()))
    };
    let blank = i64::from(anchor.sort_key().is_empty());
    let id = anchor.id().get();
    let base = format!(
        "{projection} FROM tracks WHERE missing=0 AND id<>?3 AND (?1='' OR instr(search_key,?1)>0)"
    );
    if query.column() == SortColumn::Title {
        let sql = format!(
            "{base} AND ({key},id){cmp}(?2,?3) ORDER BY {key} {key_dir},id {key_dir} LIMIT ?5"
        );
        return measure(
            db,
            &sql,
            &[&query.search(), &bound_key, &id, &blank, &(limit as i64)],
            id_column,
        );
    }
    let predicates = [
        format!("({key}=x'')=?4 AND {key}=?2 AND id{id_cmp}?3"),
        format!("({key}=x'')=?4 AND {key}{cmp}?2"),
        format!("({key}=x'')=?4"),
    ];
    let mut result = Work::default();
    for (stage, predicate) in predicates.iter().enumerate() {
        if result.ids.len() == limit {
            break;
        }
        if stage == 1 && blank == 1 {
            continue; // Every key in the blank partition is the same empty key.
        }
        if stage == 2
            && ((navigation == Navigation::Next && blank == 1)
                || (navigation == Navigation::Previous && blank == 0))
        {
            break;
        }
        let stage_blank = if stage == 2 { 1 - blank } else { blank };
        let remaining = (limit - result.ids.len()) as i64;
        // Equality makes the key constant in stage 0. Ordering by it prevents
        // this pinned planner from using the ID suffix without a temp sort.
        let stage_order = if stage == 0 {
            format!("id {id_dir}")
        } else {
            format!("{key} {key_dir},id {id_dir}")
        };
        let stage_base = if stage == 0 {
            base.replace(" AND id<>?3", "")
        } else {
            base.clone()
        };
        let sql = format!("{stage_base} AND {predicate} ORDER BY {stage_order} LIMIT ?5");
        result.add(measure(
            db,
            &sql,
            &[&query.search(), &bound_key, &id, &stage_blank, &remaining],
            id_column,
        ));
    }
    result
}

#[test]
#[ignore = "Bounded SQL VM/plan experiment; explicitly select with --ignored --nocapture"]
#[allow(
    clippy::assertions_on_constants,
    reason = "Runtime Release guard must allow Debug test-harness discovery."
)]
fn bounded_neighbor_and_page_work_counts() {
    assert!(
        !cfg!(debug_assertions),
        "select Release; counts are not wall-time claims"
    );
    let mut neighbor_cases = 0;
    let mut page_cases = 0;
    for row_count in [1000, 8192] {
        let sandbox = Sandbox::new("query-work");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        seed(&db, row_count);
        let visible = db
            .count(&Query::new("", Direction::Ascending).unwrap())
            .unwrap();
        for column in [
            SortColumn::Title,
            SortColumn::Artist,
            SortColumn::Album,
            SortColumn::Date,
        ] {
            for direction in [Direction::Ascending, Direction::Descending] {
                let all = Query::ordered("", column, direction).unwrap();
                if column != SortColumn::Title {
                    let mut positions = vec![0, visible / 2, visible * 9 / 10, visible - 1];
                    let key = column.expression();
                    let nonblank: u64 = db
                        .c()
                        .query_row(
                            &format!("SELECT count(*) FROM tracks WHERE missing=0 AND {key}<>x''"),
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    if nonblank < visible {
                        positions.push(nonblank);
                    }
                    positions.sort_unstable();
                    positions.dedup();
                    for search in ["", "NEEDLE%_曲'", "absent-value"] {
                        let query = Query::ordered(search, column, direction).unwrap();
                        for position in &positions {
                            let anchor = ranked_anchor(&db, &all, *position);
                            for navigation in [Navigation::Next, Navigation::Previous] {
                                let sql = baseline_neighbor_sql(&query, navigation);
                                let baseline = measure(
                                    &db,
                                    &sql,
                                    &[&query.search(), &anchor.sort_key(), &anchor.id().get()],
                                    1,
                                );
                                let actual = db
                                    .neighbor(&query, &anchor, navigation)
                                    .unwrap()
                                    .map(|value| value.id().get());
                                assert_eq!(baseline.ids.first().copied(), actual);
                                let projection = format!("SELECT {},id", column.expression());
                                let candidate =
                                    staged(&db, &query, &anchor, navigation, &projection, 1, 1);
                                assert_eq!(
                                    baseline.ids, candidate.ids,
                                    "{column:?}/{direction:?}/{search}/{position}/{navigation:?}"
                                );
                                neighbor_cases += 1;
                                println!(
                                    "QUERY_WORK {}",
                                    json!({"kind":"neighbor","fixture_rows":row_count,"column":format!("{column:?}"),"direction":format!("{direction:?}"),"search":search,"anchor_rank":position,"blank_anchor":anchor.sort_key().is_empty(),"navigation":format!("{navigation:?}"),"baseline":baseline.report(),"staged":candidate.report()})
                                );
                            }
                        }
                    }
                }
                for search in ["", "NEEDLE%_曲'"] {
                    let query = Query::ordered(search, column, direction).unwrap();
                    let count = db.count(&query).unwrap();
                    if count <= 128 {
                        continue;
                    }
                    let deep_offset = ((count * 3 / 4) / 128 * 128)
                        .min((count - 129) / 128 * 128)
                        .max(128.min((count - 129) / 128 * 128));
                    let max_target = (count - 129) / 128 * 128;
                    let mut offsets = vec![deep_offset];
                    for offset in [128, 512] {
                        if offset <= max_target {
                            offsets.push(offset);
                        }
                    }
                    offsets.sort_unstable();
                    offsets.dedup();
                    for offset in offsets {
                        let sql = page_sql(&query);
                        let projection = sql.split_once(" FROM tracks ").unwrap().0;
                        let baseline = measure(&db, sql, &[&query.search(), &(offset as i64)], 0);
                        for navigation in [Navigation::Next, Navigation::Previous] {
                            if navigation == Navigation::Next && offset == 0 {
                                continue;
                            }
                            let anchor_rank = if navigation == Navigation::Next {
                                offset - 1
                            } else {
                                offset + 128
                            };
                            let anchor = ranked_anchor(&db, &query, anchor_rank);
                            let lookup_sql = format!(
                                "SELECT {},id FROM tracks WHERE id=?1 AND missing=0",
                                column.expression()
                            );
                            let lookup = measure(&db, &lookup_sql, &[&anchor.id().get()], 1);
                            let mut candidate =
                                staged(&db, &query, &anchor, navigation, projection, 0, 128);
                            if navigation == Navigation::Previous {
                                candidate.ids.reverse();
                            }
                            assert_eq!(
                                baseline.ids, candidate.ids,
                                "page {column:?}/{direction:?}/{search}/{offset}/{navigation:?}"
                            );
                            page_cases += 1;
                            println!(
                                "QUERY_WORK {}",
                                json!({"kind":"page","fixture_rows":row_count,"column":format!("{column:?}"),"direction":format!("{direction:?}"),"search":search,"offset":offset,"navigation":format!("{navigation:?}"),"baseline":baseline.report(),"continuation":candidate.report(),"endpoint_lookup":lookup.report(),"continuation_plus_lookup_steps":candidate.steps+lookup.steps})
                            );
                        }
                    }
                }
            }
        }
        db.close().unwrap();
    }
    println!(
        "QUERY_WORK_COMPLETE {}",
        json!({"neighbor_cases":neighbor_cases,"page_cases":page_cases,"fixture":"1000/8192 synthetic rows; mixed ties/blanks/missing/Unicode/long-prefix; exact existing schema/UDF/VFS","no_wall_time_comparison":true})
    );
}

#[test]
fn staged_neighbors_preserve_renamed_current_exclusion() {
    for column in [SortColumn::Artist, SortColumn::Album, SortColumn::Date] {
        for direction in [Direction::Ascending, Direction::Descending] {
            let sandbox = Sandbox::new("query-work-renamed");
            let db = Database::open(sandbox.paths.clone()).unwrap();
            seed(&db, 1000);
            let query = Query::ordered("", column, direction).unwrap();
            let anchor = ranked_anchor(&db, &query, 400);
            for replacement in [String::new(), "zzzz".into(), "😀".repeat(256)] {
                let sql = match column {
                    SortColumn::Artist => "UPDATE tracks SET artist=?1 WHERE id=?2",
                    SortColumn::Album => "UPDATE tracks SET album=?1 WHERE id=?2",
                    SortColumn::Date => "UPDATE track_dates SET date=?1 WHERE track_id=?2",
                    SortColumn::Title => unreachable!(),
                };
                db.c()
                    .execute(sql, params![replacement, anchor.id().get()])
                    .unwrap();
                for search in ["", "NEEDLE%_曲'", "absent-value"] {
                    let query = Query::ordered(search, column, direction).unwrap();
                    for navigation in [Navigation::Next, Navigation::Previous] {
                        let actual = db
                            .neighbor(&query, &anchor, navigation)
                            .unwrap()
                            .map(|value| value.id().get());
                        let projection = format!("SELECT {},id", column.expression());
                        let staged = staged(&db, &query, &anchor, navigation, &projection, 1, 1);
                        assert_eq!(staged.ids.first().copied(), actual);
                        assert_ne!(staged.ids.first().copied(), Some(anchor.id().get()));
                    }
                }
            }
            db.close().unwrap();
        }
    }
}
