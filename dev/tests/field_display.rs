//! Synthetic stamped replies and real page reservations; no SQL or media.
use super::*;

fn stamp() -> ProjectionStamp {
    ProjectionStamp {
        registry: RegistryStamp {
            incarnation: 1,
            presentation_revision: 1,
            extraction_revision: 1,
        },
        database_revision: 1,
        scope_revision: 1,
        scope_id: 1,
        display_generation: 1,
    }
}
fn loading(budget: &PageBudget) -> FieldDisplay {
    let columns = FieldColumns::from_registry(&FieldRegistry::default()).unwrap();
    let mut display = FieldDisplay::new(budget.clone());
    display.projection = Some(stamp());
    display.columns = Some(columns.clone());
    display.count = Some(1);
    display.pending = Some(Pending {
        local: 1,
        stamp: stamp(),
        kind: Kind::Page,
    });
    display.phase = Phase::Load(Assembly {
        target: 0,
        cursor: 0,
        builder: Some(budget.reserve_fields(columns).unwrap()),
    });
    display
}
fn page(stamp: ProjectionStamp) -> Arc<FieldPage> {
    let columns = FieldColumns::from_registry(&FieldRegistry::default()).unwrap();
    PageBudget::new()
        .reserve_fields(columns)
        .unwrap()
        .finish(stamp, 0, 0, None)
}

#[test]
fn collection_models_field_protocol_failure_retires_partial_assembly() {
    for case in 0..3 {
        let budget = PageBudget::new();
        let mut display = loading(&budget);
        assert_eq!(budget.metrics().used_slots, 1);
        let result = match case {
            0 => display.accept_selection(1, &s::Response::Done),
            1 => {
                let mut wrong = stamp();
                wrong.database_revision += 1;
                display.accept_page(1, &page(wrong))
            }
            _ => display.accept_page(1, &page(stamp())), // Premature terminal page.
        };
        let message = result.unwrap_err();
        assert_eq!(display.error.as_deref(), Some(message.as_str()));
        assert!(display.pending.is_none());
        assert!(matches!(display.phase, Phase::Idle));
        assert_eq!(budget.metrics().used_slots, 0);
        assert!(display.next().is_none());
        display.clear();
        assert!(display.error.is_none());
    }
}

