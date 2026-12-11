//! GPL-3.0-only. Per-Application qualitative startup scenario; cfg(test) only.
//! No global selector, fabricated Ready, timing budget or production capability.
use crate::{
    eq_contract as c, pcm,
    playback::{output_policy, session, typed_transport as t},
};
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

pub(crate) const ACTUAL_READY: u64 = 1;
pub(crate) const COMPLETION_HELD: u64 = 2;
pub(crate) const PUBLICATION_HELD: u64 = 4;
pub(crate) const SUBMITTED: u64 = 8;
pub(crate) const COMPILER_CLOSED: u64 = 16;
pub(crate) const STALE_ACK_REFUSED: u64 = 32;
pub(crate) const BARRIER: usize = 0;
pub(crate) const WRITE: usize = 1;
pub(crate) const START: usize = 2;
pub(crate) const REFILL: usize = 3;
pub(crate) const HALT: usize = 4;
pub(crate) const CLOSE: usize = 5;
#[path = "eq_normal_native_trace_20261023.rs"]
mod native_trace;
use native_trace::NativeTrace;
const OUTPUTS: usize = 4;
pub(crate) struct OpenFacts {
    pub epoch: u64,
    pub endpoint: String,
    pub tuple: output_policy::Tuple,
    pub input_native: pcm::NativeSample,
    pub period: usize,
    pub buffer: usize,
    pub owner: std::thread::ThreadId,
}
pub(crate) struct OutputTrace {
    pub sequence: AtomicU64,
    pub first: [AtomicU64; 6],
    pub calls: [AtomicU64; 6],
    pub accepted_frames: AtomicU64,
    pub first_write_frames: AtomicU64,
    pub last_write_sequence: AtomicU64,
    pub first_refill_write_sequence: AtomicU64,
    pub nonzero: AtomicBool,
    pub write_failed: AtomicBool,
    pub start_failed: AtomicBool,
    pub close_failed: AtomicBool,
}
impl OutputTrace {
    fn new() -> Self {
        Self {
            sequence: AtomicU64::new(0),
            first: std::array::from_fn(|_| AtomicU64::new(0)),
            calls: std::array::from_fn(|_| AtomicU64::new(0)),
            accepted_frames: AtomicU64::new(0),
            first_write_frames: AtomicU64::new(0),
            last_write_sequence: AtomicU64::new(0),
            first_refill_write_sequence: AtomicU64::new(0),
            nonzero: AtomicBool::new(false),
            write_failed: AtomicBool::new(false),
            start_failed: AtomicBool::new(false),
            close_failed: AtomicBool::new(false),
        }
    }
    pub fn note(&self, stage: usize) {
        let sequence = self.sequence.fetch_add(1, Ordering::AcqRel) + 1;
        self.calls[stage].fetch_add(1, Ordering::AcqRel);
        let _ =
            self.first[stage].compare_exchange(0, sequence, Ordering::AcqRel, Ordering::Acquire);
    }
    pub fn count(&self, stage: usize) -> u64 {
        self.calls[stage].load(Ordering::Acquire)
    }
}
pub(crate) struct Scenario {
    pub trace_native: AtomicBool,
    pub empirical_live: AtomicBool,
    pub hold_successor_ready: AtomicBool,
    pub overlap_arm: AtomicBool,
    pub overlap_min_revision: AtomicU64,
    pub overlap_held: AtomicBool,
    pub overlap_release: AtomicBool,
    pub overlap_timed_out: AtomicBool,
    pub overlap_entry_ns: AtomicU64,
    pub overlap_release_ns: AtomicU64,
    events: Mutex<Vec<serde_json::Value>>,
    pub prepared: Mutex<Vec<PreparedProbe>>,
    pub owner_facts: Mutex<Option<OwnerFacts>>,
    pub trace_overflow: AtomicBool,
    trace_origin: Instant,
    native_traces: Mutex<[Option<NativeTrace>; OUTPUTS]>,
    pub enabled: bool,
    pub hold_ready: AtomicBool,
    pub hold_completion: AtomicBool,
    pub hold_publication: AtomicBool,
    pub hold_adoption: AtomicBool,
    pub expected_period: AtomicU64,
    pub invalid_output_geometry: AtomicBool,
    pub refuse_next_live_save: AtomicBool,
    pub expected_endpoint: Mutex<Option<String>>,
    pub stale_key: Mutex<Option<crate::playback::device::EqEventKey>>,
    pub check_stale_ack: AtomicBool,
    pub fail_write: AtomicBool,
    pub fail_start: AtomicBool,
    pub fail_close: AtomicBool,
    pub clock_ceiling: AtomicU64,
    pub compiler_clean: AtomicBool,
    pub opens: Mutex<Vec<OpenFacts>>,
    pub bindings: Mutex<Vec<c::DspKey>>,
    pub output: [OutputTrace; OUTPUTS],
    pub seen: AtomicU64,
    signal: Mutex<u64>,
    changed: Condvar,
    wakes: Mutex<Vec<Arc<dyn session::Signal>>>,
}
impl Scenario {
    pub fn new(enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            trace_native: AtomicBool::new(false),
            empirical_live: AtomicBool::new(false),
            hold_successor_ready: AtomicBool::new(false),
            overlap_arm: AtomicBool::new(false),
            overlap_min_revision: AtomicU64::new(0),
            overlap_held: AtomicBool::new(false),
            overlap_release: AtomicBool::new(false),
            overlap_timed_out: AtomicBool::new(false),
            overlap_entry_ns: AtomicU64::new(0),
            overlap_release_ns: AtomicU64::new(0),
            events: Mutex::new(Vec::with_capacity(4096)),
            prepared: Mutex::new(Vec::with_capacity(128)),
            owner_facts: Mutex::new(None),
            trace_overflow: AtomicBool::new(false),
            trace_origin: Instant::now(),
            native_traces: Mutex::new(std::array::from_fn(|_| None)),
            enabled,
            hold_ready: AtomicBool::new(false),
            hold_completion: AtomicBool::new(false),
            hold_publication: AtomicBool::new(false),
            hold_adoption: AtomicBool::new(false),
            expected_period: AtomicU64::new(0),
            invalid_output_geometry: AtomicBool::new(false),
            refuse_next_live_save: AtomicBool::new(false),
            expected_endpoint: Mutex::new(None),
            stale_key: Mutex::new(None),
            check_stale_ack: AtomicBool::new(false),
            fail_write: AtomicBool::new(false),
            fail_start: AtomicBool::new(false),
            fail_close: AtomicBool::new(false),
            clock_ceiling: AtomicU64::new(u64::MAX),
            compiler_clean: AtomicBool::new(false),
            opens: Mutex::new(Vec::with_capacity(OUTPUTS)),
            bindings: Mutex::new(Vec::with_capacity(OUTPUTS)),
            output: std::array::from_fn(|_| OutputTrace::new()),
            seen: AtomicU64::new(0),
            signal: Mutex::new(0),
            changed: Condvar::new(),
            wakes: Mutex::new(Vec::with_capacity(OUTPUTS)),
        })
    }
    /// Read only after original output close/join. JSON allocation is off render.
    pub fn native_trace_json(&self) -> serde_json::Value {
        let traces = self.native_traces.lock().unwrap();
        serde_json::Value::Array(
            traces
                .iter()
                .enumerate()
                .filter_map(|(i, trace)| {
                    trace.as_ref().map(|trace| {
                        let mut value = trace.json(i);
                        value["output_epoch"] =
                            serde_json::json!(self.opens.lock().unwrap()[i].epoch);
                        value
                    })
                })
                .collect(),
        )
    }
    pub fn note(&self, bit: u64) {
        if self.seen.fetch_or(bit, Ordering::AcqRel) & bit == 0 {
            self.pulse();
        }
    }
    pub fn pulse(&self) {
        let mut value = self.signal.lock().unwrap();
        *value = value.wrapping_add(1);
        self.changed.notify_all();
    }
    #[track_caller]
    pub fn wait<T>(&self, get: impl FnMut() -> Option<T>) -> T {
        self.wait_with(get, || ())
    }
    #[track_caller]
    pub fn wait_with<T, D: std::fmt::Debug>(
        &self,
        mut get: impl FnMut() -> Option<T>,
        context: impl FnOnce() -> D,
    ) -> T {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(value) = get() {
                return value;
            }
            if Instant::now() >= end {
                let output = self.output.each_ref().map(|o| {
                    [BARRIER, WRITE, START, REFILL, HALT, CLOSE].map(|stage| o.count(stage))
                });
                panic!(
                    "startup observation timed out, signals={:#x}, output={output:?}, context={:?}",
                    self.seen.load(Ordering::Acquire), context()
                );
            }
            let guard = self.signal.lock().unwrap();
            drop(
                self.changed
                    .wait_timeout(guard, Duration::from_millis(50))
                    .unwrap(),
            );
        }
    }
    pub fn seen(&self, bit: u64) -> bool {
        self.seen.load(Ordering::Acquire) & bit == bit
    }
    pub fn release(&self) {
        self.hold_successor_ready.store(false, Ordering::Release);
        self.overlap_release.store(true, Ordering::Release);
        self.hold_ready.store(false, Ordering::Release);
        self.hold_completion.store(false, Ordering::Release);
        self.hold_publication.store(false, Ordering::Release);
        self.hold_adoption.store(false, Ordering::Release);
        for wake in self.wakes.lock().unwrap().iter() {
            let _ = wake.wake();
        }
        self.pulse();
    }
    pub fn keep_wake(&self, wake: Arc<dyn session::Signal>) {
        let mut wakes = self.wakes.lock().unwrap();
        assert!(wakes.len() < OUTPUTS);
        wakes.push(wake);
    }
    pub fn bind(&self, key: &c::DspKey) -> Result<(), c::DspReason> {
        let mut keys = self.bindings.lock().unwrap();
        if let Some(old) = keys
            .iter()
            .find(|k| k.identity.output_epoch == key.identity.output_epoch)
        {
            if old != key {
                return Err(c::DspReason::Stale);
            }
        } else {
            if keys.len() == OUTPUTS {
                return Err(c::DspReason::Busy);
            }
            keys.push(key.clone());
        }
        Ok(())
    }
    pub fn opened(
        &self,
        epoch: u64,
        opened: &session::Opened<impl session::Output>,
        native: pcm::NativeSample,
    ) -> usize {
        let mut opens = self.opens.lock().unwrap();
        assert!(opens.len() < OUTPUTS);
        let index = opens.len();
        opens.push(OpenFacts {
            epoch,
            endpoint: opened.decision.endpoint.id.clone(),
            tuple: opened.decision.wire.tuple(),
            input_native: native,
            period: opened.period_frames,
            buffer: opened.buffer_frames,
            owner: std::thread::current().id(),
        });
        drop(opens);
        self.pulse();
        index
    }
}

