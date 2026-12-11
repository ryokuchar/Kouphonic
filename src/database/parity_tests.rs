use super::*;
use crate::{page::PageBudget, query::Direction, test_support::Sandbox};
use std::fs;

// These ordering rows also exercise source admission. Supply explicit synthetic
// facts matching their unchanged technical columns; projection-only rows cannot
// become playback sources just because a sort test requests one.
fn seed_order_source_facts(db: &Database, id: i64, key: &[u8]) {
    use crate::metadata::technical as t;
    let facts = t::Facts {
        format_revision: t::FORMAT_REVISION,
        object_key: key.to_vec(),
        file_bytes: 108,
        modified_ns: 1,
        stream: t::Stream {
            backend: t::Backend::Symphonia,
            container: t::Container::Wave,
            codec: t::Codec::Pcm,
            profile: 0,
            stream_id: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            sample_rate: 44100,
            channel_mask: 4,
            native: t::Native::Integer {
                signed: true,
                container_bits: 16,
                valid_bits: 16,
            },
            total_kind: t::TotalKind::Declared,
            total_frames: Some(32),
            trim: t::Trim::None,
            timebase_num: 1,
            timebase_den: 44100,
            capability_revision: 1,
            spec_revision: 1,
        },
    };
    let tx = db.c().unchecked_transaction().unwrap();
    super::technical::replace(&tx, id, &facts).unwrap();
    tx.commit().unwrap();
}

#[test]
fn parity_table_all_four_orders_pages_sources_and_both_direction_neighbors_agree() {
    use crate::query::{Navigation, SortColumn};
    let s = Sandbox::new("table-orders");
    let db = Database::open(s.paths.clone()).unwrap();
    let mut oracle = Vec::new();
    for i in 0..273i64 {
        let title = format!("Title {:03}", i % 17);
        let artist = if i % 9 == 0 {
            String::new()
        } else {
            format!("Artist {:03}", (i * 7) % 19)
        };
        let album = if i % 7 == 0 {
            String::new()
        } else {
            format!("Album {:03}", (i * 11) % 23)
        };
        let date = if i % 5 == 0 {
            String::new()
        } else {
            format!("20{:02}-10-10", i % 27)
        };
        let path: Vec<u8> = format!("D:/Synthetic/{i}.wav")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        db.c().execute("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key,sample_rate,channels,duration_frames,file_bytes,modified_ns) VALUES(?1,?1,?2,?3,?4,?5,'generated',44100,1,32,108,1)",params![path,title,artist,album,title.to_ascii_lowercase()]).unwrap();
        db.c()
            .execute(
                "INSERT INTO track_dates VALUES(?1,?2)",
                params![i + 1, date],
            )
            .unwrap();
        seed_order_source_facts(&db, i + 1, &path);
        oracle.push((
            i + 1,
            [
                title.to_ascii_lowercase(),
                artist.to_ascii_lowercase(),
                album.to_ascii_lowercase(),
                date,
            ],
        ));
    }
    let budget = PageBudget::new();
    for (field, column) in [
        SortColumn::Title,
        SortColumn::Artist,
        SortColumn::Album,
        SortColumn::Date,
    ]
    .into_iter()
    .enumerate()
    {
        for direction in [Direction::Ascending, Direction::Descending] {
            let query = Query::ordered("", column, direction).unwrap();
            let mut expected = oracle.clone();
            expected.sort_by(|a, b| {
                let keys = a.1[field].cmp(&b.1[field]);
                let directed = if direction == Direction::Descending {
                    keys.reverse()
                } else {
                    keys
                };
                if column == SortColumn::Title {
                    directed.then_with(|| {
                        if direction == Direction::Descending {
                            b.0.cmp(&a.0)
                        } else {
                            a.0.cmp(&b.0)
                        }
                    })
                } else {
                    a.1[field]
                        .is_empty()
                        .cmp(&b.1[field].is_empty())
                        .then(directed)
                        .then_with(|| a.0.cmp(&b.0))
                }
            });
            let mut observed = Vec::new();
            for offset in [0, 128, 256] {
                let page = db
                    .page(&query, offset, budget.reserve().unwrap(), 11)
                    .unwrap();
                assert_eq!(page.stamp().query_generation, 11);
                observed.extend(page.rows().iter().map(|r| r.id().get()));
            }
            assert_eq!(observed, expected.iter().map(|r| r.0).collect::<Vec<_>>());
            for position in 0..expected.len() {
                let id = TrackId::new(expected[position].0).unwrap();
                let source = db.source_ordered(id, column).unwrap().unwrap();
                assert_eq!(source.anchor.sort_key(), expected[position].1[field]);
                for navigation in [Navigation::Next, Navigation::Previous] {
                    let neighbor = db.neighbor(&query, &source.anchor, navigation).unwrap();
                    let next = if navigation == Navigation::Next {
                        position.checked_add(1).filter(|p| *p < expected.len())
                    } else {
                        position.checked_sub(1)
                    };
                    assert_eq!(neighbor.map(|n| n.id().get()), next.map(|p| expected[p].0));
                }
            }
        }
    }
    db.close().unwrap();
}

