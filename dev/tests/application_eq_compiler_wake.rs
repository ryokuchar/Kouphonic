//! Predicate-protocol controls; no device, runtime admission or audio work.
use super::*;
use std::sync::{TryLockError, mpsc};

fn shared() -> Arc<SharedCompiler> {
    Arc::new(SharedCompiler {
        progress: progress::Progress::default(),
        queue: Mutex::new(Queue::default()),
        wake: Condvar::new(),
        latest: AtomicU64::new(0),
        provisional: AtomicU64::new(0),
        closing: AtomicBool::new(false),
        capacity: AtomicBool::new(false),
        gate: Arc::default(),
        test_fault: AtomicU64::new(0),
        test_exit_gate: Arc::default(),
    })
}

#[test]
fn legacy_close_publication_crosses_a_captured_wait_decision() {
    let shared = shared();
    let queue = shared.queue.lock().unwrap();
    let must_wait = !shared.closing.load(Ordering::Acquire) && queue.pending.is_none();
    assert!(must_wait);
    let publisher = shared.clone();
    // Exact pre-fix publication, deliberately ordered after the wait decision
    // and before wait releases queue. Join proves notification already happened;
    // do not enter the now-stranded unbounded wait in a regression process.
    thread::spawn(move || {
        publisher.closing.store(true, Ordering::Release);
        publisher.wake.notify_one();
    })
    .join()
    .unwrap();
    assert!(must_wait && shared.closing.load(Ordering::Acquire));
    drop(queue);
}

#[test]
fn compiler_wait_predicate_publication_holds_the_wait_mutex() {
    let shared = shared();
    shared.update_wait_predicate(|| {
        // No competing worker exists: this witnesses the publisher's own guard,
        // independently of scheduling. Removing the helper's lock fails here.
        assert!(matches!(
            shared.queue.try_lock(),
            Err(TryLockError::WouldBlock)
        ));
        shared.closing.store(true, Ordering::Release);
    });
    assert!(shared.closing.load(Ordering::Acquire));
    assert!(shared.queue.try_lock().is_ok());
}

#[test]
fn capacity_publication_wakes_the_captured_wait_without_another_submit() {
    let shared = shared();
    let queue = shared.queue.lock().unwrap();
    assert!(!shared.capacity.load(Ordering::Acquire));
    let service = Service {
        shared: shared.clone(),
        owner: None,
        outcome: None,
    };
    let (returned, receiver) = mpsc::sync_channel(1);
    let publisher = thread::spawn(move || {
        service.capacity(true);
        returned.send(service).unwrap();
    });
    let (queue, timeout) = shared
        .wake
        .wait_timeout_while(queue, std::time::Duration::from_secs(5), |_| {
            !shared.capacity.load(Ordering::Acquire)
        })
        .unwrap();
    let observed = shared.capacity.load(Ordering::Acquire);
    drop(queue);
    // Release the guard before all joins even if the observation failed.
    publisher.join().unwrap();
    let mut service = receiver.recv().unwrap();
    assert!(service.close().retired.is_empty());
    assert!(
        !timeout.timed_out(),
        "Capacity wake must precede watchdog expiry"
    );
    assert!(observed, "Capacity change must wake without another submit");
}

#[test]
fn idle_compiler_close_joins_the_original_worker_and_is_repeatable() {
    let service = Service::new(Service::WORK_BYTES, std::sync::Weak::new()).unwrap();
    let shared = service.shared.clone();
    let (done, completed) = mpsc::sync_channel(1);
    let closer = thread::spawn(move || {
        let mut service = service;
        assert!(service.close().retired.is_empty());
        assert!(service.owner.is_none());
        assert!(service.close().retired.is_empty());
        done.send(()).unwrap();
    });
    let result = completed.recv_timeout(std::time::Duration::from_secs(5));
    if result.is_err() {
        // Rescue a missing-wake regression, then join the closer/original worker.
        // This is cleanup, not evidence that ordinary close succeeded.
        shared.update_wait_predicate(|| {});
    }
    closer.join().unwrap();
    assert!(
        result.is_ok(),
        "Original compiler join required a rescue notification"
    );
}
