//! Isolated authored controls; uncompiled until coordinated application.
use super::*;
use crate::{query::Direction, test_support::Sandbox};
use std::time::{Duration, Instant};

fn wait(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "adjacent paging control timed out"
        );
        thread::yield_now();
    }
}
fn receive(worker: &LibraryWorker) -> LibraryResult {
    let mut result = None;
    wait(|| {
        result = worker.try_result();
        result.is_some()
    });
    result.unwrap()
}
fn descriptor(budget: &PageBudget, offset: u64, rows: usize, stamp: PageStamp) -> Arc<Page> {
    let mut builder = budget.reserve().unwrap();
    for i in 0..rows {
        builder
            .push_projection(
                TrackId::new(offset as i64 + i as i64 + 1).unwrap(),
                "t",
                "a",
                "b",
            )
            .unwrap();
    }
    builder.finish_at(stamp, offset)
}

#[test]
#[allow(
    clippy::assertions_on_constants,
    reason = "Target layout admission for fixed retained paging metadata."
)]
fn adjacent_worker_metadata_is_fixed_bounded_and_invalidates_before_reuse() {
    assert!(std::mem::size_of::<PageContinuationCache>() <= 128);
    let budget = PageBudget::new();
    let stamp = PageStamp {
        query_generation: 1,
        db_generation: 9,
    };
    let mut cache = PageContinuationCache::default();
    for offset in [512, 640] {
        let page = descriptor(&budget, offset, 128, stamp);
        cache.remember(&page);
    }
    // Descriptors own no Page reservation after the original payload drops.
    assert_eq!(budget.metrics().used_slots, 0);
    assert!(cache.adjacent(stamp, 768).is_some());
    assert!(cache.adjacent(stamp, 512).is_some());
    assert!(cache.adjacent(stamp, 256).is_none());
    assert!(cache.adjacent(stamp, 1024).is_none());
    assert!(
        cache
            .adjacent(
                PageStamp {
                    query_generation: 2,
                    ..stamp
                },
                768
            )
            .is_none()
    );
    assert!(cache.entries.iter().all(Option::is_none));
    let page = descriptor(&budget, 640, 128, stamp);
    cache.remember(&page);
    drop(page);
    assert!(
        cache
            .adjacent(
                PageStamp {
                    db_generation: 10,
                    ..stamp
                },
                768
            )
            .is_none()
    );
    assert!(cache.entries.iter().all(Option::is_none));
    let short = descriptor(&budget, 896, 10, stamp);
    cache.remember(&short);
    drop(short);
    assert!(cache.adjacent(stamp, 1024).is_none());
    assert!(cache.adjacent(stamp, 768).is_some());
    let empty = descriptor(&budget, 1024, 0, stamp);
    cache.remember(&empty);
    drop(empty);
    assert_eq!(budget.metrics().used_slots, 0);
    assert!(cache.entries.iter().flatten().count() <= 2);
}

#[test]
fn adjacent_worker_page_scope_retirement_preserves_count_and_releases_original_owner() {
    let sandbox = Sandbox::new("adjacent-worker-retirement");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2048).unwrap();
    db.close().unwrap();
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    for offset in [512, 640] {
        worker.try_page(&token, offset).unwrap();
        let LibraryResult::Page(page) = receive(&worker) else {
            panic!("warm page");
        };
        assert_eq!(page.offset(), offset);
    }
    assert_eq!(worker.page_metrics().used_slots, 0);
    let control = worker.count_test_control();
    control.hold_sql(true);
    let scope = worker.page_scope();
    worker.try_page(&token, 768).unwrap();
    wait(|| control.sql_held());
    let cancelled = worker.metrics().cancelled_sql_queries;
    worker.retire_pages().unwrap();
    wait(|| worker.metrics().cancelled_sql_queries > cancelled);
    control.hold_sql(false);
    let LibraryResult::PageRetired {
        offset,
        scope: retired_scope,
        ..
    } = receive(&worker)
    else {
        panic!("retired page");
    };
    assert_eq!(offset, 768);
    assert_eq!(retired_scope, scope);
    assert_eq!(worker.page_metrics().used_slots, 0);
    worker.try_count(&token).unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Count { count: 2048, .. }
    ));
    worker.request_shutdown();
    worker.finish_shutdown().unwrap();
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
    assert_eq!(worker.page_metrics().used_slots, 0);
}

#[test]
fn adjacent_worker_completed_sql_rank_proof_needs_no_publication_or_retained_page() {
    let sandbox = Sandbox::new("adjacent-worker-unpublished-rank");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2048).unwrap();
    let query = Query::new("", Direction::Ascending).unwrap();
    let stamp = PageStamp {
        query_generation: 17,
        db_generation: db.revision().unwrap(),
    };
    let budget = PageBudget::new();
    let mut cache = PageContinuationCache::default();
    // This Page has completed actual SQL, but there is deliberately no result
    // sender, receiver, frontend or publication acknowledgment in this control.
    let completed = db.page(&query, 512, budget.reserve().unwrap(), 17).unwrap();
    cache.remember(&completed);
    drop(completed);
    assert_eq!(budget.metrics().used_slots, 0);
    let proof = cache.adjacent(stamp, 640);
    assert!(proof.is_some());
    let next = db
        .materialize_page_continuing(&query, 640, budget.reserve().unwrap(), stamp, proof)
        .unwrap()
        .finish_at(stamp, 640);
    assert_eq!(next.rows().len(), 128);
    assert_eq!(next.rows().first().unwrap().id().get(), 641);
    assert_eq!(next.rows().last().unwrap().id().get(), 768);
    drop(next);
    assert_eq!(budget.metrics().used_slots, 0);
    // Rank validity follows database/query identity, not publication age.
    assert!(
        cache
            .adjacent(
                PageStamp {
                    db_generation: stamp.db_generation + 1,
                    ..stamp
                },
                640
            )
            .is_none()
    );
    db.close().unwrap();
}

#[test]
fn adjacent_worker_query_filter_order_replacement_discards_old_page_and_rank_proofs() {
    let sandbox = Sandbox::new("adjacent-worker-query-replacement");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2048).unwrap();
    db.close().unwrap();
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let old = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    for offset in [512, 640] {
        worker.try_page(&old, offset).unwrap();
        assert!(matches!(receive(&worker), LibraryResult::Page(_)));
    }
    let control = worker.count_test_control();
    control.hold_sql(true);
    worker.try_page(&old, 768).unwrap();
    wait(|| control.sql_held());
    let cancelled = worker.metrics().cancelled_sql_queries;
    let current = worker
        .select_query(Query::new("artist", Direction::Descending).unwrap())
        .unwrap();
    wait(|| worker.metrics().cancelled_sql_queries > cancelled);
    control.hold_sql(false);
    worker.try_count(&current).unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Count { count: 2048, .. }
    ));
    assert!(worker.try_result().is_none());
    for offset in [768, 896] {
        worker.try_page(&current, offset).unwrap();
        let LibraryResult::Page(page) = receive(&worker) else {
            panic!("current page");
        };
        assert_eq!(page.stamp().query_generation, current.generation());
        assert_eq!(page.stamp().db_generation, worker.database_generation());
        assert_eq!(
            page.rows().first().unwrap().id().get(),
            2048 - offset as i64
        );
    }
    assert_eq!(worker.page_metrics().used_slots, 0);
    worker.request_shutdown();
    worker.finish_shutdown().unwrap();
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
    assert_eq!(worker.page_metrics().used_slots, 0);
}
