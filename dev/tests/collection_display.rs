//! Generated installations and bounded driver observations. No media/GUI/device.
use super::*;
use kouphonic::{
    collections::{CollectionName, CollectionStamp, MembershipGeneration},
    query::{Direction, Query, TrackId},
    worker::{
        LibraryWorker,
        collections::{Cancellation, Response},
    },
};
use std::time::{Duration, Instant};
fn track(id: i64) -> TrackId {
    TrackId::new(id).unwrap()
}
fn wait_reply(worker: &LibraryWorker) -> kouphonic::worker::collections::Reply {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(reply) = worker.poll_collection() {
            return reply;
        }
        assert!(Instant::now() < until, "generated SQL reply timeout");
        std::thread::yield_now();
    }
}
fn scope(
    worker: &LibraryWorker,
    source: selection::Source,
    collection: Option<CollectionStamp>,
) -> ScopeStamp {
    worker
        .try_collection(
            9001,
            Request::Selection(selection::Request::OpenScope {
                source,
                query_epoch: 71,
                display_epoch: 91,
            }),
            Cancellation::default(),
        )
        .unwrap();
    let reply = wait_reply(worker);
    let Response::Selection(selection::Response::Scope {
        token,
        library_revision,
    }) = reply.result().unwrap()
    else {
        panic!("expected scope")
    };
    ScopeStamp {
        token: *token,
        library_revision: *library_revision,
        collection,
    }
}
fn run_dense(
    worker: &LibraryWorker,
    display: &mut DenseDisplay,
    budget: &PageBudget,
) -> (usize, usize) {
    let until = Instant::now() + Duration::from_secs(30);
    let mut requests = 0;
    let mut empty_progress = 0;
    while display.busy() {
        assert!(
            Instant::now() < until,
            "bounded display did not complete: {:?}",
            display.error()
        );
        let Some((local, request)) = display.next() else {
            std::thread::yield_now();
            continue;
        };
        requests += 1;
        let start = match &request {
            Request::Selection(selection::Request::RichPage { start, .. }) => *start,
            _ => 0,
        };
        worker
            .try_collection(local, request, Cancellation::default())
            .unwrap();
        let reply = wait_reply(worker);
        let Response::Selection(response) = reply.result().unwrap() else {
            panic!("expected selection")
        };
        match response {
            selection::Response::RichPage(rich) => {
                if rich.rows().len() == 0 && rich.next_start().is_some() {
                    empty_progress += 1;
                }
                let mut builder = budget.reserve().unwrap();
                let mut positions = Vec::with_capacity(MAX_PAGE_ROWS);
                for row in rich.rows() {
                    builder
                        .push_projection_with_date(
                            row.track(),
                            row.title(),
                            row.artist(),
                            row.album(),
                            row.date(),
                        )
                        .unwrap();
                    positions.push((row.ordinal(), row.checked()));
                }
                let stamp = rich.stamp();
                let page = builder.finish_at(
                    PageStamp {
                        query_generation: stamp.token.query_epoch(),
                        db_generation: stamp.library_revision,
                    },
                    start,
                );
                display
                    .accept_rich(
                        local,
                        stamp,
                        &page,
                        &positions,
                        rich.next_start(),
                        rich.inspected(),
                    )
                    .unwrap();
            }
            _ => display.accept_selection(local, response).unwrap(),
        }
        drop(reply);
        assert!(display.pages.len() <= 2);
        assert!(display.anchors.len() <= 2);
        assert!(budget.metrics().used_slots <= 4);
    }
    assert!(display.error().is_none());
    (requests, empty_progress)
}
#[test]
fn stored_filtered_dense_pages_cross_empty_physical_chunks() {
    let sandbox = crate::test_support::Sandbox::new("dense-filter-progress");
    let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 320).unwrap();
    db.close().unwrap();
    let connection = rusqlite::Connection::open(sandbox.paths.database_path()).unwrap();
    connection
        .execute_batch(
            "BEGIN; UPDATE tracks SET file_bytes=0,modified_ns=1;
        INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status)
        SELECT id,1,1,2 FROM tracks; COMMIT;",
        )
        .unwrap();
    drop(connection);
    let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
    // This case crosses the worker's saved-field registry boundary. Seed real
    // admitted Title snapshots, so its search exercises current selected values
    // while retaining the two matching groups and 290 excluded physical rows.
    {
        use crate::library_fields::{
            FieldId, FieldRegistry, FieldSnapshot, FieldValue, NativeFamily, NativeSelector,
            SelectedField, ValueOrigin,
        };
        db.install_field_registry(&crate::settings::Settings::default())
            .unwrap();
        let mapping = FieldRegistry::default();
        for index in 0..320 {
            let fields = mapping
                .fields
                .iter()
                .map(|field| SelectedField {
                    id: field.id,
                    values: if field.id == FieldId::TITLE {
                        vec![FieldValue {
                            text: format!("曲{:08}", index / 10),
                            origin: ValueOrigin {
                                family: NativeFamily::Vorbis,
                                selector: NativeSelector::Text {
                                    key: "TITLE".into(),
                                },
                                id3_version: None,
                                occurrence: 0,
                                data_type: None,
                                original_text: None, value_position: None, original_code: None,
                            },
                            typed: None,
                            warnings: vec![],
                        }]
                    } else {
                        vec![]
                    },
                })
                .collect();
            let snapshot = FieldSnapshot {
                mapping: mapping.clone(),
                adapter: crate::library_fields::FIELD_ADAPTER_ID.into(),
                fields,
            };
            assert!(
                db.apply_field_snapshot(
                    &crate::database::fields::SnapshotTarget {
                        track: track(index + 1),
                        metadata_revision: 1,
                        object_key: format!("synthetic-{index}").into_bytes(),
                        file_bytes: 0,
                        modified_ns: 1,
                    },
                    &snapshot,
                    &std::sync::atomic::AtomicBool::new(false)
                )
                .unwrap()
            );
        }
    }
    let mut stamp = db
        .create_playlist(CollectionName::new("Filtered dense").unwrap())
        .unwrap();
    // Two five-track matching groups separated by 290 excluded physical rows.
    for id in (1..=5).chain(11..=300).chain(6..=10) {
        stamp = db.append_member(stamp, track(id)).unwrap();
    }
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let stamp = scope(
        &worker,
        selection::Source::Members {
            stamp,
            query: Query::new("00000000", Direction::Ascending).unwrap(),
            order: MemberOrder::Stored,
        },
        Some(stamp),
    );
    let budget = PageBudget::new();
    let mut display = DenseDisplay::new(budget.clone());
    display.bind(stamp, MemberOrder::Stored);
    let (_, empty) = run_dense(&worker, &mut display, &budget);
    assert!(empty >= 1);
    assert_eq!(display.count(), Some(10));
    assert_eq!(display.pages().len(), 1);
    let page = &display.pages()[0];
    assert_eq!(page.page.offset(), 0);
    assert_eq!(
        page.page
            .rows()
            .iter()
            .map(|r| r.id().get())
            .collect::<Vec<_>>(),
        (1..=10).collect::<Vec<_>>()
    );
    assert_eq!(page.positions[0].0, 0);
    assert_eq!(page.positions[5].0, 295);
    assert_eq!(page.positions.len(), 10);
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
    worker.shutdown().unwrap();
}
#[test]
fn stored_abrupt_dense_jumps_and_reverse_targeting_preserve_gaps() {
    let sandbox = crate::test_support::Sandbox::new("dense-ordinal-jumps");
    let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 390).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Ordinal gaps").unwrap())
        .unwrap();
    for id in 1..=360 {
        stamp = db.append_member(stamp, track(id)).unwrap();
    }
    stamp = db.remove_member(stamp, track(2)).unwrap();
    stamp = db.remove_member(stamp, track(140)).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let stamp = scope(
        &worker,
        selection::Source::Members {
            stamp,
            query: Query::new("", Direction::Ascending).unwrap(),
            order: MemberOrder::Stored,
        },
        Some(stamp),
    );
    let budget = PageBudget::new();
    let mut display = DenseDisplay::new(budget.clone());
    display.bind(stamp, MemberOrder::Stored);
    display.viewport([128, 256]);
    run_dense(&worker, &mut display, &budget);
    assert_eq!(display.count(), Some(358));
    assert_eq!(display.pages()[0].page.offset(), 128);
    assert_eq!(display.pages()[0].page.rows()[0].id(), track(130));
    assert_eq!(display.pages()[1].page.offset(), 256);
    assert_eq!(display.pages()[1].page.rows()[0].id(), track(259));
    assert_ne!(display.pages()[0].positions[0].0, 128);
    display.viewport([0, 128]);
    run_dense(&worker, &mut display, &budget);
    assert_eq!(display.pages()[0].page.rows()[0].id(), track(1));
    assert_eq!(display.pages()[1].page.rows()[0].id(), track(130));
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
    worker.shutdown().unwrap();
}
#[test]
fn dense_late_scope_reply_and_shared_budget_backpressure_are_explicit() {
    let sandbox = crate::test_support::Sandbox::new("dense-late-budget");
    let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let stamp = scope(
        &worker,
        selection::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
        None,
    );
    let budget = PageBudget::new();
    let mut display = DenseDisplay::new(budget.clone());
    display.bind(stamp, MemberOrder::Sorted);
    let (old, _) = display.next().unwrap();
    display.bind(stamp, MemberOrder::Sorted);
    display
        .accept_selection(
            old,
            &selection::Response::Progress(selection::SelectionProgress {
                rows: 99,
                checked: 0,
                complete: true,
                inspected: 1,
            }),
        )
        .unwrap();
    assert_eq!(display.count(), None);
    let (current, _) = display.next().unwrap();
    display
        .accept_selection(
            current,
            &selection::Response::Progress(selection::SelectionProgress {
                rows: 1,
                checked: 0,
                complete: true,
                inspected: 1,
            }),
        )
        .unwrap();
    let mut held = (0..4)
        .map(|_| budget.reserve().unwrap())
        .collect::<Vec<_>>();
    assert!(display.next().is_none());
    assert!(display.busy());
    assert!(display.error().is_none());
    held.pop();
    let (local, _) = display.next().unwrap();
    assert!(display.not_admitted(local));
    let (retry, _) = display.next().unwrap();
    assert_ne!(local, retry);
    display.failed(retry, "observed failure").unwrap();
    assert_eq!(display.error(), Some("observed failure"));
    drop(held);
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
    worker.shutdown().unwrap();
}
fn row(id: i64) -> CollectionRow {
    CollectionRow {
        stamp: CollectionStamp {
            id: CollectionId::Playlist(PlaylistId::new(id).unwrap()),
            generation: MembershipGeneration::new(id).unwrap(),
            revision: 1,
            library_revision: 1,
        },
        name: format!("Playlist {id}").into(),
        temporary: false,
        count: Some(0),
        last_play_sequence: 0,
        has_cursor: false,
    }
}
fn catalog_turn(pager: &mut CatalogPager, total: i64) -> bool {
    let Some((local, Request::Playlists { after })) = pager.next() else {
        return false;
    };
    let begin = after.map_or(1, |id| id.get() + 1);
    let end = (begin + MAX_PAGE_ROWS as i64 - 1).min(total);
    let rows = if begin <= end {
        (begin..=end).map(row).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let next = (end < total).then(|| PlaylistId::new(end).unwrap());
    pager.accept(local, 8, next, rows, None).unwrap();
    true
}
fn settle_catalog(pager: &mut CatalogPager, total: i64) -> usize {
    let mut turns = 0;
    while pager.busy() {
        assert!(catalog_turn(pager, total));
        turns += 1;
        assert!(turns < 30);
    }
    assert!(pager.page().unwrap().rows.len() <= 128);
    turns
}
#[test]
fn catalog_bidirectional_navigation_reconstructs_predecessors_without_history() {
    let mut pager = CatalogPager::default();
    settle_catalog(&mut pager, 900);
    for index in 1..=5 {
        assert!(pager.next_page());
        settle_catalog(&mut pager, 900);
        assert_eq!(pager.page().unwrap().index, index);
    }
    let mut reconstructed = 0;
    for index in (0..5).rev() {
        assert!(pager.previous_page());
        reconstructed += usize::from(settle_catalog(&mut pager, 900) > 1);
        let page = pager.page().unwrap();
        assert_eq!(page.index, index);
        assert_eq!(page.rows[0].stamp.id.get(), index as i64 * 128 + 1);
    }
    assert!(reconstructed >= 1);
    assert!(!pager.previous_enabled());
    assert!(pager.next_enabled());
    assert!(pager.next_page());
    settle_catalog(&mut pager, 900);
    assert_eq!(pager.page().unwrap().rows[0].stamp.id.get(), 129);
}
#[test]
fn catalog_late_revision_changes_and_admission_refusal_do_not_publish() {
    let mut pager = CatalogPager::default();
    pager.reset(Some(7));
    let (old, _) = pager.next().unwrap();
    pager.reset(Some(8));
    pager.accept(old, 7, None, vec![row(1)], None).unwrap();
    assert!(pager.page().is_none());
    let (current, _) = pager.next().unwrap();
    assert!(pager.not_admitted(current));
    let (fresh, _) = pager.next().unwrap();
    assert_ne!(current, fresh);
    pager.accept(fresh, 9, None, vec![row(1)], None).unwrap();
    assert!(pager.page().is_none());
    assert!(pager.error().is_none());
    assert!(pager.busy());
    let (head, Request::Playlists { after }) = pager.next().unwrap() else {
        panic!()
    };
    assert!(after.is_none());
    pager.accept(head, 9, None, vec![row(1)], None).unwrap();
    assert_eq!(pager.page().unwrap().revision, 9);
    pager.reset(Some(8));
    let (local, _) = pager.next().unwrap();
    assert!(
        pager
            .accept(local, 8, None, (1..=129).map(row).collect(), None)
            .is_err()
    );
    assert!(pager.page().is_none());
}

#[test]
fn feedback_catalog_midpage_currency_change_restarts_head_and_preserves_ticket() {
    let mut pager = CatalogPager::default();
    settle_catalog(&mut pager, 900);
    for _ in 0..3 {
        assert!(pager.next_page());
        settle_catalog(&mut pager, 900);
    }
    assert!(pager.next_page());
    let (local, Request::Playlists { after }) = pager.next().unwrap() else {
        panic!()
    };
    assert!(after.is_some());
    assert!(
        pager
            .accept(local + 1, 9, None, vec![row(777)], None)
            .is_err()
    );
    assert!(
        pager.next().is_none(),
        "Wrong ticket cannot retire the original read"
    );
    pager.accept(local, 9, None, vec![row(777)], None).unwrap();
    assert!(pager.error().is_none());
    assert!(pager.page().is_none());
    let (head, Request::Playlists { after }) = pager.next().unwrap() else {
        panic!()
    };
    assert!(after.is_none());
    // A second change still yields another bounded read from the head.
    pager.accept(head, 10, None, vec![row(3)], None).unwrap();
    let (head, Request::Playlists { after }) = pager.next().unwrap() else {
        panic!()
    };
    assert!(after.is_none());
    pager
        .accept(head, 10, None, vec![row(3), row(9)], None)
        .unwrap();
    assert_eq!(pager.page().unwrap().index, 0);
    assert_eq!(pager.page().unwrap().rows[0].stamp.id.get(), 3);
    assert!(!pager.busy());
}

#[test]
fn catalog_hidden_projection_releases_rows_and_refetches_the_same_page() {
    let mut pager = CatalogPager::default();
    settle_catalog(&mut pager, 900);
    for _ in 0..3 {
        assert!(pager.next_page());
        settle_catalog(&mut pager, 900);
    }
    assert_eq!(pager.page().unwrap().index, 3);
    let old_publication = pager.publication();
    pager.suspend_projection();
    assert!(pager.page().is_none());
    assert!(!pager.busy());
    assert!(pager.publication() > old_publication);
    assert!(pager.resume_current());
    assert!(!pager.resume_current());
    assert_eq!(settle_catalog(&mut pager, 900), 1);
    assert_eq!(pager.page().unwrap().index, 3);
    assert_eq!(pager.page().unwrap().rows[0].stamp.id.get(), 385);
    assert!(pager.previous_page());
    settle_catalog(&mut pager, 900);
    assert_eq!(pager.page().unwrap().index, 2);
    assert!(pager.next_page());
    let (late, _) = pager.next().unwrap();
    pager.suspend_projection();
    pager.accept(late, 8, None, vec![row(385)], None).unwrap();
    assert!(pager.page().is_none());
    assert!(pager.resume_current());
    settle_catalog(&mut pager, 900);
    assert_eq!(pager.page().unwrap().index, 2);
}

#[test]
fn catalog_navigation_uses_keysets_when_identity_numbers_have_gaps() {
    fn settle(pager: &mut CatalogPager) {
        let mut steps = 0;
        while pager.busy() {
            let (local, Request::Playlists { after }) = pager.next().unwrap() else {
                panic!()
            };
            let first = after.map_or(0, |id| id.get() / 3);
            let limit = (first + 128).min(450);
            let rows = (first..limit).map(|rank| row((rank + 1) * 3)).collect();
            let next = (limit < 450).then(|| PlaylistId::new(limit * 3).unwrap());
            pager.accept(local, 8, next, rows, None).unwrap();
            steps += 1;
            assert!(steps <= 4);
        }
    }
    let mut pager = CatalogPager::default();
    settle(&mut pager);
    for _ in 0..3 {
        assert!(pager.next_page());
        settle(&mut pager);
    }
    assert_eq!(pager.page().unwrap().rows[0].stamp.id.get(), 1155);
    for expected in [771, 387, 3] {
        assert!(pager.previous_page());
        settle(&mut pager);
        assert_eq!(pager.page().unwrap().rows[0].stamp.id.get(), expected);
    }
}

#[test]
fn retained_catalog_needs_exact_revision_and_never_exposes_hidden_authority() {
    let mut pager = CatalogPager::default();
    settle_catalog(&mut pager, 900);
    assert!(pager.next_page());
    settle_catalog(&mut pager, 900);
    let identity = pager.page().unwrap().rows.as_ptr();
    let publication = pager.publication();
    pager.suspend_retained_projection();
    assert!(pager.page().is_none());
    assert!(!pager.busy());
    assert!(!pager.next_enabled());
    assert!(!pager.previous_enabled());
    assert!(pager.next().is_none());
    assert!(!pager.next_page());
    assert!(pager.resume_retained(8, 1));
    assert_eq!(pager.page().unwrap().rows.as_ptr(), identity);
    assert_eq!(pager.page().unwrap().index, 1);
    assert!(pager.publication() > publication);
    assert!(pager.next().is_none());
    pager.suspend_retained_projection();
    assert!(!pager.resume_retained(9, 1));
    assert!(pager.page().is_none());
    assert!(pager.busy());
    let (fresh, _) = pager.next().unwrap();
    pager.accept(fresh, 9, None, vec![row(1)], None).unwrap();
    assert_eq!(pager.page().unwrap().revision, 9);
    pager.suspend_retained_projection();
    assert!(
        !pager.resume_retained(9, 2),
        "same catalog revision cannot retain stale library counts"
    );
    assert!(pager.page().is_none());
    assert!(pager.busy());
}

#[test]
fn retained_catalog_eviction_and_compatibility_resume_refetch_without_history() {
    let mut pager = CatalogPager::default();
    settle_catalog(&mut pager, 900);
    assert!(pager.next_page());
    settle_catalog(&mut pager, 900);
    pager.suspend_retained_projection();
    pager.evict_suspended_projection();
    assert!(pager.page.is_none());
    assert!(!pager.resume_retained(8, 1));
    assert_eq!(settle_catalog(&mut pager, 900), 1);
    assert_eq!(pager.page().unwrap().index, 1);
    assert!(pager.next_page());
    let (late, _) = pager.next().unwrap();
    pager.suspend_retained_projection();
    pager.accept(late, 8, None, vec![row(257)], None).unwrap();
    assert!(pager.page().is_none());
    assert!(pager.resume_current());
    assert_eq!(settle_catalog(&mut pager, 900), 1);
    assert_eq!(pager.page().unwrap().index, 1);
}
