// GPL-3.0-only. One cancellable display owner, one latest request/reply.
use super::eq_graph::{Cache, Counters, GraphError, Publication, ResultView};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicU64, Ordering},
};

struct State {
    visible: bool,
    stop: bool,
    active: bool,
    failed: bool,
    failure_pending: bool,
    pending: Option<(u64, Arc<Publication>, bool)>,
    reply: Option<(u64, Result<Reply, GraphError>)>,
    wake_queued: bool,
    counters: Counters,
}
pub struct Reply {
    pub publication: Arc<Publication>,
    pub sampled: ResultView,
}
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    epoch: AtomicU64,
    #[cfg(test)]
    resource_probe: Arc<resource_probe::Probe>,
    #[cfg(test)]
    lifetime_control: Arc<lifetime_tests::Control>,
}

impl Shared {
    fn clear_wake(&self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .wake_queued = false;
    }
    fn finish(&self, unwinding: bool) -> bool {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.active = false;
        s.pending = None;
        // Only an explicit stop is an ordinary worker exit. Preserve a panic
        // even if close raced it; later hide/cancel must not erase this outcome.
        if (unwinding || !s.stop) && !s.failed {
            s.failed = true;
            s.failure_pending = true;
            s.reply = None;
        }
        self.wake.notify_all();
        if s.failed && s.visible && !s.wake_queued {
            s.wake_queued = true;
            true
        } else {
            false
        }
    }
}

struct Lifetime<'a, F: Fn() -> bool> {
    shared: &'a Shared,
    post: &'a F,
}
impl<F: Fn() -> bool> Drop for Lifetime<'_, F> {
    fn drop(&mut self) {
        if self.shared.finish(std::thread::panicking()) {
            // A failed event callback must not cause a second panic while the
            // original worker unwinds. The original join still reports failure.
            let posted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(self.post));
            if !matches!(posted, Ok(true)) {
                self.shared.clear_wake();
            }
        }
    }
}

