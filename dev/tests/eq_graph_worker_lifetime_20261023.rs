// GPL-3.0-only. Actual graph owner, finite gates and original join receipts.
use super::*;
use kouphonic::pcm::Precision;
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

const WATCHDOG: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Processing,
    Rendered,
}
#[derive(Default)]
struct Gate {
    stage: Option<Stage>,
    entered: bool,
    released: bool,
    panic: bool,
    timed_out: bool,
    rescued: bool,
    hiding: bool,
    idle: bool,
    closing: bool,
}
#[derive(Default)]
pub(super) struct Control {
    gate: Mutex<Gate>,
    wake: Condvar,
}
impl Control {
    fn arm(&self, stage: Stage, panic: bool) {
        let mut g = self.gate.lock().unwrap();
        *g = Gate {
            stage: Some(stage),
            panic,
            ..Gate::default()
        };
    }
    pub(super) fn enter(&self, stage: Stage) {
        let mut g = self.gate.lock().unwrap();
        if g.stage != Some(stage) {
            return;
        }
        g.stage = None;
        g.entered = true;
        self.wake.notify_all();
        let (mut g, timeout) = self
            .wake
            .wait_timeout_while(g, WATCHDOG, |g| !g.released)
            .unwrap();
        g.timed_out = timeout.timed_out() && !g.released;
        let (panic, timed_out) = (g.panic, g.timed_out);
        drop(g); // Inject outside both probe and product locks.
        assert!(!timed_out, "graph lifetime gate watchdog expired");
        assert!(!panic, "injected graph worker unwind");
    }
    fn release(&self) {
        self.gate.lock().unwrap().released = true;
        self.wake.notify_all();
    }
    fn wait(&self, ready: impl Fn(&Gate) -> bool) {
        let g = self.gate.lock().unwrap();
        let (g, _) = self
            .wake
            .wait_timeout_while(g, WATCHDOG, |g| !ready(g))
            .unwrap();
        let observed = ready(&g);
        drop(g);
        assert!(observed, "graph lifetime observation watchdog expired");
    }
    pub(super) fn hiding(&self) {
        self.gate.lock().unwrap().hiding = true;
        self.wake.notify_all();
    }
    pub(super) fn waiting_idle(&self) {
        self.gate.lock().unwrap().idle = true;
        self.wake.notify_all();
    }
    pub(super) fn closing(&self) {
        self.gate.lock().unwrap().closing = true;
        self.wake.notify_all();
    }
}

