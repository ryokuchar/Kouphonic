//! GPL-3.0-only. Preallocated deterministic Float32 capture; no COM/native output.
use super::*;
use std::sync::{Condvar, atomic::AtomicUsize};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Normal,
    ForceF64,
    Endpoint,
    Period,
    Buffer,
    Encoding,
    WriteFail,
    StartFail,
    CloseFail,
    Hold,
    BarrierHold,
}
#[derive(Default)]
struct Signal {
    flag: Mutex<bool>,
    changed: Condvar,
}
impl t::Wake for Signal {
    fn wake(&self) -> t::Result<()> {
        *self.flag.lock().unwrap() = true;
        self.changed.notify_all();
        Ok(())
    }
}
impl s::Signal for Signal {
    fn wait(&self, ms: u32) -> t::Result<bool> {
        let mut v = self.flag.lock().unwrap();
        if !*v {
            v = self
                .changed
                .wait_timeout(v, Duration::from_millis(u64::from(ms)))
                .unwrap()
                .0;
        }
        let ready = *v;
        *v = false;
        Ok(ready)
    }
}
pub(super) fn signals() -> s::Signals {
    s::Signals {
        decoder: Arc::new(Signal::default()),
        output: Arc::new(Signal::default()),
    }
}
pub(super) struct Trace {
    pub sessions: Mutex<Vec<Arc<Mutex<Stats>>>>,
    pub freeze: AtomicBool,
    pub barrier_seen: AtomicBool,
    pub service_wait_ms: AtomicUsize,
    pub capture_samples: AtomicUsize,
    mode: Mode,
    active: AtomicUsize,
}
impl Trace {
    pub fn new(mode: Mode) -> Self {
        Self {
            sessions: Mutex::new(Vec::with_capacity(4)),
            freeze: AtomicBool::new(false),
            barrier_seen: AtomicBool::new(false),
            service_wait_ms: AtomicUsize::new(1),
            capture_samples: AtomicUsize::new(65536),
            mode,
            active: AtomicUsize::new(0),
        }
    }
}
pub(super) struct Stats {
    pub input_spec: pcm::StreamSpec,
    pub decision: policy::Decision,
    pub resources: Option<(t::Limits, usize)>,
    pub samples: Vec<f32>,
    pub pre_eq: Vec<f32>,
    pub pre_eq_f64: Vec<f64>,
    pub pre_eq_spans: Vec<(pcm::BlockMeta, usize, usize)>,
    pub capture_failure: Option<(&'static str, usize, usize)>,
    pub render_error: Option<t::Error>,
    pub starts: usize,
    pub closes: usize,
    pub halts: usize,
    pub submitted: u64,
    pub consumed: u64,
    pub render_calls: u64,
    pub render_allocations: u64,
    pub render_requested_bytes: u64,
    pub first_write: u64,
    pub first_start: u64,
    pub first_refill: u64,
    sequence: u64,
    started: bool,
}
pub(super) struct Factory {
    pub trace: Arc<Trace>,
    pub generation: u64,
}
pub(super) struct Device {
    trace: Arc<Trace>,
    stats: Arc<Mutex<Stats>>,
    owner: thread::ThreadId,
    buffer: usize,
}
impl Device {
    fn check(&self) {
        assert_eq!(self.owner, thread::current().id());
    }
}
impl t::Device for Device {
    fn test_pre_eq(
        &mut self,
        meta: pcm::BlockMeta,
        offset: usize,
        frames: usize,
        samples: pcm::PreparedView<'_>,
    ) {
        self.check();
        if let pcm::PreparedView::F32(samples) = samples {
            let mut st = self.stats.lock().unwrap();
            let len = st.pre_eq.len();
            let end = len + frames * 2;
            assert_eq!(meta.layout.channels(), 2);
            if end > st.pre_eq.capacity() {
                st.capture_failure = Some(("pre-EQ samples", end, st.pre_eq.capacity()));
                return;
            }
            if st.pre_eq_spans.len() == st.pre_eq_spans.capacity() {
                st.capture_failure = Some((
                    "pre-EQ spans",
                    st.pre_eq_spans.len() + 1,
                    st.pre_eq_spans.capacity(),
                ));
                return;
            }
            st.pre_eq.resize(end, 0.0);
            samples
                .copy_interleaved_range(offset, frames, &mut st.pre_eq[len..end])
                .unwrap();
            st.pre_eq_spans.push((meta, offset, frames));
        }
        if let pcm::PreparedView::F64(samples) = samples {
            let mut st = self.stats.lock().unwrap();
            let len = st.pre_eq_f64.len();
            let end = len + frames * 2;
            assert_eq!(meta.layout.channels(), 2);
            if end > st.pre_eq_f64.capacity() {
                st.capture_failure = Some(("pre-EQ F64 samples", end, st.pre_eq_f64.capacity()));
                return;
            }
            if st.pre_eq_spans.len() == st.pre_eq_spans.capacity() {
                st.capture_failure = Some((
                    "pre-EQ F64 spans",
                    st.pre_eq_spans.len() + 1,
                    st.pre_eq_spans.capacity(),
                ));
                return;
            }
            st.pre_eq_f64.resize(end, 0.0);
            samples
                .copy_interleaved_range(offset, frames, &mut st.pre_eq_f64[len..end])
                .unwrap();
            st.pre_eq_spans.push((meta, offset, frames));
        }
    }
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        self.check();
        Ok((self.stats.lock().unwrap().consumed, 48000))
    }
    fn write(&mut self, n: usize, bytes: &[u8]) -> t::Result<()> {
        self.check();
        if self.trace.mode == Mode::WriteFail {
            return Err(t::Error::WriteFailed);
        }
        let mut st = self.stats.lock().unwrap();
        assert_eq!(bytes.len(), n * 8);
        assert!(st.submitted - st.consumed + n as u64 <= self.buffer as u64);
        if st.capture_failure.is_some() {
            return Err(t::Error::WriteFailed);
        }
        let required = st.samples.len() + n * 2;
        if required > st.samples.capacity() {
            st.capture_failure = Some(("output samples", required, st.samples.capacity()));
            return Err(t::Error::WriteFailed);
        }
        st.sequence += 1;
        if st.first_write == 0 {
            st.first_write = st.sequence
        }
        for b in bytes.chunks_exact(4) {
            st.samples.push(f32::from_le_bytes(b.try_into().unwrap()));
        }
        st.submitted += n as u64;
        Ok(())
    }
    fn halt(&mut self) -> t::Result<()> {
        self.check();
        let mut st = self.stats.lock().unwrap();
        st.halts += 1;
        st.started = false;
        Ok(())
    }
}
impl s::Output for Device {
    fn test_transport_resources(&mut self, limits: t::Limits, native_bytes: usize) {
        self.check();
        let mut st = self.stats.lock().unwrap();
        assert!(st.resources.is_none());
        st.resources = Some((limits, native_bytes));
    }
    fn test_initial_dsp_permitted(&self) -> bool {
        if self.trace.mode == Mode::BarrierHold {
            self.trace.barrier_seen.store(true, Ordering::Release);
            false // Hold adoption only; I still must authenticate real Ready/cost.
        } else {
            true
        }
    }
    fn start(&mut self) -> t::Result<()> {
        self.check();
        if self.trace.mode == Mode::StartFail {
            return Err(t::Error::Device(-1));
        }
        let mut st = self.stats.lock().unwrap();
        st.sequence += 1;
        st.first_start = st.sequence;
        st.starts += 1;
        st.started = true;
        Ok(())
    }
    fn available(&mut self) -> t::Result<usize> {
        self.check();
        let st = self.stats.lock().unwrap();
        Ok(self.buffer - (st.submitted - st.consumed) as usize)
    }
    fn wait(&mut self, _ms: u32) -> t::Result<bool> {
        self.check();
        thread::sleep(Duration::from_millis(
            self.trace.service_wait_ms.load(Ordering::Acquire) as u64,
        ));
        let mut st = self.stats.lock().unwrap();
        if st.started && !self.trace.freeze.load(Ordering::Acquire) {
            st.consumed = (st.consumed + 480).min(st.submitted);
            if self.trace.mode == Mode::Hold && st.consumed >= 480 {
                self.trace.freeze.store(true, Ordering::Release);
            }
        }
        Ok(true)
    }
    fn close(self) -> t::Result<()> {
        self.check();
        self.stats.lock().unwrap().closes += 1;
        assert_eq!(self.trace.active.fetch_sub(1, Ordering::AcqRel), 1);
        if self.trace.mode == Mode::CloseFail {
            Err(t::Error::Device(-2))
        } else {
            Ok(())
        }
    }
    fn test_startup_observe(&mut self, observation: s::StartupObservation) {
        match observation {
            s::StartupObservation::RenderBegin { .. } => {
                crate::performance_support::begin_interval()
            }
            s::StartupObservation::RenderEnd { error, .. } => {
                let (calls, bytes) = crate::performance_support::end_interval();
                let mut st = self.stats.lock().unwrap();
                st.render_error = error;
                st.render_calls += 1;
                st.render_allocations += calls;
                st.render_requested_bytes += bytes;
            }
            s::StartupObservation::FirstRefill => {
                let mut st = self.stats.lock().unwrap();
                st.sequence += 1;
                if st.first_refill == 0 {
                    st.first_refill = st.sequence
                }
            }
            _ => {}
        }
    }
}
impl s::OutputFactory for Factory {
    type Device = Device;
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: settings::audio::AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<Device>, s::OpenFailure> {
        if cancel.requested() {
            return Err(s::OpenFailure {
                primary: s::Fault::Transport(t::Error::Canceled),
                cleanup: None,
                close: None,
            });
        }
        let mode = self.trace.mode;
        let tuple = policy::Tuple::new(
            48000,
            3,
            if mode == Mode::Encoding {
                pcm::Encoding::Float64
            } else {
                pcm::Encoding::Float32
            },
            policy::HeaderForm::Extensible,
        )
        .unwrap();
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: if mode == Mode::Endpoint {
                    "unmatched deterministic endpoint"
                } else {
                    admission::REVIEWED_ENDPOINT
                }
                .into(),
                generation: self.generation,
            },
            policy::Source {
                rate: spec.rate,
                layout: spec.layout,
                native: spec.native,
            },
            settings.config.negotiation().unwrap().1,
            tuple.wire(),
        )
        .unwrap();
        let st = Arc::new(Mutex::new(Stats {
            input_spec: spec,
            decision: decision.clone(),
            resources: None,
            samples: Vec::with_capacity(self.trace.capture_samples.load(Ordering::Acquire)),
            pre_eq: Vec::with_capacity(self.trace.capture_samples.load(Ordering::Acquire)),
            pre_eq_f64: Vec::with_capacity(
                if decision.processing_precision == pcm::Precision::F64 {
                    self.trace.capture_samples.load(Ordering::Acquire)
                } else {
                    0
                },
            ),
            pre_eq_spans: Vec::with_capacity(8192),
            capture_failure: None,
            render_error: None,
            starts: 0,
            closes: 0,
            halts: 0,
            submitted: 0,
            consumed: 0,
            render_calls: 0,
            render_allocations: 0,
            render_requested_bytes: 0,
            first_write: 0,
            first_start: 0,
            first_refill: 0,
            sequence: 0,
            started: false,
        }));
        assert_eq!(self.trace.active.fetch_add(1, Ordering::AcqRel), 0);
        self.trace.sessions.lock().unwrap().push(st.clone());
        let buffer = if mode == Mode::Buffer { 1920 } else { 2400 };
        Ok(s::Opened {
            device: Device {
                trace: self.trace,
                stats: st,
                owner: thread::current().id(),
                buffer,
            },
            decision,
            buffer_frames: buffer,
            period_frames: if mode == Mode::Period { 240 } else { 480 },
        })
    }
}
