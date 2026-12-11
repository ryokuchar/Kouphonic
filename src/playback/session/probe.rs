//! One serial probe ticket. Waiting never enters the provider, and original
//! payload/result retirement owns the permit through cancellation and close.
use super::*;
use crate::{
    import_source::IdentifiedSource,
    metadata::technical::{self, Availability, ProbeError, ProbePhase, ProbeStopReason},
};
use std::sync::{
    MutexGuard,
    mpsc::{Receiver, RecvTimeoutError, SyncSender},
};
use std::time::{Duration, Instant};

pub(super) struct Work {
    source: IdentifiedSource,
    cancel: decoder_core::Cancellation,
    reply: SyncSender<std::result::Result<Qualification, ProbeError>>,
    waiting: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Pending,
    Running,
    Retiring,
    Terminal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    User,
    Close,
    Contention,
    Delivery,
    Fatal,
}
impl Stop {
    fn reason(self) -> ProbeStopReason {
        match self {
            Self::User => ProbeStopReason::UserCancel,
            Self::Close => ProbeStopReason::EngineClosing,
            Self::Contention => ProbeStopReason::AvailabilityExpired,
            Self::Delivery => ProbeStopReason::DeliveryUnavailable,
            Self::Fatal => ProbeStopReason::None,
        }
    }
}
struct Ticket {
    phase: Phase,
    stop: Option<Stop>,
    signaled: bool,
    cancel: decoder_core::Cancellation,
    waiting: bool,
    allowance: Duration,
    charged: Duration,
    accounted: Instant,
    delivery_deadline: Instant,
}
impl Ticket {
    fn tick(&mut self, now: Instant, blocked: bool) {
        if self.phase != Phase::Pending {
            return;
        }
        let contention_deadline = (self.waiting && blocked)
            .then(|| {
                self.accounted
                    .checked_add(self.allowance.saturating_sub(self.charged))
            })
            .flatten();
        let expiry = if let Some(deadline) = contention_deadline
            && deadline <= now
            && deadline <= self.delivery_deadline
        {
            Some((deadline, Stop::Contention))
        } else if self.waiting && self.delivery_deadline <= now {
            Some((self.delivery_deadline, Stop::Delivery))
        } else {
            None
        };
        let through = expiry.map_or(now, |(deadline, _)| deadline);
        if self.waiting && blocked {
            self.charged = self
                .charged
                .saturating_add(through.saturating_duration_since(self.accounted))
                .min(self.allowance);
        }
        self.accounted = through;
        if let Some((_, reason)) = expiry {
            self.request(reason);
        }
    }
    fn request(&mut self, reason: Stop) -> bool {
        if self.phase == Phase::Terminal || self.stop == Some(Stop::Fatal) {
            return false;
        }
        if self.phase == Phase::Running && matches!(reason, Stop::Contention | Stop::Delivery) {
            return false;
        }
        if reason == Stop::Fatal || self.stop.is_none() {
            self.stop = Some(reason);
            if self.phase == Phase::Pending {
                self.phase = Phase::Retiring;
            }
            return true;
        }
        false
    }
    fn observation(&self) -> Option<ProbePhase> {
        if self.stop == Some(Stop::Fatal) {
            return None;
        }
        match self.phase {
            Phase::Pending => Some(ProbePhase::Waiting),
            Phase::Running if self.stop.is_none() => Some(ProbePhase::Running),
            Phase::Running | Phase::Retiring => self.stop.map(|s| ProbePhase::Retiring(s.reason())),
            Phase::Terminal => None,
        }
    }
}