pub struct Worker {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Worker {
    pub fn new(post: impl Fn() -> bool + Send + 'static) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                visible: false,
                stop: false,
                active: false,
                failed: false,
                failure_pending: false,
                pending: None,
                reply: None,
                wake_queued: false,
                counters: Counters::default(),
            }),
            wake: Condvar::new(),
            epoch: AtomicU64::new(0),
            #[cfg(test)]
            resource_probe: Arc::default(),
            #[cfg(test)]
            lifetime_control: Arc::default(),
        });
        let source = shared.clone();
        let thread = std::thread::Builder::new()
            .name("EQ graph display".into())
            .spawn(move || {
                // Created first, dropped after the cache and in-flight request.
                let _lifetime = Lifetime {
                    shared: &source,
                    post: &post,
                };
                let mut cache = Cache::default();
                loop {
                    let (epoch, request, preview) = {
                        let mut s = source.state.lock().unwrap_or_else(|e| e.into_inner());
                        while !s.stop && (!s.visible || s.pending.is_none()) {
                            #[cfg(test)]
                            source.resource_probe.parked();
                            s = source.wake.wait(s).unwrap_or_else(|e| e.into_inner());
                        }
                        if s.stop {
                            break;
                        }
                        s.active = true;
                        s.pending.take().unwrap()
                    };
                    #[cfg(test)]
                    source
                        .lifetime_control
                        .enter(lifetime_tests::Stage::Processing);
                    #[cfg(test)]
                    source.resource_probe.enter(&request);
                    let canceled = || source.epoch.load(Ordering::Acquire) != epoch;
                    let prepared = if preview {
                        super::eq_preview::prepare(
                            (*request).clone(),
                            &canceled,
                            &mut cache.counters.preview_compiles,
                        )
                        .map(Arc::new)
                    } else {
                        Ok(request)
                    };
                    let result = prepared.and_then(|publication| {
                        cache.render(&publication, canceled).map(|sampled| Reply {
                            publication,
                            sampled,
                        })
                    });
                    #[cfg(test)]
                    source
                        .lifetime_control
                        .enter(lifetime_tests::Stage::Rendered);
                    #[cfg(test)]
                    source.resource_probe.finished(&cache);
                    let post_needed = {
                        let mut s = source.state.lock().unwrap_or_else(|e| e.into_inner());
                        s.active = false;
                        s.counters = cache.counters;
                        let keep =
                            s.visible && !s.stop && source.epoch.load(Ordering::Acquire) == epoch;
                        if keep {
                            s.reply = Some((epoch, result));
                        }
                        source.wake.notify_all();
                        if keep && !s.wake_queued {
                            s.wake_queued = true;
                            true
                        } else {
                            false
                        }
                    };
                    if post_needed {
                        // Restore the notification slot even if the callback unwinds.
                        let posted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&post));
                        if !matches!(posted, Ok(true)) {
                            source.clear_wake();
                        }
                        if let Err(panic) = posted {
                            std::panic::resume_unwind(panic);
                        }
                    }
                }
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }
    pub fn visible(&self, visible: bool) {
        let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.visible == visible {
            return;
        }
        s.visible = visible;
        if !visible {
            let _ = self
                .shared
                .epoch
                .try_update(Ordering::AcqRel, Ordering::Acquire, |e| e.checked_add(1));
            s.pending = None;
            s.reply = None;
            self.shared.wake.notify_all();
            // Real owner fence: after hide returns no sampler is still advancing.
            #[cfg(test)]
            self.shared.resource_probe.hiding();
            #[cfg(test)]
            self.shared.lifetime_control.hiding();
            while s.active {
                s = self.shared.wake.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        }
        self.shared.wake.notify_all();
    }
    pub fn cancel(&self) {
        let _ = self
            .shared
            .epoch
            .try_update(Ordering::AcqRel, Ordering::Acquire, |e| e.checked_add(1));
        let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        s.pending = None;
        s.reply = None;
    }
    pub fn submit(&self, publication: Arc<Publication>) -> Result<(), GraphError> {
        self.submit_work(publication, false)
    }
    pub fn submit_preview(&self, publication: Arc<Publication>) -> Result<(), GraphError> {
        self.submit_work(publication, true)
    }
    fn submit_work(&self, publication: Arc<Publication>, preview: bool) -> Result<(), GraphError> {
        let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.failed {
            return Err(GraphError::WorkerFailed);
        }
        let epoch = self
            .shared
            .epoch
            .try_update(Ordering::AcqRel, Ordering::Acquire, |e| e.checked_add(1))
            .map_err(|_| GraphError::Extent)?
            + 1;
        if !s.visible || s.stop {
            return Err(GraphError::Canceled);
        }
        s.reply = None;
        s.pending = Some((epoch, publication, preview));
        self.shared.wake.notify_one();
        Ok(())
    }
    pub fn take(&self) -> Option<Result<Reply, GraphError>> {
        let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        s.wake_queued = false;
        // Worker lifetime failure is independent of a request/cancellation epoch.
        if std::mem::take(&mut s.failure_pending) {
            return Some(Err(GraphError::WorkerFailed));
        }
        s.reply.take().and_then(|(epoch, result)| {
            (epoch == self.shared.epoch.load(Ordering::Acquire)).then_some(result)
        })
    }
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Qualification reads worker counters; retain the normal counter path and layout"
        )
    )]
    pub fn counters(&self) -> Counters {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .counters
    }
    #[cfg(test)]
    pub fn wait_idle(&self) {
        let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(test)]
        self.shared.lifetime_control.waiting_idle();
        while s.active || s.pending.is_some() {
            s = self.shared.wake.wait(s).unwrap_or_else(|e| e.into_inner());
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self
            .shared
            .epoch
            .try_update(Ordering::AcqRel, Ordering::Acquire, |e| e.checked_add(1));
        {
            let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            s.stop = true;
            s.pending = None;
            self.shared.wake.notify_all();
            #[cfg(test)]
            self.shared.lifetime_control.closing();
        }
        if let Some(thread) = self.thread.take() {
            let joined_ok = thread.join().is_ok();
            #[cfg(test)]
            self.shared.resource_probe.joined(joined_ok);
            if !joined_ok {
                // Consume the original join outcome; never report a failed owner as success.
                self.shared.finish(true);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../dev/tests/eq_u_worker_observer_20261023.rs"]
pub(super) mod resource_probe;

#[cfg(test)]
#[path = "../../dev/tests/eq_graph_worker_lifetime_20261023.rs"]
mod lifetime_tests;