#[test]
fn parity_table_long_unicode_keys_bound_anchors_and_renamed_current_id_never_recurs() {
    use crate::query::{Navigation, SortColumn};
    let s = Sandbox::new("table-long-keys");
    let db = Database::open(s.paths.clone()).unwrap();
    let long = "😀".repeat(1024);
    for (id, field) in [(1, "a"), (2, long.as_str()), (3, "z")] {
        let path: Vec<u8> = format!("D:/Synthetic/{id}.wav")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        db.c().execute("INSERT INTO tracks(id,path_key,original_path,title,artist,album,sort_key,search_key,sample_rate,channels,duration_frames,file_bytes,modified_ns) VALUES(?1,?2,?2,'T',?3,?3,'t','t',44100,1,32,108,1)",params![id,path,field]).unwrap();
        db.c()
            .execute("INSERT INTO track_dates VALUES(?1,?2)", params![id, field])
            .unwrap();
        seed_order_source_facts(&db, id, &path);
    }
    for column in [SortColumn::Artist, SortColumn::Album, SortColumn::Date] {
        let source = db
            .source_ordered(TrackId::new(2).unwrap(), column)
            .unwrap()
            .unwrap();
        assert_eq!(source.anchor.sort_key().len(), 1024);
        let q = Query::ordered("", column, Direction::Ascending).unwrap();
        for n in [Navigation::Next, Navigation::Previous] {
            assert_ne!(
                db.neighbor(&q, &source.anchor, n)
                    .unwrap()
                    .map(|a| a.id().get()),
                Some(2)
            );
        }
    }
    // Capture a key, rename the playing identity across it, retain exclusion.
    let captured = db
        .source_ordered(TrackId::new(1).unwrap(), SortColumn::Artist)
        .unwrap()
        .unwrap()
        .anchor;
    db.c()
        .execute("UPDATE tracks SET artist='zzz' WHERE id=1", [])
        .unwrap();
    let q = Query::ordered("", SortColumn::Artist, Direction::Ascending).unwrap();
    for n in [Navigation::Next, Navigation::Previous] {
        assert_ne!(
            db.neighbor(&q, &captured, n).unwrap().map(|a| a.id().get()),
            Some(1)
        );
    }
    db.close().unwrap();
}

fn current_fixture(paths: &AppPaths) {
    let db = Database::open(paths.clone()).unwrap();
    super::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
}
#[test]
fn parity_unsupported_schema_versions_preserve_exact_bytes() {
    for version in [1, 2, 3, 4, 5, 7] {
        let s = Sandbox::new("schema-refusal");
        current_fixture(&s.paths);
        let c = Connection::open(s.paths.database_path()).unwrap();
        c.pragma_update(None, "user_version", version).unwrap();
        c.close().unwrap();
        let before = fs::read(s.paths.database_path()).unwrap();
        assert!(matches!(
            Database::open(s.paths.clone()),
            Err(LibraryError::InvalidSchema)
        ));
        assert_eq!(before, fs::read(s.paths.database_path()).unwrap());
    }
}
#[test]
fn parity_date_foreign_key_and_payload_constraints_reject_without_partial_changes() {
    let s = Sandbox::new("date-constraints");
    current_fixture(&s.paths);
    let db = Database::open(s.paths.clone()).unwrap();
    for (id, date) in [
        (2, "2026".to_owned()),
        (1, "x".repeat(4097)),
        (1, "bad\0date".to_owned()),
    ] {
        assert!(
            db.c()
                .execute("INSERT INTO track_dates VALUES(?1,?2)", params![id, date])
                .is_err()
        );
    }
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM track_dates", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    db.close().unwrap();
}

