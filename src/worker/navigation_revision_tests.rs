//! Authored controls for the next coordinated execution window; no endpoints.
use super::*;
use crate::{
    query::{Direction, SortColumn},
    test_support::Sandbox,
};
use std::time::{Duration, Instant};

fn wait(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "navigation/revision control timed out"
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
fn all() -> Query {
    Query::new("", Direction::Ascending).unwrap()
}
fn anchor() -> Anchor {
    Anchor::new("曲00000000", TrackId::new(1).unwrap()).unwrap()
}
fn seed(sandbox: &Sandbox) {
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 2048).unwrap();
    crate::database::tests::r1_seed_playable_source(&db);
    crate::database::tests::r1_settle_registry_fixture(&db);
    db.close().unwrap();
}
fn finish(mut worker: LibraryWorker) {
    worker.request_shutdown();
    worker.finish_shutdown().unwrap();
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
    assert_eq!(worker.page_metrics().used_slots, 0);
}

#[test]
fn navigation_scope_active_sql_retirement_is_quiet_and_releases_owner() {
    let sandbox = Sandbox::new("navigation-active-scope");
    seed(&sandbox);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(all()).unwrap();
    let control = worker.count_test_control();
    let revisions = control.revision_executions();
    control.hold_sql(true);
    worker
        .try_neighbor(
            &Query::new("absent-value", Direction::Ascending).unwrap(),
            &anchor(),
            Navigation::Next,
            11,
        )
        .unwrap();
    wait(|| control.sql_held());
    assert_eq!(worker.control.active_navigation.load(Ordering::Acquire), control.navigation_scope());
    assert_eq!(worker.control.active_query.load(Ordering::Acquire), 0);
    let cancelled = worker.metrics().cancelled_sql_queries;
    worker.retire_navigation().unwrap();
    // The progress callback wakes from scope retirement, not hold release.
    wait(|| worker.metrics().cancelled_sql_queries > cancelled);
    assert_eq!(control.revision_executions(), revisions);
    assert_eq!(worker.metrics().completed_requests, 0);
    assert!(worker.try_result().is_none());
    assert_eq!(worker.status(), WorkerStatus::Running);
    control.hold_sql(false);
    worker.try_count(&token).unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Count { count: 2048, .. }
    ));
    finish(worker);
}

#[test]
fn navigation_scope_ui_queries_and_pages_preserve_frozen_active_sql() {
    let sandbox = Sandbox::new("navigation-frozen-scope");
    seed(&sandbox);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let control = worker.count_test_control();
    control.hold_sql(true);
    let scope = control.navigation_scope();
    worker
        .try_neighbor(
            &Query::new("absent-value", Direction::Ascending).unwrap(),
            &anchor(),
            Navigation::Next,
            12,
        )
        .unwrap();
    wait(|| control.sql_held());
    let token = worker
        .select_query(Query::ordered("", SortColumn::Artist, Direction::Descending).unwrap())
        .unwrap();
    worker.retire_pages().unwrap();
    assert_eq!(control.navigation_scope(), scope);
    assert!(control.sql_held());
    control.hold_sql(false);
    assert!(matches!(
        receive(&worker),
        LibraryResult::Neighbor {
            request_id: 12,
            anchor: None,
            ..
        }
    ));
    assert_eq!(worker.metrics().cancelled_sql_queries, 0);
    worker.try_count(&token).unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Count { count: 2048, .. }
    ));
    finish(worker);
}

#[test]
fn navigation_scope_queued_sources_and_neighbors_skip_sql_but_keep_current_request() {
    let sandbox = Sandbox::new("navigation-queued-scope");
    seed(&sandbox);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(all()).unwrap();
    let control = worker.count_test_control();
    let revisions = control.revision_executions();
    control.hold_sql(true);
    worker.try_count(&token).unwrap();
    wait(|| control.sql_held());
    worker.try_source(TrackId::new(1).unwrap(), 21).unwrap();
    worker
        .try_neighbor(&all(), &anchor(), Navigation::Next, 22)
        .unwrap();
    worker.retire_navigation().unwrap();
    assert!(
        control.sql_held(),
        "navigation retirement must not interrupt Count"
    );
    worker.try_source(TrackId::new(1).unwrap(), 23).unwrap();
    control.hold_sql(false);
    assert!(matches!(
        receive(&worker),
        LibraryResult::Count { count: 2048, .. }
    ));
    assert!(matches!(
        receive(&worker),
        LibraryResult::Source {
            request_id: 23,
            source: Some(_),
            ..
        }
    ));
    assert_eq!(control.revision_executions() - revisions, 2);
    assert_eq!(worker.metrics().discarded_requests, 2);
    assert_eq!(worker.metrics().cancelled_sql_queries, 0);
    finish(worker);
}