/// Wrapper is constructed/opened on the original output owner. After open,
/// observations touch fixed atomics only; no render callback enters Application.
pub(crate) struct ObservedFactory<F> {
    pub inner: F,
    pub scenario: Arc<Scenario>,
    pub epoch: u64,
}
pub(crate) struct Observed<D> {
    inner: D,
    scenario: Arc<Scenario>,
    index: usize,
    trace: Option<NativeTrace>,
}
impl<F: session::OutputFactory> session::OutputFactory for ObservedFactory<F> {
    type Device = Observed<F::Device>;
    fn successor_plan(
        previous: &output_policy::Decision,
        source: output_policy::Source,
        cancel: &kouphonic_decoder_core::Cancellation,
    ) -> session::Result<output_policy::Decision> {
        F::successor_plan(previous, source, cancel)
    }
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: crate::settings::audio::AudioSettings,
        cancel: &session::Cancellation,
    ) -> Result<session::Opened<Self::Device>, session::OpenFailure> {
        let opened = self.inner.open(spec, settings, cancel)?;
        let index = self.scenario.opened(self.epoch, &opened, spec.native);
        Ok(session::Opened {
            decision: opened.decision,
            period_frames: opened.period_frames,
            buffer_frames: opened.buffer_frames,
            device: Observed {
                trace: self
                    .scenario
                    .trace_native
                    .load(Ordering::Acquire)
                    .then(|| NativeTrace::new(self.scenario.trace_origin)),
                inner: opened.device,
                scenario: self.scenario,
                index,
            },
        })
    }
}
impl<D: session::Output> t::Device for Observed<D> {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        let begin = Instant::now();
        let result = self.inner.clock();
        if let Some(trace) = &mut self.trace {
            let (ticks, frequency) = result.as_ref().copied().unwrap_or((0, 0));
            trace.push(
                "clock",
                begin,
                Instant::now(),
                result.is_ok(),
                [ticks, frequency, 0, 0, 0, 0],
            );
        }
        result
    }
    fn write(&mut self, n: usize, bytes: &[u8]) -> t::Result<()> {
        let begin = Instant::now();
        let trace = &self.scenario.output[self.index];
        if self.scenario.fail_write.load(Ordering::Acquire) {
            trace.write_failed.store(true, Ordering::Release);
            if let Some(trace) = &mut self.trace {
                trace.push(
                    "write_injected_failure",
                    begin,
                    Instant::now(),
                    false,
                    [n as u64, bytes.len() as u64, 0, 0, 0, 0],
                );
            }
            return Err(t::Error::WriteFailed);
        }
        let result = self.inner.write(n, bytes);
        if let Some(trace) = &mut self.trace {
            trace.push(
                "write",
                begin,
                Instant::now(),
                result.is_ok(),
                [n as u64, bytes.len() as u64, 0, 0, 0, 0],
            );
        }
        if let Err(error) = result {
            trace.write_failed.store(true, Ordering::Release);
            return Err(error);
        }
        // Only finite first writes are inspected for the silent witness.
        if trace.count(WRITE) < 2 && bytes.iter().any(|b| *b != 0) {
            trace.nonzero.store(true, Ordering::Release);
        }
        trace.accepted_frames.fetch_add(n as u64, Ordering::AcqRel);
        let _ = trace.first_write_frames.compare_exchange(
            0,
            n as u64,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        trace.note(WRITE);
        trace
            .last_write_sequence
            .store(trace.sequence.load(Ordering::Acquire), Ordering::Release);
        Ok(())
    }
    fn halt(&mut self) -> t::Result<()> {
        let begin = Instant::now();
        let result = self.inner.halt();
        if let Some(trace) = &mut self.trace {
            trace.push("halt", begin, Instant::now(), result.is_ok(), [0; 6]);
        }
        self.scenario.output[self.index].note(HALT);
        result
    }
}
impl<D: session::Output> session::Output for Observed<D> {
    fn test_initial_dsp_permitted(&self) -> bool {
        !self.scenario.hold_adoption.load(Ordering::Acquire)
    }
    fn test_startup_observe(&mut self, stage: session::StartupObservation) {
        let now = Instant::now();
        if let Some(trace) = &mut self.trace {
            match stage {
                session::StartupObservation::RenderBegin { frames, initial } => trace.push(
                    "render_begin",
                    now,
                    now,
                    true,
                    [frames as u64, initial as u64],
                ),
                session::StartupObservation::RenderEnd {
                    frames,
                    initial,
                    successful,
                    revision,
                    guard,
                    fade,
                    scalar_revision,
                    scalar_frames,
                    unfinished_topology,
                    submitted,
                    consumed,
                    ..
                } => trace.push(
                    "render_end",
                    now,
                    now,
                    successful,
                    [
                        frames as u64,
                        initial as u64,
                        revision,
                        guard as u64,
                        fade as u64,
                        scalar_revision,
                        scalar_frames as u64,
                        unfinished_topology as u64,
                        submitted,
                        consumed,
                    ],
                ),
                session::StartupObservation::ClockCursor {
                    cursor,
                    submitted,
                    consumed,
                    origin,
                    content,
                    silence,
                    starvation,
                    padding,
                } => {
                    let id = cursor.identity;
                    let (ticks, frequency) = origin.unwrap_or((0, 0));
                    trace.push(
                        "cursor",
                        now,
                        now,
                        true,
                        [
                            cursor.physical_frame,
                            cursor.output_frame,
                            cursor.source_frame,
                            id.map_or(0, |i| i.source_generation),
                            id.map_or(0, |i| i.session),
                            id.map_or(0, |i| i.output_epoch),
                            consumed,
                            submitted,
                            ticks,
                            frequency,
                            cursor.ended as u64,
                            content,
                            silence,
                            starvation,
                            padding,
                        ],
                    );
                }
                session::StartupObservation::BarrierPassed => {
                    trace.push("barrier", now, now, true, [0; 0])
                }
                session::StartupObservation::FirstRefill => {
                    trace.push("refill_complete", now, now, true, [0; 0])
                }
            }
        }
        // Explicit N4-only artificial inter-service delay, never a normal sample.
        if let session::StartupObservation::RenderEnd {
            successful: true,
            revision,
            guard,
            fade,
            unfinished_topology: true,
            ..
        } = stage
            && revision > self.scenario.overlap_min_revision.load(Ordering::Acquire)
            && guard + fade > 0
            && self.scenario.overlap_arm.swap(false, Ordering::AcqRel)
        {
            let s = &self.scenario;
            s.overlap_entry_ns.store(s.ns(now), Ordering::Release);
            s.overlap_held.store(true, Ordering::Release);
            s.pulse();
            let guard = s.signal.lock().unwrap();
            let (wait_guard, timeout) = s
                .changed
                .wait_timeout_while(guard, Duration::from_secs(5), |_| {
                    !s.overlap_release.load(Ordering::Acquire)
                })
                .unwrap();
            drop(wait_guard);
            s.overlap_timed_out
                .store(timeout.timed_out(), Ordering::Release);
            s.overlap_release_ns
                .store(s.ns(Instant::now()), Ordering::Release);
        }
        if matches!(stage, session::StartupObservation::FirstRefill) {
            let trace = &self.scenario.output[self.index];
            let _ = trace.first_refill_write_sequence.compare_exchange(
                0,
                trace.last_write_sequence.load(Ordering::Acquire),
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
        self.scenario.output[self.index].note(match stage {
            session::StartupObservation::BarrierPassed => BARRIER,
            session::StartupObservation::FirstRefill => REFILL,
            _ => return,
        });
    }
    fn start(&mut self) -> t::Result<()> {
        let trace = &self.scenario.output[self.index];
        if self.scenario.fail_start.load(Ordering::Acquire) {
            trace.start_failed.store(true, Ordering::Release);
            return Err(t::Error::Device(-711));
        }
        let begin = Instant::now();
        let result = self.inner.start();
        if let Some(trace) = &mut self.trace {
            trace.push("start", begin, Instant::now(), result.is_ok(), [0; 6]);
        }
        if result.is_ok() {
            trace.note(START);
        } else {
            trace.start_failed.store(true, Ordering::Release);
        }
        result
    }
    fn available(&mut self) -> t::Result<usize> {
        let begin = Instant::now();
        let result = self.inner.available();
        if let Some(trace) = &mut self.trace {
            trace.push(
                "available",
                begin,
                Instant::now(),
                result.is_ok(),
                [result.as_ref().copied().unwrap_or(0) as u64, 0, 0, 0, 0, 0],
            );
        }
        result
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        let begin = Instant::now();
        let result = self.inner.wait(ms);
        if let Some(trace) = &mut self.trace {
            trace.push(
                "wait",
                begin,
                Instant::now(),
                result.is_ok(),
                [
                    ms as u64,
                    result.as_ref().copied().unwrap_or(false) as u64,
                    0,
                    0,
                    0,
                    0,
                ],
            );
        }
        result
    }
    fn close(mut self) -> t::Result<()> {
        let begin = Instant::now();
        let result = self.inner.close();
        if let Some(mut trace) = self.trace.take() {
            trace.push("close", begin, Instant::now(), result.is_ok(), [0; 6]);
            // After native close only; never a render mutex or streaming dump.
            self.scenario.native_traces.lock().unwrap()[self.index] = Some(trace);
        }
        let trace = &self.scenario.output[self.index];
        trace.note(CLOSE);
        let result = if result.is_ok() && self.scenario.fail_close.load(Ordering::Acquire) {
            Err(t::Error::Device(-712))
        } else {
            result
        };
        trace.close_failed.store(result.is_err(), Ordering::Release);
        result
    }
}

#[path = "eq_normal_scenario_records_20261023.rs"]
mod normal_records;
pub(crate) use normal_records::{OwnerFacts, PreparedProbe};