pub(super) struct Gate {
    closed: Option<Stop>,
    occupied: bool,
    queued: bool,
    ticket: Option<Ticket>,
}
impl Gate {
    fn tick_at(&mut self, now: Instant) {
        let blocked = self.occupied || self.queued;
        if let Some(t) = &mut self.ticket {
            t.tick(now, blocked);
        }
    }
    pub(super) fn closed(&self) -> bool {
        self.closed.is_some()
    }
    pub(super) fn playback_enqueued(&mut self) {
        self.tick_at(Instant::now());
        self.queued = true;
    }
    pub(super) fn playback_taken(&mut self) {
        self.tick_at(Instant::now());
        self.queued = false;
        self.occupied = true;
    }
    pub(super) fn playback_retired(&mut self) {
        self.tick_at(Instant::now());
        self.occupied = false;
    }
}
struct Shared {
    admission: Mutex<Gate>,
    busy: AtomicBool,
    unsafe_retirement: AtomicBool,
    #[cfg(test)]
    running_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    idle_dispatch_ms: AtomicU64,
    #[cfg(test)]
    observed_dispatch_ms: AtomicU64,
    #[cfg(test)]
    provider_calls: AtomicU64,
}
pub struct Client {
    jobs: SyncSender<Work>,
    shared: Arc<Shared>,
    wake: Arc<dyn Signal>,
}
/// Actual original-worker inspection result. Facts are not a source lease or
/// task permit; a capability is usable only by its originating live engine.
#[derive(Debug)]
pub(crate) struct Qualification {
    facts: technical::Facts,
    seek_supported: bool,
    runtime: std::sync::Weak<provider::OptionalRuntime>,
    family: std::sync::Weak<Shared>,
}
pub(crate) const SEEK_QUALIFICATION_INLINE_BYTES: usize = std::mem::size_of::<Qualification>();
pub(crate) const SEEK_QUALIFICATION_KEY_BYTES: usize = crate::eq_contract::MAX_OBJECT_KEY_BYTES;
impl Qualification {
    pub(super) fn observed(
        facts: technical::Facts,
        seek_supported: bool,
        runtime: &Arc<provider::OptionalRuntime>,
    ) -> Self {
        Self { facts, seek_supported, runtime: Arc::downgrade(runtime), family: std::sync::Weak::new() }
    }
    pub(super) fn into_facts(self) -> technical::Facts { self.facts }
}
pub struct Server {
    jobs: Option<Receiver<Work>>,
    shared: Arc<Shared>,
    pending: Option<Work>,
    normal_close: bool,
}
pub fn channel(wake: Arc<dyn Signal>) -> (Arc<Client>, Server) {
    let (jobs, rx) = mpsc::sync_channel(1);
    let shared = Arc::new(Shared {
        admission: Mutex::new(Gate {
            closed: None,
            occupied: false,
            queued: false,
            ticket: None,
        }),
        busy: AtomicBool::new(false),
        unsafe_retirement: AtomicBool::new(false),
        #[cfg(test)]
        running_gate: Arc::default(),
        #[cfg(test)]
        idle_dispatch_ms: AtomicU64::new(0),
        #[cfg(test)]
        observed_dispatch_ms: AtomicU64::new(0),
        #[cfg(test)]
        provider_calls: AtomicU64::new(0),
    });
    (
        Arc::new(Client {
            jobs,
            shared: shared.clone(),
            wake,
        }),
        Server {
            jobs: Some(rx),
            shared,
            pending: None,
            normal_close: false,
        },
    )
}