#[test]
fn navigation_scope_completed_results_and_old_failures_are_quiet() {
    let sandbox = Sandbox::new("navigation-completed-scope");
    seed(&sandbox);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(all()).unwrap();
    worker.try_source(TrackId::new(1).unwrap(), 31).unwrap();
    worker
        .try_neighbor(&all(), &anchor(), Navigation::Next, 32)
        .unwrap();
    // Synthetic row 2 intentionally has no admitted playable path.
    worker.try_source(TrackId::new(2).unwrap(), 33).unwrap();
    wait(|| worker.metrics().completed_requests == 3);
    worker.retire_navigation().unwrap();
    worker.try_count(&token).unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Count { count: 2048, .. }
    ));
    assert_eq!(worker.metrics().discarded_requests, 3);
    assert!(worker.try_result().is_none());
    finish(worker);
}

#[test]
fn navigation_scope_full_result_mailbox_retires_pending_navigation_only() {
    let sandbox = Sandbox::new("navigation-pending-scope");
    seed(&sandbox);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(all()).unwrap();
    for expected in 1..=RESULT_CAPACITY as u64 {
        worker.try_count(&token).unwrap();
        wait(|| worker.metrics().completed_requests == expected);
    }
    worker
        .try_neighbor(&all(), &anchor(), Navigation::Next, 41)
        .unwrap();
    wait(|| worker.metrics().waiting_for_result);
    worker.retire_navigation().unwrap();
    wait(|| !worker.metrics().waiting_for_result);
    for _ in 0..RESULT_CAPACITY {
        assert!(matches!(
            receive(&worker),
            LibraryResult::Count { count: 2048, .. }
        ));
    }
    assert!(worker.try_result().is_none());
    assert_eq!(worker.metrics().discarded_requests, 1);
    finish(worker);
}

#[test]
fn navigation_scope_exhaustion_terminally_closes_admission() {
    let sandbox = Sandbox::new("navigation-scope-exhaustion");
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(all()).unwrap();
    worker
        .control
        .latest_navigation
        .store(u64::MAX, Ordering::Release);
    assert!(matches!(
        worker.retire_navigation(),
        Err(LibraryError::Closed)
    ));
    assert_eq!(worker.try_count(&token), Err(Admission::Closed));
    assert!(matches!(receive(&worker), LibraryResult::Terminated(_)));
    assert!(worker.finish_shutdown().is_err());
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
}

#[test]
fn revision_reads_each_query_has_one_authoritative_completion_read() {
    let sandbox = Sandbox::new("revision-query-counts");
    seed(&sandbox);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker.select_query(all()).unwrap();
    let control = worker.count_test_control();
    let mut before = control.revision_executions();
    worker.try_page(&token, 128).unwrap();
    let LibraryResult::Page(page) = receive(&worker) else {
        panic!("page");
    };
    assert_eq!(page.offset(), 128);
    assert_eq!(page.stamp().db_generation, worker.database_generation());
    drop(page);
    assert_eq!(control.revision_executions() - before, 1);
    println!("REVISION_MECHANISM request=Page reads=1");
    before = control.revision_executions();
    worker.try_source(TrackId::new(1).unwrap(), 51).unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Source {
            request_id: 51,
            source: Some(_),
            ..
        }
    ));
    assert_eq!(control.revision_executions() - before, 1);
    println!("REVISION_MECHANISM request=Source reads=1");
    before = control.revision_executions();
    worker
        .try_neighbor(&all(), &anchor(), Navigation::Next, 52)
        .unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Neighbor { request_id: 52, .. }
    ));
    assert_eq!(control.revision_executions() - before, 1);
    println!("REVISION_MECHANISM request=Neighbor reads=1");
    before = control.revision_executions();
    worker.try_count(&token).unwrap();
    let LibraryResult::Count {
        count,
        db_generation,
        ..
    } = receive(&worker)
    else {
        panic!("count");
    };
    assert_eq!(count, 2048);
    assert_eq!(control.revision_executions() - before, 1);
    println!("REVISION_MECHANISM request=Count reads=1");
    let count_sql = control.executions();
    before = control.revision_executions();
    worker
        .try_count_reusing(
            &token,
            Some(SettledCount {
                count,
                db_generation,
            }),
        )
        .unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Count { count: 2048, .. }
    ));
    assert_eq!(control.revision_executions() - before, 1);
    assert_eq!(control.executions(), count_sql);
    println!("REVISION_MECHANISM request=CurrentCountOffer reads=1 count_sql=0");
    before = control.revision_executions();
    worker
        .try_count_reusing(
            &token,
            Some(SettledCount {
                count: 999,
                db_generation: db_generation + 1,
            }),
        )
        .unwrap();
    assert!(matches!(
        receive(&worker),
        LibraryResult::Count { count: 2048, .. }
    ));
    assert_eq!(control.revision_executions() - before, 2);
    assert_eq!(control.executions(), count_sql + 1);
    println!("REVISION_MECHANISM request=StaleCountOffer reads=2 count_sql=1");
    finish(worker);
}