#[test]
fn collection_models_field_obsolete_or_unmatched_reply_keeps_successor_assembly() {
    let budget = PageBudget::new();
    let mut display = loading(&budget);
    let old = page(stamp());
    assert!(display.accept_page(2, &old).is_err());
    assert!(display.pending.is_some());
    assert!(display.error.is_none());
    assert_eq!(budget.metrics().used_slots, 1);
    let mut successor = stamp();
    successor.display_generation += 1;
    display.projection = Some(successor);
    display.accept_page(1, &old).unwrap();
    assert!(display.pending.is_none());
    assert!(display.error.is_none());
    assert!(matches!(display.phase, Phase::Load(_)));
    assert_eq!(budget.metrics().used_slots, 1);
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn table_hidden_display_waits_for_original_partial_assembly_and_preserves_ticket() {
    let budget = PageBudget::new();
    let mut display = loading(&budget);
    assert!(!display.suspend_projection());
    assert_eq!(display.pending.unwrap().local, 1);
    assert_eq!(budget.metrics().used_slots, 1);
    // A real pending failure retires its original partial builder. Suspension
    // must preserve the diagnosed error and must not silently schedule a retry.
    assert!(display.failed(1, "Generated failure").unwrap());
    assert!(display.suspend_projection());
    assert_eq!(budget.metrics().used_slots, 0);
    display.resume_projection();
    assert!(display.next().is_none());
    assert_eq!(display.error.as_deref(), Some("Generated failure"));
}

#[test]
fn table_hidden_display_refills_same_scope_from_retained_physical_anchor() {
    let budget = PageBudget::new();
    let scope = paging_scope();
    let mut display = paging_display(scope, &budget, 512);
    paging_load(&mut display, 0, (0..128).map(|n| n * 2), Some(256));
    display.pages.clear();
    paging_load(&mut display, 256, (128..256).map(|n| n * 2), Some(512));
    display.pages.clear();
    display.viewport(264, 64).unwrap();
    paging_load(&mut display, 512, (256..384).map(|n| n * 2), Some(768));
    let stamp = display.stamp();
    let targets = display.targets();
    assert!(display.suspend_projection());
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(display.count, Some(512));
    assert_eq!(display.scope, Some(scope));
    assert_eq!(display.stamp(), stamp);
    assert_eq!(display.targets(), targets);
    assert!(display.next().is_none());
    display.resume_projection();
    paging_load(&mut display, 512, (256..384).map(|n| n * 2), Some(768));
    assert_eq!(display.pages[0].start(), 256);
    assert_eq!(display.pages[0].rows()[0].rank(), 512);
}

// Obtain an opaque real scope identity; all page/rank replies below are
// deterministic synthetic fixtures so request counts do not depend on SQL.
fn paging_scope() -> ScopeStamp {
    use kouphonic::{
        query::{Direction, Query},
        worker::{
            LibraryWorker,
            collections::{Cancellation, Response},
        },
    };
    let sandbox = crate::test_support::Sandbox::new("field-paging-scope");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .try_collection(
            1,
            Request::Selection(s::Request::OpenScope {
                source: s::Source::Songs(Query::new("", Direction::Ascending).unwrap()),
                query_epoch: 1,
                display_epoch: 1,
            }),
            Cancellation::default(),
        )
        .unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let scope = loop {
        if let Some(reply) = worker.poll_collection() {
            let Response::Selection(s::Response::Scope {
                token,
                library_revision,
            }) = reply.result().unwrap()
            else {
                panic!("Expected a scope identity");
            };
            break ScopeStamp {
                token: *token,
                library_revision: *library_revision,
                collection: None,
            };
        }
        assert!(std::time::Instant::now() < until);
        std::thread::yield_now();
    };
    worker.shutdown().unwrap();
    scope
}
fn paging_display(scope: ScopeStamp, budget: &PageBudget, count: u64) -> FieldDisplay {
    let mut display = FieldDisplay::new(budget.clone());
    display
        .bind(
            scope,
            stamp().registry,
            &FieldRegistry::default(),
            MemberOrder::Stored,
        )
        .unwrap();
    let (local, request) = display.next().unwrap();
    assert!(matches!(
        request,
        Request::Selection(s::Request::BuildScope(_))
    ));
    display
        .accept_selection(
            local,
            &s::Response::Progress(s::SelectionProgress {
                rows: count,
                checked: 0,
                complete: true,
                inspected: 0,
            }),
        )
        .unwrap();
    display
}
fn paging_page(
    display: &FieldDisplay,
    start: u64,
    ranks: impl IntoIterator<Item = u64>,
    next: Option<u64>,
) -> Arc<FieldPage> {
    let mut builder = PageBudget::new()
        .reserve_fields(display.columns.clone().unwrap())
        .unwrap();
    let values = vec!["Synthetic 音楽"; builder.columns().len()];
    for rank in ranks {
        builder
            .push(
                kouphonic::query::TrackId::new(rank as i64 + 1).unwrap(),
                rank,
                false,
                &values,
            )
            .unwrap();
    }
    builder.finish(display.stamp().unwrap(), start, 128, next)
}
fn paging_load(
    display: &mut FieldDisplay,
    start: u64,
    ranks: impl IntoIterator<Item = u64>,
    next: Option<u64>,
) {
    let (local, request) = display.next().unwrap();
    assert!(
        matches!(request, Request::Selection(s::Request::FieldPage {start: actual, ..}) if actual == start),
        "Expected an anchored field load at {start}, got {request:?}"
    );
    let page = paging_page(display, start, ranks, next);
    display.accept_page(local, &page).unwrap();
}

#[test]
fn collection_paging_field_forward_pages_reuse_dense_physical_proof() {
    let budget = PageBudget::new();
    let mut display = paging_display(paging_scope(), &budget, 512);
    // The physical sequence has holes. Neither dense rank 128 nor physical
    // start 256 can be inferred from the other without the admitted page.
    paging_load(&mut display, 0, (0..128).map(|n| n * 2), Some(256));
    display.pages.clear(); // Composition hands off the payload; proof is scalar.
    assert_eq!(budget.metrics().used_slots, 0);
    paging_load(&mut display, 256, (128..256).map(|n| n * 2), Some(512));
    assert_eq!(display.pages[0].start(), 128);
    assert_eq!(display.pages[0].rows()[0].rank(), 256);
    display.pages.clear();
    display.viewport(264, 64).unwrap(); // New dense window [256,384].
    paging_load(&mut display, 512, (256..384).map(|n| n * 2), Some(768));
    display.pages.clear();
    paging_load(&mut display, 768, (384..512).map(|n| n * 2), None);
    assert!(display.next().is_none());
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn table_scroll_display_preserves_shared_page_and_fetches_only_missing_half() {
    let budget = PageBudget::new();
    let scope = paging_scope();
    let mut display = paging_display(scope, &budget, 1024);
    paging_load(&mut display, 0, (0..128).map(|n| n * 2), Some(256));
    paging_load(&mut display, 256, (128..256).map(|n| n * 2), Some(512));
    let shared = display.pages[1].clone();
    let original_stamp = display.stamp();
    display.viewport(200, 64).unwrap();
    assert_eq!(display.targets(), [128, 256]);
    assert_eq!(display.pages.len(), 1);
    assert!(Arc::ptr_eq(&shared, &display.pages[0]));
    assert_eq!(display.ready, [(128, 128)]);
    paging_load(&mut display, 512, (256..384).map(|n| n * 2), Some(768));
    assert!(
        display.next().is_none(),
        "One new page completes the forward window"
    );
    assert_eq!(budget.metrics().used_slots, 2);
    display.viewport(130, 64).unwrap();
    assert_eq!(display.targets(), [0, 128]);
    assert_eq!(display.pages.len(), 1);
    assert!(Arc::ptr_eq(&shared, &display.pages[0]));
    paging_load(&mut display, 0, (0..128).map(|n| n * 2), Some(256));
    assert!(
        display.next().is_none(),
        "One new page completes the backward window"
    );
    assert_eq!(display.scope, Some(scope));
    assert_eq!(display.stamp(), original_stamp);
    assert_eq!(display.count, Some(1024));
    assert_eq!(shared.rows()[0].id().get(), 257);
    assert_eq!(shared.rows()[0].rank(), 256);
    assert_eq!(budget.metrics().used_slots, 2);
    drop(shared);
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn collection_paging_field_partial_reply_keeps_first_unused_row() {
    let budget = PageBudget::new();
    let mut display = paging_display(paging_scope(), &budget, 384);
    paging_load(&mut display, 0, (0..100).map(|n| n * 2), Some(256));
    assert!(display.pages.is_empty());
    // Only 28 of these 128 rows finish the dense page. next_start=512 would
    // skip 100 still-live members; the following page must start at 312.
    paging_load(&mut display, 256, (128..256).map(|n| n * 2), Some(512));
    assert_eq!(display.pages[0].rows().last().unwrap().rank(), 310);
    display.pages.clear();
    paging_load(&mut display, 312, (156..284).map(|n| n * 2), Some(568));
    assert_eq!(display.pages[0].start(), 128);
    assert_eq!(display.pages[0].rows()[0].rank(), 312);
    assert_eq!(display.pages[0].rows().last().unwrap().rank(), 566);
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn collection_paging_field_cursor_can_cross_empty_physical_chunks() {
    let budget = PageBudget::new();
    let mut display = paging_display(paging_scope(), &budget, 256);
    paging_load(&mut display, 0, 0..128, Some(128));
    display.pages.clear();
    paging_load(&mut display, 128, [], Some(256));
    assert!(display.pages.is_empty());
    assert_eq!(budget.metrics().used_slots, 1);
    paging_load(&mut display, 256, 256..384, None);
    assert_eq!(display.pages[0].start(), 128);
    assert_eq!(display.pages[0].rows()[0].rank(), 256);
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn collection_paging_field_nearest_proof_seeks_forward_and_falls_back_backward() {
    let budget = PageBudget::new();
    let mut display = paging_display(paging_scope(), &budget, 512);
    paging_load(&mut display, 0, (0..128).map(|n| n * 2), Some(256));
    display.pages.clear();
    display.viewport(144, 240).unwrap(); // Unaligned dense target 136.
    let (local, request) = display.next().unwrap();
    assert!(matches!(
        request,
        Request::Selection(s::Request::ScopePage {
            after: Some(255),
            ..
        })
    ));
    let rows = (128..256)
        .map(|n| s::SelectionRow {
            track: kouphonic::query::TrackId::new(n * 2 + 1).unwrap(),
            ordinal: n as u64 * 2,
            checked: false,
        })
        .collect();
    display
        .accept_selection(
            local,
            &s::Response::Page(s::SelectionPage::new(rows, Some(510))),
        )
        .unwrap();
    paging_load(&mut display, 272, (136..264).map(|n| n * 2), Some(528));
    assert_eq!(display.pages[0].start(), 136);
    display.pages.clear();
    display.viewport(8, 64).unwrap();
    paging_load(&mut display, 0, (0..128).map(|n| n * 2), Some(256));
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn collection_paging_field_cancelled_reply_cannot_seed_proof_and_bind_clears_it() {
    let budget = PageBudget::new();
    let scope = paging_scope();
    let mut display = paging_display(scope, &budget, 512);
    paging_load(&mut display, 0, (0..128).map(|n| n * 2), Some(256));
    display.pages.clear();
    let (late, request) = display.next().unwrap();
    assert!(matches!(
        request,
        Request::Selection(s::Request::FieldPage { start: 256, .. })
    ));
    let page = paging_page(&display, 256, (128..256).map(|n| n * 2), Some(512));
    display.viewport(264, 64).unwrap();
    assert_eq!(budget.metrics().used_slots, 0);
    assert!(
        display.next().is_none(),
        "Original request must still be drained"
    );
    display.accept_page(late, &page).unwrap();
    assert!(display.pages.is_empty());
    let (local, request) = display.next().unwrap();
    assert!(
        matches!(
            request,
            Request::Selection(s::Request::ScopePage {
                after: Some(255),
                ..
            })
        ),
        "The cancelled reply must not prove rank 256: {request:?}"
    );
    display.not_admitted(local);
    // Even rebinding the same supplied identity explicitly retires all proofs.
    display
        .bind(
            scope,
            stamp().registry,
            &FieldRegistry::default(),
            MemberOrder::Stored,
        )
        .unwrap();
    let (local, _) = display.next().unwrap();
    display
        .accept_selection(
            local,
            &s::Response::Progress(s::SelectionProgress {
                rows: 512,
                checked: 0,
                complete: true,
                inspected: 0,
            }),
        )
        .unwrap();
    let (_, request) = display.next().unwrap();
    assert!(matches!(
        request,
        Request::Selection(s::Request::ScopePage { after: None, .. })
    ));
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn collection_paging_field_changed_column_order_is_terminal_without_publication() {
    let budget = PageBudget::new();
    let mut display = paging_display(paging_scope(), &budget, 128);
    let (local, _) = display.next().unwrap();
    let mut registry = FieldRegistry::default();
    registry.fields.swap(1, 2); // Same number of columns, different identities.
    let mut builder = PageBudget::new()
        .reserve_fields(FieldColumns::from_registry(&registry).unwrap())
        .unwrap();
    let values = vec!["Wrong field"; builder.columns().len()];
    for rank in 0..128 {
        builder
            .push(
                kouphonic::query::TrackId::new(rank + 1).unwrap(),
                rank as u64,
                false,
                &values,
            )
            .unwrap();
    }
    let page = builder.finish(display.stamp().unwrap(), 0, 128, Some(128));
    assert!(display.accept_page(local, &page).is_err());
    assert!(display.error.is_some());
    assert!(display.pages.is_empty());
    assert!(display.next().is_none());
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn collection_paging_field_sorted_pages_keep_dense_cursor_and_wait_for_budget() {
    let budget = PageBudget::new();
    let scope = paging_scope();
    let mut display = FieldDisplay::new(budget.clone());
    display
        .bind(
            scope,
            stamp().registry,
            &FieldRegistry::default(),
            MemberOrder::Sorted,
        )
        .unwrap();
    let (local, _) = display.next().unwrap();
    display
        .accept_selection(
            local,
            &s::Response::Progress(s::SelectionProgress {
                rows: 512,
                checked: 0,
                complete: true,
                inspected: 0,
            }),
        )
        .unwrap();
    display.viewport(264, 64).unwrap();
    let mut held = (0..4)
        .map(|_| budget.reserve().unwrap())
        .collect::<Vec<_>>();
    assert!(
        display.next().is_none(),
        "No request or builder without admission"
    );
    assert_eq!(budget.metrics().used_slots, 4);
    drop(held.pop());
    paging_load(&mut display, 256, 256..384, Some(384));
    assert_eq!(display.pages[0].start(), 256);
    assert_eq!(budget.metrics().used_slots, 4);
    display.clear();
    drop(held);
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn collection_paging_field_owned_complete_reply_moves_buffers_and_keeps_charge() {
    let budget = PageBudget::new();
    let mut display = loading(&budget);
    display.count = Some(256);
    let Phase::Load(a) = &mut display.phase else { panic!() };
    a.target = 128;
    a.cursor = 256;
    let mut builder = budget.reserve_fields(display.columns.clone().unwrap()).unwrap();
    let title = "😀".repeat(300);
    for rank in 256..384 {
        builder.push(
            kouphonic::query::TrackId::new(rank + 1).unwrap(),
            rank as u64 * 2,
            rank == 263,
            &[&title, "literal…\0日本", "Album", "2026"],
        ).unwrap();
    }
    let page = builder.finish(stamp(), 256, 128, Some(768));
    let rows = page.rows().as_ptr();
    let text = page.cell(0, 0).unwrap().as_ptr();
    let bytes = page.string_bytes();
    let capacity = page.capacity_bytes();
    assert_eq!(budget.metrics().used_slots, 2);
    display.accept_owned_page(1, page).unwrap();
    assert_eq!(budget.metrics().used_slots, 1);
    assert_eq!(budget.metrics().actual_string_bytes, bytes);
    assert_eq!(budget.metrics().high_actual_string_bytes, bytes);
    let output = &display.pages[0];
    assert_eq!(output.rows().as_ptr(), rows);
    assert_eq!(output.cell(0, 0).unwrap().as_ptr(), text);
    assert_eq!(output.capacity_bytes(), capacity);
    assert_eq!(output.stamp(), stamp());
    assert_eq!(output.start(), 128);
    assert_eq!(output.inspected(), 128);
    assert_eq!(output.next_start(), None);
    assert_eq!(output.rows()[7].id().get(), 264);
    assert_eq!(output.rows()[7].rank(), 526);
    assert!(output.rows()[7].checked());
    assert_eq!(output.cell_marker(0, 0), Some(380));
    assert_eq!(output.cell(0, 1), Some("literal…\0日本"));
    assert_eq!(output.cell_marker(0, 1), None);
    assert_eq!(display.anchors[1], Some((256, 768)));
    let retained = display.pages[0].clone();
    display.clear();
    assert_eq!(budget.metrics().used_slots, 1);
    drop(retained);
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn collection_paging_field_shared_reply_preserves_observer_and_copies_output() {
    let budget = PageBudget::new();
    let mut display = loading(&budget);
    let mut builder = budget.reserve_fields(display.columns.clone().unwrap()).unwrap();
    builder.push(kouphonic::query::TrackId::new(7).unwrap(), 0, true,
        &["日本", "literal…", "Album", "2026"]).unwrap();
    let page = builder.finish(stamp(), 0, 1, Some(1));
    display.accept_owned_page(1, page.clone()).unwrap();
    assert!(!Arc::ptr_eq(&page, &display.pages[0]));
    assert_eq!(page.next_start(), Some(1));
    assert_eq!(display.pages[0].next_start(), None);
    assert_eq!(display.pages[0].rows()[0].id(), page.rows()[0].id());
    assert!(display.pages[0].rows()[0].checked());
    assert_eq!(display.pages[0].cell(0, 0), Some("日本"));
    assert_eq!(budget.metrics().used_slots, 2);
    display.clear();
    assert_eq!(budget.metrics().used_slots, 1);
    drop(page);
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn collection_paging_field_owned_partial_reply_keeps_first_unused_physical_row() {
    let budget = PageBudget::new();
    let mut display = paging_display(paging_scope(), &budget, 384);
    let (local, _) = display.next().unwrap();
    let page = paging_page(&display, 0, (0..100).map(|n| n * 2), Some(256));
    display.accept_owned_page(local, page).unwrap();
    assert!(display.pages.is_empty());
    let (local, _) = display.next().unwrap();
    let page = paging_page(&display, 256, (128..256).map(|n| n * 2), Some(512));
    display.accept_owned_page(local, page).unwrap();
    assert_eq!(display.pages[0].rows().len(), 128);
    assert_eq!(display.pages[0].rows().last().unwrap().rank(), 310);
    assert_eq!(display.anchors[1], Some((128, 312)));
    display.pages.clear();
    let (_, request) = display.next().unwrap();
    assert!(matches!(request, Request::Selection(s::Request::FieldPage { start: 312, .. })));
    display.clear();
    assert_eq!(budget.metrics().used_slots, 0);
}
