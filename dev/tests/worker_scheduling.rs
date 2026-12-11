//! Deterministic service boundaries on the actual original library owner.
use super::*;
use crate::{query::Direction, test_support::Sandbox};
use std::{
    collections::HashMap,
    sync::OnceLock,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lane {
    Details,
    Sources,
    Collection,
    Ordinary,
    Import,
}

struct Observer {
    events: SyncSender<Lane>,
    continuation: Mutex<Receiver<()>>,
}
static OBSERVERS: OnceLock<Mutex<HashMap<u64, Arc<Observer>>>> = OnceLock::new();

pub(super) fn after_service(identity: u64, lane: Lane) {
    let observer = OBSERVERS
        .get()
        .and_then(|observers| observers.lock().unwrap().get(&identity).cloned());
    if let Some(observer) = observer {
        if observer.events.send(lane).is_ok() {
            // Test watchdog only. A failed assertion releases the same owner
            // through Observation::drop before LibraryWorker joins it.
            observer
                .continuation
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(15))
                .unwrap();
        }
    }
}

pub(super) struct Observation {
    identity: u64,
    events: Receiver<Lane>,
    continuation: SyncSender<()>,
}
impl Observation {
    pub(super) fn new(worker: &LibraryWorker) -> Self {
        let (events, receiver) = mpsc::sync_channel(1);
        let (continuation, resume) = mpsc::sync_channel(1);
        assert!(
            OBSERVERS
                .get_or_init(Default::default)
                .lock()
                .unwrap()
                .insert(
                    worker.control.identity,
                    Arc::new(Observer {
                        events,
                        continuation: Mutex::new(resume)
                    }),
                )
                .is_none()
        );
        Self {
            identity: worker.control.identity,
            events: receiver,
            continuation,
        }
    }
    pub(super) fn next(&self) -> Lane {
        self.events.recv_timeout(Duration::from_secs(5)).unwrap()
    }
    pub(super) fn resume(&self) {
        self.continuation.send(()).unwrap();
    }
}
impl Drop for Observation {
    fn drop(&mut self) {
        OBSERVERS
            .get()
            .unwrap()
            .lock()
            .unwrap()
            .remove(&self.identity);
        let _ = self.continuation.try_send(());
    }
}

fn submit(worker: &LibraryWorker, lane: Lane, id: u64) {
    match lane {
        Lane::Details => worker.try_metadata_refresh_summary(id).unwrap(),
        Lane::Sources => worker.try_list_sources(0, id).unwrap(),
        _ => unreachable!(),
    }
}
fn poll(worker: &LibraryWorker, lane: Lane, id: u64) {
    match lane {
        Lane::Details => {
            let result = worker.poll_metadata_details().unwrap();
            assert_eq!(result.request_id, id);
            assert_eq!(result.db_generation, worker.database_generation());
            assert!(matches!(
                result.result.unwrap(),
                metadata::DetailsResponse::Summary(_)
            ));
        }
        Lane::Sources => {
            let result = worker.poll_source_result().unwrap();
            assert_eq!(result.request_id, id);
            let SourceResponse::Page(page) = result.result.unwrap() else {
                panic!("source page")
            };
            assert!(page.sources.is_empty());
            assert_eq!(page.db_generation, worker.database_generation());
        }
        _ => unreachable!(),
    }
}
fn collection(worker: &LibraryWorker, id: u64) {
    worker
        .try_collection(id, collections::Request::State, Default::default())
        .unwrap();
}
fn poll_collection(worker: &LibraryWorker, id: u64) {
    let reply = worker.poll_collection().unwrap();
    assert_eq!(reply.request_id(), id);
    assert!(matches!(
        reply.result().unwrap(),
        collections::Response::State(_)
    ));
    drop(reply);
}
fn until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !predicate() {
        assert!(Instant::now() < deadline, "original owner fence timed out");
        thread::yield_now();
    }
}

fn requeued_lane_yields(lane: Lane) {
    let sandbox = Sandbox::new("worker-scheduling-requeue");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    let observe = Observation::new(&worker);
    submit(&worker, lane, 1);
    assert_eq!(observe.next(), lane);
    // The completed result still occupies its original one-slot mailbox.
    assert_eq!(
        match lane {
            Lane::Details => worker.try_metadata_refresh_summary(99),
            Lane::Sources => worker.try_list_sources(0, 99),
            _ => unreachable!(),
        },
        Err(Admission::QueueFull)
    );
    poll(&worker, lane, 1);
    submit(&worker, lane, 2);
    collection(&worker, 7);
    worker.try_count(&token).unwrap();
    observe.resume();
    assert_eq!(
        observe.next(),
        Lane::Ordinary,
        "a requeued lane overtook an already admitted ordinary command"
    );
    observe.resume();
    assert_eq!(
        observe.next(),
        Lane::Collection,
        "a requeued lane overtook an already admitted collection request"
    );
    poll_collection(&worker, 7);
    assert!(matches!(
        worker.try_result(),
        Some(LibraryResult::Count { count: 0, .. })
    ));
    observe.resume();
    assert_eq!(observe.next(), lane);
    poll(&worker, lane, 2);
    // No lower-priority work remains: a spent turn must rearm without an
    // unrelated timer/wake, including after the owner's first return to idle.
    for id in 3..=18 {
        submit(&worker, lane, id);
        observe.resume();
        assert_eq!(observe.next(), lane);
        poll(&worker, lane, id);
    }
    assert_eq!(worker.metrics().completed_requests, 1);
    assert_eq!(worker.page_metrics().used_slots, 0);
    assert_eq!(worker.metadata_details_reserved_bytes(), 0);
    drop(observe);
    worker.shutdown().unwrap();
}

