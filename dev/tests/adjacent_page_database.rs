//! Isolated authored controls; uncompiled until coordinated application.
use super::*;
use crate::{page::PageBudget, query::SortColumn, test_support::Sandbox};
use rusqlite::StatementStatus;

fn seed(db: &Database) {
    let tx = db.c().unchecked_transaction().unwrap();
    {
        let mut tracks = tx.prepare("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key,missing) VALUES(?1,?1,?2,?3,?4,?5,?6,?7)").unwrap();
        let mut dates = tx.prepare("INSERT INTO track_dates VALUES(?1,?2)").unwrap();
        let long = "😀".repeat(256);
        for i in 0..2048i64 {
            let path = format!("D:/Synthetic/音楽-{i}.wav")
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            let title = if i % 19 == 0 {
                String::new()
            } else {
                format!("Title {:03}", i % 131)
            };
            let artist = if i % 7 == 0 {
                String::new()
            } else if i % 17 == 0 {
                format!("{long}suffix{i}")
            } else {
                format!("Artist {:03}", i % 29)
            };
            let album = if i % 5 == 0 {
                String::new()
            } else {
                format!("Album {:03}", i % 37)
            };
            let date = if i % 11 == 0 {
                String::new()
            } else {
                format!("20{:02}", i % 27)
            };
            tracks
                .execute(params![
                    path,
                    title,
                    artist,
                    album,
                    title.to_ascii_lowercase(),
                    if i % 2 == 0 { "needle%_曲'" } else { "other" },
                    i64::from(i % 23 == 0)
                ])
                .unwrap();
            dates.execute(params![i + 1, date]).unwrap();
        }
    }
    tx.execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    tx.commit().unwrap();
}
fn stamp(db: &Database) -> PageStamp {
    PageStamp {
        query_generation: 17,
        db_generation: db.revision().unwrap(),
    }
}
fn projection(page: &Page) -> Vec<(i64, String, String, String, String)> {
    page.rows()
        .iter()
        .map(|row| {
            (
                row.id().get(),
                row.title().into(),
                row.artist().into(),
                row.album().into(),
                row.date().into(),
            )
        })
        .collect()
}
fn sql_forms(query: &Query, navigation: Navigation) -> Vec<&'static str> {
    let ascending = (query.direction() == Direction::Ascending) == (navigation == Navigation::Next);
    let mut forms = vec![page_sql(query), page_endpoint_sql(query.column())];
    let seeks = page_seek_sql(query.column(), ascending, navigation == Navigation::Next);
    forms.extend_from_slice(if query.column() == SortColumn::Title {
        &seeks[..1]
    } else {
        &seeks
    });
    forms
}
fn reset(db: &Database, forms: &[&str]) {
    for sql in forms {
        let statement = db.c().prepare_cached(sql).unwrap();
        statement.reset_status(StatementStatus::VmStep);
        statement.reset_status(StatementStatus::Sort);
    }
}
fn work(db: &Database, forms: &[&str]) -> Vec<i32> {
    forms
        .iter()
        .map(|sql| {
            let statement = db.c().prepare_cached(sql).unwrap();
            assert_eq!(statement.get_status(StatementStatus::Sort), 0);
            statement.get_status(StatementStatus::VmStep)
        })
        .collect()
}