#[test]
fn revision_reads_failure_stays_terminal_for_every_query_kind() {
    for kind in 0..5 {
        let sandbox = Sandbox::new("revision-query-failure");
        seed(&sandbox);
        let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        let token = worker.select_query(all()).unwrap();
        let before = worker.count_test_control().revision_executions();
        worker.inject_fault(1);
        match kind {
            0 => worker.try_page(&token, 0).unwrap(),
            1 => worker.try_count(&token).unwrap(),
            2 => worker.try_source(TrackId::new(1).unwrap(), 61).unwrap(),
            3 => worker
                .try_neighbor(&all(), &anchor(), Navigation::Next, 62)
                .unwrap(),
            _ => worker
                .try_count_reusing(
                    &token,
                    Some(SettledCount {
                        count: 2048,
                        db_generation: worker.database_generation(),
                    }),
                )
                .unwrap(),
        }
        assert!(matches!(receive(&worker), LibraryResult::Terminated(_)));
        assert_eq!(
            worker.count_test_control().revision_executions() - before,
            1
        );
        assert_eq!(worker.try_count(&token), Err(Admission::Closed));
        assert!(worker.try_result().is_none());
        assert!(worker.finish_shutdown().is_err());
        assert_eq!(worker.page_metrics().used_slots, 0);
        assert_eq!(worker.metrics().open_files, 0);
        assert_eq!(worker.metrics().factory_filenames, 0);
    }
}

#[test]
fn revision_reads_standalone_page_keeps_stamp_and_single_revision_read() {
    let sandbox = Sandbox::new("revision-standalone-page");
    let mut db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 256).unwrap();
    let revisions = Arc::new(AtomicU64::new(0));
    db.count_revision_queries(revisions.clone());
    let budget = PageBudget::new();
    let page = db.page(&all(), 128, budget.reserve().unwrap(), 17).unwrap();
    assert_eq!(page.offset(), 128);
    assert_eq!(page.rows().len(), 128);
    assert_eq!(
        page.stamp(),
        PageStamp {
            query_generation: 17,
            db_generation: 1
        }
    );
    assert_eq!(revisions.load(Ordering::Acquire), 1);
    drop(page);
    assert_eq!(budget.metrics().used_slots, 0);
    db.close().unwrap();
}

#[test]
fn navigation_scope_non_title_seek_each_stage_interrupts_without_revision_or_reply() {
    for stage in 0..3 {
        let sandbox = Sandbox::new("navigation-staged-seek-retirement");
        seed(&sandbox);
        let db = Database::open(sandbox.paths.clone()).unwrap();
        // Prior stages have at most one candidate. The intended stage alone
        // rejects 2,047 rows and reaches the real 1,000-op progress callback.
        db.set_neighbor_cancellation_fixture(stage).unwrap();
        db.close().unwrap();
        let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        let token = worker.select_query(all()).unwrap();
        let control = worker.count_test_control();
        let revisions = control.revision_executions();
        control.hold_sql(true);
        worker
            .try_neighbor(
                &Query::ordered("absent-value", SortColumn::Artist, Direction::Ascending).unwrap(),
                &Anchor::new("a", TrackId::new(1).unwrap()).unwrap(),
                Navigation::Next,
                71 + stage,
            )
            .unwrap();
        wait(|| control.sql_held());
        assert_eq!(worker.control.active_navigation.load(Ordering::Acquire), control.navigation_scope());
        assert_eq!(worker.control.active_query.load(Ordering::Acquire), 0);
        let cancelled = worker.metrics().cancelled_sql_queries;
        worker.retire_navigation().unwrap();
        wait(|| worker.metrics().cancelled_sql_queries > cancelled);
        assert_eq!(control.revision_executions(), revisions);
        assert_eq!(worker.metrics().completed_requests, 0);
        assert!(worker.try_result().is_none());
        assert_eq!(worker.status(), WorkerStatus::Running);
        control.hold_sql(false);
        worker.try_count(&token).unwrap();
        assert!(matches!(
            receive(&worker),
            LibraryResult::Count { count: 2048, .. }
        ));
        assert_eq!(control.revision_executions(), revisions + 1);
        assert_eq!(worker.metrics().completed_requests, 1);
        assert_eq!(worker.metrics().cancelled_sql_queries, cancelled + 1);
        finish(worker);
        println!(
            "NEIGHBOR_CANCEL stage={stage} cancelled=1 retired_revision_reads=0 retired_replies=0 subsequent_count=2048 count_revision_reads=1 owners_joined=true"
        );
    }
}