#[test]
fn worker_scheduling_requeued_details_yields_to_admitted_commands() {
    requeued_lane_yields(Lane::Details);
}
#[test]
fn worker_scheduling_requeued_sources_yields_to_admitted_commands() {
    requeued_lane_yields(Lane::Sources);
}

fn full_results_preserve_reserved_progress_and_close(lane: Lane, pages: bool) {
    let sandbox = Sandbox::new("worker-scheduling-backpressure");
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    // Keep four channel replies and the fifth pending under original ownership.
    for count in 1..=5 {
        if pages && count <= 4 {
            worker.try_page(&token, (count - 1) * 128).unwrap();
        } else {
            worker.try_count(&token).unwrap();
        }
        until(|| worker.metrics().completed_requests == count);
    }
    until(|| worker.metrics().waiting_for_result);
    let slots = if pages { 4 } else { 0 };
    assert_eq!(worker.page_metrics().used_slots, slots);
    if pages {
        assert_eq!(
            worker.try_page(&token, 512),
            Err(Admission::PageBudgetExhausted)
        );
        assert_eq!(
            worker.try_collection(99, collections::Request::Queues, Default::default()),
            Err(Admission::PageBudgetExhausted)
        );
    }
    let observe = Observation::new(&worker);
    submit(&worker, lane, 1);
    assert_eq!(observe.next(), lane);
    poll(&worker, lane, 1);
    submit(&worker, lane, 2);
    collection(&worker, 8);
    observe.resume();
    assert_eq!(
        observe.next(),
        Lane::Collection,
        "full ordinary replies allowed a hot lane to block reserved progress"
    );
    poll_collection(&worker, 8);
    assert!(worker.metrics().waiting_for_result);
    assert_eq!(worker.metrics().completed_requests, 5);
    assert_eq!(worker.page_metrics().used_slots, slots);
    observe.resume();
    assert_eq!(observe.next(), lane);
    poll(&worker, lane, 2);
    submit(&worker, lane, 3); // Admitted before the terminal close fence.
    worker.request_shutdown();
    assert_eq!(worker.try_count(&token), Err(Admission::Closed));
    drop(observe);
    until(|| worker.shutdown_ready());
    worker.finish_shutdown().unwrap();
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
    // Joining SQL retires its pending result, not the four receiver-held pages.
    assert_eq!(worker.page_metrics().used_slots, slots);
    assert_eq!(worker.metadata_details_reserved_bytes(), 0);
    assert!(!worker.control.failed.load(Ordering::Acquire));
    let budget = worker.budget.clone();
    drop(worker);
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(budget.metrics().reserved_bytes, 0);
}

#[test]
fn worker_scheduling_details_progresses_and_joins_with_full_ordinary_replies() {
    full_results_preserve_reserved_progress_and_close(Lane::Details, false);
}
#[test]
fn worker_scheduling_sources_progresses_and_joins_with_full_ordinary_replies() {
    full_results_preserve_reserved_progress_and_close(Lane::Sources, false);
}

#[test]
fn worker_scheduling_details_keeps_retained_pages_charged_through_original_close() {
    full_results_preserve_reserved_progress_and_close(Lane::Details, true);
}
#[test]
fn worker_scheduling_sources_keeps_retained_pages_charged_through_original_close() {
    full_results_preserve_reserved_progress_and_close(Lane::Sources, true);
}

#[test]
fn worker_scheduling_hot_reserved_lanes_rearm_together_under_backpressure() {
    let sandbox = Sandbox::new("worker-scheduling-round-rearm");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let token = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    for count in 1..=5 {
        worker.try_count(&token).unwrap();
        until(|| worker.metrics().completed_requests == count);
    }
    until(|| worker.metrics().waiting_for_result);
    let observe = Observation::new(&worker);
    submit(&worker, Lane::Details, 1);
    for id in 1..=16 {
        assert_eq!(observe.next(), Lane::Details);
        poll(&worker, Lane::Details, id);
        if id < 16 {
            submit(&worker, Lane::Details, id + 1);
        }
        if id == 1 {
            submit(&worker, Lane::Sources, 1);
        }
        observe.resume();
        assert_eq!(
            observe.next(),
            Lane::Sources,
            "rearming one hot upper lane prevented the lower lane from rearming"
        );
        poll(&worker, Lane::Sources, id);
        if id < 16 {
            submit(&worker, Lane::Sources, id + 1);
        }
        if id < 16 {
            observe.resume();
        }
    }
    assert!(worker.metrics().waiting_for_result);
    assert_eq!(worker.metrics().completed_requests, 5);
    assert_eq!(worker.page_metrics().used_slots, 0);
    drop(observe);
    worker.shutdown().unwrap();
}