#[test]
fn adjacent_pages_all_orders_projection_parity_and_actual_work() {
    let sandbox = Sandbox::new("adjacent-page-parity");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db);
    let budget = PageBudget::new();
    let current = stamp(&db);
    for column in [
        SortColumn::Title,
        SortColumn::Artist,
        SortColumn::Album,
        SortColumn::Date,
    ] {
        for direction in [Direction::Ascending, Direction::Descending] {
            for search in ["", "NEEDLE%_曲'"] {
                let query = Query::ordered(search, column, direction).unwrap();
                let mut targets = vec![512, 768];
                if column != SortColumn::Title {
                    let count = db.count(&query).unwrap();
                    let nonblank:u64=db.c().query_row(&format!("SELECT count(*) FROM tracks WHERE missing=0 AND {}<>x'' AND (?1='' OR instr(search_key,?1)>0)",column.expression()),[query.search()],|row|row.get(0)).unwrap();
                    let crossing = nonblank / 128 * 128;
                    if crossing >= 512 && crossing + 128 < count && !targets.contains(&crossing) {
                        targets.push(crossing);
                    }
                }
                for target in targets {
                    for navigation in [Navigation::Next, Navigation::Previous] {
                        let source_offset = if navigation == Navigation::Next {
                            target - 128
                        } else {
                            target + 128
                        };
                        let source = db
                            .page(&query, source_offset, budget.reserve().unwrap(), 17)
                            .unwrap();
                        let edge = PageEdges::from_page(&source).unwrap();
                        assert_eq!(edge.adjacent(current, target), Some(navigation));
                        let forms = sql_forms(&query, navigation);
                        reset(&db, &forms);
                        let expected = db
                            .page(&query, target, budget.reserve().unwrap(), 17)
                            .unwrap();
                        let baseline = work(&db, &forms)[0];
                        reset(&db, &forms);
                        let actual = db
                            .materialize_page_continuing(
                                &query,
                                target,
                                budget.reserve().unwrap(),
                                current,
                                Some(edge),
                            )
                            .unwrap()
                            .finish_at(current, target);
                        assert_eq!(projection(&actual), projection(&expected));
                        let steps = work(&db, &forms);
                        assert_eq!(steps[0], 0, "eligible adjacent request must avoid OFFSET");
                        assert!(
                            steps[1] > 0,
                            "count canonical lookup including revision guard"
                        );
                        let total: i32 = steps.iter().sum();
                        assert!(
                            total < baseline,
                            "{column:?}/{direction:?}/{navigation:?}/{search}/{target}: {steps:?} vs {baseline}"
                        );
                        println!(
                            "PAGE_CONTINUATION_WORK column={column:?} direction={direction:?} navigation={navigation:?} offset={target} baseline={baseline} actual={total} lookup={} sorts=0",
                            steps[1]
                        );
                    }
                }
            }
        }
    }
    assert_eq!(budget.metrics().used_slots, 0);
    db.close().unwrap();
}