#[derive(Clone, Copy)]
enum Call {
    Idle,
    Hide,
    Close,
}
struct Harness {
    worker: Option<Worker>,
    shared: Arc<Shared>,
    control: Arc<Control>,
    probe: resource_probe::Handle,
}
impl Harness {
    fn new(post: impl Fn() -> bool + Send + 'static) -> Self {
        let worker = Worker::new(post).unwrap();
        worker.visible(true);
        Self {
            shared: worker.shared.clone(),
            control: worker.shared.lifetime_control.clone(),
            probe: worker.resource_probe(),
            worker: Some(worker),
        }
    }
    fn worker(&self) -> &Worker {
        self.worker.as_ref().unwrap()
    }
    fn begin(&self, stage: Stage, panic: bool, p: Arc<Publication>) {
        self.control.arm(stage, panic);
        self.worker().submit(p).unwrap();
        self.control.wait(|g| g.entered);
        assert!(self.shared.state.lock().unwrap().active);
    }
    fn rescue(&self) {
        // Failure-only cleanup for the old stranded-active defect. It cannot
        // produce a passing receipt: every successful path asserts !rescued.
        self.control.release();
        let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        self.control.gate.lock().unwrap().rescued = true;
        s.active = false;
        s.pending = None;
        s.stop = true;
        self.shared.wake.notify_all();
    }
    fn call(&mut self, call: Call, held: bool) {
        let worker = self.worker.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        let caller = std::thread::spawn(move || {
            let result = match call {
                Call::Idle => {
                    worker.wait_idle();
                    Some(worker)
                }
                Call::Hide => {
                    worker.visible(false);
                    Some(worker)
                }
                Call::Close => {
                    drop(worker);
                    None
                }
            };
            let _ = tx.send(result);
        });
        if held {
            self.control.wait(|g| match call {
                Call::Idle => g.idle,
                Call::Hide => g.hiding,
                Call::Close => g.closing,
            });
            assert!(
                matches!(rx.try_recv(), Err(TryRecvError::Empty)),
                "owner fence returned before release"
            );
            self.control.release();
        }
        let result = match rx.recv_timeout(WATCHDOG) {
            Ok(result) => result,
            Err(first) => {
                self.rescue();
                // Rescue the original owner before failing; never join a caller
                // that has not acknowledged completion within this second bound.
                if let Ok(worker) = rx.recv_timeout(WATCHDOG) {
                    self.worker = worker;
                    caller.join().unwrap();
                }
                panic!("graph lifetime caller watchdog expired: {first}");
            }
        };
        self.worker = result;
        caller.join().unwrap();
        let g = self.control.gate.lock().unwrap();
        let clean = !g.rescued && !g.timed_out;
        drop(g);
        assert!(clean);
    }
    fn close(&mut self, success: bool, held: bool) {
        self.call(Call::Close, held);
        assert_eq!(self.probe.join_outcome(), (1, Some(success)));
        let s = self.shared.state.lock().unwrap();
        assert!(!s.active && s.pending.is_none());
        assert_eq!(s.failed, !success);
    }
    fn assert_failure(&self) {
        let s = self.shared.state.lock().unwrap();
        assert!(s.failed && !s.active && s.pending.is_none() && s.reply.is_none());
        drop(s);
        assert!(matches!(
            self.worker().take(),
            Some(Err(GraphError::WorkerFailed))
        ));
        assert!(self.worker().take().is_none());
        let p = publication(2.);
        assert_eq!(
            self.worker().submit(p.clone()),
            Err(GraphError::WorkerFailed)
        );
        assert_eq!(
            self.worker().submit_preview(p),
            Err(GraphError::WorkerFailed)
        );
    }
}
impl Drop for Harness {
    fn drop(&mut self) {
        let was_panicking = std::thread::panicking();
        self.control.release();
        if was_panicking {
            self.rescue();
        }
        // Successful controls explicitly close through the bounded caller above.
        // Assertion cleanup also bounds the caller wait, while the original
        // Worker continues to own its JoinHandle until its own Drop completes.
        if let Some(worker) = self.worker.take() {
            let (tx, rx) = mpsc::sync_channel(1);
            let cleanup = std::thread::spawn(move || {
                drop(worker);
                let _ = tx.send(());
            });
            if rx.recv_timeout(WATCHDOG).is_ok() {
                cleanup.join().unwrap();
            } else {
                eprintln!("FAILED: original graph owner did not finish rescue cleanup");
            }
            assert!(
                was_panicking,
                "control omitted explicit original-owner close"
            );
        }
    }
}
fn publication(gain: f64) -> Arc<Publication> {
    Arc::new(super::super::eq_graph::tests::publication(
        &[(1000., gain, 1.)],
        Precision::F64,
        48000,
        true,
    ))
}

#[test]
fn normal_completion_releases_idle_and_original_join() {
    let mut h = Harness::new(|| false);
    h.begin(Stage::Processing, false, publication(6.));
    h.call(Call::Idle, true);
    assert!(h.worker().take().unwrap().is_ok());
    assert!(h.worker().take().is_none());
    assert!(h.worker().counters().evaluations > 0);
    h.close(true, false);
}

#[test]
fn request_error_is_not_a_success_or_a_terminal_worker_failure() {
    let mut h = Harness::new(|| false);
    let mut invalid = (*publication(6.)).clone();
    invalid.intent.rate = 44100;
    h.begin(Stage::Processing, false, Arc::new(invalid));
    h.call(Call::Idle, true);
    assert!(matches!(h.worker().take(), Some(Err(GraphError::Identity))));
    assert!(!h.shared.state.lock().unwrap().failed);
    h.begin(Stage::Processing, false, publication(3.));
    h.call(Call::Idle, true);
    assert!(h.worker().take().unwrap().is_ok());
    h.close(true, false);
}