fn copy_source(source: &IdentifiedSource) -> std::result::Result<IdentifiedSource, ProbeError> {
    // OsStr::as_encoded_bytes/OsString capacity use Rust's owned representation,
    // independent of reversible UTF16LE path_bytes. Reserve before every copy.
    let native = source.path.as_os_str().as_encoded_bytes().len();
    if native > 65_536 || source.path_bytes.len() > 32_768 || source.path_key.len() > 128 {
        return Err(ProbeError::Limit);
    }
    let mut path = std::ffi::OsString::new();
    path.try_reserve_exact(native)
        .map_err(|_| ProbeError::Limit)?;
    path.push(source.path.as_os_str());
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(source.path_bytes.len())
        .map_err(|_| ProbeError::Limit)?;
    bytes.extend_from_slice(&source.path_bytes);
    let mut key = Vec::new();
    key.try_reserve_exact(source.path_key.len())
        .map_err(|_| ProbeError::Limit)?;
    key.extend_from_slice(&source.path_key);
    if path.capacity() > 65_536 || bytes.capacity() > 32_768 || key.capacity() > 128 {
        return Err(ProbeError::Limit);
    }
    Ok(IdentifiedSource {
        path: path.into(),
        path_bytes: bytes,
        path_key: key,
        size: source.size,
        mtime_ns: source.mtime_ns,
    })
}
impl technical::Probe for Client {
    fn probe(
        &self,
        source: &IdentifiedSource,
        canceled: &AtomicBool,
    ) -> std::result::Result<technical::Facts, ProbeError> {
        self.probe_with(source, canceled, |_| {})
    }
    fn probe_when_available(
        &self,
        source: &IdentifiedSource,
        canceled: &AtomicBool,
        remaining: &mut Duration,
        observe: &mut dyn FnMut(ProbePhase),
    ) -> std::result::Result<Availability, ProbeError> {
        if canceled.load(Ordering::Acquire) {
            return Ok(Availability::UserCancelled);
        }
        let (result, stop, charged) =
            self.call(source, canceled, Some(*remaining), observe, |_| {});
        *remaining = remaining.saturating_sub(charged);
        match (result, stop) {
            (Err(ProbeError::Canceled), Some(Stop::Contention)) => {
                Ok(Availability::Deferred(ProbeStopReason::AvailabilityExpired))
            }
            (Err(ProbeError::Canceled), Some(Stop::Delivery)) => {
                Ok(Availability::Deferred(ProbeStopReason::DeliveryUnavailable))
            }
            (Ok(_) | Err(ProbeError::Canceled), Some(Stop::User)) => {
                Ok(Availability::UserCancelled)
            }
            (Ok(_) | Err(ProbeError::Canceled), Some(Stop::Close)) => {
                Ok(Availability::EngineClosing)
            }
            (_, Some(Stop::Fatal)) | (Err(ProbeError::Canceled), None) => Err(ProbeError::Backend),
            (result, _) => result.map(|q|Availability::Ready(q.into_facts())),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Admission {
    Checked,
    Reserved,
    Enqueued,
}
impl Client {
    /// Runs on the same original serial provider, from an off-render caller.
    /// Cancellation waits for original delivery/retirement, like ordinary probe.
    pub(crate) fn qualify_seek(&self, source: &IdentifiedSource, cancel: &AtomicBool) -> std::result::Result<Qualification, ProbeError> {
        let result = self.call(source, cancel, None, &mut |_| {}, |_| {}).0;
        match result {
            Ok(_) if cancel.load(Ordering::Acquire) => Err(ProbeError::Canceled),
            other => other,
        }
    }
    pub(crate) fn accepts_seek(&self, q: &Qualification, facts: &technical::Facts) -> bool {
        q.seek_supported
            && q.facts.object_key.capacity() <= SEEK_QUALIFICATION_KEY_BYTES
            && q.facts == *facts
            && q.family.ptr_eq(&Arc::downgrade(&self.shared))
            && !self.arbitration().closed()
            && !self.shared.unsafe_retirement.load(Ordering::Acquire)
            && q.runtime.upgrade().is_some_and(|r| r.available() || r.set_id().is_empty())
    }
    #[cfg(test)]
    pub(crate) fn virtual_idle_dispatch_for_test(&self, ms: u64) {
        self.shared.idle_dispatch_ms.store(ms, Ordering::Release);
    }
    #[cfg(test)]
    pub(crate) fn observed_dispatch_for_test(&self) -> u64 {
        self.shared.observed_dispatch_ms.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(crate) fn provider_calls_for_test(&self) -> u64 {
        self.shared.provider_calls.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(crate) fn elapse_occupied_for_test(&self, elapsed: Duration) {
        let mut gate = self.arbitration();
        assert!(
            gate.occupied || gate.queued,
            "Only an authoritative playback interval"
        );
        let t = gate.ticket.as_mut().unwrap();
        assert_eq!(t.phase, Phase::Pending);
        t.accounted = t.accounted.checked_sub(elapsed).unwrap();
        t.delivery_deadline = t.delivery_deadline.checked_sub(elapsed).unwrap();
        gate.tick_at(Instant::now());
    }
    #[cfg(test)]
    pub(crate) fn running_gate_for_test(&self) -> Arc<crate::playback::device::DeviceTestGate> {
        self.shared.running_gate.clone()
    }
    pub(super) fn arbitration(&self) -> MutexGuard<'_, Gate> {
        self.shared
            .admission
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
    /// Seal admission and capture the original token; request/wake after locks.
    pub(super) fn seal(&self, fatal: bool) -> Option<decoder_core::Cancellation> {
        let mut gate = self.arbitration();
        gate.tick_at(Instant::now());
        let reason = if fatal { Stop::Fatal } else { Stop::Close };
        if gate.closed.is_none() || fatal {
            gate.closed = Some(reason);
        }
        gate.ticket.as_mut().and_then(|t| {
            if t.request(reason) && !t.signaled {
                t.signaled = true;
                Some(t.cancel.clone())
            } else {
                None
            }
        })
    }
    fn probe_with(
        &self,
        source: &IdentifiedSource,
        canceled: &AtomicBool,
        boundary: impl FnMut(Admission),
    ) -> std::result::Result<technical::Facts, ProbeError> {
        self.call(source, canceled, None, &mut |_| {}, boundary).0.map(Qualification::into_facts)
    }
    fn call(
        &self,
        source: &IdentifiedSource,
        canceled: &AtomicBool,
        allowance: Option<Duration>,
        observe: &mut dyn FnMut(ProbePhase),
        mut boundary: impl FnMut(Admission),
    ) -> (
        std::result::Result<Qualification, ProbeError>,
        Option<Stop>,
        Duration,
    ) {
        let failed = |e| (Err(e), None, Duration::ZERO);
        if canceled.load(Ordering::Acquire) {
            return (Err(ProbeError::Canceled), Some(Stop::User), Duration::ZERO);
        }
        if self.arbitration().closed() {
            return failed(ProbeError::RuntimeUnavailable);
        }
        boundary(Admission::Checked);
        if self
            .shared
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return failed(ProbeError::Busy);
        }
        struct Reservation(Arc<Shared>);
        impl Drop for Reservation {
            fn drop(&mut self) {
                // The original response has arrived or enqueue never happened.
                self.0
                    .admission
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .ticket
                    .take();
                if !self.0.unsafe_retirement.load(Ordering::Acquire) {
                    self.0.busy.store(false, Ordering::Release);
                }
            }
        }
        let _reservation = Reservation(self.shared.clone());
        boundary(Admission::Reserved);
        let source = match copy_source(source) {
            Ok(s) => s,
            Err(e) => return failed(e),
        };
        let cancel = decoder_core::Cancellation::default();
        let (reply, rx) = mpsc::sync_channel(1);
        {
            let mut gate = self.arbitration();
            if gate.closed() {
                return failed(ProbeError::RuntimeUnavailable);
            }
            let now = Instant::now();
            let Some(deadline) = now.checked_add(technical::PROBE_DELIVERY_GRACE) else {
                return failed(ProbeError::Limit);
            };
            gate.ticket = Some(Ticket {
                phase: Phase::Pending,
                stop: None,
                signaled: false,
                cancel: cancel.clone(),
                waiting: allowance.is_some(),
                allowance: allowance.unwrap_or(Duration::ZERO),
                charged: Duration::ZERO,
                accounted: now,
                delivery_deadline: deadline,
            });
            if self
                .jobs
                .try_send(Work {
                    source,
                    cancel: cancel.clone(),
                    reply,
                    waiting: allowance.is_some(),
                })
                .is_err()
            {
                return failed(ProbeError::RuntimeUnavailable);
            }
        }
        boundary(Admission::Enqueued);
        let initial_wake_failed = self.wake.wake().is_err();
        let mut last = None;
        let mut observer_panic = None;
        loop {
            let (phase, token, timeout) = {
                let mut gate = self.arbitration();
                gate.tick_at(Instant::now());
                let ticket = gate.ticket.as_mut().expect("Original probe ticket");
                let changed = if canceled.load(Ordering::Acquire) {
                    ticket.request(Stop::User)
                } else if initial_wake_failed && ticket.waiting {
                    ticket.request(Stop::Delivery)
                } else {
                    false
                };
                // A deadline tick can itself have requested Pending retirement.
                let signal = (changed || ticket.phase == Phase::Retiring) && !ticket.signaled;
                if signal {
                    ticket.signaled = true;
                }
                (
                    ticket.observation(),
                    signal.then(|| ticket.cancel.clone()),
                    Duration::from_millis(50),
                )
            };
            if let Some(token) = token {
                token.request();
                let _ = self.wake.wake();
            }
            if allowance.is_some() && phase != last && observer_panic.is_none() {
                if let Some(phase) = phase
                    && let Err(payload) = catch_unwind(AssertUnwindSafe(|| observe(phase)))
                {
                    // An observer cannot unwind past an accepted Work and
                    // release its permit. Retire the original token/reply
                    // first, then resume that same panic on the caller.
                    observer_panic = Some(payload);
                    let token = {
                        let mut gate = self.arbitration();
                        let ticket = gate.ticket.as_mut().expect("Original observer ticket");
                        ticket.request(Stop::Fatal);
                        if !ticket.signaled {
                            ticket.signaled = true;
                            Some(ticket.cancel.clone())
                        } else {
                            None
                        }
                    };
                    if let Some(token) = token {
                        token.request();
                        let _ = self.wake.wake();
                    }
                }
                last = phase;
            }
            match rx.recv_timeout(timeout) {
                Ok(result) => {
                    let gate = self.arbitration();
                    let ticket = gate.ticket.as_ref().expect("Unconsumed original result");
                    let outcome = (result, ticket.stop, ticket.charged);
                    drop(gate);
                    if let Some(payload) = observer_panic {
                        std::panic::resume_unwind(payload);
                    }
                    return outcome;
                }
                Err(RecvTimeoutError::Disconnected) => return failed(ProbeError::Backend),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}
impl Server {
    fn take(&mut self) -> Option<Work> {
        self.pending
            .take()
            .or_else(|| self.jobs.as_ref()?.try_recv().ok())
    }
    /// Called inside the engine's playback-first gate, after actual safe idle.
    pub(super) fn take_idle(&mut self, gate: &mut Gate) -> Option<Work> {
        let work = self.take()?;
        #[cfg(test)]
        if !gate.occupied && !gate.queued {
            let ms = self.shared.idle_dispatch_ms.load(Ordering::Acquire);
            if let Some(ticket) = &mut gate.ticket {
                if ticket.phase == Phase::Pending {
                    let duration = Duration::from_millis(ms);
                    ticket.accounted = ticket.accounted.checked_sub(duration).unwrap();
                    ticket.delivery_deadline =
                        ticket.delivery_deadline.checked_sub(duration).unwrap();
                    self.shared
                        .observed_dispatch_ms
                        .fetch_add(ms, Ordering::Release);
                }
            }
        }
        gate.tick_at(Instant::now());
        if gate
            .ticket
            .as_ref()
            .is_some_and(|t| t.phase == Phase::Pending)
            && (gate.occupied || gate.queued)
        {
            self.pending = Some(work);
            return None;
        }
        if let Some(ticket) = &mut gate.ticket
            && ticket.phase == Phase::Pending
            && !gate.occupied
            && !gate.queued
            && gate.closed.is_none()
        {
            ticket.phase = Phase::Running;
        }
        Some(work)
    }
    fn finish(
        &mut self,
        work: Work,
        mut result: std::result::Result<Qualification, ProbeError>,
    ) {
        {
            let mut gate = self
                .shared
                .admission
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(ticket) = &mut gate.ticket {
                if ticket.stop == Some(Stop::Fatal) {
                    result = Err(ProbeError::Backend);
                }
                ticket.phase = Phase::Terminal;
            }
        }
        let Work {
            source,
            cancel,
            reply,
            ..
        } = work;
        drop(source);
        drop(cancel);
        let _ = reply.send(result);
    }
    pub fn service_busy(&mut self) -> bool {
        let Some(work) = self.take() else {
            return false;
        };
        let stop = {
            let mut gate = self
                .shared
                .admission
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            gate.tick_at(Instant::now());
            gate.ticket.as_ref().and_then(|t| t.stop)
        };
        if work.waiting && stop.is_none() {
            self.pending = Some(work);
            return false;
        }
        self.finish(
            work,
            Err(if stop == Some(Stop::Fatal) {
                ProbeError::Backend
            } else if stop.is_some() {
                ProbeError::Canceled
            } else {
                ProbeError::Busy
            }),
        );
        true
    }
    pub(super) fn run<A: provider::Authority + 'static>(
        &mut self,
        work: Work,
        owner: &source::Owner<A>,
    ) {
        let admitted = self
            .shared
            .admission
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ticket
            .as_ref()
            .is_some_and(|t| t.phase == Phase::Running);
        #[cfg(test)]
        if admitted {
            self.shared.running_gate.pass();
            self.shared.provider_calls.fetch_add(1, Ordering::Release);
        }
        let result = if admitted {
            owner.probe_qualified(&work.source, work.cancel.clone()).map(|mut q|{q.family=Arc::downgrade(&self.shared);q})
        } else {
            Err(ProbeError::Canceled)
        };
        if !owner.runtime_safe() {
            self.shared.unsafe_retirement.store(true, Ordering::Release);
            self.fail();
        }
        self.finish(work, result);
    }
    pub fn service<A: provider::Authority + 'static>(&mut self, owner: &source::Owner<A>) -> bool {
        let shared = self.shared.clone();
        let work = {
            let mut gate = shared.admission.lock().unwrap_or_else(|e| e.into_inner());
            self.take_idle(&mut gate)
        };
        let Some(work) = work else {
            return false;
        };
        self.run(work, owner);
        true
    }
    fn terminate(&mut self, reason: Stop) {
        let token = {
            let mut gate = self
                .shared
                .admission
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            gate.tick_at(Instant::now());
            if gate.closed.is_none() || reason == Stop::Fatal {
                gate.closed = Some(reason);
            }
            gate.ticket
                .as_mut()
                .and_then(|t| t.request(reason).then(|| t.cancel.clone()))
        };
        if let Some(token) = token {
            token.request();
        }
        if let Some(work) = self.take() {
            self.finish(
                work,
                Err(if reason == Stop::Fatal {
                    ProbeError::Backend
                } else {
                    ProbeError::Canceled
                }),
            );
        }
        self.jobs.take();
    }
    pub fn close(&mut self) {
        self.normal_close = true;
        self.terminate(Stop::Close);
    }
    pub(super) fn fail(&mut self) {
        self.terminate(Stop::Fatal);
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        if self.normal_close {
            self.terminate(Stop::Close);
        } else {
            self.terminate(Stop::Fatal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use technical::Probe as _;

    struct Wake;
    impl t::Wake for Wake {
        fn wake(&self) -> t::Result<()> {
            Ok(())
        }
    }
    impl Signal for Wake {
        fn wait(&self, _: u32) -> t::Result<bool> {
            Ok(false)
        }
    }

    #[test]
    fn cancellation_keeps_reservation_until_original_owner_reply() {
        let (client, server) = channel(Arc::new(Wake));
        // The mailbox test never opens this observation or calls a decoder.
        let source = IdentifiedSource {
            path: std::env::current_exe().unwrap(),
            path_bytes: vec![1, 0],
            path_key: vec![1],
            size: 0,
            mtime_ns: 0,
        };
        let canceled = Arc::new(AtomicBool::new(false));
        thread::scope(|scope| {
            let original = {
                let (client, source, canceled) = (client.clone(), source.clone(), canceled.clone());
                scope.spawn(move || client.probe(&source, &canceled))
            };
            let work = server
                .jobs
                .as_ref()
                .unwrap()
                .recv_timeout(Duration::from_secs(2))
                .unwrap();
            canceled.store(true, Ordering::Release);
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !work.cancel.is_requested() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "Cancellation was not relayed"
                );
                thread::yield_now();
            }
            assert!(
                !original.is_finished(),
                "Cancel flag cannot stand in for owner completion"
            );
            assert_eq!(
                client.probe(&source, &AtomicBool::new(false)),
                Err(ProbeError::Busy)
            );
            work.reply.send(Err(ProbeError::Canceled)).unwrap();
            assert_eq!(original.join().unwrap(), Err(ProbeError::Canceled));
            assert!(!client.shared.busy.load(Ordering::Acquire));
        });
    }
    fn close_at_boundary(stage: Admission) {
        let (client, mut server) = channel(Arc::new(Wake));
        let source = IdentifiedSource {
            path: std::env::current_exe().unwrap(),
            path_bytes: vec![1, 0],
            path_key: vec![1],
            size: 0,
            mtime_ns: 0,
        };
        let (entered_tx, entered_rx) = mpsc::sync_channel(1);
        let (resume_tx, resume_rx) = mpsc::sync_channel(1);
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let canceled = Arc::new(AtomicBool::new(false));
        let (c, observation, flag) = (client.clone(), source.clone(), canceled.clone());
        let caller = thread::spawn(move || {
            let result = c.probe_with(&observation, &flag, |at| {
                if at == stage {
                    entered_tx.send(()).unwrap();
                    resume_rx.recv().unwrap();
                }
            });
            done_tx.send(result).unwrap();
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        server.close();
        server.close(); // Close is idempotent with the Server still alive.
        canceled.store(true, Ordering::Release);
        resume_tx.send(()).unwrap();
        let result = done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            result,
            Err(if stage == Admission::Enqueued {
                ProbeError::Canceled
            } else {
                ProbeError::RuntimeUnavailable
            })
        );
        caller.join().unwrap();
        assert!(!client.shared.busy.load(Ordering::Acquire));
        assert!(server.jobs.is_none());
        assert_eq!(
            client.probe(&source, &AtomicBool::new(false)),
            Err(ProbeError::RuntimeUnavailable)
        );
        assert!(done_rx.try_recv().is_err(), "Only one terminal response");
    }
    #[test]
    fn close_after_initial_check_rejects_late_admission() {
        close_at_boundary(Admission::Checked);
    }
    #[test]
    fn close_after_reservation_rejects_late_enqueue() {
        close_at_boundary(Admission::Reserved);
    }
    #[test]
    fn close_after_enqueue_replies_before_shutdown_waits_for_caller() {
        close_at_boundary(Admission::Enqueued);
    }

    fn ticket(now: Instant, allowance: Duration) -> Ticket {
        Ticket {
            phase: Phase::Pending,
            stop: None,
            signaled: false,
            cancel: Default::default(),
            waiting: true,
            allowance,
            charged: Duration::ZERO,
            accounted: now,
            delivery_deadline: now + technical::PROBE_DELIVERY_GRACE,
        }
    }
    fn observation() -> IdentifiedSource {
        IdentifiedSource {
            path: std::env::current_exe().unwrap(),
            path_bytes: vec![1, 0],
            path_key: vec![1],
            size: 0,
            mtime_ns: 0,
        }
    }
    #[test]
    fn ir_recovery_contention_clock_excludes_idle_and_accumulates_across_tickets() {
        let start = Instant::now();
        let mut remaining = technical::PLAYBACK_CONTENTION_GRACE;
        for index in 0..10_000 {
            let now = start + Duration::from_millis(index * 3);
            let mut t = ticket(now, remaining);
            t.tick(now + Duration::from_millis(3), false);
            assert_eq!(t.phase, Phase::Pending);
            assert_eq!(t.charged, Duration::ZERO);
            remaining = remaining.saturating_sub(t.charged);
        }
        assert_eq!(remaining, Duration::from_secs(2));
        for (ms, expected) in [
            (700, Phase::Pending),
            (1299, Phase::Pending),
            (1, Phase::Retiring),
        ] {
            let mut t = ticket(start, remaining);
            t.tick(start + Duration::from_millis(ms), true);
            assert_eq!(t.phase, expected);
            remaining = remaining.saturating_sub(t.charged);
        }
        assert_eq!(remaining, Duration::ZERO);
        let mut t = ticket(start, Duration::ZERO);
        t.tick(start, false);
        assert_eq!(
            t.phase,
            Phase::Pending,
            "Idle needs no contention allowance"
        );
        t.tick(start, true);
        assert_eq!(t.stop, Some(Stop::Contention));
    }
    #[test]
    fn ir_recovery_contention_transitions_charge_each_interval_once_and_expiry_loses_claim() {
        let start = Instant::now();
        let mut gate = Gate {
            closed: None,
            occupied: true,
            queued: false,
            ticket: Some(ticket(start, Duration::from_secs(2))),
        };
        gate.tick_at(start + Duration::from_millis(500));
        gate.occupied = false;
        gate.tick_at(start + Duration::from_secs(3));
        assert_eq!(
            gate.ticket.as_ref().unwrap().charged,
            Duration::from_millis(500)
        );
        gate.queued = true;
        gate.tick_at(start + Duration::from_millis(4499));
        assert_eq!(gate.ticket.as_ref().unwrap().phase, Phase::Pending);
        gate.tick_at(start + Duration::from_millis(4500));
        assert_eq!(gate.ticket.as_ref().unwrap().stop, Some(Stop::Contention));
        gate.tick_at(start + Duration::from_millis(4501));
        assert_eq!(
            gate.ticket.as_ref().unwrap().charged,
            Duration::from_secs(2)
        );
    }
    #[test]
    fn ir_recovery_lost_delivery_is_distinct_and_keeps_permit_until_original_ack() {
        let (client, mut server) = channel(Arc::new(Wake));
        let source = observation();
        let (tx, rx) = mpsc::sync_channel(8);
        let c = client.clone();
        let caller = thread::spawn(move || {
            let mut remaining = technical::PLAYBACK_CONTENTION_GRACE;
            let result = c.probe_when_available(
                &source,
                &AtomicBool::new(false),
                &mut remaining,
                &mut |phase| {
                    tx.send(phase).unwrap();
                },
            );
            (result, remaining)
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            ProbePhase::Waiting
        );
        let work = server
            .jobs
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        server.pending = Some(work);
        client
            .arbitration()
            .ticket
            .as_mut()
            .unwrap()
            .delivery_deadline = Instant::now();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            ProbePhase::Retiring(ProbeStopReason::DeliveryUnavailable)
        );
        assert!(!caller.is_finished());
        assert!(client.shared.busy.load(Ordering::Acquire));
        assert_eq!(
            client.probe(&observation(), &AtomicBool::new(false)),
            Err(ProbeError::Busy)
        );
        assert!(server.service_busy());
        let (result, remaining) = caller.join().unwrap();
        assert!(matches!(
            result,
            Ok(Availability::Deferred(ProbeStopReason::DeliveryUnavailable))
        ));
        assert_eq!(remaining, technical::PLAYBACK_CONTENTION_GRACE);
        assert!(!client.shared.busy.load(Ordering::Acquire));
        server.close();
    }
    #[test]
    fn ir_recovery_pending_cancel_close_and_fatal_have_one_truthful_original_reply() {
        let (client, mut server) = channel(Arc::new(Wake));
        let (result, stop, _) = client.call(
            &observation(),
            &AtomicBool::new(true),
            Some(technical::PLAYBACK_CONTENTION_GRACE),
            &mut |_| {},
            |_| {},
        );
        assert!(matches!(result, Err(ProbeError::Canceled)));
        assert_eq!(stop, Some(Stop::User));
        assert!(!client.shared.busy.load(Ordering::Acquire));
        server.close();
        for cause in [Stop::User, Stop::Close, Stop::Fatal] {
            let (client, mut server) = channel(Arc::new(Wake));
            let c = client.clone();
            let (tx, rx) = mpsc::sync_channel(4);
            let caller = thread::spawn(move || {
                let mut remaining = technical::PLAYBACK_CONTENTION_GRACE;
                c.probe_when_available(
                    &observation(),
                    &AtomicBool::new(false),
                    &mut remaining,
                    &mut |phase| {
                        let _ = tx.try_send(phase);
                    },
                )
            });
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
            {
                let mut gate = client.arbitration();
                assert!(gate.ticket.as_mut().unwrap().request(cause));
                assert_eq!(gate.ticket.as_ref().unwrap().phase, Phase::Retiring);
            }
            assert!(server.service_busy());
            let result = caller.join().unwrap();
            assert!(match cause {
                Stop::User => matches!(result, Ok(Availability::UserCancelled)),
                Stop::Close => matches!(result, Ok(Availability::EngineClosing)),
                Stop::Fatal => matches!(result, Err(ProbeError::Backend)),
                _ => unreachable!(),
            });
            assert!(!server.service_busy());
            server.close();
        }
    }
    #[test]
    fn ir_recovery_running_ignores_grace_but_close_cancels_original_and_real_error_wins() {
        let (client, mut server) = channel(Arc::new(Wake));
        let c = client.clone();
        let (tx, rx) = mpsc::sync_channel(4);
        let caller = thread::spawn(move || {
            let mut remaining = technical::PLAYBACK_CONTENTION_GRACE;
            c.probe_when_available(
                &observation(),
                &AtomicBool::new(false),
                &mut remaining,
                &mut |phase| {
                    let _ = tx.try_send(phase);
                },
            )
        });
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let work = {
            let mut gate = client.arbitration();
            server.take_idle(&mut gate).unwrap()
        };
        {
            let mut gate = client.arbitration();
            let t = gate.ticket.as_mut().unwrap();
            assert_eq!(t.phase, Phase::Running);
            t.tick(Instant::now() + Duration::from_secs(100), true);
            assert_eq!(t.stop, None);
            assert!(
                !t.request(Stop::Delivery),
                "A failed late wake cannot defer Running"
            );
            assert!(!t.request(Stop::Contention));
        }
        client.seal(false).unwrap().request();
        assert!(work.cancel.is_requested());
        assert!(!caller.is_finished());
        server.finish(work, Err(ProbeError::Io));
        assert!(matches!(caller.join().unwrap(), Err(ProbeError::Io)));
        server.close();
    }

    #[test]
    fn ir_recovery_late_poll_selects_earliest_deadline_and_only_charges_until_it() {
        let start = Instant::now();
        for (idle_ms, reason, charged_ms) in [
            (4000, Stop::Delivery, 1000),
            (2000, Stop::Contention, 2000),
            (3000, Stop::Contention, 2000),
        ] {
            let mut t = ticket(start, technical::PLAYBACK_CONTENTION_GRACE);
            t.tick(start + Duration::from_millis(idle_ms), false);
            t.tick(start + Duration::from_secs(7), true);
            assert_eq!(t.stop, Some(reason));
            assert_eq!(t.charged, Duration::from_millis(charged_ms));
            assert_eq!(t.phase, Phase::Retiring);
        }
    }

    #[test]
    fn ir_recovery_unexpected_server_drop_is_backend_and_never_user_cancel() {
        let (client, server) = channel(Arc::new(Wake));
        let c = client.clone();
        let (tx, rx) = mpsc::sync_channel(4);
        let caller = thread::spawn(move || {
            let mut remaining = technical::PLAYBACK_CONTENTION_GRACE;
            c.probe_when_available(
                &observation(),
                &AtomicBool::new(false),
                &mut remaining,
                &mut |phase| {
                    let _ = tx.try_send(phase);
                },
            )
        });
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        drop(server);
        assert!(matches!(caller.join().unwrap(), Err(ProbeError::Backend)));
        assert!(client.arbitration().closed());
    }

    #[test]
    fn ir_recovery_observer_panic_drains_original_work_before_resuming_unwind() {
        let (client, mut server) = channel(Arc::new(Wake));
        let c = client.clone();
        let caller = thread::spawn(move || {
            let mut remaining = technical::PLAYBACK_CONTENTION_GRACE;
            c.probe_when_available(
                &observation(),
                &AtomicBool::new(false),
                &mut remaining,
                &mut |_| panic!("Injected probe observer failure"),
            )
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if client
                .arbitration()
                .ticket
                .as_ref()
                .is_some_and(|t| t.stop == Some(Stop::Fatal))
            {
                break;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(!caller.is_finished());
        assert!(client.shared.busy.load(Ordering::Acquire));
        assert_eq!(
            client.probe(&observation(), &AtomicBool::new(false)),
            Err(ProbeError::Busy)
        );
        assert!(server.service_busy());
        assert!(caller.join().is_err());
        assert!(!client.shared.busy.load(Ordering::Acquire));
        assert!(!server.service_busy());
        server.close();
    }
}
