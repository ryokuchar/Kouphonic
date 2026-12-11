//! Completion wake fences. No timing target is inferred from watchdogs.
use super::*;

#[test]
fn completion_before_wait_is_latched_and_coalesced() {
    let shared = super::tests::shared();
    shared.signal_work();
    shared.signal_work();
    assert!(shared.work_pending.load(Ordering::Acquire));
    let observer = shared.clone();
    let (done, result) = mpsc::sync_channel(1);
    let owner = thread::spawn(move || {
        // A lost pre-wait notification would block here for the full watchdog.
        observer.wait_for_work(Duration::from_secs(30));
        done.send(()).unwrap();
    });
    result.recv_timeout(Duration::from_secs(5)).unwrap();
    owner.join().unwrap();
    assert!(!shared.work_pending.load(Ordering::Acquire));
}

#[test]
fn completion_racing_with_wait_uses_the_wait_mutex() {
    let shared = super::tests::shared();
    let queue = shared.commands.lock().unwrap();
    let worker = shared.clone();
    let (began, begin) = mpsc::sync_channel(1);
    let owner = thread::spawn(move || {
        began.send(()).unwrap();
        worker.signal_work();
    });
    begin.recv_timeout(Duration::from_secs(5)).unwrap();
    // Worker cannot publish its signal until Condvar atomically releases queue.
    assert!(!shared.work_pending.load(Ordering::Acquire));
    let (queue, timeout) = shared
        .wake
        .wait_timeout_while(queue, Duration::from_secs(5), |_| {
            !shared.work_pending.load(Ordering::Acquire)
        })
        .unwrap();
    assert!(!timeout.timed_out());
    assert!(shared.work_pending.swap(false, Ordering::AcqRel));
    drop(queue);
    owner.join().unwrap();
}

#[test]
fn render_progress_callback_completes_while_the_commands_mutex_is_held() {
    let shared = super::tests::shared();
    let callback = shared.render_progress_wake();
    let queue = shared.commands.lock().unwrap();
    let (sent, received) = mpsc::sync_channel(1);
    let producer = thread::spawn(move || {
        callback();
        sent.send(()).unwrap();
    });
    let completed = received.recv_timeout(Duration::from_secs(5));
    // Release before any assertion/join so a broken callback cannot strand a
    // worker during test unwind. The watchdog is not a service-time claim.
    drop(queue);
    producer.join().unwrap();
    assert!(completed.is_ok(), "render wake acquired the commands mutex");
    assert!(shared.work_pending.load(Ordering::Acquire));
}

#[test]
fn render_signal_between_owner_registration_and_park_keeps_the_level_predicate() {
    let shared = super::tests::shared();
    let callback = shared.render_progress_wake();
    let observer = shared.clone();
    let (ready_send, ready) = mpsc::sync_channel(1);
    let (park_send, park) = mpsc::sync_channel(1);
    let (done_send, done) = mpsc::sync_channel(1);
    let owner = thread::spawn(move || {
        observer.wake.bind_current();
        ready_send.send(()).unwrap();
        // This actual channel wait can consume the original thread's unpark
        // token. The separately retained pending predicate must still prevent
        // sleeping after the renderer's signal, without a replacement signal.
        park.recv().unwrap();
        observer.wake.park(Duration::from_secs(30));
        done_send.send(()).unwrap();
    });
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    callback();
    park_send.send(()).unwrap();
    let completed = done.recv_timeout(Duration::from_secs(5));
    if completed.is_err() {
        shared.wake.notify_owner();
    }
    owner.join().unwrap();
    assert!(completed.is_ok(), "pre-park pending render work was lost");
}

#[test]
fn render_callback_is_cached_without_retaining_the_shared_owner() {
    let shared = super::tests::shared();
    let weak = Arc::downgrade(&shared);
    let first = shared.render_progress_wake();
    let second = shared.render_progress_wake();
    assert!(Arc::ptr_eq(&first, &second));
    drop(shared);
    assert!(weak.upgrade().is_none());
    // The small independent wake handle remains valid. It has no Shared guard
    // to release on its invoking thread and no detached completion owner.
    first();
}