fn current_date_fixture(paths: &AppPaths) {
    current_fixture(paths);
    let db = Database::open(paths.clone()).unwrap();
    db.c()
        .execute("INSERT INTO track_dates VALUES(1,'2026-10-11')", [])
        .unwrap();
    super::tests::r1_seed_playable_source(&db);
    db.close().unwrap();
}
#[test]
fn parity_current_schema_date_triggers_preserve_data_and_reopen() {
    let s = Sandbox::new("table-r1-schema2");
    current_date_fixture(&s.paths);
    let db = Database::open(s.paths.clone()).unwrap();
    assert_eq!(db.revision().unwrap(), 1);
    let q = Query::ordered("", crate::query::SortColumn::Date, Direction::Ascending).unwrap();
    let budget = PageBudget::new();
    assert_eq!(
        db.page(&q, 0, budget.reserve().unwrap(), 1).unwrap().rows()[0].date(),
        "2026-10-11"
    );
    assert_eq!(
        db.source_ordered(
            crate::query::TrackId::new(1).unwrap(),
            crate::query::SortColumn::Date
        )
        .unwrap()
        .unwrap()
        .anchor
        .sort_key(),
        "2026-10-11"
    );
    db.c()
        .execute("UPDATE track_dates SET date='2030' WHERE track_id=1", [])
        .unwrap();
    assert_eq!(
        db.source_ordered(
            crate::query::TrackId::new(1).unwrap(),
            crate::query::SortColumn::Date
        )
        .unwrap()
        .unwrap()
        .anchor
        .sort_key(),
        "2030"
    );
    db.c()
        .execute("DELETE FROM track_dates WHERE track_id=1", [])
        .unwrap();
    assert_eq!(
        db.source_ordered(
            crate::query::TrackId::new(1).unwrap(),
            crate::query::SortColumn::Date
        )
        .unwrap()
        .unwrap()
        .anchor
        .sort_key(),
        ""
    );
    db.close().unwrap();
    Database::open(s.paths.clone()).unwrap().close().unwrap();
}
#[test]
fn parity_table_r1_stale_date_key_or_missing_index_refuses_admission_preserving_bytes() {
    for sql in [
        "UPDATE tracks SET date_sort_key=x'61' WHERE id=1",
        "DROP INDEX tracks_visible_artist_desc",
    ] {
        let s = Sandbox::new("table-r1-invariant");
        let db = Database::open(s.paths.clone()).unwrap();
        super::tests::seed(&db, 1).unwrap();
        db.c().execute(sql, []).unwrap();
        db.close().unwrap();
        let before = fs::read(s.paths.database_path()).unwrap();
        assert!(matches!(
            Database::open(s.paths.clone()),
            Err(LibraryError::InvalidSchema)
        ));
        assert_eq!(fs::read(s.paths.database_path()).unwrap(), before);
    }
}

#[test]
fn parity_table_r1_actual_page_plans_use_order_indexes_without_temporary_sort() {
    use crate::query::SortColumn;
    let s = Sandbox::new("table-r1-plan");
    let db = Database::open(s.paths.clone()).unwrap();
    super::tests::seed(&db, 1024).unwrap();
    for column in [
        SortColumn::Title,
        SortColumn::Artist,
        SortColumn::Album,
        SortColumn::Date,
    ] {
        for direction in [Direction::Ascending, Direction::Descending] {
            let q = Query::ordered("", column, direction).unwrap();
            let sql = page_sql(&q);
            let details = db
                .c()
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap()
                .query_map(params!["", 896], |r| r.get::<_, String>(3))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            let expected = match column {
                SortColumn::Title => "tracks_visible_sort",
                SortColumn::Artist => "tracks_visible_artist_",
                SortColumn::Album => "tracks_visible_album_",
                SortColumn::Date => "tracks_visible_date_",
            };
            assert!(details.iter().any(|s| s.contains(expected)), "{details:?}");
            assert!(
                !details.iter().any(|s| s.contains("TEMP B-TREE")),
                "{details:?}"
            );
            let mut stmt = db.c().prepare(sql).unwrap();
            let mut rows = stmt.query(params!["", 896]).unwrap();
            let mut delivered = 0;
            while rows.next().unwrap().is_some() {
                delivered += 1;
            }
            drop(rows);
            assert_eq!(delivered, 128);
            assert_eq!(stmt.get_status(rusqlite::StatementStatus::Sort), 0);
            assert!(stmt.get_status(rusqlite::StatementStatus::VmStep) < 10_000);
        }
    }
}

