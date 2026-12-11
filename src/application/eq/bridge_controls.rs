//! Actual Application/provider/worker/facade bridge controls; generated PCM only.
//! Deterministic clock/output adapters establish software behavior, no device claim.
use super::*;
use crate::playback::{output_policy as policy, session as s, typed_transport as t};
use crate::test_support::Sandbox;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    sync::{Condvar, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Event {
    PrepareQueued,
    Prepared,
    PayloadPublished,
    CommitQueued,
    CommitCompleted,
    CommitFailed,
    DiscardQueued,
    DiscardCompleted,
    NativeAccepted,
    OutputRetired,
    WorkerReturned,
    NotificationError,
    RetirementQueued,
    RetirementReply,
    DescriptorReturned,
}
#[derive(Default)]
struct Probe {
    events: Mutex<Vec<(Event, c::OperationToken)>>,
    resources: Mutex<Vec<Weak<resource_admission::BridgeAdmission>>>,
    workers: Mutex<Vec<(c::OperationToken, WorkerIncarnation, WorkerIncarnation)>>,
    initial_worker: Mutex<Option<WorkerIncarnation>>,
    first_transaction: Mutex<Vec<c::ProcessingWriteObservation>>,
}
static PROBES: OnceLock<Mutex<BTreeMap<usize, Weak<Probe>>>> = OnceLock::new();
pub(super) fn note(shared: &Arc<Shared>, event: Event, token: c::OperationToken) {
    let probe = PROBES.get().and_then(|map| {
        map.lock()
            .unwrap()
            .get(&(Arc::as_ptr(shared) as usize))
            .and_then(Weak::upgrade)
    });
    if let Some(probe) = probe {
        let mut events = probe.events.lock().unwrap();
        assert!(
            events.len() < 128,
            "bounded bridge observation history exhausted"
        );
        events.push((event, token));
    }
}
pub(super) fn note_resource(
    shared: &Arc<Shared>,
    admission: &Arc<resource_admission::BridgeAdmission>,
) {
    if let Some(probe) = PROBES.get().and_then(|map| {
        map.lock()
            .unwrap()
            .get(&(Arc::as_ptr(shared) as usize))
            .and_then(Weak::upgrade)
    }) {
        let mut tokens = probe.resources.lock().unwrap();
        assert!(tokens.len() < 64);
        tokens.push(Arc::downgrade(admission));
    }
}
pub(super) fn note_initial_worker(shared: &Arc<Shared>, worker: WorkerIncarnation) {
    if let Some(probe) = PROBES.get().and_then(|map| {
        map.lock()
            .unwrap()
            .get(&(Arc::as_ptr(shared) as usize))
            .and_then(Weak::upgrade)
    }) {
        probe.initial_worker.lock().unwrap().get_or_insert(worker);
    }
}
// Observe only A's fully authenticated successful-write join. Keep the first
// transaction's exact original receipts, independently of the latest UI view.
pub(super) fn note_processing_write(
    shared: &Arc<Shared>,
    observation: c::ProcessingWriteObservation,
) {
    if let Some(probe) = PROBES.get().and_then(|map| {
        map.lock()
            .unwrap()
            .get(&(Arc::as_ptr(shared) as usize))
            .and_then(Weak::upgrade)
    }) {
        let mut receipts = probe.first_transaction.lock().unwrap();
        if receipts.first().is_none_or(|first| {
            first.content().transaction() == observation.content().transaction()
        }) {
            assert!(receipts.len() < 9, "bounded first transaction regions");
            receipts.push(observation);
        }
    }
}
pub(super) fn note_workers(
    shared: &Arc<Shared>,
    token: c::OperationToken,
    previous: WorkerIncarnation,
    replacement: WorkerIncarnation,
) {
    if let Some(probe) = PROBES.get().and_then(|map| {
        map.lock()
            .unwrap()
            .get(&(Arc::as_ptr(shared) as usize))
            .and_then(Weak::upgrade)
    }) {
        let mut workers = probe.workers.lock().unwrap();
        assert!(workers.len() < 64);
        workers.push((token, previous, replacement));
    }
}
impl Probe {
    fn count(&self, event: Event) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.0 == event)
            .count()
    }
}
#[derive(Default)]
struct Signal {
    pending: Mutex<bool>,
    ready: Condvar,
    notification_failure: Option<Arc<AtomicBool>>,
}
impl t::Wake for Signal {
    fn wake(&self) -> t::Result<()> {
        *self.pending.lock().unwrap() = true;
        self.ready.notify_one();
        // The original event is delivered, but its accepted-send notification
        // reports failure once. This never removes or replays a queued request.
        if thread::current().name() == Some("kouphonic-application")
            && self
                .notification_failure
                .as_ref()
                .is_some_and(|fail| fail.swap(false, Ordering::SeqCst))
        {
            return Err(t::Error::Device(-9001));
        }
        Ok(())
    }
}
impl s::Signal for Signal {
    fn wait(&self, ms: u32) -> t::Result<bool> {
        let guard = self.pending.lock().unwrap();
        let (mut guard, _) = self
            .ready
            .wait_timeout_while(guard, Duration::from_millis(u64::from(ms)), |p| !*p)
            .unwrap();
        let signaled = *guard;
        *guard = false;
        Ok(signaled)
    }
}
#[derive(Clone)]
struct FirstWrite {
    physical_start: u64,
    frames: usize,
    started: bool,
    pcm32: Vec<i32>,
}
struct Gate {
    allow: AtomicBool,
    credit: AtomicU64,
    writes: AtomicU64,
    frames: AtomicU64,
    opens: AtomicU64,
    closes: AtomicU64,
    last_sample: std::sync::atomic::AtomicI32,
    notification_failure: Arc<AtomicBool>,
    reference: Mutex<Option<(i32, i64)>>,
    reference_samples: AtomicU64,
    float_output: AtomicBool,
    float_reference: Mutex<Option<f32>>,
    float_reference_samples: AtomicU64,
    pause_write: Mutex<bool>,
    write_entered: AtomicBool,
    write_release: Condvar,
    first_write: Mutex<Option<FirstWrite>>,
    first_start: Mutex<Option<(u64, u64)>>,
    signal: Mutex<Option<Arc<dyn s::Signal>>>,
}
impl Default for Gate {
    fn default() -> Self {
        Self {
            allow: AtomicBool::new(true),
            credit: AtomicU64::new(0),
            writes: AtomicU64::new(0),
            frames: AtomicU64::new(0),
            opens: AtomicU64::new(0),
            closes: AtomicU64::new(0),
            last_sample: std::sync::atomic::AtomicI32::new(0),
            notification_failure: Arc::new(AtomicBool::new(false)),
            reference: Mutex::new(None),
            reference_samples: AtomicU64::new(0),
            float_output: AtomicBool::new(false),
            float_reference: Mutex::new(None),
            float_reference_samples: AtomicU64::new(0),
            pause_write: Mutex::new(false),
            write_entered: AtomicBool::new(false),
            write_release: Condvar::new(),
            first_write: Mutex::new(None),
            first_start: Mutex::new(None),
            signal: Mutex::new(None),
        }
    }
}
impl Gate {
    fn release_write(&self) {
        *self.pause_write.lock().unwrap() = false;
        self.write_release.notify_all();
    }
    fn pump(&self) {
        self.credit.fetch_add(480, Ordering::SeqCst);
        if let Some(s) = self.signal.lock().unwrap().as_ref() {
            let _ = s.wake();
        }
    }
}
struct OutputFactory {
    generation: u64,
    signal: Arc<dyn s::Signal>,
    gate: Arc<Gate>,
}
struct Output {
    submitted: u64,
    consumed: u64,
    started: bool,
    signal: Arc<dyn s::Signal>,
    gate: Arc<Gate>,
    owner: thread::ThreadId,
}
impl Output {
    fn check(&self) {
        assert_eq!(self.owner, thread::current().id());
    }
    fn consume(&mut self) {
        if self.started && self.gate.allow.load(Ordering::SeqCst) {
            let credit = self.gate.credit.swap(0, Ordering::SeqCst);
            self.consumed = self.submitted.min(self.consumed.saturating_add(credit));
        }
    }
}
impl t::Device for Output {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        self.check();
        self.consume();
        Ok((self.consumed, 48000))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> t::Result<()> {
        self.check();
        self.gate.write_entered.store(true, Ordering::SeqCst);
        let mut held = self.gate.pause_write.lock().unwrap();
        while *held {
            held = self.gate.write_release.wait(held).unwrap();
        }
        drop(held);
        assert_eq!(bytes.len(), frames * 8);
        assert!(self.submitted - self.consumed + frames as u64 <= 2400);
        self.submitted += frames as u64;
        self.gate.frames.fetch_add(frames as u64, Ordering::SeqCst);
        self.gate.writes.fetch_add(1, Ordering::SeqCst);
        if let Some((expected, tolerance)) = *self.gate.reference.lock().unwrap() {
            for sample in bytes.chunks_exact(4) {
                let actual = i32::from_le_bytes(sample.try_into().unwrap());
                assert!(
                    (i64::from(actual) - i64::from(expected)).abs() <= tolerance,
                    "native PCM32 differs from independent once-only scalar/master reference: actual={actual}, expected={expected}, tolerance={tolerance}"
                );
            }
            self.gate
                .reference_samples
                .fetch_add((frames * 2) as u64, Ordering::SeqCst);
        }
        if let Some(expected) = *self.gate.float_reference.lock().unwrap() {
            assert!(self.gate.float_output.load(Ordering::SeqCst));
            for sample in bytes.chunks_exact(4) {
                let actual = f32::from_le_bytes(sample.try_into().unwrap());
                assert!(
                    actual.is_finite() && (actual - expected).abs() <= 2.0 * f32::EPSILON,
                    "Float32 native content differs from independent once-only source/master reference: actual={actual}, expected={expected}"
                );
            }
            self.gate
                .float_reference_samples
                .fetch_add((frames * 2) as u64, Ordering::SeqCst);
        }
        // Bounded copy from the original synthetic native owner, after all
        // validation and immediately before this infallible successful return.
        // It is never reconstructed from Applied or a production packer.
        let mut first = self.gate.first_write.lock().unwrap();
        if first.is_none() {
            assert!(frames <= 2400);
            *first = Some(FirstWrite {
                physical_start: self.submitted - frames as u64,
                frames,
                started: self.started,
                pcm32: bytes
                    .chunks_exact(4)
                    .map(|sample| i32::from_le_bytes(sample.try_into().unwrap()))
                    .collect(),
            });
        }
        drop(first);
        if let Some(sample) = bytes.chunks_exact(4).last() {
            self.gate.last_sample.store(
                i32::from_le_bytes(sample.try_into().unwrap()),
                Ordering::SeqCst,
            );
        }
        Ok(())
    }
    fn halt(&mut self) -> t::Result<()> {
        self.check();
        self.started = false;
        self.consumed = self.submitted;
        Ok(())
    }
}
impl s::Output for Output {
    fn start(&mut self) -> t::Result<()> {
        self.check();
        self.gate
            .first_start
            .lock()
            .unwrap()
            .get_or_insert((self.submitted, self.gate.writes.load(Ordering::SeqCst)));
        self.started = true;
        self.signal.wake()
    }
    fn available(&mut self) -> t::Result<usize> {
        self.check();
        self.consume();
        Ok(if self.gate.allow.load(Ordering::SeqCst) {
            2400 - (self.submitted - self.consumed) as usize
        } else {
            0
        })
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        self.check();
        let signaled = self.signal.wait(ms)?;
        self.consume();
        Ok(signaled)
    }
    fn close(self) -> t::Result<()> {
        self.check();
        self.gate.closes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}
struct ExactIntegralQuery {
    endpoint: policy::EndpointKey,
    wire: policy::WireFormat,
}
impl policy::FormatQuery for ExactIntegralQuery {
    fn endpoint(&self) -> &policy::EndpointKey {
        &self.endpoint
    }
    fn exclusive_support(
        &mut self,
        wire: &policy::WireFormat,
    ) -> Result<policy::Support, policy::Fault> {
        Ok(if *wire == self.wire {
            policy::Support::Supported
        } else {
            policy::Support::Unsupported
        })
    }
}
impl s::OutputFactory for OutputFactory {
    type Device = Output;
    fn open(
        self,
        spec: crate::pcm::StreamSpec,
        settings: crate::settings::audio::AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<Output>, s::OpenFailure> {
        let fail = |e| s::OpenFailure {
            primary: s::Fault::Transport(e),
            cleanup: None,
            close: None,
        };
        if cancel.requested() {
            return Err(fail(t::Error::Canceled));
        }
        let (mode, preferences) = settings
            .config
            .negotiation()
            .map_err(|_| fail(t::Error::Invariant))?;
        let tuple = policy::Tuple::new(
            48000,
            3,
            if self.gate.float_output.load(Ordering::SeqCst) {
                crate::pcm::Encoding::Float32
            } else {
                crate::pcm::Encoding::Pcm32
            },
            policy::HeaderForm::Extensible,
        )
        .unwrap();
        let endpoint = policy::EndpointKey {
            id: "A deterministic bridge endpoint".into(),
            generation: self.generation,
        };
        let source = policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        };
        let decision = if mode == policy::Mode::Exclusive {
            assert!(!self.gate.float_output.load(Ordering::SeqCst));
            let mut query = ExactIntegralQuery {
                endpoint: endpoint.clone(),
                wire: tuple.wire(),
            };
            let control = policy::Control::new(cancel.flag());
            let mut search = policy::Search::new(
                endpoint.clone(),
                source,
                preferences,
                policy::Budget::default(),
            )
            .unwrap();
            search.next_supported(&mut query, &control).unwrap();
            search
                .initialization_candidate(&endpoint, &control)
                .unwrap();
            // Explicit synthetic output initialization; no OS client/device.
            match search
                .initialization_result(
                    policy::InitResult::Initialized {
                        period_hns: 100_000,
                    },
                    &control,
                )
                .unwrap()
            {
                policy::InitDisposition::Ready(initialized) => initialized.decision,
                policy::InitDisposition::Retry(_) => {
                    panic!("exact software tuple unexpectedly retried")
                }
            }
        } else {
            policy::shared_decision(endpoint, source, preferences, tuple.wire()).unwrap()
        };
        assert_eq!(decision.mode, mode);
        assert_eq!(decision.wire, tuple.wire());
        self.gate.opens.fetch_add(1, Ordering::SeqCst);
        Ok(s::Opened {
            device: Output {
                submitted: 0,
                consumed: 0,
                started: false,
                signal: self.signal,
                gate: self.gate,
                owner: thread::current().id(),
            },
            decision,
            period_frames: 480,
            buffer_frames: 2400,
        })
    }
}
struct Harness {
    app: Option<Application>,
    gate: Arc<Gate>,
    probe: Arc<Probe>,
    sandbox: Sandbox,
    wave: std::path::PathBuf,
    key: usize,
}
impl Harness {
    fn new(bits: u16, bypassed: bool, preamp: f64) -> Self {
        Self::with_frames(bits, bypassed, preamp, 2_000_000)
    }
    fn with_frames(bits: u16, bypassed: bool, preamp: f64, frames: u32) -> Self {
        Self::with_startup(bits, bypassed, preamp, frames, false)
    }
    fn with_startup(
        bits: u16,
        bypassed: bool,
        preamp: f64,
        frames: u32,
        shared_default_rg: bool,
    ) -> Self {
        Self::with_startup_mode(bits, bypassed, preamp, frames, shared_default_rg, false)
    }
    fn with_startup_mode(
        bits: u16,
        bypassed: bool,
        preamp: f64,
        frames: u32,
        default_rg: bool,
        exclusive: bool,
    ) -> Self {
        assert!(bits == 16 || bits == 32);
        assert!(frames > 0);
        let sandbox = Sandbox::new("a-real-facade-bridge");
        let mut settings = crate::settings::Settings::default();
        if exclusive {
            settings.audio.config.mode = crate::settings::audio::AudioMode::Exclusive;
        }
        let mut profile = settings.eq.active_profile().unwrap().clone();
        profile.rg_mode = if default_rg {
            c::ReplayGainMode::TrackFallbackAlbum
        } else {
            c::ReplayGainMode::Disabled
        };
        if default_rg {
            profile.enabled = false;
        }
        profile.preamp_without_db = c::PreampDb::new(preamp).unwrap();
        settings.eq.profiles = c::BoundedVec::new(vec![profile]).unwrap();
        settings.eq.processing_bypassed = bypassed;
        crate::settings::save_settings(&sandbox.paths, &settings).unwrap();
        let wave = sandbox.paths.root().join("generated-bridge-input.wav");
        let block = bits / 8 * 2;
        let data = frames * u32::from(block);
        let mut header = b"RIFF".to_vec();
        header.extend(((if default_rg { 60 } else { 36 }) + data).to_le_bytes());
        header.extend(b"WAVEfmt ");
        header.extend((if default_rg { 40u32 } else { 16 }).to_le_bytes());
        header.extend((if default_rg { 0xfffeu16 } else { 1 }).to_le_bytes());
        header.extend(2u16.to_le_bytes());
        header.extend(48000u32.to_le_bytes());
        header.extend((48000 * u32::from(block)).to_le_bytes());
        header.extend(block.to_le_bytes());
        header.extend(bits.to_le_bytes());
        if default_rg {
            header.extend(22u16.to_le_bytes());
            header.extend(bits.to_le_bytes());
            header.extend(3u32.to_le_bytes());
            header.extend([1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
        }
        header.extend(b"data");
        header.extend(data.to_le_bytes());
        let mut file = fs::File::create(&wave).unwrap();
        file.write_all(&header).unwrap();
        let sample = if bits == 16 {
            (1i16 << 13).to_le_bytes().to_vec()
        } else {
            (1i32 << 29).to_le_bytes().to_vec()
        };
        let chunk = sample.repeat(4096 * 2);
        let mut remaining = data as usize;
        while remaining > 0 {
            let n = remaining.min(chunk.len());
            file.write_all(&chunk[..n]).unwrap();
            remaining -= n;
        }
        drop(file);
        let gate = Arc::new(Gate::default());
        gate.float_output
            .store(default_rg && !exclusive, Ordering::SeqCst);
        let output_gate = gate.clone();
        let factory: crate::application::PlaybackFactory = Box::new(move |engine, request| {
            let gate = output_gate.clone();
            DevicePlayback::with_output_factory(
                engine,
                request.endpoint,
                Box::new(move |_, generation| {
                    let output: Arc<dyn s::Signal> = Arc::new(Signal::default());
                    let decoder: Arc<dyn s::Signal> = Arc::new(Signal {
                        notification_failure: Some(gate.notification_failure.clone()),
                        ..Signal::default()
                    });
                    *gate.signal.lock().unwrap() = Some(output.clone());
                    Ok((
                        crate::platform::output_events::Factory::wrap(OutputFactory {
                            generation,
                            signal: output.clone(),
                            gate: gate.clone(),
                        }),
                        s::Signals { output, decoder },
                    ))
                }),
            )
        });
        let app = Application::spawn_inner(Some(sandbox.paths.clone()), Some(factory)).unwrap();
        let key = Arc::as_ptr(&app.shared) as usize;
        let probe = Arc::new(Probe::default());
        PROBES
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(key, Arc::downgrade(&probe));
        let harness = Self {
            app: Some(app),
            gate,
            probe,
            sandbox,
            wave,
            key,
        };
        harness.wait(false, |v| v.state == ApplicationState::Ready);
        harness.command(|| Command::Import(harness.wave.clone()));
        let view = harness.wait(false, |v| {
            v.import.finished()
                && v.import.retired
                && v.count == 1
                && v.page.as_ref().is_some_and(|p| p.rows().len() == 1)
        });
        assert_eq!(view.import.errors, 0);
        let track = view.page.as_ref().unwrap().rows()[0].id();
        harness.command(|| Command::Select {
            track,
            query_generation: view.query_generation,
        });
        harness.wait(false, |v| v.selected == Some(track));
        harness
    }
    fn app(&self) -> &Application {
        self.app.as_ref().unwrap()
    }
    fn wait(
        &self,
        pump: bool,
        predicate: impl Fn(&ApplicationSnapshot) -> bool,
    ) -> ApplicationSnapshot {
        let end = Instant::now() + Duration::from_secs(10);
        let mut last = None;
        loop {
            if let Some(view) = self.app().snapshot() {
                if predicate(&view) {
                    return view;
                }
                assert!(
                    view.playback
                        .as_ref()
                        .is_none_or(|p| p.failure.is_none() && p.teardown_failure.is_none()),
                    "playback failed: {:?}; {}",
                    view.playback,
                    view.eq.audio_message
                );
                last = Some(view);
            }
            assert!(
                Instant::now() < end,
                "Application bridge wait expired: {:?}; bridge events={:?}; prepared workers={:?}",
                last.map(|v| (
                    v.state,
                    v.eq.processing_operation,
                    v.eq.audio_message,
                    v.playback
                )),
                self.probe.events.lock().unwrap(),
                self.probe.workers.lock().unwrap()
            );
            if pump {
                self.gate.pump();
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn command(&self, make: impl Fn() -> Command) {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            match self.app().try_command(make()) {
                Ok(()) => return,
                Err(CommandAdmission::Busy | CommandAdmission::Full) => {}
                Err(e) => panic!("command: {e:?}"),
            }
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn save(
        &self,
        make: impl Fn(&ApplicationSnapshot) -> c::ProcessingDocumentAction,
    ) -> c::DocumentRevision {
        use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;

        let view = self.wait(false, |_| true);
        let settings_path = self.sandbox.paths.settings_path();
        let original = fs::read(settings_path).unwrap();
        let mut result = self.save_once(make(&view), view.eq.saved.revision);
        if result.phase == EqOperationPhase::Rejected
            && result.failure == Some(c::SaveFailure::Storage)
            && self.app().shared.eq.lock().unwrap().settings_os_rejection.take()
                == Some((result.token, ERROR_ACCESS_DENIED as i32))
        {
            // An OS denial with confirmed original bytes allows a fresh edit
            // in these bridge tests. Keep the rejected token retired.
            assert_eq!(fs::read(settings_path).unwrap(), original);
            assert_eq!(self.wait(false, |_| true).eq.saved, view.eq.saved);
            eprintln!("Confirmed Windows settings denial for {:?}; submitting a fresh edit", result.token);
            let rejected = result.token;
            result = self.save_once(make(&view), view.eq.saved.revision);
            assert_ne!(result.token, rejected);
        }
        assert!(
            matches!(result.phase, EqOperationPhase::Saved | EqOperationPhase::NoChange),
            "{result:?}"
        );
        let revision = result.document_revision.unwrap();
        self.wait(false, |v| v.eq.saved.revision == revision);
        revision
    }

    fn save_once(
        &self,
        action: c::ProcessingDocumentAction,
        revision: c::DocumentRevision,
    ) -> crate::application::EqOperationStatus {
        let end = Instant::now() + Duration::from_secs(5);
        let token = loop {
            match self
                .app()
                .try_processing_document_action(action.clone(), revision)
            {
                Ok(t) => break t,
                Err(CommandAdmission::Busy | CommandAdmission::Full) => {}
                Err(e) => panic!("processing save: {e:?}"),
            }
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(1));
        };
        loop {
            match self.app().try_take_eq_result(token) {
                Ok(Some(result)) => return result,
                Ok(None) | Err(CommandAdmission::Busy) => {}
                Err(e) => panic!("save result: {e:?}"),
            }
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn preamp(&self, db: f64) -> c::DocumentRevision {
        self.save(|v| {
            c::ProcessingDocumentAction::Profile(c::ProfileAction::SetPreamp {
                profile: v.eq.saved.active_profile_id,
                branch: c::PreampBranch::WithoutGain,
                value: c::PreampDb::new(db).unwrap(),
            })
        })
    }
    fn play(&self) -> c::ProcessingWriteObservation {
        self.command(|| Command::Play);
        self.wait(true, |v| v.eq.processing_applied.is_some())
            .eq
            .processing_applied
            .unwrap()
    }
    fn settled(&self, revision: c::DocumentRevision) -> ApplicationSnapshot {
        self.wait(true, |v| {
            v.eq.processing_applied.is_some_and(|o| {
                o.intent().stamp().document == revision
                    && matches!(o.phase(), c::ProcessingSpanPhase::SettledNewOnly(_))
            })
        })
    }
    fn assert_pcm_reference(&self, db: f64, precision: crate::pcm::Precision) {
        // Let the genuine output ramp finish, then compare every native sample
        // in a further 100ms window. No production DSP or packer computes this
        // oracle; the generated source is exactly 1/4 in either integer width.
        let start = self.gate.frames.load(Ordering::SeqCst);
        let view = self.wait(true, |_| {
            self.gate.frames.load(Ordering::SeqCst) >= start + 4800
        });
        let gain = 10.0_f64.powf(db / 20.0);
        let value = match precision {
            crate::pcm::Precision::F32 => f64::from((0.25f32 * gain as f32) * view.gain as f32),
            crate::pcm::Precision::F64 => (0.25f64 * gain) * view.gain,
        };
        let expected = (value * 2147483648.0).round() as i32;
        // F32 endpoint/native target rounding can differ by one audio ULP;
        // this finite tolerance is far below one repeated -6dB multiplication.
        let tolerance = if precision == crate::pcm::Precision::F32 {
            128
        } else {
            2
        };
        *self.gate.reference.lock().unwrap() = Some((expected, tolerance));
        let start = self.gate.reference_samples.load(Ordering::SeqCst);
        self.wait(true, |_| {
            self.gate.reference_samples.load(Ordering::SeqCst) >= start + 9600
        });
        *self.gate.reference.lock().unwrap() = None;
        assert!(
            (i64::from(self.gate.last_sample.load(Ordering::SeqCst)) - i64::from(expected)).abs()
                <= tolerance
        );
    }
    fn finish(mut self) {
        self.gate.release_write();
        self.gate.allow.store(true, Ordering::SeqCst);
        self.gate.pump();
        let app = self.app.take().unwrap();
        app.request_close();
        app.join().unwrap();
        PROBES.get().unwrap().lock().unwrap().remove(&self.key);
        assert_eq!(
            self.gate.opens.load(Ordering::SeqCst),
            self.gate.closes.load(Ordering::SeqCst)
        );
        assert!(fs::metadata(&self.wave).unwrap().len() > 44);
        let _ = &self.sandbox;
    }
}
impl Drop for Harness {
    fn drop(&mut self) {
        self.gate.release_write();
        self.gate.allow.store(true, Ordering::SeqCst);
        self.gate.pump();
        if let Some(app) = self.app.take() {
            app.request_close();
            let _ = app.join();
        }
        if let Some(map) = PROBES.get() {
            map.lock().unwrap().remove(&self.key);
        }
    }
}
#[test]
fn real_shared_float32_i16_default_rg_after_idle_bypass_roundtrip_starts_latest_document() {
    let h = Harness::with_startup(16, false, 0.0, 960_000, true);
    let initial = h.wait(false, |_| true).eq.saved;
    assert_eq!(initial.revision.get(), 1);
    assert_eq!(
        initial.active_profile().unwrap().rg_mode,
        c::ReplayGainMode::TrackFallbackAlbum
    );
    assert!(!initial.active_profile().unwrap().enabled);
    let on = h.save(|_| c::ProcessingDocumentAction::SetBypassed(true));
    let revision = h.save(|_| c::ProcessingDocumentAction::SetBypassed(false));
    assert_eq!((on.get(), revision.get()), (2, 3));
    let idle = h.wait(false, |v| v.eq.saved.revision == revision);
    assert_eq!(idle.eq.saved.profiles, initial.profiles);
    assert!(!idle.eq.saved.processing_bypassed);
    assert!(idle.eq.processing_applied.is_none());
    assert_eq!(h.gate.opens.load(Ordering::SeqCst), 0);
    *h.gate.pause_write.lock().unwrap() = true;
    h.command(|| Command::Play);
    let submitted = h.wait(false, |v| {
        h.gate.write_entered.load(Ordering::SeqCst)
            && v.eq.processing_operation.is_some_and(|o| {
                o.document == revision && o.phase == c::ProcessingOperationPhase::AwaitingWrite
            })
    });
    assert!(submitted.eq.processing_applied.is_none());
    assert!(submitted.eq.output.accepted.is_none());
    assert_eq!(h.gate.writes.load(Ordering::SeqCst), 0);
    h.gate.release_write();
    let receipt = h
        .wait(true, |v| v.eq.processing_applied.is_some())
        .eq
        .processing_applied
        .unwrap();
    assert_eq!(receipt.intent().stamp().document, revision);
    assert_eq!(
        receipt.phase(),
        c::ProcessingSpanPhase::SettledNewOnly(c::ProcessingMode::ScalarOnly)
    );
    let settled = h.settled(revision);
    assert!(
        settled
            .playback
            .as_ref()
            .is_some_and(|p| p.submitted_content_frames > 0)
    );
    assert_eq!(
        h.probe.count(Event::PrepareQueued),
        0,
        "the actual Float32 conversion needs no I32 bridge"
    );
    // Compare a further actual write window after the original master ramp.
    let start = h.gate.frames.load(Ordering::SeqCst);
    h.wait(true, |_| {
        h.gate.frames.load(Ordering::SeqCst) >= start + 4800
    });
    let expected = 0.25f32 * settled.gain as f32;
    *h.gate.float_reference.lock().unwrap() = Some(expected);
    let start = h.gate.float_reference_samples.load(Ordering::SeqCst);
    h.wait(true, |_| {
        h.gate.float_reference_samples.load(Ordering::SeqCst) >= start + 9600
    });
    *h.gate.float_reference.lock().unwrap() = None;
    assert_eq!(h.gate.opens.load(Ordering::SeqCst), 1);
    h.finish();
}
#[test]
fn real_exclusive_integral_i16_first_start_default_rg_uses_actual_initial_float_before_first_write()
{
    for preamp in [0.0, -6.0] {
        let h = Harness::with_startup_mode(16, false, preamp, 960_000, true, true);
        let idle = h.wait(false, |_| true);
        let revision = idle.eq.saved.revision;
        assert_eq!(revision.get(), 1);
        assert!(!idle.eq.saved.processing_bypassed);
        assert_eq!(
            idle.eq.saved.active_profile().unwrap().rg_mode,
            c::ReplayGainMode::TrackFallbackAlbum
        );
        assert!(!idle.audio.session.saved().config.force_f64);
        *h.gate.pause_write.lock().unwrap() = true;
        h.command(|| Command::Play);
        let pending = h.wait(false, |v| {
            h.gate.write_entered.load(Ordering::SeqCst)
                && v.eq.processing_operation.is_some_and(|o| {
                    o.document == revision && o.phase == c::ProcessingOperationPhase::AwaitingWrite
                })
        });
        assert_eq!(h.gate.writes.load(Ordering::SeqCst), 0);
        assert_eq!(h.probe.count(Event::NativeAccepted), 0);
        assert!(pending.eq.processing_applied.is_none());
        assert!(h.probe.first_transaction.lock().unwrap().is_empty());
        assert!(h.gate.first_write.lock().unwrap().is_none());
        assert!(h.gate.first_start.lock().unwrap().is_none());
        for event in [
            Event::PrepareQueued,
            Event::Prepared,
            Event::PayloadPublished,
            Event::CommitQueued,
            Event::CommitCompleted,
        ] {
            assert_eq!(
                h.probe.count(event),
                0,
                "processing startup must choose its actual float representation before old typed publication: {event:?}"
            );
        }
        assert!(h.probe.workers.lock().unwrap().is_empty());
        let initial = h
            .probe
            .initial_worker
            .lock()
            .unwrap()
            .expect("actual Current Ready worker");
        h.gate.release_write();
        let latest = h.settled(revision).eq.processing_applied.unwrap();
        h.wait(true, |_| h.gate.first_start.lock().unwrap().is_some());
        let receipts = h.probe.first_transaction.lock().unwrap().clone();
        let first = *receipts
            .first()
            .expect("original first successful content receipt");
        let write = h
            .gate
            .first_write
            .lock()
            .unwrap()
            .as_ref()
            .expect("original successful Device::write")
            .clone();
        assert_eq!(write.physical_start, 0);
        assert_eq!(write.frames, 2400, "complete initial native buffer");
        assert!(!write.started, "initial prefill must precede Start");
        assert_eq!(*h.gate.first_start.lock().unwrap(), Some((2400, 1)));
        let mut next = 0;
        for receipt in &receipts {
            assert_eq!(receipt.intent().stamp().document, revision);
            assert_eq!(receipt.representation(), initial.representation());
            assert_eq!(receipt.source_binding(), initial.source_binding());
            assert_eq!(receipt.content().identity(), initial.identity());
            assert_eq!(
                receipt.content().transaction(),
                first.content().transaction()
            );
            assert_eq!(receipt.content().physical().start, next);
            assert_eq!(receipt.content().content_output().start, next);
            assert_eq!(
                receipt.phase(),
                c::ProcessingSpanPhase::SettledNewOnly(c::ProcessingMode::ScalarOnly)
            );
            next = receipt.content().physical().end().unwrap();
        }
        assert_eq!(next, write.frames as u64);
        assert_eq!(first.content().physical().start, 0);
        // The latest projection may already describe the held-master region
        // after the initial ramp, or a later transaction. It is not a latch.
        assert_eq!(latest.representation(), initial.representation());
        assert_eq!(latest.source_binding(), initial.source_binding());
        assert_eq!(latest.content().identity(), initial.identity());
        assert_eq!(latest.intent(), first.intent());
        assert_eq!(latest.phase(), first.phase());
        assert!(latest.content().physical().start >= first.content().physical().start);
        eprintln!("first native transaction receipts={receipts:?}; latest={latest:?}");
        // Independent first-buffer oracle: generated I16 quarter-scale,
        // once-only captured profile scalar, native F32 linear 20ms master
        // ramp from zero, then held target, and PCM32 packing. No production
        // DSP/ramp/packer computes the reference; every first-write sample is
        // checked, including the very first frame and the ramp boundary.
        let scalar = 10.0_f64.powf(preamp / 20.0) as f32;
        assert_eq!(write.pcm32.len(), write.frames * 2);
        for (sample, actual) in write.pcm32.iter().enumerate() {
            let frame = sample / 2 + 1;
            let t = frame.min(960) as f32 / 960.0f32;
            let master = t * pending.gain as f32;
            let value = (0.25f32 * scalar) * master;
            let expected = (f64::from(value) * 2147483648.0).round() as i32;
            assert!(
                (i64::from(*actual) - i64::from(expected)).abs() <= 128,
                "first native PCM32 frame {frame}: actual={actual}, expected={expected}"
            );
        }
        h.assert_pcm_reference(preamp, crate::pcm::Precision::F32);
        assert_eq!(h.gate.opens.load(Ordering::SeqCst), 1);
        h.finish();
    }
}
#[test]
fn real_facade_live_i32_to_f64_keeps_source_and_submits_original_bridge_once() {
    let h = Harness::new(32, false, 0.0);
    let before = h.play();
    assert_eq!(
        before.phase(),
        c::ProcessingSpanPhase::SettledNewOnly(c::ProcessingMode::ScalarOnly)
    );
    let revision = h.preamp(-6.0);
    let after = h.settled(revision);
    let receipt = after.eq.processing_applied.unwrap();
    assert_eq!(receipt.content().identity(), before.content().identity());
    assert_eq!(receipt.source_binding(), before.source_binding());
    assert_ne!(receipt.representation(), before.representation());
    assert!(!receipt.intent().bypassed());
    assert!(after.eq.applied.is_none());
    assert!(after.eq.coefficients.applied().is_none());
    assert_eq!(h.probe.count(Event::PrepareQueued), 1);
    assert_eq!(h.probe.count(Event::Prepared), 1);
    assert_eq!(h.probe.count(Event::CommitQueued), 1);
    assert_eq!(h.probe.count(Event::CommitCompleted), 1);
    assert!(h.probe.count(Event::NativeAccepted) >= 1);
    assert_eq!(h.gate.opens.load(Ordering::SeqCst), 1);
    h.assert_pcm_reference(-6.0, crate::pcm::Precision::F64);
    h.finish();
}
#[test]
fn real_facade_bypass_off_i32_to_f32_uses_actual_full_intent_and_original_binding() {
    let h = Harness::new(16, true, -6.0);
    let before = h.play();
    assert_eq!(
        before.phase(),
        c::ProcessingSpanPhase::SettledNewOnly(c::ProcessingMode::Bypassed)
    );
    let revision = h.save(|_| c::ProcessingDocumentAction::SetBypassed(false));
    let after = h.settled(revision);
    let receipt = after.eq.processing_applied.unwrap();
    assert_eq!(receipt.content().identity(), before.content().identity());
    assert_eq!(receipt.source_binding(), before.source_binding());
    assert_ne!(receipt.representation(), before.representation());
    assert!(!receipt.intent().bypassed());
    assert!(!after.eq.saved.processing_bypassed);
    assert!(after.eq.applied.is_none());
    assert_eq!(h.probe.count(Event::PrepareQueued), 1);
    assert_eq!(h.probe.count(Event::CommitQueued), 1);
    assert_eq!(h.probe.count(Event::CommitCompleted), 1);
    assert_eq!(h.gate.opens.load(Ordering::SeqCst), 1);
    h.assert_pcm_reference(-6.0, crate::pcm::Precision::F32);
    h.finish();
}
#[test]
fn real_facade_newer_neutral_desire_discards_original_preparation_and_preserves_i32() {
    let h = Harness::new(32, false, 0.0);
    let before = h.play();
    h.gate.allow.store(false, Ordering::SeqCst);
    h.gate.credit.store(0, Ordering::SeqCst);
    let _ = h.preamp(-6.0);
    h.wait(false, |_| h.probe.count(Event::Prepared) == 1);
    assert_eq!(h.probe.count(Event::CommitCompleted), 0);
    let revision = h.preamp(0.0);
    h.wait(false, |_| h.probe.count(Event::DiscardCompleted) == 1);
    assert_eq!(h.probe.count(Event::DiscardQueued), 1);
    assert_eq!(h.probe.count(Event::CommitCompleted), 0);
    assert_eq!(h.probe.count(Event::NativeAccepted), 0);
    h.gate.allow.store(true, Ordering::SeqCst);
    let after = h.settled(revision).eq.processing_applied.unwrap();
    assert_eq!(after.content().identity(), before.content().identity());
    assert_eq!(after.representation(), before.representation());
    assert_eq!(after.source_binding(), before.source_binding());
    assert!(!after.intent().bypassed());
    assert_eq!(h.probe.count(Event::PrepareQueued), 1);
    assert!(h.probe.count(Event::CommitQueued) <= 1);
    assert_eq!(h.gate.opens.load(Ordering::SeqCst), 1);
    h.finish();
}
#[test]
fn real_facade_stop_releases_only_on_original_discard_or_worker_scope_return() {
    let h = Harness::new(32, false, 0.0);
    let before = h.play();
    h.gate.allow.store(false, Ordering::SeqCst);
    h.gate.credit.store(0, Ordering::SeqCst);
    let _ = h.preamp(-6.0);
    h.wait(false, |_| h.probe.count(Event::Prepared) == 1);
    assert_eq!(h.probe.count(Event::CommitCompleted), 0);
    h.command(|| Command::Stop);
    h.wait(false, |v| {
        v.playback
            .as_ref()
            .is_none_or(|p| p.state == crate::playback::device::DeviceState::Stopped)
    });
    h.wait(false, |_| {
        h.probe.count(Event::DiscardCompleted) == 1
            || h.probe.count(Event::OutputRetired) == 1
            || h.probe.count(Event::WorkerReturned) == 1
    });
    assert_eq!(h.probe.count(Event::CommitCompleted), 0);
    assert_eq!(h.probe.count(Event::NativeAccepted), 0);
    let view = h.wait(false, |_| true);
    if let Some(actual) = view.eq.processing_applied {
        assert_eq!(actual.representation(), before.representation());
    }
    h.finish();
}

#[test]
fn real_facade_notification_error_keeps_original_bridge_request_and_pcm() {
    let h = Harness::new(32, false, 0.0);
    let before = h.play();
    h.assert_pcm_reference(0.0, crate::pcm::Precision::F64);
    h.gate.allow.store(false, Ordering::SeqCst);
    h.gate.credit.store(0, Ordering::SeqCst);
    h.gate.notification_failure.store(true, Ordering::SeqCst);
    let revision = h.preamp(-6.0);
    h.wait(false, |_| h.probe.count(Event::Prepared) == 1);
    assert_eq!(h.probe.count(Event::NotificationError), 1);
    assert!(!h.gate.notification_failure.load(Ordering::SeqCst));
    h.gate.allow.store(true, Ordering::SeqCst);
    let after = h.settled(revision).eq.processing_applied.unwrap();
    assert_eq!(after.content().identity(), before.content().identity());
    assert_eq!(after.source_binding(), before.source_binding());
    assert_ne!(after.representation(), before.representation());
    assert_eq!(h.probe.count(Event::PrepareQueued), 1);
    assert_eq!(h.probe.count(Event::CommitQueued), 1);
    assert_eq!(h.probe.count(Event::CommitCompleted), 1);
    h.assert_pcm_reference(-6.0, crate::pcm::Precision::F64);
    h.finish();
}

#[test]
fn real_facade_rapid_postcommit_edits_keep_actual_converter_and_latest_pcm() {
    let h = Harness::new(32, false, 0.0);
    let before = h.play();
    let _ = h.preamp(-6.0);
    h.wait(true, |_| h.probe.count(Event::CommitCompleted) == 1);
    let _ = h.preamp(-3.0);
    let revision = h.preamp(-9.0);
    let after = h.settled(revision).eq.processing_applied.unwrap();
    assert_eq!(after.content().identity(), before.content().identity());
    assert_eq!(after.source_binding(), before.source_binding());
    assert_ne!(after.representation(), before.representation());
    assert_eq!(h.probe.count(Event::PrepareQueued), 1);
    assert_eq!(h.probe.count(Event::CommitQueued), 1);
    assert_eq!(h.probe.count(Event::CommitCompleted), 1);
    h.assert_pcm_reference(-9.0, crate::pcm::Precision::F64);
    h.finish();
}

#[test]
fn real_facade_committed_bridge_and_newer_intent_finish_exact_generated_eof() {
    const FRAMES: u32 = 96_000;
    let h = Harness::with_frames(32, false, 0.0, FRAMES);
    let before = h.play();
    let _ = h.preamp(-6.0);
    h.wait(true, |_| h.probe.count(Event::CommitQueued) == 1);
    let revision = h.preamp(-12.0);
    let after = h.settled(revision).eq.processing_applied.unwrap();
    assert_eq!(after.content().identity(), before.content().identity());
    assert_eq!(after.source_binding(), before.source_binding());
    h.assert_pcm_reference(-12.0, crate::pcm::Precision::F64);
    let ended = h.wait(true, |view| {
        view.playback.as_ref().is_some_and(|playback| {
            playback.state == crate::playback::device::DeviceState::Ended
                && playback.worker_completed
                && playback.output_stop_acknowledged
        })
    });
    let playback = ended.playback.unwrap();
    assert_eq!(playback.submitted_content_frames, u64::from(FRAMES));
    assert_eq!(h.probe.count(Event::PrepareQueued), 1);
    assert_eq!(h.probe.count(Event::CommitQueued), 1);
    assert!(
        ended
            .eq
            .processing_operation
            .is_none_or(|operation| operation.phase != c::ProcessingOperationPhase::Unknown)
    );
    h.finish();
}

#[path = "bridge_unwritten_controls.rs"]
mod unwritten;

#[test]
fn real_facade_resource_token_retains_original_future_fact_and_view_through_close() {
    let h = Harness::new(32, false, 0.0);
    h.play();
    let revision = h.preamp(-6.0);
    h.settled(revision);
    let token = h
        .probe
        .resources
        .lock()
        .unwrap()
        .iter()
        .find_map(Weak::upgrade)
        .expect("actual admitted bridge token");
    let (facts, view) = token.test_external_owners();
    let report = token.report();
    assert!(
        report["charge"]["constructor_screen_bytes"]
            .as_u64()
            .unwrap()
            <= report["charge"]["constructor_limit_bytes"]
                .as_u64()
                .unwrap()
    );
    assert_eq!(
        report["charge"]["future_facts_owner_bytes"],
        report["charge"]["future_facts_existing_context_slot_credit_bytes"]
    );
    h.finish(); // Actual facade original worker/output joins, not a cancel ACK.
    assert_eq!(token.report()["original_returned"], true);
    assert!(!token.releasable());
    drop(facts);
    assert!(
        !token.releasable(),
        "actual immutable view is still an original retained owner"
    );
    drop(view);
    assert!(token.releasable());
}

#[test]
fn real_facade_repeated_unapplied_preparations_release_resources_while_original_i32_remains_current()
 {
    let h = Harness::new(32, false, 0.0);
    let before = h.play();
    h.gate.allow.store(false, Ordering::SeqCst);
    h.gate.credit.store(0, Ordering::SeqCst);
    let mut latest = None;
    for count in 1..=7 {
        h.preamp(-6.0);
        h.wait(false, |_| h.probe.count(Event::Prepared) == count);
        latest = Some(h.preamp(0.0));
        h.wait(false, |_| {
            h.probe.count(Event::DiscardCompleted) == count
                && h.probe
                    .resources
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|token| token.strong_count() == 0)
        });
    }
    assert_eq!(h.probe.count(Event::CommitCompleted), 0);
    assert_eq!(h.probe.count(Event::NativeAccepted), 0);
    assert_eq!(h.gate.opens.load(Ordering::SeqCst), 1);
    h.gate.allow.store(true, Ordering::SeqCst);
    let after = h.settled(latest.unwrap()).eq.processing_applied.unwrap();
    assert_eq!(after.content().identity(), before.content().identity());
    assert_eq!(after.representation(), before.representation());
    assert_eq!(after.source_binding(), before.source_binding());
    h.assert_pcm_reference(0.0, crate::pcm::Precision::F64);
    h.finish();
}