#[test]
fn processing_unwind_wakes_idle_and_preserves_failed_join() {
    let mut h = Harness::new(|| false);
    let p = publication(6.);
    let weak = Arc::downgrade(&p);
    h.begin(Stage::Processing, true, p);
    h.call(Call::Idle, true);
    h.assert_failure();
    assert!(weak.upgrade().is_none());
    h.close(false, false);
}

#[test]
fn rendered_unwind_discards_computed_success_and_posts_terminal_once() {
    let (tx, rx) = mpsc::sync_channel(1);
    let posts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = posts.clone();
    let mut h = Harness::new(move || {
        observed.fetch_add(1, Ordering::AcqRel);
        tx.try_send(()).is_ok()
    });
    h.begin(Stage::Rendered, true, publication(6.));
    h.call(Call::Idle, true);
    rx.recv_timeout(WATCHDOG).unwrap();
    h.assert_failure();
    h.close(false, false);
    assert_eq!(posts.load(Ordering::Acquire), 1);
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
}

#[test]
fn supersession_keeps_only_latest_normal_reply() {
    let mut h = Harness::new(|| false);
    h.begin(Stage::Processing, false, publication(6.));
    let latest = publication(-3.);
    h.worker().submit(latest.clone()).unwrap();
    h.call(Call::Idle, true);
    let reply = h.worker().take().unwrap().unwrap();
    assert_eq!(reply.publication.intent, latest.intent);
    assert!(h.worker().take().is_none());
    h.close(true, false);
}

#[test]
fn superseded_unwind_retires_pending_and_survives_cancel() {
    let mut h = Harness::new(|| false);
    h.begin(Stage::Processing, true, publication(6.));
    let latest = publication(-3.);
    let weak = Arc::downgrade(&latest);
    h.worker().submit(latest).unwrap();
    h.call(Call::Idle, true);
    h.worker().cancel();
    h.assert_failure();
    assert!(weak.upgrade().is_none());
    h.close(false, false);
}

#[test]
fn hide_is_a_real_normal_completion_fence() {
    let mut h = Harness::new(|| false);
    h.begin(Stage::Processing, false, publication(6.));
    h.call(Call::Hide, true);
    assert!(h.worker().take().is_none());
    assert!(!h.shared.state.lock().unwrap().active);
    assert_eq!(
        h.worker().submit(publication(3.)),
        Err(GraphError::Canceled)
    );
    h.close(true, false);
}

#[test]
fn hide_unwind_wakes_waiter_and_failure_survives_reopen() {
    let mut h = Harness::new(|| false);
    h.begin(Stage::Processing, true, publication(6.));
    h.call(Call::Hide, true);
    h.worker().visible(true);
    h.worker().cancel();
    h.assert_failure();
    h.close(false, false);
}

#[test]
fn close_joins_original_owner_after_normal_or_unwind_release() {
    for panic in [false, true] {
        let mut h = Harness::new(|| false);
        h.begin(Stage::Processing, panic, publication(6.));
        h.close(!panic, true);
    }
}

#[test]
fn post_unwind_releases_notification_slot_and_preserves_failed_join() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = calls.clone();
    let mut h = Harness::new(move || {
        assert_ne!(
            observed.fetch_add(1, Ordering::AcqRel),
            0,
            "injected post unwind"
        );
        true
    });
    h.begin(Stage::Processing, false, publication(6.));
    h.control.release();
    let s = h.shared.state.lock().unwrap();
    let (s, _) = h
        .shared
        .wake
        .wait_timeout_while(s, WATCHDOG, |s| !s.failed)
        .unwrap();
    assert!(s.failed);
    drop(s);
    h.assert_failure();
    h.close(false, false);
    assert_eq!(calls.load(Ordering::Acquire), 2);
}