// Independent scalar-order oracle: no SQL predicate or encoded index key is
// reused to decide the expected neighbor. Each fixture stays bounded.
fn seek_order(a: &(String, i64), b: &(String, i64), direction: Direction) -> std::cmp::Ordering {
    let directed = a.0.cmp(&b.0);
    a.0.is_empty()
        .cmp(&b.0.is_empty())
        .then(if direction == Direction::Ascending {
            directed
        } else {
            directed.reverse()
        })
        .then(a.1.cmp(&b.1))
}

#[test]
fn neighbor_seeks_frozen_renamed_missing_literal_unicode_and_empty_partitions() {
    use crate::query::SortColumn;
    let long = "😀".repeat(256);
    let keys = [
        "",
        "a",
        "a",
        "b",
        "b",
        "z",
        "音楽",
        long.as_str(),
        long.as_str(),
        "",
        "",
        "AA",
        "c",
    ];
    for column in [SortColumn::Artist, SortColumn::Album, SortColumn::Date] {
        let sandbox = Sandbox::new("neighbor-seek-oracle");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        for (i, key) in keys.iter().enumerate() {
            let id = i as i64 + 1;
            let path = format!("synthetic-{id}").into_bytes();
            // Suffix after the admitted 256 scalars must tie with the prefix.
            let value = if i == 8 {
                format!("{key}different suffix")
            } else {
                (*key).into()
            };
            let search = if id % 2 == 0 {
                "needle%_曲'"
            } else {
                "needle-any"
            };
            db.c().execute("INSERT INTO tracks(id,path_key,original_path,title,artist,album,sort_key,search_key,missing) VALUES(?1,?2,?2,'t',?3,?3,'t',?4,?5)", params![id,path,value,search,i64::from(id==5)]).unwrap();
            db.c()
                .execute("INSERT INTO track_dates VALUES(?1,?2)", params![id, value])
                .unwrap();
        }
        for direction in [Direction::Ascending, Direction::Descending] {
            for captured_key in ["", "a", long.as_str()] {
                // Identity 3 moves across the frozen anchor and partitions.
                for replacement in ["", "a", "zzzz", long.as_str()] {
                    db.c()
                        .execute(
                            "UPDATE tracks SET artist=?1,album=?1 WHERE id=3",
                            [replacement],
                        )
                        .unwrap();
                    db.c()
                        .execute(
                            "UPDATE track_dates SET date=?1 WHERE track_id=3",
                            [replacement],
                        )
                        .unwrap();
                    let captured = Anchor::new(captured_key, TrackId::new(3).unwrap()).unwrap();
                    for search in ["", "NEEDLE%_曲'", "absent-value"] {
                        let query = Query::ordered(search, column, direction).unwrap();
                        let mut oracle = keys
                            .iter()
                            .enumerate()
                            .filter_map(|(i, key)| {
                                let id = i as i64 + 1;
                                let row_search = if id % 2 == 0 {
                                    "needle%_曲'"
                                } else {
                                    "needle-any"
                                };
                                if id != 3 && id != 5 && row_search.contains(query.search()) {
                                    Some((key.to_ascii_lowercase(), id))
                                } else {
                                    None
                                }
                            })
                            .collect::<Vec<_>>();
                        oracle.sort_by(|a, b| seek_order(a, b, direction));
                        let position = (captured_key.to_ascii_lowercase(), 3);
                        for navigation in [Navigation::Next, Navigation::Previous] {
                            let expected = if navigation == Navigation::Next {
                                oracle
                                    .iter()
                                    .find(|row| seek_order(row, &position, direction).is_gt())
                            } else {
                                oracle
                                    .iter()
                                    .rev()
                                    .find(|row| seek_order(row, &position, direction).is_lt())
                            };
                            let found = db.neighbor(&query, &captured, navigation).unwrap();
                            assert_eq!(
                                found
                                    .as_ref()
                                    .map(|a| (a.sort_key().to_owned(), a.id().get())),
                                expected.cloned(),
                                "{column:?}/{direction:?}/{navigation:?}/{captured_key:?}/{replacement:?}/{search}"
                            );
                        }
                    }
                }
            }
        }
        // Exercise empty and all-blank partitions after live membership change.
        db.c()
            .execute("UPDATE tracks SET artist='',album=''", [])
            .unwrap();
        db.c()
            .execute("UPDATE track_dates SET date=''", [])
            .unwrap();
        for direction in [Direction::Ascending, Direction::Descending] {
            let q = Query::ordered("", column, direction).unwrap();
            let captured = Anchor::new("", TrackId::new(3).unwrap()).unwrap();
            assert_eq!(
                db.neighbor(&q, &captured, Navigation::Next)
                    .unwrap()
                    .unwrap()
                    .id()
                    .get(),
                4
            );
            assert_eq!(
                db.neighbor(&q, &captured, Navigation::Previous)
                    .unwrap()
                    .unwrap()
                    .id()
                    .get(),
                2
            );
            db.c().execute("UPDATE tracks SET missing=1", []).unwrap();
            for nav in [Navigation::Next, Navigation::Previous] {
                assert!(db.neighbor(&q, &captured, nav).unwrap().is_none());
            }
            db.c()
                .execute(
                    "UPDATE tracks SET missing=CASE WHEN id=5 THEN 1 ELSE 0 END",
                    [],
                )
                .unwrap();
        }
        assert!(db.c().is_autocommit());
        assert_eq!(db.revision().unwrap(), 0);
        db.close().unwrap();
    }
}