#[test]
fn adjacent_pages_shallow_arbitrary_empty_short_and_stale_references_use_offset() {
    let sandbox = Sandbox::new("adjacent-page-fallback");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db);
    let budget = PageBudget::new();
    let current = stamp(&db);
    for column in [
        SortColumn::Title,
        SortColumn::Artist,
        SortColumn::Album,
        SortColumn::Date,
    ] {
        for direction in [Direction::Ascending, Direction::Descending] {
            let query = Query::ordered("", column, direction).unwrap();
            for (source_offset, target, expected_stamp) in [
                (128, 0, current),
                (0, 128, current),
                (512, 384, current),
                (640, 513, current),
                (640, 1024, current),
                (
                    640,
                    768,
                    PageStamp {
                        query_generation: 18,
                        ..current
                    },
                ),
                (
                    640,
                    768,
                    PageStamp {
                        db_generation: current.db_generation + 1,
                        ..current
                    },
                ),
            ] {
                let source = db
                    .page(&query, source_offset, budget.reserve().unwrap(), 17)
                    .unwrap();
                let edge = PageEdges::from_page(&source).unwrap();
                let forms = sql_forms(&query, Navigation::Next);
                let expected = db
                    .page(&query, target, budget.reserve().unwrap(), 17)
                    .unwrap();
                reset(&db, &forms);
                let actual = db
                    .materialize_page_continuing(
                        &query,
                        target,
                        budget.reserve().unwrap(),
                        expected_stamp,
                        Some(edge),
                    )
                    .unwrap()
                    .finish_at(expected_stamp, target);
                assert_eq!(projection(&actual), projection(&expected));
                let steps = work(&db, &forms);
                assert!(steps[0] > 0);
                assert!(steps[1..].iter().all(|steps| *steps == 0));
            }
            let count = db.count(&query).unwrap();
            let end = count / 128 * 128;
            let tail = db.page(&query, end, budget.reserve().unwrap(), 17).unwrap();
            let tail_edge = PageEdges::from_page(&tail);
            if let Some(edge) = tail_edge {
                assert!(edge.rows < 128);
                assert!(edge.adjacent(current, end + 128).is_none());
            }
            let forms = sql_forms(&query, Navigation::Next);
            reset(&db, &forms);
            let expected_end = db
                .page(&query, end + 128, budget.reserve().unwrap(), 17)
                .unwrap();
            assert!(expected_end.rows().is_empty());
            let baseline_end: i32 = work(&db, &forms).iter().sum();
            drop(expected_end);
            reset(&db, &forms);
            let after = db
                .materialize_page_continuing(
                    &query,
                    end + 128,
                    budget.reserve().unwrap(),
                    current,
                    tail_edge,
                )
                .unwrap();
            assert!(after.is_empty());
            let end_steps = work(&db, &forms);
            assert!(end_steps[0] > 0);
            assert!(end_steps[1..].iter().all(|steps| *steps == 0));
            let actual_end: i32 = end_steps.iter().sum();
            assert_eq!(
                actual_end, baseline_end,
                "empty short-source fallback retains OFFSET work"
            );
            println!(
                "PAGE_CONTINUATION_WORK kind=empty_end column={column:?} direction={direction:?} offset={} baseline={baseline_end} actual={actual_end} lookup=0 sorts=0",
                end + 128
            );
            drop(after);
            let empty = db
                .page(&query, end + 128, budget.reserve().unwrap(), 17)
                .unwrap();
            assert!(PageEdges::from_page(&empty).is_none());
            drop(empty);
            drop(tail);
        }
    }
    assert_eq!(budget.metrics().used_slots, 0);
    db.close().unwrap();
}

#[test]
fn adjacent_pages_persisted_revision_rejects_deleted_and_renamed_anchor_rank() {
    for mutation in ["rename", "missing", "delete"] {
        let sandbox = Sandbox::new("adjacent-page-revision");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        seed(&db);
        let budget = PageBudget::new();
        let query = Query::ordered("", SortColumn::Artist, Direction::Descending).unwrap();
        let old = stamp(&db);
        let source = db.page(&query, 640, budget.reserve().unwrap(), 17).unwrap();
        let edge = PageEdges::from_page(&source).unwrap();
        let id = edge.last.get();
        let tx = db.c().unchecked_transaction().unwrap();
        match mutation {
            "rename" => {
                tx.execute("UPDATE tracks SET artist='zzzz' WHERE id=?1", [id])
                    .unwrap();
            }
            "missing" => {
                tx.execute("UPDATE tracks SET missing=1 WHERE id=?1", [id])
                    .unwrap();
            }
            _ => {
                tx.execute("DELETE FROM tracks WHERE id=?1", [id]).unwrap();
            }
        }
        tx.execute("UPDATE library_state SET revision=revision+1", [])
            .unwrap();
        tx.commit().unwrap();
        let current = stamp(&db);
        let expected = db.page(&query, 768, budget.reserve().unwrap(), 17).unwrap();
        let forms = sql_forms(&query, Navigation::Next);
        reset(&db, &forms);
        // Deliberately stale expected stamp exercises the persisted guard even
        // before a queued owner notification observes the committed revision.
        let actual = db
            .materialize_page_continuing(&query, 768, budget.reserve().unwrap(), old, Some(edge))
            .unwrap()
            .finish_at(current, 768);
        assert_eq!(projection(&actual), projection(&expected));
        let steps = work(&db, &forms);
        assert!(steps[0] > 0 && steps[1] > 0);
        assert!(steps[2..].iter().all(|steps| *steps == 0));
        drop(actual);
        drop(expected);
        drop(source);
        assert_eq!(budget.metrics().used_slots, 0);
        db.close().unwrap();
    }
}
