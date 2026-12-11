//! Bounded test-only observer of the original graph worker and JoinHandle.
use super::super::eq_graph::resource_observer::CurveSnapshot;
use super::*;
use std::sync::Weak;
use std::time::Duration;

const WATCHDOG: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Observations {
    armed: bool,
    entered: bool,
    released: bool,
    gate_timeout: bool,
    hiding: usize,
    started: usize,
    finished: usize,
    parks: usize,
    parked_finished: usize,
    local: Option<Weak<Publication>>,
    cache: CurveSnapshot,
    joins: usize,
    joined_ok: Option<bool>,
}
#[derive(Default)]
pub(crate) struct Probe {
    state: Mutex<Observations>,
    wake: Condvar,
}
impl Probe {
    pub(super) fn enter(&self, request: &Arc<Publication>) {
        let mut state = self.state.lock().unwrap();
        state.started += 1;
        state.local = Some(Arc::downgrade(request));
        if state.armed {
            state.armed = false;
            state.entered = true;
            self.wake.notify_all();
            let (mut state, timeout) = self
                .wake
                .wait_timeout_while(state, WATCHDOG, |state| !state.released)
                .unwrap();
            state.gate_timeout |= timeout.timed_out() && !state.released;
            state.released = true;
        }
    }
    pub(super) fn finished(&self, cache: &Cache) {
        let mut state = self.state.lock().unwrap();
        state.cache = cache.resource_snapshot();
        state.local = None;
        state.finished += 1;
        self.wake.notify_all();
    }
    pub(super) fn hiding(&self) {
        let mut state = self.state.lock().unwrap();
        state.hiding += 1;
        self.wake.notify_all();
    }
    pub(super) fn parked(&self) {
        let mut state = self.state.lock().unwrap();
        state.parks += 1;
        state.parked_finished = state.finished;
        self.wake.notify_all();
    }
    pub(super) fn joined(&self, ok: bool) {
        let mut state = self.state.lock().unwrap();
        state.joins += 1;
        state.joined_ok = Some(ok);
    }
}

#[derive(Clone)]
pub(crate) struct Handle {
    shared: Weak<Shared>,
    probe: Arc<Probe>,
}
pub(crate) struct Snapshot {
    pub active: bool,
    pub visible: bool,
    pub pending: bool,
    pub reply: bool,
    pub pending_publication: Option<Weak<Publication>>,
    pub local_publication: Option<Weak<Publication>>,
    pub cache: CurveSnapshot,
    pub hiding: usize,
    pub started: usize,
    pub finished: usize,
    pub parks: usize,
    pub gate_timeout: bool,
}
pub(crate) struct Hold(Arc<Probe>);
impl Hold {
    pub fn release(self) {
        drop(self);
    }
}
impl Drop for Hold {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        state.released = true;
        self.0.wake.notify_all();
    }
}
impl Handle {
    pub fn hold_next(&self) -> Hold {
        let mut state = self.probe.state.lock().unwrap();
        assert!(!state.armed && (!state.entered || state.released));
        state.armed = true;
        state.entered = false;
        state.released = false;
        Hold(self.probe.clone())
    }
    pub fn wait_entered(&self) -> bool {
        let state = self.probe.state.lock().unwrap();
        let (state, timeout) = self
            .probe
            .wake
            .wait_timeout_while(state, WATCHDOG, |state| !state.entered)
            .unwrap();
        state.entered && !timeout.timed_out()
    }
    pub fn wait_hiding_after(&self, previous: usize) -> bool {
        let state = self.probe.state.lock().unwrap();
        let (state, timeout) = self
            .probe
            .wake
            .wait_timeout_while(state, WATCHDOG, |state| state.hiding <= previous)
            .unwrap();
        state.hiding > previous && !timeout.timed_out()
    }
    pub fn wait_idle(&self) -> bool {
        let shared = self.shared.upgrade().unwrap();
        let state = shared.state.lock().unwrap();
        let (state, timeout) = shared
            .wake
            .wait_timeout_while(state, WATCHDOG, |state| {
                state.active || state.pending.is_some()
            })
            .unwrap();
        let idle = !state.active && state.pending.is_none() && !timeout.timed_out();
        drop(state);
        if !idle {
            return false;
        }
        // A parked original loop has dropped the preceding job's local owners.
        let state = self.probe.state.lock().unwrap();
        let finished = state.finished;
        let (state, timeout) = self
            .probe
            .wake
            .wait_timeout_while(state, WATCHDOG, |state| state.parked_finished < finished)
            .unwrap();
        state.parked_finished >= finished && !timeout.timed_out()
    }
    pub fn snapshot(&self) -> Snapshot {
        let shared = self.shared.upgrade().unwrap();
        let state = shared.state.lock().unwrap();
        let observed = self.probe.state.lock().unwrap();
        Snapshot {
            active: state.active,
            visible: state.visible,
            pending: state.pending.is_some(),
            reply: state.reply.is_some(),
            pending_publication: state.pending.as_ref().map(|(_, p, _)| Arc::downgrade(p)),
            local_publication: observed.local.clone(),
            cache: observed.cache.clone(),
            hiding: observed.hiding,
            started: observed.started,
            finished: observed.finished,
            parks: observed.parks,
            gate_timeout: observed.gate_timeout,
        }
    }
    pub fn join_outcome(&self) -> (usize, Option<bool>) {
        let state = self.probe.state.lock().unwrap();
        (state.joins, state.joined_ok)
    }
    pub fn shared_released(&self) -> bool {
        self.shared.upgrade().is_none()
    }
}
impl Worker {
    pub(crate) fn resource_probe(&self) -> Handle {
        Handle {
            shared: Arc::downgrade(&self.shared),
            probe: self.shared.resource_probe.clone(),
        }
    }
}