#[test]
fn neighbor_seeks_actual_cached_statements_are_indexed_bounded_and_unsorted() {
    use crate::query::SortColumn;
    use rusqlite::StatementStatus;
    let sandbox = Sandbox::new("neighbor-seek-work");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    super::tests::seed(&db, 2048).unwrap();
    // Non-title tie lookup must not walk the preceding 1,024 visible identities.
    db.c()
        .execute("INSERT INTO track_dates SELECT id,'2026' FROM tracks", [])
        .unwrap();
    for column in [SortColumn::Artist, SortColumn::Album, SortColumn::Date] {
        for direction in [Direction::Ascending, Direction::Descending] {
            let q = Query::ordered("", column, direction).unwrap();
            // Capture the known scalar keys without admitting synthetic paths.
            let key = match column {
                SortColumn::Artist => "artist",
                SortColumn::Album => "album",
                _ => "2026",
            };
            let anchor = Anchor::new(key, TrackId::new(1024).unwrap()).unwrap();
            for navigation in [Navigation::Next, Navigation::Previous] {
                let next = navigation == Navigation::Next;
                let ascending = (direction == Direction::Ascending) == next;
                let forms = neighbor_seek_sql(column, ascending, next);
                for sql in forms {
                    let stmt = db.c().prepare_cached(sql).unwrap();
                    stmt.reset_status(StatementStatus::VmStep);
                    stmt.reset_status(StatementStatus::Sort);
                }
                let found = db.neighbor(&q, &anchor, navigation).unwrap().unwrap();
                assert_eq!(found.id().get(), if next { 1025 } else { 1023 });
                let mut steps = 0;
                for sql in forms {
                    let stmt = db.c().prepare_cached(sql).unwrap();
                    steps += stmt.get_status(StatementStatus::VmStep);
                    assert_eq!(stmt.get_status(StatementStatus::Sort), 0);
                }
                assert!(
                    steps > 0 && steps < 128,
                    "actual cached Neighbor work: {steps}"
                );
                println!(
                    "NEIGHBOR_WORK kind=tie column={column:?} direction={direction:?} navigation={navigation:?} steps={steps} sorts=0"
                );
                // Admit every stage with the real expressions and bound blobs.
                for (stage, sql) in forms.into_iter().enumerate() {
                    let bound = sort_keys::ordered(key);
                    let partition = i64::from(stage == 2);
                    let details = db
                        .c()
                        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                        .unwrap()
                        .query_map(params!["", bound, 1024, partition], |r| {
                            r.get::<_, String>(3)
                        })
                        .unwrap()
                        .collect::<rusqlite::Result<Vec<_>>>()
                        .unwrap();
                    let index = match column {
                        SortColumn::Artist => "tracks_visible_artist_",
                        SortColumn::Album => "tracks_visible_album_",
                        _ => "tracks_visible_date_",
                    };
                    assert!(
                        details
                            .iter()
                            .any(|p| p.contains("SEARCH") && p.contains(index)),
                        "{stage}/{details:?}"
                    );
                    assert!(
                        !details.iter().any(|p| p.contains("TEMP B-TREE")),
                        "{details:?}"
                    );
                }
            }
        }
    }
    db.close().unwrap();
}

