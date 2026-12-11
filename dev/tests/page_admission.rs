use kouphonic::{
    page::{
        MAX_PAGE_ROWS, MAX_PAGE_SLOTS, PAGE_RESERVED_BYTES, PageBudget, PageError, PageStamp,
        TOTAL_RESERVED_BYTES,
    },
    query::{Anchor, Direction, MAX_ANCHOR_BYTES, MAX_QUERY_BYTES, Query, QueryError, TrackId},
};
use std::sync::{Arc, Barrier};

fn id(value: i64) -> TrackId {
    TrackId::new(value).unwrap()
}

#[test]
fn query_bounds_are_bytes_and_semantics_are_explicit() {
    let query = Query::new(" ABC 日本 É e\u{301} %_ ", Direction::Descending).unwrap();
    assert_eq!(query.search(), " abc 日本 É e\u{301} %_ ");
    assert_eq!(query.direction(), Direction::Descending);
    assert_ne!(
        Query::new("é", Direction::Ascending).unwrap(),
        Query::new("e\u{301}", Direction::Ascending).unwrap()
    );
    assert!(Query::new(&"x".repeat(MAX_QUERY_BYTES), Direction::Ascending).is_ok());
    assert_eq!(
        Query::new(&"x".repeat(MAX_QUERY_BYTES + 1), Direction::Ascending),
        Err(QueryError::SearchTooLong)
    );
    assert_eq!(
        Query::new(&"界".repeat(1366), Direction::Ascending),
        Err(QueryError::SearchTooLong)
    );
    assert_eq!(
        Query::new("a\0b", Direction::Ascending),
        Err(QueryError::EmbeddedNul)
    );
    assert_eq!(TrackId::new(0), Err(QueryError::InvalidTrackId));
    assert_eq!(TrackId::new(-1), Err(QueryError::InvalidTrackId));
    assert_eq!(id(i64::MAX).get(), i64::MAX);
    let anchor = Anchor::new("captured", id(7)).unwrap();
    assert_eq!(anchor.sort_key(), "captured");
    assert_eq!(anchor.id(), id(7));
    assert!(Anchor::new(&"x".repeat(MAX_ANCHOR_BYTES), id(1)).is_ok());
    assert_eq!(
        Anchor::new(&"x".repeat(MAX_ANCHOR_BYTES + 1), id(1)),
        Err(QueryError::AnchorTooLong)
    );
    assert_eq!(Anchor::new("a\0b", id(1)), Err(QueryError::EmbeddedNul));
}

#[test]
fn reservation_precedes_materialization_and_no_fifth_page_exists() {
    let budget = PageBudget::new();
    let cloned_budget = budget.clone();
    let builders: Vec<_> = (0..MAX_PAGE_SLOTS)
        .map(|_| budget.reserve().unwrap())
        .collect();
    let metrics = budget.metrics();
    assert_eq!(metrics.used_slots, MAX_PAGE_SLOTS);
    assert_eq!(metrics.reserved_bytes, TOTAL_RESERVED_BYTES);
    assert_eq!(metrics.actual_string_bytes, 0);
    assert!(metrics.row_capacity_bytes > 0);
    assert!(matches!(
        cloned_budget.reserve(),
        Err(PageError::BudgetExhausted)
    ));
    drop(builders);
    let metrics = budget.metrics();
    assert_eq!(metrics.used_slots, 0);
    assert_eq!(metrics.reserved_bytes, 0);
    assert_eq!(metrics.actual_string_bytes, 0);
    assert_eq!(metrics.row_capacity_bytes, 0);
    assert_eq!(metrics.high_used_slots, MAX_PAGE_SLOTS);
    assert_eq!(metrics.high_reserved_bytes, TOTAL_RESERVED_BYTES);
}

#[test]
fn unicode_projection_obeys_scalar_and_byte_bounds_without_changing_input() {
    let budget = PageBudget::new();
    let original = "🦀".repeat(100_000);
    let mut builder = budget.reserve().unwrap();
    builder
        .push_projection(id(1), &original, &original, &original)
        .unwrap();
    let page = builder.finish(PageStamp::default());
    let row = &page.rows()[0];
    assert_eq!(row.id(), id(1));
    assert_eq!(row.title().chars().count(), 224);
    assert_eq!(row.artist().chars().count(), 128);
    assert_eq!(row.album().chars().count(), 128);
    assert_eq!(row.title().len(), 895);
    assert_eq!(row.artist().len(), 511);
    assert_eq!(row.album().len(), 511);
    assert!(row.title().ends_with('…'));
    assert_eq!(row.string_bytes(), 1917);
    assert_eq!(page.string_bytes(), 1917);
    assert_eq!(budget.metrics().actual_string_bytes, 1917);
    assert_eq!(original.chars().count(), 100_000);
    drop(page);
    assert_eq!(budget.metrics().actual_string_bytes, 0);
}

