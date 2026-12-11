//! The actual scanner's next SQL request is admitted before service resumes.
use super::scheduling_tests::{Lane, Observation};
use super::*;
use crate::{query::Direction, test_support::Sandbox};
use std::time::{Duration, Instant};

fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "original scanner/SQL owner fence timed out"
        );
        thread::yield_now();
    }
}

fn queued_import_yields(full_results: bool, close_at_collection: bool) {
    let sandbox = Sandbox::new("mixed-import-service-round");
    let empty = sandbox.paths.root().join("generated-empty-音楽");
    std::fs::create_dir(&empty).unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::r1_settle_registry_fixture(&db);
    db.close().unwrap();
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    if full_results {
        for count in 1..=5 {
            worker.try_count(&token).unwrap();
            until(|| worker.metrics().completed_requests == count);
        }
        until(|| worker.metrics().waiting_for_result);
    }
    let observe = Observation::new(&worker);
    let id = worker.try_import(&empty).unwrap();
    assert_eq!(observe.next(), Lane::Import);
    let calls = worker.control.imports.rpc_counts().1;
    // First reply is already delivered, but the real SQL owner is still held
    // at that exact service boundary. rpc_calls increments only after the
    // original scanner successfully enqueues its next command. No sleep,
    // substitute command, fabricated receiver or elapsed-time assumption.
    until(|| worker.control.imports.rpc_counts().1 >= 2);
    assert_eq!(worker.control.imports.rpc_counts().0, 1);
    assert_eq!(worker.control.imports.rpc_counts().1, 2);
    assert!((1..=2).contains(&calls));
    worker.try_metadata_refresh_summary(41).unwrap();
    worker.try_list_sources(0, 42).unwrap();
    worker
        .try_collection(43, collections::Request::State, Default::default())
        .unwrap();
    // Begin advances the library revision. The four unpolled channel owners
    // remain physical backpressure, while their old pending fifth result must
    // retire. This newly admitted count supplies a current pending owner.
    worker.try_count(&token).unwrap();
    observe.resume();
    if !full_results {
        assert_eq!(
            observe.next(),
            Lane::Ordinary,
            "import completion lost its existing ordinary-command opportunity"
        );
        observe.resume();
    }
    assert_eq!(observe.next(), Lane::Details);
    let details = worker.poll_metadata_details().unwrap();
    assert_eq!(details.request_id, 41);
    assert!(details.result.is_ok());
    drop(details);
    worker.try_metadata_refresh_summary(44).unwrap();
    observe.resume();
    if full_results {
        // The old pending reply retires at the loop head; Details then offers
        // the ordinary command. Its new reply encounters the still-full channel.
        assert_eq!(observe.next(), Lane::Ordinary);
        observe.resume();
    }
    assert_eq!(observe.next(), Lane::Sources);
    let source = worker.poll_source_result().unwrap();
    assert_eq!(source.request_id, 42);
    let SourceResponse::Page(page) = source.result.unwrap() else {
        panic!("source page")
    };
    assert_eq!(page.sources.len(), 1);
    drop(page);
    worker.try_list_sources(0, 45).unwrap();
    observe.resume();
    assert_eq!(
        observe.next(),
        Lane::Collection,
        "a witnessed second scanner command overtook an admitted collection"
    );
    let reply = worker.poll_collection().unwrap();
    assert_eq!(reply.request_id(), 43);
    assert!(matches!(
        reply.result().unwrap(),
        collections::Response::State(_)
    ));
    drop(reply);
    // The next original scanner request is still queued and has not acquired
    // another reply owner. Collection completion rearms the spent import turn.
    assert_eq!(worker.control.imports.rpc_counts().1, 2);
    // Observe receipts before another real import operation can change the
    // library revision and correctly retire these older ordinary results.
    if full_results {
        assert!(worker.metrics().waiting_for_result);
        assert_eq!(worker.metrics().completed_requests, 6);
    } else {
        assert_eq!(worker.metrics().completed_requests, 1);
        assert!(matches!(
            worker.try_result(),
            Some(LibraryResult::Count { count: 0, .. })
        ));
    }
    if close_at_collection {
        worker.request_shutdown();
        assert_eq!(worker.try_count(&token), Err(Admission::Closed));
        drop(observe);
        until(|| worker.shutdown_ready());
        worker.finish_shutdown().unwrap();
        assert_eq!(worker.status(), WorkerStatus::Stopping);
        assert_eq!(worker.control.imports.rpc_counts().1, 2);
        assert!(!worker.control.imports.busy_for_test());
        assert!(worker.import_progress().finished());
        assert!(!worker.import_progress().completion_fence);
        assert_eq!(worker.metrics().open_files, 0);
        assert_eq!(worker.metrics().factory_filenames, 0);
        assert_eq!(worker.page_metrics().used_slots, 0);
        return;
    }
    observe.resume();
    assert_eq!(
        observe.next(),
        Lane::Details,
        "queued import bypassed round reset for a later Details read"
    );
    let details = worker.poll_metadata_details().unwrap();
    assert_eq!(details.request_id, 44);
    assert!(details.result.is_ok());
    drop(details);
    observe.resume();
    assert_eq!(
        observe.next(),
        Lane::Sources,
        "queued import bypassed round reset for a later source read"
    );
    let source = worker.poll_source_result().unwrap();
    assert_eq!(source.request_id, 45);
    assert!(source.result.is_ok());
    drop(source);
    observe.resume();
    assert_eq!(observe.next(), Lane::Import);
    drop(observe);
    until(|| worker.import_progress().request_id == id && worker.import_progress().retired);
    until(|| !worker.control.imports.busy_for_test());
    let progress = worker.import_progress();
    assert_eq!(progress.status, import::ImportStatus::Completed);
    assert_eq!(progress.errors, 0);
    assert_eq!(progress.committed, 0);
    assert!(progress.completion_fence);
    assert_eq!(worker.control.imports.rpc_counts().0, 1);
    assert_eq!(worker.page_metrics().used_slots, 0);
    worker.shutdown().unwrap();
}

#[test]
fn worker_import_fairness_preserves_mixed_lanes_and_ordinary_opportunity() {
    queued_import_yields(false, false);
}

#[test]
fn worker_import_fairness_services_collection_with_full_ordinary_results() {
    queued_import_yields(true, false);
}

#[test]
fn worker_import_fairness_close_joins_spent_turn_and_original_queued_rpc() {
    queued_import_yields(true, true);
}