// Read the counters on the exact cached statements executed by Database::neighbor,
// not an independently reconstructed SQL prototype. Prepared-only forms stay zero.
fn measured_neighbor_seek(
    db: &Database,
    kind: &str,
    query: &Query,
    anchor: &Anchor,
    navigation: Navigation,
) -> (Anchor, [i32; 3]) {
    use rusqlite::StatementStatus;
    let next = navigation == Navigation::Next;
    let ascending = (query.direction() == Direction::Ascending) == next;
    let forms = neighbor_seek_sql(query.column(), ascending, next);
    for sql in forms {
        let statement = db.c().prepare_cached(sql).unwrap();
        statement.reset_status(StatementStatus::VmStep);
        statement.reset_status(StatementStatus::Sort);
    }
    let found = db.neighbor(query, anchor, navigation).unwrap().unwrap();
    let steps = forms.map(|sql| {
        let statement = db.c().prepare_cached(sql).unwrap();
        assert_eq!(statement.get_status(StatementStatus::Sort), 0);
        statement.get_status(StatementStatus::VmStep)
    });
    let total: i32 = steps.iter().sum();
    assert!(total > 0 && total < 192, "actual seek stage work {steps:?}");
    println!(
        "NEIGHBOR_WORK kind={kind} column={:?} direction={:?} navigation={navigation:?} steps={total} stages={steps:?} sorts=0",
        query.column(),
        query.direction()
    );
    (found, steps)
}

#[test]
fn neighbor_seeks_actual_range_and_crossing_work_is_bounded_in_both_directions() {
    use crate::query::SortColumn;
    let sandbox = Sandbox::new("neighbor-seek-range-cross-work");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    super::tests::seed(&db, 2048).unwrap();
    db.c().execute("UPDATE tracks SET artist=CASE WHEN id=2048 THEN '' ELSE printf('key%05d',id) END,album=CASE WHEN id=2048 THEN '' ELSE printf('key%05d',id) END", []).unwrap();
    db.c().execute("INSERT INTO track_dates SELECT id,CASE WHEN id=2048 THEN '' ELSE printf('key%05d',id) END FROM tracks", []).unwrap();
    for column in [SortColumn::Artist, SortColumn::Album, SortColumn::Date] {
        for direction in [Direction::Ascending, Direction::Descending] {
            let query = Query::ordered("", column, direction).unwrap();
            for navigation in [Navigation::Next, Navigation::Previous] {
                let next = navigation == Navigation::Next;
                let ascending = (direction == Direction::Ascending) == next;
                // The captured ID bound rejects the equal key without scanning
                // earlier/later groups. Only the different-key stage can succeed.
                let captured = Anchor::new(
                    "key01024",
                    TrackId::new(if next { 2048 } else { 1 }).unwrap(),
                )
                .unwrap();
                let (found, steps) =
                    measured_neighbor_seek(&db, "range", &query, &captured, navigation);
                let expected = if ascending { 1025 } else { 1023 };
                assert_eq!(found.id().get(), expected);
                assert_eq!(found.sort_key(), format!("key{expected:05}"));
                assert!(steps[0] > 0 && steps[1] > 0);
                assert_eq!(steps[2], 0, "successful range must not cross partitions");

                // Exactly one blank row forces a real partition crossing. Next
                // starts at the last nonblank in display order; Previous starts
                // at the first blank and skips the impossible blank-key range.
                let id = if next {
                    if direction == Direction::Ascending {
                        2047
                    } else {
                        1
                    }
                } else {
                    2048
                };
                let key = if next {
                    format!("key{id:05}")
                } else {
                    String::new()
                };
                let captured = Anchor::new(&key, TrackId::new(id).unwrap()).unwrap();
                let (found, steps) =
                    measured_neighbor_seek(&db, "crossing", &query, &captured, navigation);
                let expected = if next {
                    2048
                } else if direction == Direction::Ascending {
                    2047
                } else {
                    1
                };
                assert_eq!(found.id().get(), expected);
                let expected_key = if next {
                    String::new()
                } else {
                    format!("key{expected:05}")
                };
                assert_eq!(found.sort_key(), expected_key);
                assert!(steps[0] > 0 && steps[2] > 0);
                if next {
                    assert!(steps[1] > 0);
                } else {
                    assert_eq!(steps[1], 0);
                }
            }
        }
    }
    assert!(db.c().is_autocommit());
    db.close().unwrap();
}