#[test]
fn full_payload_and_row_overflow_have_one_reserved_owner() {
    let budget = PageBudget::new();
    let other_fields = "🦀".repeat(128);
    let mut builder = budget.reserve().unwrap();
    for i in 1..=MAX_PAGE_ROWS {
        builder
            .push_projection_with_date(
                id(i as i64),
                &"🦀".repeat(224),
                &other_fields,
                &other_fields,
                &"🦀".repeat(32),
            )
            .unwrap();
    }
    assert_eq!(builder.len(), MAX_PAGE_ROWS);
    assert_eq!(builder.string_bytes(), PAGE_RESERVED_BYTES);
    assert_eq!(
        builder.push_projection(id(129), "extra", "", ""),
        Err(PageError::RowLimit)
    );
    assert_eq!(budget.metrics().actual_string_bytes, PAGE_RESERVED_BYTES);
    let page = builder.finish(PageStamp::default());
    assert_eq!(page.rows().len(), MAX_PAGE_ROWS);
    drop(page);
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(budget.metrics().actual_string_bytes, 0);
    assert_eq!(
        budget.metrics().high_actual_string_bytes,
        PAGE_RESERVED_BYTES
    );
}

#[test]
fn four_worst_case_pages_bound_total_payload_and_release_in_owner_order() {
    let budget = PageBudget::new();
    let other_fields = "🦀".repeat(128);
    let mut pages = Vec::new();
    for _ in 0..MAX_PAGE_SLOTS {
        let mut builder = budget.reserve().unwrap();
        for i in 1..=MAX_PAGE_ROWS {
            builder
                .push_projection_with_date(
                    id(i as i64),
                    &"🦀".repeat(224),
                    &other_fields,
                    &other_fields,
                    &"🦀".repeat(32),
                )
                .unwrap();
        }
        pages.push(builder.finish(PageStamp::default()));
    }
    let retained = Arc::clone(&pages[0]);
    assert_eq!(budget.metrics().actual_string_bytes, TOTAL_RESERVED_BYTES);
    assert_eq!(
        budget.metrics().high_actual_string_bytes,
        TOTAL_RESERVED_BYTES
    );
    assert!(matches!(budget.reserve(), Err(PageError::BudgetExhausted)));
    drop(pages);
    assert_eq!(budget.metrics().used_slots, 1);
    assert_eq!(budget.metrics().actual_string_bytes, PAGE_RESERVED_BYTES);
    assert_eq!(retained.string_bytes(), PAGE_RESERVED_BYTES);
    drop(retained);
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(budget.metrics().actual_string_bytes, 0);
    assert_eq!(budget.metrics().row_capacity_bytes, 0);
}

#[test]
fn cached_inflight_queued_and_cloned_pages_share_the_same_admission() {
    let budget = PageBudget::new();
    let cached = budget.reserve().unwrap().finish(PageStamp::default());
    let inflight = budget.reserve().unwrap();
    let queued = budget.reserve().unwrap().finish(PageStamp::default());
    let retained = budget.reserve().unwrap().finish(PageStamp::default());
    let ui_handle = Arc::clone(&cached);
    assert!(matches!(budget.reserve(), Err(PageError::BudgetExhausted)));
    drop(cached);
    assert_eq!(budget.metrics().used_slots, 4);
    assert!(matches!(budget.reserve(), Err(PageError::BudgetExhausted)));
    drop(ui_handle);
    assert_eq!(budget.metrics().used_slots, 3);
    let replacement = budget.reserve().unwrap();
    assert_eq!(budget.metrics().used_slots, 4);
    drop((inflight, queued, retained, replacement));
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn both_generation_changes_drop_stale_results_and_release_capacity() {
    let budget = PageBudget::new();
    let stamp = PageStamp {
        query_generation: 4,
        db_generation: 9,
    };
    for current in [
        PageStamp {
            query_generation: 5,
            ..stamp
        },
        PageStamp {
            db_generation: 10,
            ..stamp
        },
    ] {
        let mut builder = budget.reserve().unwrap();
        builder
            .push_projection(id(1), "old result", "", "")
            .unwrap();
        let completion = builder.finish(stamp);
        assert!(completion.is_current(stamp));
        assert!(!completion.is_current(current));
        drop(completion);
        assert_eq!(budget.metrics().used_slots, 0);
        assert_eq!(budget.metrics().actual_string_bytes, 0);
    }
}

#[test]
fn dropped_cancelled_or_failed_builders_release_payload_and_admission() {
    let budget = PageBudget::new();
    let materialize = || -> Result<(), PageError> {
        let mut builder = budget.reserve()?;
        for i in 1..=MAX_PAGE_ROWS + 1 {
            builder.push_projection(id(i as i64), "bounded", "tag", "album")?;
        }
        Ok(())
    };
    assert_eq!(materialize(), Err(PageError::RowLimit));
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(budget.metrics().actual_string_bytes, 0);
    let mut cancelled = budget.reserve().unwrap();
    cancelled.push_projection(id(1), "partial", "", "").unwrap();
    drop(cancelled);
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(budget.metrics().actual_string_bytes, 0);
}

#[test]
fn simultaneous_reservations_cannot_cross_the_four_slot_limit() {
    let budget = PageBudget::new();
    let start = Arc::new(Barrier::new(9));
    let admitted = Arc::new(Barrier::new(9));
    let workers: Vec<_> = (0..8)
        .map(|_| {
            let budget = budget.clone();
            let start = Arc::clone(&start);
            let admitted = Arc::clone(&admitted);
            std::thread::spawn(move || {
                start.wait();
                let owner = budget.reserve();
                admitted.wait();
                owner.is_ok()
            })
        })
        .collect();
    start.wait();
    admitted.wait();
    let count = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .filter(|ok| *ok)
        .count();
    assert_eq!(count, 4);
    assert_eq!(budget.metrics().high_used_slots, 4);
    assert_eq!(budget.metrics().high_reserved_bytes, TOTAL_RESERVED_BYTES);
    assert_eq!(budget.metrics().used_slots, 0);
}
