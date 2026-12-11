//! Full application correction regressions with generated inputs and simulated
//! output only. Native output ownership/decoding remains the production path;
//! fake clocks/write counters are test evidence, never physical audio evidence.
use super::*;
use crate::{
    metadata::technical::Probe as _,
    playback::{
        device::{DeviceControlError, NativeError},
        output_policy as policy, session, typed_transport as transport,
    },
    test_support::Sandbox,
};
use std::{fs, os::windows::fs::OpenOptionsExt, sync::atomic::AtomicU32, time::Instant};

fn poll_retired(owner: &mut Owner) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        owner.poll_retirement();
        if let Some(snapshot) = owner.playback.as_ref().map(|p| p.snapshot()) {
            owner.observe_failure(&snapshot);
            owner.view.playback = Some(snapshot);
        }
        owner.library_playback_unavailable();
        if owner.retiring.is_none()
            && owner.playback.as_ref().is_none_or(|p| {
                let v = p.snapshot();
                !matches!(
                    v.state,
                    DeviceState::Opening | DeviceState::StoppingIO | DeviceState::Closing
                ) || v.worker_completed
            })
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Retirement did not complete: {:?}",
            owner.view
        );
        thread::yield_now();
    }
}
const PERIOD: u32 = 128;
#[derive(Default)]
struct Record {
    padding: u32,
    consumed: u64,
    submitted: u64,
    started: bool,
    starts: u64,
    halted: bool,
    released: bool,
    owner: Option<thread::ThreadId>,
    first_sample: Option<f32>,
}
#[derive(Default)]
pub(super) struct Simulation {
    review_device_changed: AtomicBool,
    attempts: Mutex<Vec<OpenRequest>>,
    records: Mutex<Vec<Record>>,
    pub(super) credit: AtomicU32,
    pub(super) consumption_target: std::sync::atomic::AtomicU64,
    /// Hardware consumption between the last observation and final halt.
    pub(super) halt_credit: AtomicU32,
    pub(super) allow_nonzero: AtomicBool,
    pub(super) buffer_frames: AtomicU32,
    integer_only: AtomicBool,
    close_hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    pub(super) fail_close: AtomicBool,
    fail_write: AtomicBool,
    pub(super) setup_gate: Arc<crate::playback::device::DeviceTestGate>,
    pub(super) halt_gate: Arc<crate::playback::device::DeviceTestGate>,
    wait_gate: Arc<crate::playback::device::DeviceTestGate>,
    pub(super) boundary_notification_failure: std::sync::OnceLock<Arc<AtomicBool>>,
}
struct BoundaryNotificationSignal {
    original: Arc<dyn session::Signal>,
    failure: Arc<AtomicBool>,
    owner: thread::ThreadId,
}
impl transport::Wake for BoundaryNotificationSignal {
    fn wake(&self) -> transport::Result<()> {
        self.original.wake()?;
        if thread::current().id() == self.owner && self.failure.swap(false, Ordering::AcqRel) {
            return Err(transport::Error::Device(-8137));
        }
        Ok(())
    }
}
impl session::Signal for BoundaryNotificationSignal {
    fn wait(&self, ms: u32) -> transport::Result<bool> {
        self.original.wait(ms)
    }
}
impl Simulation {
    pub(super) fn retired_started_outputs(&self) -> usize {
        self.records.lock().unwrap().iter()
            .filter(|record| record.released && record.starts != 0).count()
    }
    pub(super) fn output_audit(&self) -> (usize, usize, u64, u64, u64, usize) {
        let attempts = self.attempts.lock().unwrap().len();
        let records = self.records.lock().unwrap();
        (
            attempts,
            records.len(),
            records.iter().map(|r| r.starts).sum(),
            records.iter().map(|r| r.submitted).sum(),
            records.iter().map(|r| r.consumed).sum(),
            records.iter().filter(|r| r.released).count(),
        )
    }
    pub(super) fn first_samples(&self) -> Vec<f32> {
        self.records
            .lock()
            .unwrap()
            .iter()
            .filter_map(|r| r.first_sample)
            .collect()
    }
    fn buffer_frames(&self) -> u32 {
        match self.buffer_frames.load(Ordering::Acquire) {
            0 => PERIOD,
            frames => frames,
        }
    }
}
struct FakeDriver {
    simulation: Arc<Simulation>,
    index: usize,
    rate: u32,
    frame_bytes: usize,
}
impl FakeDriver {
    fn access<T>(&self, action: impl FnOnce(&mut Record) -> T) -> T {
        let mut records = self.simulation.records.lock().unwrap();
        let record = &mut records[self.index];
        assert_eq!(record.owner, Some(thread::current().id()));
        action(record)
    }
}
impl transport::Device for FakeDriver {
    fn clock(&mut self) -> transport::Result<(u64, u64)> {
        Ok((90_000 + self.access(|r| r.consumed), u64::from(self.rate)))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> transport::Result<()> {
        if self.simulation.fail_write.load(Ordering::Acquire) {
            return Err(transport::Error::Device(-91));
        }
        assert_eq!(bytes.len(), frames * self.frame_bytes);
        if !self.simulation.allow_nonzero.load(Ordering::Acquire) {
            assert!(
                bytes.iter().all(|b| *b == 0),
                "Zero app gain reaches typed packing"
            );
        }
        self.access(|r| {
            assert!(!r.released);
            assert!(r.padding + frames as u32 <= self.simulation.buffer_frames());
            if r.first_sample.is_none() && bytes.len() >= 4 {
                r.first_sample = Some(f32::from_le_bytes(bytes[..4].try_into().unwrap()));
            }
            r.padding += frames as u32;
            r.submitted += frames as u64;
        });
        Ok(())
    }
    fn halt(&mut self) -> transport::Result<()> {
        self.simulation.halt_gate.pass();
        let credit = self.simulation.halt_credit.swap(0, Ordering::AcqRel);
        self.access(|r| {
            let count = credit.min(r.padding);
            r.padding -= count;
            r.consumed += u64::from(count);
            r.started = false;
            r.halted = true;
        });
        Ok(())
    }
}
impl session::Output for FakeDriver {
    fn start(&mut self) -> transport::Result<()> {
        self.access(|r| {
            r.started = true;
            r.starts += 1;
        });
        Ok(())
    }
    fn available(&mut self) -> transport::Result<usize> {
        Ok(self.access(|r| self.simulation.buffer_frames() - r.padding) as usize)
    }
    fn wait(&mut self, _: u32) -> transport::Result<bool> {
        self.simulation.wait_gate.pass();
        if self
            .simulation
            .review_device_changed
            .swap(false, Ordering::AcqRel)
        {
            return Err(transport::Error::DeviceChanged);
        }
        let credit = self.simulation.credit.swap(0, Ordering::AcqRel);
        let target = self.simulation.consumption_target.load(Ordering::Acquire);
        self.access(|r| {
            if r.started {
                let count = if target == 0 {
                    credit.min(r.padding)
                } else {
                    target.saturating_sub(r.consumed).min(u64::from(r.padding)) as u32
                };
                r.padding -= count;
                r.consumed += u64::from(count);
            }
        });
        thread::sleep(Duration::from_millis(2));
        Ok(true)
    }
    fn close(mut self) -> transport::Result<()> {
        // Native close also stops/resets an initialized but never-started client.
        if !self.access(|r| r.halted) {
            transport::Device::halt(&mut self)?;
        }
        let hook = self.simulation.close_hook.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
        self.access(|r| {
            assert!(r.halted);
            r.released = true;
        });
        if self.simulation.fail_close.load(Ordering::Acquire) {
            Err(transport::Error::Device(-77))
        } else {
            Ok(())
        }
    }
}
impl Drop for FakeDriver {
    fn drop(&mut self) {
        let mut records = self
            .simulation
            .records
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let record = &mut records[self.index];
        assert_eq!(record.owner, Some(thread::current().id()));
        record.released = true;
    }
}
struct FakeFactory {
    simulation: Arc<Simulation>,
    generation: u64,
}
impl session::OutputFactory for FakeFactory {
    type Device = FakeDriver;
    fn open(
        self,
        spec: crate::pcm::StreamSpec,
        settings: settings::audio::AudioSettings,
        cancel: &session::Cancellation,
    ) -> Result<session::Opened<FakeDriver>, session::OpenFailure> {
        self.simulation.setup_gate.pass();
        let fail = |primary| session::OpenFailure {
            primary,
            cleanup: None,
            close: None,
        };
        if cancel.requested() {
            return Err(fail(session::Fault::Transport(transport::Error::Canceled)));
        }
        let (mode, preferences) = settings.config.negotiation().unwrap();
        let encoding = preferences
            .encoding
            .unwrap_or(crate::pcm::Encoding::Float32);
        let rate = match preferences.rate {
            policy::RatePolicy::SourceFollow => spec.rate,
            policy::RatePolicy::Fixed(r) => r,
        };
        let tuple = policy::Tuple::new(
            rate,
            spec.layout.mask(),
            encoding,
            policy::HeaderForm::Extensible,
        )
        .unwrap();
        let request = OpenRequest {
            mode: if mode == policy::Mode::Exclusive {
                OutputMode::Exclusive
            } else {
                OutputMode::Shared
            },
            endpoint: EndpointPolicy::Default,
            exclusive_format: Some(NativeFormat {
                rate,
                channels: spec.layout.channels() as u16,
                container_bits: tuple.container_bits(),
                valid_bits: tuple.valid_bits(),
                channel_mask: spec.layout.mask(),
                float: !encoding.integer(),
            }),
        };
        self.simulation.attempts.lock().unwrap().push(request);
        if self.simulation.integer_only.load(Ordering::Acquire)
            && encoding != crate::pcm::Encoding::Pcm16
        {
            return Err(fail(session::Fault::Policy(
                policy::Error::NoSupportedCandidate { probes: 1 },
            )));
        }
        let source = policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        };
        let mut decision = policy::shared_decision(
            policy::EndpointKey {
                id: "application-test-exclusive".into(),
                generation: self.generation,
            },
            source,
            preferences,
            tuple.wire(),
        )
        .unwrap();
        decision.mode = mode;
        let mut records = self.simulation.records.lock().unwrap();
        let index = records.len();
        records.push(Record {
            owner: Some(thread::current().id()),
            ..Record::default()
        });
        drop(records);
        let buffer_frames = self.simulation.buffer_frames() as usize;
        Ok(session::Opened {
            device: FakeDriver {
                simulation: self.simulation,
                index,
                rate,
                frame_bytes: usize::from(tuple.block_align()),
            },
            decision,
            buffer_frames,
            period_frames: 32,
        })
    }
}
pub(super) fn create_playback(
    simulation: Arc<Simulation>,
    engine: crate::playback::app_engine::Handle,
    request: OpenRequest,
) -> Result<DevicePlayback, DeviceControlError> {
    let mut captured = settings::audio::AudioSettings::default();
    captured.config.mode = if request.mode == OutputMode::Shared {
        settings::audio::AudioMode::Shared
    } else {
        settings::audio::AudioMode::Exclusive
    };
    if let Some(native) = request.exclusive_format {
        use settings::audio::OutputEncoding as E;
        captured.config.exclusive_encoding =
            match (native.float, native.container_bits, native.valid_bits) {
                (true, 64, _) => E::Float64,
                (true, _, _) => E::Float32,
                (false, 16, _) => E::Pcm16,
                (false, 24, _) => E::Pcm24,
                (false, 32, 24) => E::Pcm24In32,
                _ => E::Pcm32,
            };
    }
    let playback = DevicePlayback::with_output_factory(
        engine,
        request.endpoint,
        Box::new(move |_, generation| {
            let (_, mut signals) = crate::platform::output_events::Factory::new(None, generation)?;
            if let Some(failure) = simulation.boundary_notification_failure.get() {
                signals.output = Arc::new(BoundaryNotificationSignal {
                    original: signals.output,
                    failure: failure.clone(),
                    owner: thread::current().id(),
                });
            }
            Ok((
                crate::platform::output_events::Factory::wrap(FakeFactory {
                    simulation: simulation.clone(),
                    generation,
                }),
                signals,
            ))
        }),
    )?;
    playback.capture_settings(captured)?;
    Ok(playback)
}
/// Admit generated input through the actual import/Probe/SQL owner before a
/// standalone facade control. The caller owns and joins this exact engine.
pub(super) fn play_test_source(
    owner: &mut Owner,
    playback: &mut DevicePlayback,
    path: &std::path::Path,
    format: DecoderFormat,
) {
    let source = register_test_source(owner, path, TrackId::new(1).unwrap());
    owner.playback_intent = PlaybackIntent::Playing;
    playback.set_gain(0.0).unwrap();
    let generation = playback
        .play_source(
            &source,
            format,
            owner.library.database_generation(),
            owner.token.generation(),
        )
        .unwrap();
    owner.bind_playback_operation(generation);
}
fn register_test_source(
    owner: &mut Owner,
    path: &std::path::Path,
    track: TrackId,
) -> LibrarySource {
    let request = owner.library.try_import(path).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        while owner.library.try_result().is_some() {}
        let p = owner.library.import_progress();
        if p.request_id == request && p.finished() && p.completion_fence {
            assert_eq!(p.errors, 0, "{p:?}");
            break;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    owner.library.try_source(track, 991).unwrap();
    loop {
        if let Some(LibraryResult::Source {
            request_id: 991,
            source,
            ..
        }) = owner.library.try_result()
        {
            break source.unwrap();
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
}
// These transport fixtures do not qualify nonneutral startup DSP. Capture the
// canonical identity profile explicitly; production admission remains unchanged.
pub(super) fn neutral_transport_document() -> crate::eq_contract::EqDocument {
    let defaults = crate::eq_contract::EqDocument::default();
    let eq = defaults
        .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
            profile: defaults.active_profile_id,
            mode: crate::eq_contract::ReplayGainMode::Disabled,
        })
        .unwrap()
        .apply_action(&crate::eq_contract::ProfileAction::SetPreamp {
            profile: defaults.active_profile_id,
            branch: crate::eq_contract::PreampBranch::WithoutGain,
            value: crate::eq_contract::PreampDb::new(0.0).unwrap(),
        })
        .unwrap();
    assert!(
        eq.active_profile()
            .unwrap()
            .is_source_independent_passthrough()
    );
    eq
}

pub(super) fn neutral_transport_settings(sandbox: &Sandbox) {
    settings::save_settings(
        &sandbox.paths,
        &Settings {
            eq: neutral_transport_document(),
            ..Settings::default()
        },
    )
    .unwrap();
}
pub(super) fn application(sandbox: &Sandbox, simulation: &Arc<Simulation>) -> Application {
    let simulation = simulation.clone();
    let app = Application::spawn_with_factory(sandbox.paths.clone(), move |engine, request| {
        create_playback(simulation.clone(), engine, request)
    })
    .unwrap();
    wait_view(&app, |view| view.state == ApplicationState::Ready);
    command(&app, || Command::Gain(0.0));
    wait_view(&app, |view| view.gain == 0.0);
    app
}
#[track_caller]
pub(super) fn wait_view(
    app: &Application,
    predicate: impl Fn(&ApplicationSnapshot) -> bool,
) -> ApplicationSnapshot {
    let started = Instant::now();
    loop {
        if let Some(view) = app.snapshot() {
            if predicate(&view) {
                return view;
            }
            assert_ne!(view.state, ApplicationState::Error, "{:?}", view.error);
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "application condition timed out at {}: {:?}",
            std::panic::Location::caller(),
            app.snapshot()
        );
        thread::sleep(Duration::from_millis(1));
    }
}
fn panic_diagnostic(text: &str) -> bool {
    text.contains("WorkerPanicked")
        || text.contains("OutputPanicked")
        || text.contains("DecoderPanicked")
}
fn current_view(app: &Application) -> ApplicationSnapshot {
    wait_view(app, |_| true)
}
pub(super) fn command(app: &Application, make: impl Fn() -> Command) {
    match make() {
        Command::Mode(mode) => {
            let format = saved_format(&current_view(app));
            save_audio(app, mode, format);
            pause_after_save(app);
            return;
        }
        Command::ExclusiveFormat(format) => {
            let mode = saved_mode(&current_view(app));
            save_audio(app, mode, format);
            pause_after_save(app);
            return;
        }
        _ => (),
    }
    raw_command(app, make);
}
fn pause_after_save(app: &Application) {
    raw_command(app, || Command::Pause);
    same_gain_fence(app);
}
fn same_gain_fence(app: &Application) -> ApplicationSnapshot {
    // A distinct gain sequence is an owner-processing fence. Its unchanged
    // value preserves silence and does not imply output retirement.
    let gain = current_view(app).gain;
    let deadline = Instant::now() + Duration::from_secs(10);
    let sequence = loop {
        match app.try_gain(gain) {
            Ok(s) => break s,
            Err(CommandAdmission::Busy | CommandAdmission::Full) => thread::yield_now(),
            e => panic!("{e:?}"),
        };
        assert!(Instant::now() < deadline);
    };
    wait_view(app, |v| v.gain_processed >= sequence)
}
fn raw_command(app: &Application, make: impl Fn() -> Command) {
    let started = Instant::now();
    loop {
        match app.try_command(make()) {
            Ok(()) => return,
            Err(CommandAdmission::Busy | CommandAdmission::Full) => (),
            Err(error) => panic!("command rejected: {error:?}"),
        };
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
}
fn ui_transport_command(app: &Application, stop: bool) {
    let expected_epoch = current_view(app).transport_epoch;
    command(app, || Command::PlayPause {
        pause: stop,
        expected_epoch,
    });
}
fn tracked_transport(app: &Application, stop: bool) -> TransportTicket {
    let epoch = current_view(app).transport_epoch;
    let started = Instant::now();
    loop {
        match app.try_play_pause(stop, epoch, None) {
            Ok(ticket) => return ticket,
            Err(CommandAdmission::Busy) => thread::yield_now(),
            other => panic!("unexpected tracked admission {other:?}"),
        }
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
#[test]
fn transport_tracked_control_rejections_are_published_without_false_acceptance() {
    let sandbox = Sandbox::new("transport-control-rejection");
    let mut owner = super::tests::owner(&sandbox);
    let format = DecoderFormat {
        sample_rate: 48000,
        channels: 2,
        bits_per_sample: 16,
        total_frames: 64,
    };
    let simulation = Arc::new(Simulation::default());
    // Neither the empty library nor the idle facade can authorize playback.
    let playback = create_playback(
        simulation.clone(),
        owner.audio_engine.handle(),
        OpenRequest {
            mode: OutputMode::Exclusive,
            endpoint: EndpointPolicy::Default,
            exclusive_format: Some(ExclusiveFormat::Pcm16.native(format)),
        },
    )
    .unwrap();
    assert!(matches!(playback.check_resume(), Err(DeviceControlError::NoSource)));
    owner.playback = Some(playback);
    let app = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let play = app.try_play_pause(false, 0, None).unwrap();
    let (action, command) = app.shared.commands.lock().unwrap().pop_front().unwrap();
    owner.process_command(action, command);
    owner.publish();
    let snapshot = current_view(&app);
    assert!(snapshot.transport_settled(play));
    assert_eq!(
        snapshot.transport_ack.unwrap().outcome,
        TransportOutcome::Rejected(TransportRejection::NoSelection)
    );
    assert!(snapshot.error.as_deref().unwrap().contains("Select a track"));
    owner.playback.as_mut().unwrap().request_close();
    let stop = app.try_play_pause(true, 0, None).unwrap();
    let (action, command) = app.shared.commands.lock().unwrap().pop_front().unwrap();
    owner.process_command(action, command);
    owner.publish();
    let snapshot = current_view(&app);
    assert!(snapshot.transport_settled(stop));
    assert_eq!(
        snapshot.transport_ack.unwrap().outcome,
        TransportOutcome::Rejected(TransportRejection::Control)
    );
    assert!(snapshot.error.as_deref().unwrap().contains("Closed"));
    assert!(!snapshot.transport_stoppable);
    assert!(simulation.attempts.lock().unwrap().is_empty());
    assert!(
        owner
            .playback
            .take()
            .unwrap()
            .join_with_snapshot()
            .1
            .is_ok()
    );
}
#[test]
fn transport_tracked_outcome_remains_distinct_from_simulated_output_start_and_release() {
    let sandbox = Sandbox::new("transport-output-ack");
    let path = sandbox.paths.root().join("generated.wav");
    wave(&path, "generated", 44_100, 2, 8192);
    let simulation = Arc::new(Simulation::default());
    simulation.integer_only.store(true, Ordering::Release);
    let app = application(&sandbox, &simulation);
    let page = import(&app, &path, 1);
    let id = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Float32);
    let play = tracked_transport(&app, false);
    let rejected = wait_view(&app, |view| {
        view.transport_settled(play)
            && view.playback.as_ref().is_some_and(|device| {
                device.state == DeviceState::Error && device.output_stop_acknowledged
            })
    });
    // Owner processing accepted the intent; simulated acquisition failed later.
    assert_eq!(
        rejected.transport_ack.unwrap().outcome,
        TransportOutcome::Accepted
    );
    assert!(!rejected.transport_stoppable);
    assert_eq!(
        rejected.playback.unwrap().failure,
        Some(DeviceFailure::Native(NativeError::UnsupportedFormat))
    );
    assert!(simulation.records.lock().unwrap().is_empty());
    command(&app, || Command::ExclusiveFormat(ExclusiveFormat::Pcm16));
    wait_view(&app, |view| {
        saved_format(view) == ExclusiveFormat::Pcm16
            && view
                .playback
                .as_ref()
                .is_none_or(|p| p.output_stop_acknowledged)
    });
    let play = tracked_transport(&app, false);
    let playing = admitted(&app, id);
    assert!(playing.transport_settled(play));
    assert_eq!(
        playing.transport_ack.unwrap().outcome,
        TransportOutcome::Accepted
    );
    let stop = tracked_transport(&app, true);
    let released = wait_view(&app, |view| {
        view.transport_settled(stop)
            && view
                .playback
                .as_ref()
                .is_some_and(|device| device.output_stop_acknowledged)
    });
    assert_eq!(
        released.transport_ack.unwrap().outcome,
        TransportOutcome::Accepted
    );
    assert!(!released.transport_stoppable);
    assert_eq!(simulation.records.lock().unwrap().len(), 1);
    assert!(simulation.records.lock().unwrap()[0].released);
    finish(app);
}
pub(super) fn finish(app: Application) -> ApplicationSnapshot {
    app.request_close();
    let started = Instant::now();
    while !app.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
    let view = current_view(&app);
    assert_eq!(view.state, ApplicationState::Closed);
    app.join()
        .unwrap_or_else(|error| panic!("Application join: {error:?}; final snapshot: {view:#?}"));
    view
}
pub(super) fn wave(path: &std::path::Path, title: &str, rate: u32, channels: u16, frames: u32) {
    fn chunk(bytes: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
        bytes.extend_from_slice(id);
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(payload);
        if !payload.len().is_multiple_of(2) {
            bytes.push(0);
        }
    }
    let mut bytes = b"RIFF\0\0\0\0WAVE".to_vec();
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    fmt.extend_from_slice(&(channels * 2).to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());
    chunk(&mut bytes, b"fmt ", &fmt);
    let mut info = b"INFO".to_vec();
    let mut tag = title.as_bytes().to_vec();
    tag.push(0);
    chunk(&mut info, b"INAM", &tag);
    chunk(&mut bytes, b"LIST", &info);
    let samples: Vec<u8> = (0..frames * u32::from(channels))
        .flat_map(|sample| (((sample % 1001) as i16) - 500).to_le_bytes())
        .collect();
    chunk(&mut bytes, b"data", &samples);
    let size = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    fs::write(path, bytes).unwrap();
}
pub(super) fn import(app: &Application, path: &std::path::Path, count: u64) -> ApplicationSnapshot {
    wait_view(app, |view| view.state == ApplicationState::Ready);
    command(app, || Command::Import(path.to_path_buf()));
    wait_view(app, |view| {
        view.import.finished() && view.count == count && view.page.is_some()
    })
}
fn select(app: &Application, view: &ApplicationSnapshot, index: usize) -> TrackId {
    let id = view.page.as_ref().unwrap().rows()[index].id();
    let generation = view.query_generation;
    command(app, || Command::Select {
        track: id,
        query_generation: generation,
    });
    wait_view(app, |view| view.selected == Some(id));
    id
}
fn encoding(format: ExclusiveFormat) -> settings::audio::OutputEncoding {
    use settings::audio::OutputEncoding as E;
    match format {
        ExclusiveFormat::Float32 => E::Float32,
        ExclusiveFormat::Pcm16 => E::Pcm16,
        ExclusiveFormat::Pcm24 => E::Pcm24,
        ExclusiveFormat::Pcm24In32 => E::Pcm24In32,
        ExclusiveFormat::Pcm32 => E::Pcm32,
    }
}
fn saved_format(view: &ApplicationSnapshot) -> ExclusiveFormat {
    use settings::audio::OutputEncoding as E;
    match view.audio.session.saved().config.exclusive_encoding {
        E::Pcm16 => ExclusiveFormat::Pcm16,
        E::Pcm24 => ExclusiveFormat::Pcm24,
        E::Pcm24In32 => ExclusiveFormat::Pcm24In32,
        E::Pcm32 => ExclusiveFormat::Pcm32,
        _ => ExclusiveFormat::Float32,
    }
}
fn saved_mode(view: &ApplicationSnapshot) -> OutputMode {
    if view.audio.session.saved().config.mode == settings::audio::AudioMode::Shared {
        OutputMode::Shared
    } else {
        OutputMode::Exclusive
    }
}
fn next_audio_save_request() -> u64 {
    static REQUEST: AtomicU64 = AtomicU64::new(10_000);
    REQUEST.fetch_add(1, Ordering::Relaxed)
}
fn save_audio(app: &Application, mode: OutputMode, format: ExclusiveFormat) {
    let before = current_view(app).audio.session.saved();
    let mut draft = before;
    draft.config.mode = if mode == OutputMode::Shared {
        settings::audio::AudioMode::Shared
    } else {
        settings::audio::AudioMode::Exclusive
    };
    draft.config.exclusive_encoding = encoding(format);
    let request = next_audio_save_request();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match app.try_save_audio(draft, before.revision, request) {
            Ok(()) => break,
            Err(CommandAdmission::Busy | CommandAdmission::Full) => thread::yield_now(),
            e => panic!("{e:?}"),
        };
        assert!(Instant::now() < deadline);
    }
    wait_view(app, |v| {
        v.audio.save_request == request
            && !v.audio.save_pending
            && v.audio.session.saved().config == draft.config
    });
}
pub(super) fn mode_format(app: &Application, format: ExclusiveFormat) {
    save_audio(app, OutputMode::Exclusive, format);
}
fn configure_owner(owner: &mut Owner, format: ExclusiveFormat) {
    let mut saved = owner.view.audio.session.saved();
    saved.config.mode = settings::audio::AudioMode::Exclusive;
    saved.config.exclusive_encoding = encoding(format);
    owner.view.audio.session = settings::audio::AudioSession::new(saved).unwrap();
}
fn expected(rate: u32, channels: u16, bits: u16, valid: u16, float: bool) -> NativeFormat {
    NativeFormat {
        rate,
        channels,
        container_bits: bits,
        valid_bits: valid,
        float,
        channel_mask: if channels == 1 { 4 } else { 3 },
    }
}
#[track_caller]
pub(super) fn admitted(app: &Application, id: TrackId) -> ApplicationSnapshot {
    wait_view(app, |view| {
        view.playing == Some(id)
            && view.playback.as_ref().is_some_and(|device| {
                matches!(device.state, DeviceState::Playing | DeviceState::Draining)
                    && device.device_generation == device.generation
                    && device.requested_position_frames.is_none()
                    && device.output.is_some()
            })
    })
}
fn assert_actual(view: &ApplicationSnapshot, native: NativeFormat) {
    assert_eq!(saved_mode(view), OutputMode::Exclusive);

    let output = view.playback.as_ref().unwrap().output.as_ref().unwrap();
    assert_eq!(output.requested_mode, OutputMode::Exclusive);
    assert_eq!(output.actual_mode, OutputMode::Exclusive);
    assert_eq!(output.format.sample_rate, native.rate);
    assert_eq!(output.format.channels, native.channels);
    assert_eq!(output.format.container_bits, native.container_bits);
    assert_eq!(output.format.valid_bits, native.valid_bits);
    assert_eq!(output.format.channel_mask, u64::from(native.channel_mask));
}

#[test]
fn application_float_rejection_requires_explicit_pcm16_then_actual_exclusive_succeeds() {
    let sandbox = Sandbox::new("m3-r3-integer-only");
    let path = sandbox.paths.root().join("generated.wav");
    wave(&path, "a", 44_100, 2, 8192);
    let simulation = Arc::new(Simulation::default());
    simulation.integer_only.store(true, Ordering::Release);
    let app = application(&sandbox, &simulation);
    let page = import(&app, &path, 1);
    let id = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Float32);
    command(&app, || Command::Play);
    let rejected = wait_view(&app, |view| {
        view.playback.as_ref().is_some_and(|device| {
            device.state == DeviceState::Error && device.output_stop_acknowledged
        })
    });
    assert_eq!(
        simulation.attempts.lock().unwrap()[0].exclusive_format,
        Some(expected(44_100, 2, 32, 32, true))
    );
    let device = rejected.playback.unwrap();
    assert_eq!(
        device.failure,
        Some(DeviceFailure::Native(NativeError::UnsupportedFormat))
    );
    assert_eq!(device.submitted_content_frames, 0);
    assert!(simulation.records.lock().unwrap().is_empty());
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    command(&app, || Command::ExclusiveFormat(ExclusiveFormat::Pcm16));
    wait_view(&app, |view| {
        saved_format(view) == ExclusiveFormat::Pcm16
            && view
                .playback
                .as_ref()
                .is_none_or(|p| p.output_stop_acknowledged)
    });
    assert_eq!(
        simulation.attempts.lock().unwrap().len(),
        1,
        "choosing conversion must not autoplay"
    );
    command(&app, || Command::Play);
    let played = admitted(&app, id);
    assert_actual(&played, expected(44_100, 2, 16, 16, false));
    let attempts = simulation.attempts.lock().unwrap();
    assert_eq!(attempts.len(), 2);
    assert!(
        attempts
            .iter()
            .all(|request| request.mode == OutputMode::Exclusive)
    );
    drop(attempts);
    let closed = finish(app);
    assert!(closed.shutdown_error.is_none());
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|record| record.released)
    );
}
#[test]
fn all_five_explicit_choices_reach_actual_application_exclusive_admission() {
    for (choice, bits, valid, float) in [
        (ExclusiveFormat::Float32, 32, 32, true),
        (ExclusiveFormat::Pcm16, 16, 16, false),
        (ExclusiveFormat::Pcm24, 24, 24, false),
        (ExclusiveFormat::Pcm24In32, 32, 24, false),
        (ExclusiveFormat::Pcm32, 32, 32, false),
    ] {
        let sandbox = Sandbox::new("m3-r3-encodings");
        let path = sandbox.paths.root().join("generated.wav");
        wave(&path, "a", 48_000, 1, 8192);
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let page = import(&app, &path, 1);
        command(&app, || Command::Gain(0.0));
        wait_view(&app, |view| view.gain == 0.0);
        let id = select(&app, &page, 0);
        drop(page);
        mode_format(&app, choice);
        command(&app, || Command::Play);
        let played = admitted(&app, id);
        assert_actual(&played, expected(48_000, 1, bits, valid, float));
        assert_eq!(saved_format(&played), choice);
        let closed = finish(app);
        assert!(closed.shutdown_error.is_none());
        let attempts = simulation.attempts.lock().unwrap();
        assert_eq!(attempts.len(), 1);
        assert_eq!(
            attempts[0].exclusive_format,
            Some(expected(48_000, 1, bits, valid, float))
        );
    }
}
fn two_sources(sandbox: &Sandbox, first_frames: u32) -> PathBuf {
    let root = sandbox.paths.root().join("generated");
    fs::create_dir(&root).unwrap();
    wave(&root.join("a.wav"), "a", 44_100, 2, first_frames);
    wave(&root.join("b.wav"), "b", 48_000, 1, 8192);
    root
}

fn queue_step(app: &Application, command: QueueCommand) -> ApplicationSnapshot {
    let ticket = app.try_queue_command(command).unwrap();
    wait_view(app, |view| {
        !view.queues.busy
            && view.queues.acknowledgment.is_some_and(|ack| {
                ack.ticket == ticket && ack.outcome == QueueOutcome::Completed
            })
    })
}

pub(super) fn select_fixture_queue(app: &Application, tracks: [TrackId; 2]) {
    let name = "Successor fixture";
    let stamp = |view: ApplicationSnapshot| {
        view.queues.rows.iter().find(|row| row.name.as_ref() == name).unwrap().stamp
    };
    let mut current = stamp(queue_step(
        app,
        QueueCommand::Create(crate::collections::CollectionName::new(name).unwrap()),
    ));
    for track in tracks {
        current = stamp(queue_step(app, QueueCommand::Append { stamp: current, track }));
    }
    let crate::collections::CollectionId::Queue(id) = current.id else {
        unreachable!("Create returned a queue");
    };
    queue_step(app, QueueCommand::Select(id));
}

#[test]
fn live_next_retains_integer_choice_and_reopens_different_rate_and_channels() {
    let sandbox = Sandbox::new("m3-r3-next");
    let sources = two_sources(&sandbox, 8192);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &sources, 2);
    let second = page.page.as_ref().unwrap().rows()[1].id();
    let first = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm24In32);
    select_fixture_queue(&app, [first, second]);
    command(&app, || Command::Play);
    assert_actual(&admitted(&app, first), expected(44_100, 2, 32, 24, false));
    let before = simulation.attempts.lock().unwrap().len();
    command(&app, || Command::Next);
    let advanced = wait_view(&app, |view| {
        view.playing == Some(second)
            && view.playback.as_ref().is_some_and(|device| {
                device.state == DeviceState::Playing
                    && device.device_generation == device.generation
                    && device.output.is_some()
            })
    });
    assert_eq!(saved_format(&advanced), ExclusiveFormat::Pcm24In32);
    assert_actual(&advanced, expected(48_000, 1, 32, 24, false));
    let attempts = simulation.attempts.lock().unwrap();
    assert_eq!(attempts.len(), before + 1);
    assert_eq!(
        attempts[before - 1].exclusive_format,
        Some(expected(44_100, 2, 32, 24, false))
    );
    assert_eq!(
        attempts[before].exclusive_format,
        Some(expected(48_000, 1, 32, 24, false))
    );
    drop(attempts);
    finish(app);
}
#[test]
fn drained_eof_advances_once_and_retains_integer_choice_for_new_source_format() {
    let sandbox = Sandbox::new("m3-r3-eof");
    let sources = two_sources(&sandbox, 256);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &sources, 2);
    let second = page.page.as_ref().unwrap().rows()[1].id();
    let first = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm32);
    select_fixture_queue(&app, [first, second]);
    command(&app, || Command::Play);
    admitted(&app, first);
    let before = simulation.attempts.lock().unwrap().len();
    let started = Instant::now();
    let advanced = loop {
        if let Some(view) = app.snapshot()
            && view.playing == Some(second)
            && view.playback.as_ref().is_some_and(|device| {
                matches!(device.state, DeviceState::Playing | DeviceState::Draining)
                    && device.output.is_some()
            })
        {
            break view;
        }
        simulation.credit.fetch_add(PERIOD, Ordering::AcqRel);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            app.snapshot()
        );
        thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(saved_format(&advanced), ExclusiveFormat::Pcm32);
    assert_actual(&advanced, expected(48_000, 1, 32, 32, false));
    assert_eq!(simulation.attempts.lock().unwrap().len(), before + 1);
    thread::sleep(Duration::from_millis(50));
    assert_eq!(
        simulation.attempts.lock().unwrap().len(),
        before + 1,
        "one drained EOF must advance only once"
    );
    finish(app);
}
#[test]
fn drained_eof_same_tuple_advances_once_without_reopening_output() {
    let sandbox = Sandbox::new("m3-r3-eof");
    neutral_transport_settings(&sandbox);
    let sources = two_sources(&sandbox, 65_537);
    wave(&sources.join("b.wav"), "b", 44_100, 2, 8195);
    let simulation = Arc::new(Simulation::default());
    // The synthetic clock can advance a short A to its real render cutoff
    // before SQL has granted B. Give the original owners enough device time
    // to complete registration and exercise same-format continuation.
    simulation.buffer_frames.store(2048, Ordering::Release);
    let app = application(&sandbox, &simulation);
    let page = import(&app, &sources, 2);
    let second = page.page.as_ref().unwrap().rows()[1].id();
    let first = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm32);
    select_fixture_queue(&app, [first, second]);
    command(&app, || Command::Play);
    let active = admitted(&app, first).audio.session.active().unwrap();
    let before = simulation.attempts.lock().unwrap().len();
    save_audio(&app, OutputMode::Exclusive, ExclusiveFormat::Pcm16);
    let pending = current_view(&app);
    assert_eq!(pending.audio.session.active(), Some(active));
    assert!(pending.audio.session.pending());
    let started = Instant::now();
    let advanced = loop {
        if let Some(view) = app.snapshot()
            && view.playing == Some(second)
            && view.playback.as_ref().is_some_and(|device| {
                matches!(device.state, DeviceState::Playing | DeviceState::Draining)
                    && device.output.is_some()
            })
        {
            break view;
        }
        simulation.credit.fetch_add(PERIOD, Ordering::AcqRel);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            app.snapshot()
        );
        thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(saved_format(&advanced), ExclusiveFormat::Pcm16);
    assert_eq!(advanced.audio.session.active(), Some(active));
    assert!(advanced.audio.session.pending());
    assert_eq!(advanced.duration_frames, Some(8195));
    assert_eq!(
        advanced.playback.as_ref().unwrap().generation,
        pending.playback.as_ref().unwrap().generation
    );
    assert_actual(&advanced, expected(44_100, 2, 32, 32, false));
    assert_eq!(simulation.attempts.lock().unwrap().len(), before);
    thread::sleep(Duration::from_millis(50));
    assert_eq!(
        simulation.attempts.lock().unwrap().len(),
        before,
        "one drained EOF must advance only once"
    );
    finish(app);
}

#[test]
fn default_processing_advances_after_partial_output_buffer_at_eof() {
    let sandbox = Sandbox::new("default-processing-partial-eof");
    let sources = two_sources(&sandbox, 65_537);
    wave(&sources.join("b.wav"), "b", 44_100, 2, 8195);
    let simulation = Arc::new(Simulation::default());
    simulation.buffer_frames.store(2048, Ordering::Release);
    let app = application(&sandbox, &simulation);
    let page = import(&app, &sources, 2);
    let second = page.page.as_ref().unwrap().rows()[1].id();
    let first = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm32);
    select_fixture_queue(&app, [first, second]);
    command(&app, || Command::Play);
    let original = admitted(&app, first).playback.unwrap();
    let started = Instant::now();
    loop {
        let view = current_view(&app);
        let device = view.playback.as_ref().unwrap();
        assert!(device.failure.is_none(), "{device:?}");
        if view.playing == Some(second) && device.played_position_frames > 0 {
            let retirement = view.queues.last_retirement.unwrap();
            assert_eq!(retirement.retired_generation, original.generation);
            assert_eq!(retirement.consumed_frame, Some(65_537));
            assert!(retirement.output_owner_joined && retirement.output_stop_acknowledged);
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "{device:?}");
        simulation.credit.fetch_add(PERIOD, Ordering::AcqRel);
        thread::sleep(Duration::from_millis(2));
    }
    finish(app);
}

struct SetupGate {
    entered: AtomicBool,
    released: Mutex<bool>,
    wake: Condvar,
}
impl SetupGate {
    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.wake.notify_all();
    }
}
#[test]
fn queued_new_format_and_stop_fence_prepared_source_before_device_admission() {
    for stop in [false, true] {
        let sandbox = Sandbox::new("m3-r3-stale-setup");
        neutral_transport_settings(&sandbox);
        let path = sandbox.paths.root().join("generated.wav");
        wave(&path, "a", 44_100, 2, 8192);
        let simulation = Arc::new(Simulation::default());
        let gate = Arc::new(SetupGate {
            entered: AtomicBool::new(false),
            released: Mutex::new(false),
            wake: Condvar::new(),
        });
        let entered = gate.clone();
        let output = simulation.clone();
        let app = Application::spawn_with_factory(sandbox.paths.clone(), move |engine, request| {
            if !entered.entered.swap(true, Ordering::AcqRel) {
                let guard = entered.released.lock().unwrap();
                let (guard, timed) = entered
                    .wake
                    .wait_timeout_while(guard, Duration::from_secs(10), |released| !*released)
                    .unwrap();
                if timed.timed_out() && !*guard {
                    return Err(DeviceControlError::InvalidSource);
                }
            }
            create_playback(output.clone(), engine, request)
        })
        .unwrap();
        wait_view(&app, |view| view.state == ApplicationState::Ready);
        command(&app, || Command::Gain(0.0));
        wait_view(&app, |view| view.gain == 0.0);
        let page = import(&app, &path, 1);
        let id = select(&app, &page, 0);
        drop(page);
        mode_format(&app, ExclusiveFormat::Float32);
        command(&app, || Command::Play);
        let started = Instant::now();
        while !gate.entered.load(Ordering::Acquire) {
            assert!(started.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(1));
        }
        let before = current_view(&app).audio.session.saved();
        let mut draft = before;
        draft.config.exclusive_encoding = encoding(ExclusiveFormat::Pcm16);
        app.try_save_audio(draft, before.revision, next_audio_save_request()).unwrap();
        command(&app, || Command::Pause);
        if stop {
            command(&app, || Command::Stop);
        }
        gate.release();
        wait_view(&app, |view| {
            saved_format(view) == ExclusiveFormat::Pcm16
                && !view.queues.busy
                && view.queues.operation == view.queues.completed
                && view
                    .playback
                    .as_ref()
                    .is_none_or(|p| matches!(p.state, DeviceState::Paused | DeviceState::Stopped))
        });
        assert!(
            simulation.records.lock().unwrap().iter().all(|record| record.starts == 0),
            "a paused validation or superseded target must not start playback"
        );
        let before_play = simulation.attempts.lock().unwrap().len();
        command(&app, || Command::Play);
        assert_actual(&admitted(&app, id), expected(44_100, 2, 16, 16, false));
        let attempts = simulation.attempts.lock().unwrap();
        assert_eq!(attempts.len(), before_play + 1, "stop={stop}, attempts={attempts:?}");
        assert_eq!(attempts[before_play].exclusive_format, Some(expected(44_100, 2, 16, 16, false)));
        drop(attempts);
        finish(app);
    }
}
#[test]
fn denied_settings_replace_preserves_bytes_and_returns_final_shutdown_error() {
    let sandbox = Sandbox::new("m3-r2-denied-settings");
    settings::save_settings(&sandbox.paths, &Settings::default()).unwrap();
    let before = fs::read(sandbox.paths.settings_path()).unwrap();
    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    wait_view(&app, |view| view.state == ApplicationState::Ready);
    command(&app, || Command::Gain(0.37));
    wait_view(&app, |view| view.gain == 0.37);
    let pin = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(sandbox.paths.settings_path())
        .unwrap();
    app.request_close();
    let started = Instant::now();
    while !app.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
    let closed = current_view(&app);
    assert_eq!(closed.state, ApplicationState::Closed);
    let failure = closed.shutdown_error.as_ref().unwrap();
    assert!(!failure.is_empty());
    assert_eq!(closed.error.as_deref(), Some(failure.as_ref()));
    match app.join() {
        Err(ApplicationCloseError::Shutdown(error)) => assert_eq!(error.as_ref(), failure.as_ref()),
        other => panic!("shutdown outcome lost: {other:?}"),
    };
    assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), before);
    drop(pin);
}
#[test]
fn lifecycle_application_native_shutdown_error_requires_final_acknowledgment() {
    let sandbox = Sandbox::new("lifecycle-application-close");
    let path = sandbox.paths.root().join("generated.wav");
    wave(&path, "generated", 44_100, 2, 20_000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &path, 1);
    let id = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Play);
    admitted(&app, id);
    simulation.fail_close.store(true, Ordering::Release);
    app.request_close();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.is_finished() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    let closed = current_view(&app);
    let result = app.join();
    println!("shutdown={closed:?} join={result:?}");
    assert_eq!(closed.state, ApplicationState::Closed);
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.released)
    );
    assert!(
        closed.shutdown_error.is_some(),
        "native shutdown failure lost"
    );
    assert!(matches!(result, Err(ApplicationCloseError::Shutdown(_))));
}
#[test]
fn lifecycle_application_mode_changes_cannot_erase_failed_old_release() {
    let sandbox = Sandbox::new("lifecycle-application-sticky-release");
    let path = sandbox.paths.root().join("generated.wav");
    wave(&path, "generated", 44_100, 2, 20_000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &path, 1);
    let id = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Play);
    let old = admitted(&app, id).playback.unwrap().generation;
    simulation.fail_close.store(true, Ordering::Release);
    command(&app, || Command::Mode(OutputMode::Shared));
    let failed = wait_view(&app, |v| {
        saved_mode(v) == OutputMode::Shared
            && v.playback
                .as_ref()
                .is_some_and(|p| p.teardown_failure.is_some())
    });
    assert_eq!(
        failed
            .playback
            .unwrap()
            .teardown_failure
            .unwrap()
            .stream_generation,
        old
    );
    command(&app, || Command::Play);
    wait_view(&app, |v| {
        v.error
            .as_deref()
            .is_some_and(|e| e.contains("Close and restart"))
    });
    command(&app, || Command::Mode(OutputMode::Exclusive));
    wait_view(&app, |v| saved_mode(v) == OutputMode::Exclusive);
    command(&app, || Command::ExclusiveFormat(ExclusiveFormat::Pcm24));
    wait_view(&app, |v| saved_format(v) == ExclusiveFormat::Pcm24);
    command(&app, || Command::Play);
    wait_view(&app, |v| {
        v.error
            .as_deref()
            .is_some_and(|e| e.contains("Close and restart"))
    });
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    app.request_close();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.is_finished() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    assert!(current_view(&app).shutdown_error.is_some());
    assert!(matches!(
        app.join(),
        Err(ApplicationCloseError::Shutdown(_))
    ));
}
#[test]
fn earlier_operational_error_is_visible_but_successful_shutdown_joins_ok() {
    let sandbox = Sandbox::new("m3-r2-operational-error");
    settings::save_settings(
        &sandbox.paths,
        &Settings { volume_percent: 20, ..Settings::default() },
    )
    .unwrap();
    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    wait_view(&app, |view| view.state == ApplicationState::Ready);
    command(&app, || Command::Play);
    wait_view(&app, |view| {
        view.error
            .as_ref()
            .is_some_and(|error| error.contains("Select a track"))
    });
    let closed = finish(app);
    assert!(closed.error.is_some());
    assert!(closed.shutdown_error.is_none());
    assert_eq!(
        settings::load_settings(&sandbox.paths)
            .unwrap()
            .volume_percent,
        20
    );
}

#[test]
fn selection_is_independent_repeated_play_is_idempotent_and_seek_targets_transport() {
    let sandbox = Sandbox::new("m4-transport-selection");
    let input = two_sources(&sandbox, 100_000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &input, 2);
    let first = select(&app, &page, 0);
    let second = page.page.as_ref().unwrap().rows()[1].id();
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Play);
    let playing = admitted(&app, first);
    let generation = playing.playback.as_ref().unwrap().generation;
    let frames = playing.duration_frames;
    for _ in 0..10 {
        command(&app, || Command::Play);
    }
    // A distinct unchanged-gain acknowledgment follows the transport requests.
    let same = same_gain_fence(&app);
    assert_eq!(same.playback.as_ref().unwrap().generation, generation);
    assert_eq!(same.playing, Some(first));
    select(&app, &page, 0);
    select(&app, &page, 1);
    let selected = wait_view(&app, |view| {
        view.selected == Some(second) && view.seek_action.is_some()
    });
    assert_eq!(selected.playing, Some(first));
    assert_eq!(selected.duration_frames, frames);
    assert_eq!(selected.playing_title.as_ref(), "a");
    assert_eq!(selected.playback.as_ref().unwrap().generation, generation);
    command(&app, || Command::Seek {
        seconds: 0.1,
        track: first,
        generation,
        source_session: playing.playback.as_ref().unwrap().source_session,
    });
    let sought = wait_view(&app, |view| {
        view.playback
            .as_ref()
            .is_some_and(|p| p.generation > generation)
    });
    assert_eq!(sought.playing, Some(first));
    assert_eq!(sought.selected, Some(second));
    let stamp = page.page.as_ref().unwrap().stamp();
    command(&app, || Command::Activate { track: second, stamp });
    let replaced = wait_view(&app, |view| view.playing == Some(second));
    assert_eq!(replaced.selected, Some(second));
    assert_eq!(replaced.playing_title.as_ref(), "b");
    assert_eq!(replaced.sample_rate, 48_000);
    finish(app);
}

#[test]
fn saved_gain_and_explicit_zero_survive_restart_without_source_or_output() {
    let sandbox = Sandbox::new("m4-startup-gain");
    for percent in [20, 37, 0, 100] {
        settings::save_settings(
            &sandbox.paths,
            &Settings {
                volume_percent: percent,
                ..Settings::default()
            },
        )
        .unwrap();
        let app = Application::start_at(sandbox.paths.clone()).unwrap();
        let ready = wait_view(&app, |view| view.state == ApplicationState::Ready);
        assert_eq!(ready.gain, f64::from(percent) / 100.0);
        assert!(ready.playback.is_none());
        assert!(ready.playing.is_none());
        assert!(ready.selected.is_none());
        finish(app);
    }
}

fn submit_audio_apply(app: &Application, target: AudioApplyTarget) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match app.try_apply_audio(target) {
            Ok(()) => return,
            Err(CommandAdmission::Busy) => thread::yield_now(),
            error => panic!("{error:?}"),
        }
        assert!(Instant::now() < deadline);
    }
}

#[test]
fn audio_apply_now_restarts_the_same_track_at_final_consumption() {
    let sandbox = Sandbox::new("audio-apply-now");
    neutral_transport_settings(&sandbox);
    let music = sandbox.paths.root().join("generated.wav");
    wave(&music, "Apply now", 48000, 2, 48000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &music, 1);
    let track = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Float32);
    command(&app, || Command::Play);
    let initial = admitted(&app, track);
    simulation.credit.store(64, Ordering::Release);
    let before = wait_view(&app, |view| {
        view.playback.as_ref().unwrap().played_position_frames >= 64
    });
    let position = before.playback.as_ref().unwrap().played_position_frames;
    mode_format(&app, ExclusiveFormat::Pcm16);
    let stale = wait_view(&app, |view| view.audio.apply_target.is_some())
        .audio.apply_target.unwrap();
    mode_format(&app, ExclusiveFormat::Pcm24);
    let pending = wait_view(&app, |view| {
        view.audio.apply_target.is_some_and(|target| target.revision > stale.revision)
    });
    let target = pending.audio.apply_target.unwrap();
    assert_eq!(pending.audio.session.active(), initial.audio.session.active());
    loop {
        match app.try_apply_audio(stale) {
            Err(CommandAdmission::Busy) => thread::yield_now(),
            result => {
                assert_eq!(result, Err(CommandAdmission::Superseded));
                break;
            }
        }
    }
    assert_eq!(simulation.output_audit().0, 1);
    simulation.halt_credit.store(24, Ordering::Release);
    submit_audio_apply(&app, target);
    let resumed = wait_view(&app, |view| {
        view.audio.session.active() == Some(pending.audio.session.saved())
            && view.playback.as_ref().is_some_and(|device| {
                device.generation != target.generation && device.state == DeviceState::Playing
            })
    });
    assert_eq!(resumed.playing, Some(track));
    assert_eq!(resumed.queues.selected, pending.queues.selected);
    assert_eq!(resumed.queues.last_retirement.unwrap().consumed_frame, Some(position + 24));
    assert_eq!(resumed.playback.as_ref().unwrap().position_frames, position + 24);
    assert_actual(&resumed, expected(48_000, 2, 24, 24, false));
    assert_eq!(simulation.output_audit().0, 2);
    assert_eq!(simulation.retired_started_outputs(), 1);

    let pause = tracked_transport(&app, true);
    wait_view(&app, |view| {
        view.transport_settled(pause)
            && view.playback.as_ref().is_some_and(|device| device.state == DeviceState::Paused)
    });
    mode_format(&app, ExclusiveFormat::Pcm16);
    let paused = current_view(&app);
    assert!(paused.audio.apply_target.is_none());
    assert!(paused.audio.session.pending());
    assert_eq!(simulation.output_audit().0, 2);
    finish(app);
}

#[test]
fn audio_apply_now_respects_stop_and_keeps_failed_settings_pending() {
    for stop in [true, false] {
        let sandbox = Sandbox::new("audio-apply-now-interrupted");
        neutral_transport_settings(&sandbox);
        let music = sandbox.paths.root().join("generated.wav");
        wave(&music, "Apply now interrupted", 48000, 2, 48000);
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let page = import(&app, &music, 1);
        let track = select(&app, &page, 0);
        drop(page);
        mode_format(&app, ExclusiveFormat::Pcm16);
        command(&app, || Command::Play);
        let initial = admitted(&app, track);
        simulation.credit.store(64, Ordering::Release);
        let before = wait_view(&app, |view| {
            view.playback.as_ref().unwrap().played_position_frames >= 64
        });
        let position = before.playback.as_ref().unwrap().played_position_frames;
        mode_format(&app, ExclusiveFormat::Float32);
        let pending = wait_view(&app, |view| view.audio.apply_target.is_some());
        let target = pending.audio.apply_target.unwrap();
        let held = simulation.halt_gate.arm();
        submit_audio_apply(&app, target);
        wait_view(&app, |view| {
            view.audio.applying_revision == Some(target.revision)
                && simulation.halt_gate.reached.load(Ordering::Acquire)
        });
        assert_eq!(simulation.output_audit().0, 1);
        if stop {
            raw_command(&app, || Command::Stop);
            wait_view(&app, |view| !view.transport_stoppable);
        } else {
            simulation.integer_only.store(true, Ordering::Release);
        }
        drop(held);
        let completed = wait_view(&app, |view| {
            !view.queues.busy
                && view.audio.applying_revision.is_none()
                && view.playback.as_ref().is_some_and(|device| {
                    if stop {
                        device.state == DeviceState::Stopped && device.output_stop_acknowledged
                    } else {
                        device.failure.is_some()
                    }
                })
        });
        assert_eq!(completed.audio.session.saved(), pending.audio.session.saved());
        assert!(completed.audio.session.pending());
        assert!(completed.audio.apply_target.is_none());
        if stop {
            assert_eq!(completed.audio.session.active(), None);
            assert_eq!(simulation.output_audit().0, 1);
            assert_eq!(completed.playback.as_ref().unwrap().position_frames, 0);
        } else {
            assert_eq!(completed.audio.session.active(), initial.audio.session.active());
            assert_eq!(completed.queues.last_retirement.unwrap().consumed_frame, Some(position));
            assert!(completed.error.is_some());
            assert_eq!(simulation.output_audit().0, 2);
        }
        finish(app);
    }
}

#[test]
fn audio_apply_now_preserves_the_retiring_output_device_loss() {
    let sandbox = Sandbox::new("audio-apply-device-loss");
    neutral_transport_settings(&sandbox);
    let music = sandbox.paths.root().join("generated.wav");
    wave(&music, "Apply now device loss", 48000, 2, 48000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &music, 1);
    let track = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Play);
    let initial = admitted(&app, track);
    simulation.credit.store(64, Ordering::Release);
    wait_view(&app, |view| view.playback.as_ref().unwrap().played_position_frames >= 64);
    mode_format(&app, ExclusiveFormat::Pcm24);
    let target = wait_view(&app, |view| view.audio.apply_target.is_some())
        .audio.apply_target.unwrap();

    let held = simulation.wait_gate.arm();
    wait_view(&app, |_| simulation.wait_gate.reached.load(Ordering::Acquire));
    submit_audio_apply(&app, target);
    wait_view(&app, |view| {
        view.audio.applying_revision == Some(target.revision)
            && view.playback.as_ref().unwrap().state == DeviceState::StoppingIO
    });
    simulation.review_device_changed.store(true, Ordering::Release);
    drop(held);
    let lost = wait_view(&app, |view| {
        !view.queues.busy
            && view.audio.applying_revision.is_none()
            && view.playback.as_ref().unwrap().state == DeviceState::DeviceLost
    });
    let retirement = lost.queues.last_retirement.unwrap();
    assert!(retirement.reusable && retirement.output_owner_joined);
    assert_eq!(retirement.retired_generation, target.generation);
    assert_eq!(lost.playback.as_ref().unwrap().failure, Some(DeviceFailure::Native(NativeError::DeviceLost)));
    assert_eq!(lost.audio.session.active(), initial.audio.session.active());
    assert!(lost.audio.session.pending());
    assert_eq!(simulation.output_audit().0, 1);

    command(&app, || Command::Play);
    let resumed = admitted(&app, track);
    assert_eq!(resumed.audio.session.active(), Some(resumed.audio.session.saved()));
    assert_eq!(resumed.playback.as_ref().unwrap().position_frames, retirement.consumed_frame.unwrap());
    assert_eq!(simulation.output_audit().0, 2);
    finish(app);
}

#[test]
fn workspace_settings_session_pause_resume_preserves_consumed_frames_and_real_stop_resets() {
    let sandbox = Sandbox::new("ui-play-pause-release");
    neutral_transport_settings(&sandbox);
    let music = sandbox.paths.root().join("generated.wav");
    wave(&music, "Generated UI transport", 48000, 2, 48000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &music, 1);
    let track = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Float32);
    let play = tracked_transport(&app, false);
    let started = admitted(&app, track);
    assert!(started.transport_settled(play));
    simulation.credit.store(64, Ordering::Release);
    wait_view(&app, |v| {
        v.playback
            .as_ref()
            .is_some_and(|p| p.played_position_frames >= 64)
    });
    let pause = tracked_transport(&app, true);
    let paused = wait_view(&app, |v| {
        v.transport_settled(pause)
            && v.playback
                .as_ref()
                .is_some_and(|p| p.state == DeviceState::Paused && p.output_stop_acknowledged)
    });
    let position = paused.playback.as_ref().unwrap().played_position_frames;
    assert!(position >= 64);
    assert!(!paused.transport_stoppable);
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.released)
    );
    let play = tracked_transport(&app, false);
    let resumed = admitted(&app, track);
    assert!(resumed.transport_settled(play));
    assert_eq!(
        resumed.playback.as_ref().unwrap().played_position_frames,
        position
    );
    assert_eq!(
        resumed.playback.as_ref().unwrap().source_session,
        started.playback.as_ref().unwrap().source_session
    );
    // Genuine internal Stop still releases and explicitly resets the origin.
    command(&app, || Command::Stop);
    wait_view(&app, |v| {
        v.playback
            .as_ref()
            .is_some_and(|p| p.state == DeviceState::Stopped && p.output_stop_acknowledged)
    });
    ui_transport_command(&app, false);
    let replay = admitted(&app, track);
    assert_eq!(replay.playback.as_ref().unwrap().played_position_frames, 0);
    finish(app);
}

#[test]
fn navigation_scope_same_track_replay_retires_pending_navigation() {
    let sandbox = Sandbox::new("navigation-replay-retirement");
    super::navigation_revision_tests::replacement_after_held_next(&sandbox, true);
}

#[test]
fn activation_stale_import_and_query_pages_never_start_previous_selection() {
    let sandbox = Sandbox::new("m4-activation-import-page");
    let input = two_sources(&sandbox, 100_000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let old = import(&app, &input, 2);
    let first = select(&app, &old, 0);
    let second = old.page.as_ref().unwrap().rows()[1].id();
    let stamp = old.page.as_ref().unwrap().stamp();
    drop(old);
    let added = input.join("c.wav");
    wave(&added, "c", 44_100, 2, 8192);
    let refreshed = import(&app, &added, 3);
    assert!(refreshed.query_generation > stamp.query_generation);
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Activate {
        track: second,
        stamp,
    });
    command(&app, || Command::Gain(0.25)); // ordered owner acknowledgment, no source/output
    let rejected = wait_view(&app, |view| view.gain == 0.25);
    assert_eq!(rejected.selected, Some(first));
    assert!(rejected.playing.is_none() && rejected.playback.is_none());
    assert!(simulation.attempts.lock().unwrap().is_empty());
    let current_stamp = refreshed.page.as_ref().unwrap().stamp();
    command(&app, || {
        Command::Query(Query::new("b", Direction::Ascending).unwrap())
    });
    let filtered = wait_view(&app, |view| {
        view.count == 1
            && view
                .page
                .as_ref()
                .is_some_and(|page| page.rows()[0].id() == second)
    });
    command(&app, || Command::Activate {
        track: second,
        stamp: current_stamp,
    });
    command(&app, || Command::Gain(0.0));
    let rejected = wait_view(&app, |view| view.gain == 0.0);
    assert_eq!(rejected.selected, Some(first));
    assert!(rejected.playing.is_none() && rejected.playback.is_none());
    let stamp = filtered.page.as_ref().unwrap().stamp();
    command(&app, || Command::Activate {
        track: second,
        stamp,
    });
    let valid = admitted(&app, second);
    assert_eq!(valid.selected, Some(second));
    assert_eq!(valid.playing_title.as_ref(), "b");
    finish(app);
}

#[test]
fn activation_repeats_resume_and_explicit_replacement_follow_activated_identity() {
    let sandbox = Sandbox::new("m4-activation-transport");
    neutral_transport_settings(&sandbox);
    let input = two_sources(&sandbox, 100_000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &input, 2);
    let first = page.page.as_ref().unwrap().rows()[0].id();
    let second = page.page.as_ref().unwrap().rows()[1].id();
    let stamp = page.page.as_ref().unwrap().stamp();
    mode_format(&app, ExclusiveFormat::Pcm16);
    assert!(current_view(&app).selected.is_none());
    command(&app, || Command::Activate {
        track: first,
        stamp,
    });
    let started = admitted(&app, first);
    let generation = started.playback.as_ref().unwrap().generation;
    for _ in 0..20 {
        command(&app, || Command::Activate {
            track: first,
            stamp,
        });
    }
    select(&app, &page, 1); // ordered acknowledgment, independent selection
    let active = wait_view(&app, |s| {
        !s.queues.busy && s.queues.operation == s.queues.completed
    });
    assert_eq!(active.playing, Some(first));
    assert_eq!(active.selected, Some(second));
    assert_eq!(active.playback.as_ref().unwrap().generation, generation,
        "Activation changed the original output: before={:?}, after={:?}", started.queues, active.queues);
    command(&app, || Command::Pause);
    wait_view(&app, |view| {
        view.playback
            .as_ref()
            .is_some_and(|p| p.state == DeviceState::Paused && p.output_stop_acknowledged)
    });
    command(&app, || Command::Activate {
        track: first,
        stamp,
    });
    let resumed = admitted(&app, first);
    assert_eq!(resumed.selected, Some(first));
    assert!(resumed.playback.as_ref().unwrap().generation > generation);
    command(&app, || Command::Activate {
        track: second,
        stamp,
    });
    let replaced = admitted(&app, second);
    assert_eq!(replaced.selected, Some(second));
    assert_eq!(replaced.playing_title.as_ref(), "b");
    assert_eq!(replaced.sample_rate, 48_000);
    finish(app);
}

#[test]
fn activation_pending_replacement_then_stop_fences_output_admission() {
    let sandbox = Sandbox::new("m4-activation-pending-stop");
    let input = two_sources(&sandbox, 100_000);
    let simulation = Arc::new(Simulation::default());
    let gate = Arc::new(SetupGate {
        entered: AtomicBool::new(false),
        released: Mutex::new(false),
        wake: Condvar::new(),
    });
    let setup = gate.clone();
    let output = simulation.clone();
    let app = Application::spawn_with_factory(sandbox.paths.clone(), move |engine, request| {
        if !setup.entered.swap(true, Ordering::AcqRel) {
            let guard = setup.released.lock().unwrap();
            let (guard, timed) = setup
                .wake
                .wait_timeout_while(guard, Duration::from_secs(10), |released| !*released)
                .unwrap();
            if timed.timed_out() && !*guard {
                return Err(DeviceControlError::InvalidSource);
            }
        }
        create_playback(output.clone(), engine, request)
    })
    .unwrap();
    wait_view(&app, |view| view.state == ApplicationState::Ready);
    command(&app, || Command::Gain(0.0));
    wait_view(&app, |view| view.gain == 0.0);
    let page = import(&app, &input, 2);
    let first = page.page.as_ref().unwrap().rows()[0].id();
    let second = page.page.as_ref().unwrap().rows()[1].id();
    let stamp = page.page.as_ref().unwrap().stamp();
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Activate {
        track: first,
        stamp,
    });
    let start = Instant::now();
    while !gate.entered.load(Ordering::Acquire) {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
    command(&app, || Command::Activate {
        track: second,
        stamp,
    });
    command(&app, || Command::Stop);
    command(&app, || Command::Gain(0.25)); // ordered acknowledgment after Stop, no started source
    gate.release();
    let stopped = wait_view(&app, |view| view.gain == 0.25);
    assert_eq!(stopped.selected, Some(second));
    assert!(stopped.playing.is_none());
    assert!(
        stopped
            .playback
            .as_ref()
            .is_none_or(|p| p.submitted_content_frames == 0)
    );
    command(&app, || Command::Gain(0.0));
    wait_view(&app, |view| view.gain == 0.0);
    command(&app, || Command::Activate {
        track: second,
        stamp,
    });
    let valid = admitted(&app, second);
    assert_eq!(valid.playing_title.as_ref(), "b");
    finish(app);
}
#[test]
fn library_ui_batch_prepared_labels_survive_page_eviction() {
    let sandbox = Sandbox::new("library-ui-batch-labels");
    let source = sandbox.paths.root().join("generated.wav");
    wave(&source, "Viewport 曲", 48_000, 2, 8192);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &source, 1);
    let selected = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Play);
    let before = admitted(&app, selected);
    assert_eq!(before.playing_title.as_ref(), "Viewport 曲");
    let source_session = before.playback.unwrap().source_session;
    command(&app, || Command::Query(Query::new("no matches", Direction::Ascending).unwrap()));
    let after = wait_view(&app, |view| {
        view.count == 0 && view.page.as_ref().is_some_and(|p| p.rows().is_empty())
    });
    assert_eq!(after.playing, Some(selected));
    assert_eq!(after.playback.unwrap().source_session, source_session);
    assert_eq!(after.playing_title.as_ref(), "Viewport 曲");
    assert_eq!(after.playing_artist, before.playing_artist);
    finish(app);
}

#[test]
fn parity_viewport_import_refresh_and_eviction_preserve_transport_and_pause_resume() {
    let sandbox = Sandbox::new("parity-import-transport");
    // This case exercises transport/import ownership on synthetic output, not
    // startup DSP qualification for its Exclusive fixture endpoint.
    let defaults = crate::eq_contract::EqDocument::default();
    let eq = defaults
        .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
            profile: defaults.active_profile_id,
            mode: crate::eq_contract::ReplayGainMode::Disabled,
        })
        .unwrap();
    settings::save_settings(
        &sandbox.paths,
        &Settings {
            eq,
            ..Default::default()
        },
    )
    .unwrap();
    let input = two_sources(&sandbox, 100_000);
    let simulation = Arc::new(Simulation::default());
    // Give each generated output real consumed-clock credit. This scenario
    // exercises Pause of running content, including after the import refresh.
    simulation.consumption_target.store(u64::from(PERIOD), Ordering::Release);
    let app = application(&sandbox, &simulation);
    let initial = import(&app, &input, 2);
    mode_format(&app, ExclusiveFormat::Pcm16);
    let first = initial.page.as_ref().unwrap().rows()[0].id();
    let second = initial.page.as_ref().unwrap().rows()[1].id();
    let stale = initial.page.as_ref().unwrap().stamp();
    command(&app, || Command::Viewport {
        offsets: [0, 128],
        query_generation: initial.query_generation,
    });
    drop(initial);
    let pages = wait_view(&app, |v| v.viewport_pages.len() == 2);
    let stamp = pages
        .viewport_pages
        .iter()
        .find(|p| p.offset() == 0)
        .unwrap()
        .stamp();
    drop(pages);
    command(&app, || Command::Activate {
        track: first,
        stamp,
    });
    let playing = admitted(&app, first);
    let mut session = playing.playback.as_ref().unwrap().generation;
    drop(playing);
    wait_view(&app, |v| v.playback.as_ref().is_some_and(|p| {
        p.generation == session && p.clock_available && p.played_position_frames > 0
    }));
    command(&app, || Command::SelectStamped {
        track: second,
        stamp,
    });
    wait_view(&app, |v| {
        v.selected == Some(second) && v.playing == Some(first)
    });
    let added = input.join("c.wav");
    wave(&added, "c", 44_100, 2, 8192);
    let previous_import = current_view(&app).import.request_id;
    command(&app, || Command::Import(added.clone()));
    let availability = wait_view(&app, |v| {
        v.import.request_id > previous_import
            && matches!(
                v.import.status,
                crate::import::ImportStatus::WaitingForPlayback
                    | crate::import::ImportStatus::Deferred
            )
    });
    assert_eq!(availability.playing, Some(first));
    assert_eq!(availability.playback.as_ref().unwrap().generation, session);
    if availability.import.status == crate::import::ImportStatus::WaitingForPlayback {
        assert!(!availability.import.finished() && !availability.import.retired);
    }
    let request = availability.import.request_id;
    // Pending Work may acknowledge retirement before a UI observation of the
    // Retiring phase. Require its exact terminal outcome, not a transient poll.
    let deferred = wait_view(&app, |v| {
        v.import.request_id == request
            && v.import.status == crate::import::ImportStatus::Deferred
            && v.import.retired
    });
    assert_eq!(
        deferred.import.probe_stop_reason,
        crate::metadata::technical::ProbeStopReason::AvailabilityExpired
    );
    assert_eq!(deferred.import.errors, 0);
    assert_eq!(deferred.import.parsed, 0);
    assert_eq!(deferred.import.committed, 0);
    assert_eq!(deferred.import.marked_missing, 0);
    assert!(!deferred.import.completion_fence && !deferred.import.reconciliation_complete);
    assert_eq!(deferred.playing, Some(first));
    assert_eq!(deferred.selected, Some(second));
    assert_eq!(deferred.playback.as_ref().unwrap().generation, session);
    // The import's one bounded availability allowance expired without replacing
    // playback or inventing a file error. Pause and retry explicitly.
    command(&app, || Command::Pause);
    wait_view(&app, |v| {
        v.playback.as_ref().is_some_and(|p| {
            p.state == DeviceState::Paused && p.worker_completed && p.output_stop_acknowledged
        })
    });
    command(&app, || Command::Import(added.clone()));
    let refreshed = wait_view(&app, |v| {
        v.import.finished()
            && v.count == 3
            && v.viewport_pages.len() == 2
            && v.query_generation > stamp.query_generation
    });
    let current = refreshed
        .viewport_pages
        .iter()
        .find(|p| p.offset() == 0)
        .unwrap()
        .stamp();
    assert_eq!(refreshed.playing, Some(first));
    drop(refreshed);
    command(&app, || Command::Activate {
        track: first,
        stamp: current,
    });
    session = admitted(&app, first).playback.as_ref().unwrap().generation;
    wait_view(&app, |v| v.playback.as_ref().is_some_and(|p| {
        p.generation == session && p.clock_available && p.played_position_frames > 0
    }));
    command(&app, || Command::SelectStamped {
        track: second,
        stamp: current,
    });
    wait_view(&app, |v| {
        v.selected == Some(second) && v.playing == Some(first)
    });
    command(&app, || Command::Activate {
        track: second,
        stamp: stale,
    });
    command(&app, || Command::Gain(0.0));
    let rejected = wait_view(&app, |v| v.gain == 0.0);
    assert_eq!(rejected.playing, Some(first));
    assert_eq!(rejected.playback.as_ref().unwrap().generation, session);
    drop(rejected);
    command(&app, || Command::Pause);
    wait_view(&app, |v| {
        v.playback
            .as_ref()
            .is_some_and(|p| p.state == DeviceState::Paused && p.output_stop_acknowledged)
    });
    command(&app, || Command::Activate {
        track: first,
        stamp: current,
    });
    admitted(&app, first);
    command(&app, || Command::Viewport {
        offsets: [128, 256],
        query_generation: current.query_generation,
    });
    wait_view(&app, |v| {
        v.viewport_pages.len() == 2 && v.viewport_pages.iter().all(|p| p.offset() >= 128)
    });
    command(&app, || Command::Activate {
        track: second,
        stamp: current,
    });
    command(&app, || Command::Gain(0.25));
    let rejected = wait_view(&app, |v| v.gain == 0.25);
    assert_eq!(rejected.playing, Some(first));
    assert_eq!(rejected.selected, Some(first));
    drop(rejected);
    command(&app, || Command::Stop);
    wait_view(&app, |v| {
        v.playback
            .as_ref()
            .is_some_and(|p| p.output_stop_acknowledged)
    });
    finish(app);
}

fn row_ticket(app: &Application, activate: bool) -> RowTicket {
    let start = Instant::now();
    loop {
        match app.begin_row(activate) {
            Ok(ticket) => return ticket,
            Err(CommandAdmission::Busy) => thread::yield_now(),
            Err(error) => panic!("row ticket: {error:?}"),
        }
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
fn dispatch_row(intent: &mut RowIntent, app: &Application, id: TrackId, stamp: PageStamp) {
    let start = Instant::now();
    loop {
        if let Some(snapshot) = app.snapshot() {
            match intent.advance(app, &snapshot, intent.index, Some((id, stamp))) {
                RowProgress::Submitted(track) => {
                    assert_eq!(track, id);
                    return;
                }
                RowProgress::Pending => thread::yield_now(),
                progress => panic!("unexpected {progress:?}"),
            }
        }
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
#[test]
fn parity_correction_deferred_enter_is_fenced_by_newer_transport_and_close() {
    for control in 0..7 {
        let sandbox = Sandbox::new("parity-row-fence");
        let input = two_sources(&sandbox, 100_000);
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let initial = import(&app, &input, 2);
        mode_format(&app, ExclusiveFormat::Pcm16);
        let page = initial.page.as_ref().unwrap();
        let id = page.rows()[1].id();
        let stamp = page.stamp();
        let mut pending = RowIntent::new(1, stamp, row_ticket(&app, true));
        assert_eq!(
            pending.advance(&app, &initial, 1, None),
            RowProgress::Pending
        );
        command(&app, || match control {
            0 => Command::Stop,
            1 => Command::Pause,
            2 => Command::Mode(OutputMode::Shared),
            3 => Command::ExclusiveFormat(ExclusiveFormat::Pcm24),
            4 => Command::Previous,
            5 => Command::Next,
            _ => Command::Play,
        });
        // Ordered owner acknowledgment, not a sleep or assumed UI frame.
        command(&app, || Command::Gain(0.25));
        let acknowledged = wait_view(&app, |s| s.gain == 0.25);
        assert_eq!(
            pending.advance(&app, &acknowledged, 1, Some((id, stamp))),
            RowProgress::Finished(RowOutcome::Superseded)
        );
        assert!(acknowledged.playing.is_none());
        assert!(simulation.attempts.lock().unwrap().is_empty());
        let mut closing = RowIntent::new(1, stamp, row_ticket(&app, true));
        app.request_close();
        assert_eq!(
            closing.advance(&app, &acknowledged, 1, Some((id, stamp))),
            RowProgress::Finished(RowOutcome::Superseded)
        );
        finish(app);
    }
}
#[test]
fn parity_correction_owner_rejection_retires_same_generation_row_after_page_returns() {
    let sandbox = Sandbox::new("parity-row-rejection");
    let input = two_sources(&sandbox, 100_000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let initial = import(&app, &input, 2);
    let page = initial.page.as_ref().unwrap();
    let a = page.rows()[0].id();
    let b = page.rows()[1].id();
    let stamp = page.stamp();
    command(&app, || Command::SelectStamped { track: a, stamp });
    wait_view(&app, |s| s.selected == Some(a));
    command(&app, || Command::Viewport {
        offsets: [128, 256],
        query_generation: stamp.query_generation,
    });
    wait_view(&app, |s| {
        s.viewport_pages.len() == 2 && s.viewport_pages.iter().all(|p| p.offset() >= 128)
    });
    let mut pending = RowIntent::new(1, stamp, row_ticket(&app, false));
    dispatch_row(&mut pending, &app, b, stamp);
    let rejected = wait_view(&app, |s| {
        s.row_ack.is_some_and(|a| a.outcome == RowOutcome::Rejected)
    });
    assert_eq!(rejected.selected, Some(a));
    command(&app, || Command::Viewport {
        offsets: [0, 128],
        query_generation: stamp.query_generation,
    });
    let restored = wait_view(&app, |s| s.viewport_pages.iter().any(|p| p.offset() == 0));
    assert_eq!(restored.query_generation, stamp.query_generation);
    assert_eq!(
        pending.advance(&app, &restored, 1, Some((b, stamp))),
        RowProgress::Finished(RowOutcome::Rejected)
    );
    // No retry-driven playback or selection after restoration.
    assert_eq!(restored.selected, Some(a));
    assert!(simulation.attempts.lock().unwrap().is_empty());
    finish(app);
}
#[test]
fn parity_correction_repeat_enter_supersedes_older_ticket_but_gain_does_not() {
    let sandbox = Sandbox::new("parity-row-repeat");
    let input = two_sources(&sandbox, 100_000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let initial = import(&app, &input, 2);
    mode_format(&app, ExclusiveFormat::Pcm16);
    let page = initial.page.as_ref().unwrap();
    let id = page.rows()[0].id();
    let stamp = page.stamp();
    let mut older = RowIntent::new(0, stamp, row_ticket(&app, true));
    let mut latest = RowIntent::new(0, stamp, row_ticket(&app, true));
    command(&app, || Command::Gain(0.25));
    let gain = wait_view(&app, |s| s.gain == 0.25);
    assert_eq!(
        older.advance(&app, &gain, 0, Some((id, stamp))),
        RowProgress::Finished(RowOutcome::Superseded)
    );
    assert_eq!(latest.advance(&app, &gain, 0, None), RowProgress::Pending);
    command(&app, || Command::Gain(0.0));
    wait_view(&app, |s| s.gain == 0.0);
    dispatch_row(&mut latest, &app, id, stamp);
    let playing = admitted(&app, id);
    let generation = playing.playback.as_ref().unwrap().generation;
    let accepted = wait_view(&app, |s| {
        s.row_ack.is_some_and(|a| a.outcome == RowOutcome::Accepted)
    });
    assert_eq!(
        latest.advance(&app, &accepted, 0, Some((id, stamp))),
        RowProgress::Finished(RowOutcome::Accepted)
    );
    let mut repeated = RowIntent::new(0, stamp, row_ticket(&app, true));
    dispatch_row(&mut repeated, &app, id, stamp);
    let repeated_ack = wait_view(&app, |s| {
        s.row_ack.is_some_and(|a| a.ticket == repeated.ticket)
    });
    assert_eq!(
        repeated_ack.playback.as_ref().unwrap().generation,
        generation
    );
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    command(&app, || Command::Pause);
    wait_view(&app, |s| {
        s.playback
            .as_ref()
            .is_some_and(|p| p.state == DeviceState::Paused && p.output_stop_acknowledged)
    });
    let mut resume = RowIntent::new(0, stamp, row_ticket(&app, true));
    dispatch_row(&mut resume, &app, id, stamp);
    admitted(&app, id);
    assert_eq!(simulation.attempts.lock().unwrap().len(), 2);
    finish(app);
}
#[test]
fn parity_correction_newer_navigation_replacement_cannot_be_overtaken_by_deferred_enter() {
    let sandbox = Sandbox::new("parity-row-navigation");
    neutral_transport_settings(&sandbox);
    let input = two_sources(&sandbox, 100_000);
    wave(&input.join("c.wav"), "c", 32_000, 2, 100_000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let initial = import(&app, &input, 3);
    mode_format(&app, ExclusiveFormat::Pcm16);
    let page = initial.page.as_ref().unwrap();
    let stamp = page.stamp();
    let a = page.rows()[0].id();
    let b = page.rows()[1].id();
    let c = page.rows()[2].id();
    drop(initial);
    select_fixture_queue(&app, [a, b]);
    command(&app, || Command::Play);
    admitted(&app, a);
    let mut older = RowIntent::new(2, stamp, row_ticket(&app, true));
    command(&app, || Command::Next);
    let newer = admitted(&app, b);
    assert_actual(&newer, expected(48_000, 1, 16, 16, false));
    assert_eq!(
        older.advance(&app, &newer, 2, Some((c, stamp))),
        RowProgress::Finished(RowOutcome::Superseded)
    );
    assert_eq!(newer.playing, Some(b));
    finish(app);
    let attempts = simulation.attempts.lock().unwrap();
    assert!(attempts.iter().all(|request| {
        request.exclusive_format.is_some_and(|format| format.rate != 32_000)
    }), "The superseded row must never open its output");
}

#[test]
fn parity_correction_active_transport_cannot_resume_from_older_deferred_row() {
    for control in 0..5 {
        let sandbox = Sandbox::new("parity-active-row-fence");
        neutral_transport_settings(&sandbox);
        let input = two_sources(&sandbox, 100_000);
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let initial = import(&app, &input, 2);
        mode_format(&app, ExclusiveFormat::Pcm16);
        let page = initial.page.as_ref().unwrap();
        let stamp = page.stamp();
        let a = page.rows()[0].id();
        let b = page.rows()[1].id();
        command(&app, || Command::Activate { track: a, stamp });
        admitted(&app, a);
        let mut pending = RowIntent::new(1, stamp, row_ticket(&app, true));
        command(&app, || match control {
            0 => Command::Stop,
            1 => Command::Pause,
            2 => Command::Mode(OutputMode::Shared),
            3 => Command::ExclusiveFormat(ExclusiveFormat::Pcm24),
            _ => Command::Previous,
        });
        command(&app, || Command::Gain(0.25));
        let after = wait_view(&app, |s| s.gain == 0.25);
        assert_eq!(
            pending.advance(&app, &after, 1, Some((b, stamp))),
            RowProgress::Finished(RowOutcome::Superseded)
        );
        if control == 1 {
            wait_view(&app, |v| {
                v.playback.as_ref().is_some_and(|p| {
                    p.state == DeviceState::Paused
                        && p.worker_completed
                        && p.output_stop_acknowledged
                })
            });
        }
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        finish(app);
    }
}

#[test]
fn parity_r5_retired_deferred_enter_cannot_autoplay_after_return_retry_and_fresh_enter_plays() {
    let sandbox = Sandbox::new("r5-explicit-row-recovery");
    let input = two_sources(&sandbox, 100_000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let initial = import(&app, &input, 2);
    mode_format(&app, ExclusiveFormat::Pcm16);
    let page = initial.page.as_ref().unwrap();
    let stamp = page.stamp();
    let b = page.rows()[1].id();
    let mut displaced = RowIntent::new(1, stamp, row_ticket(&app, true));
    assert!(displaced.displace([128, 256]));
    for _ in 0..1000 {
        assert_eq!(
            displaced.advance(&app, &initial, 1, Some((b, stamp))),
            RowProgress::Finished(RowOutcome::Superseded)
        );
    }
    let mut older = RowIntent::new(1, stamp, row_ticket(&app, true));
    let mut repeated = RowIntent::new(1, stamp, row_ticket(&app, true));
    let mut failed = initial.clone();
    failed.page_failures[0] = Some(PageLoadFailure {
        stamp,
        offset: 0,
        request_generation: failed.page_request_generation,
        error: "Generated page failure".into(),
    });
    assert_eq!(
        older.advance(&app, &failed, 1, None),
        RowProgress::Finished(RowOutcome::Superseded)
    );
    assert_eq!(
        repeated.advance(&app, &failed, 1, None),
        RowProgress::Finished(RowOutcome::Rejected)
    );
    command(&app, || Command::RetryPages {
        query_generation: stamp.query_generation,
        request_generation: initial.page_request_generation,
    });
    let retried = wait_view(&app, |s| {
        s.page_request_generation > initial.page_request_generation
    });
    assert_eq!(
        repeated.advance(&app, &retried, 1, Some((b, stamp))),
        RowProgress::Finished(RowOutcome::Rejected)
    );
    assert!(simulation.attempts.lock().unwrap().is_empty());
    assert!(retried.playing.is_none());
    let mut stopped = RowIntent::new(1, stamp, row_ticket(&app, true));
    command(&app, || Command::Stop);
    command(&app, || Command::Gain(0.25));
    let after_stop = wait_view(&app, |s| s.gain == 0.25);
    assert_eq!(
        stopped.advance(&app, &after_stop, 1, Some((b, stamp))),
        RowProgress::Finished(RowOutcome::Superseded)
    );
    command(&app, || Command::Gain(0.0));
    wait_view(&app, |s| s.gain == 0.0);
    let mut fresh = RowIntent::new(1, stamp, row_ticket(&app, true));
    dispatch_row(&mut fresh, &app, b, stamp);
    admitted(&app, b);
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    finish(app);
}

#[test]
fn parity_r6_fatal_library_stops_pinned_audio_without_reopening_or_autoplay() {
    let sandbox = Sandbox::new("r6-pinned-stop");
    let input = two_sources(&sandbox, 100_000);
    let simulation = Arc::new(Simulation::default());
    let mut owner = super::tests::owner(&sandbox);
    owner.query = Query::new("", Direction::Ascending).unwrap();
    owner.token = owner.library.select_query(owner.query.clone()).unwrap();
    owner.view.query_generation = owner.token.generation();
    owner.view.gain = 0.0;
    configure_owner(&mut owner, ExclusiveFormat::Pcm16);
    owner.page_retry = true;
    owner.count_retry = true;
    let fake = simulation.clone();
    owner.playback_factory = Some(Box::new(move |engine, request| {
        create_playback(fake.clone(), engine, request)
    }));
    let fault = owner.library.fault_trigger();
    let shared = owner.shared.clone();
    let thread = thread::spawn(move || owner.run());
    let app = Application {
        shared,
        owner: std::sync::Mutex::new((Some(thread), false)),
    };
    wait_view(&app, |s| s.state == ApplicationState::Ready);
    let imported = import(&app, &input, 2);
    let page = imported.page.unwrap();
    let id = page.rows()[0].id();
    command(&app, || Command::Activate {
        track: id,
        stamp: page.stamp(),
    });
    wait_view(&app, |s| {
        s.playing == Some(id)
            && s.playback
                .as_ref()
                .is_some_and(|p| p.state == DeviceState::Playing)
    });
    fault(2);
    let start = Instant::now();
    loop {
        if app.snapshot().is_some_and(|s| s.library_failure.is_some())
            && simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .all(|r| r.released)
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
    let attempts = simulation.attempts.lock().unwrap().len();
    command(&app, || Command::Play);
    command(&app, || Command::Next);
    command(&app, || Command::Gain(0.0));
    app.request_close();
    let start = Instant::now();
    while !app.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(simulation.attempts.lock().unwrap().len(), attempts);
    assert!(matches!(app.join(), Err(ApplicationCloseError::Shutdown(_))));
}
fn fatal_during_output_setup(old_owner: bool) {
    let sandbox = Sandbox::new("r6b-setup-fault");
    neutral_transport_settings(&sandbox);
    let mut owner = super::tests::owner(&sandbox);
    let music = sandbox.paths.root().join("generated");
    fs::create_dir(&music).unwrap();
    wave(&music.join("a.wav"), "A", 44100, 2, 48000);
    wave(&music.join("b.wav"), "B", 48000, 2, 48000);
    owner.query = Query::new("", crate::query::Direction::Ascending).unwrap();
    owner.view.gain = 0.0;
    configure_owner(&mut owner, ExclusiveFormat::Pcm16);
    owner.initialize_eq_coordinator(neutral_transport_document()).unwrap();
    let simulation = Arc::new(Simulation::default());
    let trigger = owner.library.fault_trigger();
    let failed = owner.library.failure_reader();
    let fail = move || {
        trigger(2);
        let begin = Instant::now();
        while !failed() {
            assert!(begin.elapsed() < Duration::from_secs(5));
            thread::yield_now();
        }
    };
    let output = simulation.clone();
    if old_owner {
        *simulation.close_hook.lock().unwrap() = Some(Box::new(fail));
        owner.playback_factory = Some(Box::new(move |engine, request| {
            create_playback(output.clone(), engine, request)
        }));
    } else {
        owner.playback_factory = Some(Box::new(move |engine, request| {
            fail();
            create_playback(output.clone(), engine, request)
        }));
    }
    let (app, _) = super::settled_count_tests::launch(owner);
    let page = import(&app, &music, 2).page.unwrap();
    let [first, second] = [page.rows()[0].id(), page.rows()[1].id()];
    let stamp = page.stamp();
    drop(page);
    if old_owner {
        command(&app, || Command::Activate { track: first, stamp });
        admitted(&app, first);
    }
    command(&app, || Command::Activate { track: second, stamp });
    let failed = wait_view(&app, |v| v.library_failure.is_some());
    assert_eq!(failed.state, ApplicationState::Error);
    assert_ne!(failed.playing, Some(second));
    assert_eq!(
        simulation.attempts.lock().unwrap().len(),
        usize::from(old_owner),
        "No new native setup may acquire output after library failure"
    );
    assert!(matches!(app.join(), Err(ApplicationCloseError::Shutdown(_))));
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.released)
    );
}

#[test]
fn parity_r6b_failure_during_factory_must_not_admit_playback() {
    fatal_during_output_setup(false);
}

#[test]
fn parity_r6b_failure_during_old_exclusive_join_must_not_admit_playback() {
    fatal_during_output_setup(true);
}

#[test]
fn parity_r6b_failed_library_cannot_resume_paused_pinned_audio() {
    let sandbox = Sandbox::new("r6b-paused-failure");
    let mut owner = super::tests::owner(&sandbox);
    let source = super::tests::wav(&sandbox.paths.root().join("silent.wav"));
    let id = source.anchor.id();
    let format = DecoderFormat {
        sample_rate: 48000,
        channels: 2,
        bits_per_sample: 16,
        total_frames: 64,
    };
    let simulation = Arc::new(Simulation::default());
    let mut playback = create_playback(
        simulation.clone(),
        owner.audio_engine.handle(),
        OpenRequest {
            mode: OutputMode::Exclusive,
            endpoint: EndpointPolicy::Default,
            exclusive_format: Some(ExclusiveFormat::Pcm16.native(format)),
        },
    )
    .unwrap();
    playback.set_gain(0.0).unwrap();
    play_test_source(&mut owner, &mut playback, &source.path, format);
    let begin = Instant::now();
    while simulation.records.lock().unwrap().is_empty() {
        assert!(begin.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
    let paused = playback.pause().unwrap();
    let pin = std::fs::File::open(&source.path).unwrap();
    owner.view.playing = Some(id);
    owner.view.selected = Some(id);
    owner.selected_source = Some((source, format, pin));
    owner.playback = Some(playback);
    let failed = owner.library.failure_reader();
    owner.library.inject_fault(2);
    let begin = Instant::now();
    while !failed() {
        assert!(begin.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    owner.play_selected();
    assert!(owner.view.library_failure.is_some());
    // Exactly the terminal Stop, with no new Resume generation.
    assert_eq!(
        owner.playback.as_ref().unwrap().snapshot().generation,
        paused + 1
    );
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert!(owner.view.shutdown_error.is_some());
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.released)
    );
}

#[path = "owner_join_tests.rs"]
mod owner_join;
#[path = "settled_count_output_tests.rs"]
mod settled_count_output;

#[test]
fn duration_application_unknown_seek_discovery_pause_resume_stop_replay_and_automatic_next() {
    let sandbox = Sandbox::new("duration-application");
    neutral_transport_settings(&sandbox);
    let music = sandbox.paths.root().join("generated-music");
    fs::create_dir(&music).unwrap();
    let fixtures = crate::test_support::fixture_path(
        "dev/artifacts/decoder-application-root-review-20261018-r1",
    );
    fs::copy(fixtures.join("review-unknown.mp3"), music.join("a.mp3")).unwrap();
    wave(&music.join("z.wav"), "z", 44100, 2, 20000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    // B is deliberately not registered until the terminal-duration lifecycle
    // leg completes. Continuous handoff may otherwise replace A's terminal view.
    let page = import(&app, &music.join("a.mp3"), 1);
    let first = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Float32);
    command(&app, || Command::Play);
    let unknown = admitted(&app, first);
    assert_eq!(unknown.duration_frames, None);
    assert_eq!(unknown.sample_rate, 44100);
    let session = unknown.playback.as_ref().unwrap().source_session;
    let generation = unknown.playback.as_ref().unwrap().generation;
    // Unknown absolute seek is supported by the backend even though the range
    // control is disabled. This target cannot be interpreted as metadata zero.
    command(&app, || Command::Seek {
        seconds: 0.1,
        track: first,
        generation,
        source_session: session,
    });
    let sought = wait_view(&app, |v| {
        v.playback.as_ref().is_some_and(|d| {
            d.generation > generation
                && d.device_generation == d.generation
                && d.requested_position_frames.is_none()
                && matches!(d.state, DeviceState::Playing | DeviceState::Draining)
        })
    });
    assert_eq!(sought.playback.as_ref().unwrap().position_frames, 4410);
    assert_eq!(sought.duration_frames, None);
    // Restore origin so the owning decoder can establish the real total.
    let generation = sought.playback.as_ref().unwrap().generation;
    command(&app, || Command::Seek {
        seconds: 0.0,
        track: first,
        generation,
        source_session: session,
    });
    let started = Instant::now();
    let discovered = loop {
        if let Some(v) = app.snapshot()
            && v.duration_frames == Some(34560)
            && v.playback.as_ref().is_some_and(|p| {
                p.state == DeviceState::Ended && p.worker_completed && p.output_stop_acknowledged
            })
        {
            break v;
        }
        simulation.credit.fetch_add(PERIOD, Ordering::AcqRel);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            app.snapshot()
        );
        thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(
        discovered.playback.as_ref().unwrap().source_session,
        session
    );
    // End was actually consumed. Restart from a real Stop before testing a
    // paused/resumed live session; resuming exactly at End cannot start PCM.
    command(&app, || Command::Stop);
    wait_view(&app, |v| {
        v.playback.as_ref().is_some_and(|p| {
            p.state == DeviceState::Stopped && p.worker_completed && p.output_stop_acknowledged
        })
    });
    command(&app, || Command::Play);
    admitted(&app, first);
    for paused in [true, false] {
        command(&app, || {
            if paused {
                Command::Pause
            } else {
                Command::Stop
            }
        });
        let stopped = wait_view(&app, |v| {
            v.playback.as_ref().is_some_and(|d| {
                d.state
                    == if paused {
                        DeviceState::Paused
                    } else {
                        DeviceState::Stopped
                    }
                    && d.worker_completed
                    && d.output_stop_acknowledged
            })
        });
        assert_eq!(stopped.duration_frames, Some(34560));
        assert_eq!(stopped.playback.as_ref().unwrap().source_session, session);
        command(&app, || Command::Play);
        let replayed = admitted(&app, first);
        assert_eq!(replayed.duration_frames, Some(34560));
        assert_eq!(replayed.playback.as_ref().unwrap().source_session, session);
    }
    // With the provider actually idle, add B for a separate automatic-next
    // leg. The frozen all-tracks query uses current live membership.
    command(&app, || Command::Pause);
    wait_view(&app, |v| {
        v.playback.as_ref().is_some_and(|p| {
            p.state == DeviceState::Paused && p.worker_completed && p.output_stop_acknowledged
        })
    });
    let pair = import(&app, &music.join("z.wav"), 2);
    let second = pair
        .page
        .as_ref()
        .unwrap()
        .rows()
        .iter()
        .find(|r| r.id() != first)
        .unwrap()
        .id();
    select_fixture_queue(&app, [first, second]);
    command(&app, || Command::Play);
    let old_generation = admitted(&app, first).playback.as_ref().unwrap().generation;
    let started = Instant::now();
    let advanced = loop {
        if let Some(v) = app.snapshot()
            && v.playing == Some(second)
            && v.duration_frames == Some(20000)
            && v.playback.as_ref().is_some_and(|p| {
                p.device_generation == p.generation
                    && p.requested_position_frames.is_none()
                    && matches!(p.state, DeviceState::Playing | DeviceState::Draining)
            })
        {
            break v;
        }
        simulation.credit.fetch_add(PERIOD, Ordering::AcqRel);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            app.snapshot()
        );
        thread::sleep(Duration::from_millis(2));
    };
    assert_ne!(advanced.playback.as_ref().unwrap().source_session, session);
    assert_eq!(advanced.sample_rate, 44100);
    let generation = advanced.playback.as_ref().unwrap().generation;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match app.try_command(Command::Seek {
            seconds: 0.1,
            track: first,
            generation: old_generation,
            source_session: session,
        }) {
            Err(CommandAdmission::Busy) if Instant::now() < deadline => thread::yield_now(),
            result => {
                assert_eq!(result, Err(CommandAdmission::Superseded));
                break;
            }
        }
    }
    let acknowledged = same_gain_fence(&app);
    assert_eq!(
        acknowledged.playback.as_ref().unwrap().generation,
        generation
    );
    finish(app);
}

#[test]
fn duration_application_unknown_absolute_seek_error_stays_visible() {
    let sandbox = Sandbox::new("duration-visible-error");
    let path = sandbox.paths.root().join("unknown.mp3");
    fs::copy(
        crate::test_support::fixture_path(
            "dev/artifacts/decoder-application-root-review-20261018-r1/review-unknown.mp3",
        ),
        &path,
    )
    .unwrap();
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &path, 1);
    let id = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Float32);
    command(&app, || Command::Play);
    let playing = admitted(&app, id);
    let playback = playing.playback.as_ref().unwrap();
    assert_eq!(playing.duration_frames, None);
    command(&app, || Command::Seek {
        seconds: 10.0,
        track: id,
        generation: playback.generation,
        source_session: playback.source_session,
    });
    let failed = wait_view(&app, |v| {
        v.error.is_some()
            && v.playback.as_ref().is_some_and(|d| {
                d.state == DeviceState::Error && d.output_stop_acknowledged && d.worker_completed
            })
    });
    assert_eq!(failed.duration_frames, None);
    assert!(failed.error.as_deref().unwrap().contains("Source"));
    assert!(failed.playback.as_ref().unwrap().failure.is_some());
    finish(app);
}

#[test]
fn default_flac_capability_requires_optional_runtime_before_decode() {
    let sandbox = Sandbox::new("default-flac-runtime-capability");
    let path = sandbox.paths.root().join("recognized.flac");
    // Signature/STREAMINFO framing only: this is a recognition control, not a
    // valid decoded FLAC fixture or a new qualification of native Symphonia FLAC.
    let mut header = b"fLaC\x80\x00\x00\x22".to_vec();
    header.resize(42, 0);
    fs::write(&path, &header).unwrap();
    let mut owner = super::tests::owner(&sandbox);
    let observation = import_source::identify(&path).unwrap();
    assert_eq!(
        owner
            .audio_engine
            .handle()
            .probe()
            .probe(&observation, &AtomicBool::new(false)),
        Err(crate::metadata::technical::ProbeError::RuntimeUnavailable)
    );
    assert_eq!(fs::read(&path).unwrap(), header);
    assert!(owner.playback.is_none());
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
}

#[path = "preparation_integration_tests.rs"]
mod preparation_integration;

#[test]
fn publication_snapshot_reuse_keeps_one_observation_and_fresh_command_eligibility() {
    let sandbox = Sandbox::new("publication-snapshot-reuse");
    let mut owner = super::tests::owner(&sandbox);
    let path = sandbox.paths.root().join("generated.wav");
    wave(&path, "Generated snapshot control", 48_000, 2, 20_000);
    let format = DecoderFormat {
        sample_rate: 48_000,
        channels: 2,
        bits_per_sample: 16,
        total_frames: 20_000,
    };
    let simulation = Arc::new(Simulation::default());
    let mut playback = create_playback(
        simulation.clone(),
        owner.audio_engine.handle(),
        OpenRequest {
            mode: OutputMode::Exclusive,
            endpoint: EndpointPolicy::Default,
            exclusive_format: Some(ExclusiveFormat::Pcm16.native(format)),
        },
    )
    .unwrap();
    playback.set_gain(0.0).unwrap();
    play_test_source(&mut owner, &mut playback, &path, format);
    let deadline = Instant::now() + Duration::from_secs(5);
    let captured = loop {
        let snapshot = playback.snapshot();
        if snapshot.state == DeviceState::Playing {
            break snapshot;
        }
        assert!(Instant::now() < deadline);
        thread::yield_now();
    };
    playback.pause().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while playback.snapshot().state != DeviceState::Paused {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    owner.view.playback = Some(captured.clone());
    owner.playback = Some(playback);
    owner.publish();
    {
        let snapshot = owner.shared.snapshot.lock().unwrap();
        assert_eq!(
            snapshot.playback.as_ref().unwrap().state,
            DeviceState::Playing
        );
        assert!(snapshot.transport_stoppable);
    }
    assert!(!owner.transport_stoppable()); // Command path observes the actual pause.
    owner.navigation = Some(PendingNavigation {
        epoch: owner.epoch,
        request: 1,
        direction: Navigation::Next,
    });
    assert!(owner.transport_stoppable_with(|| panic!("pending intent must short-circuit")));
    owner.navigation = None;
    owner.close_output();
    assert!(owner.playback.is_none());
    // Model a retained historical view even if close already completed.
    owner.view.playback = Some(captured);
    owner.publish();
    assert!(!owner.shared.snapshot.lock().unwrap().transport_stoppable);
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|record| record.released)
    );
}

#[path = "../../dev/tests/prepared_labels_proposal.rs"]
mod prepared_labels_proposal;

#[path = "../../dev/tests/control_flow_application.rs"]
mod control_flow_application;

#[path = "source_tests.rs"]
mod source_management;

#[path = "../../dev/tests/audio_settings_playback.rs"]
mod audio_settings_playback;
#[path = "../../dev/tests/metadata_application_playback.rs"]
mod metadata_playback;
include!("../../dev/tests/application_boundary_review.rs");
include!("../../dev/tests/application_boundary_controls.rs");
include!("../../dev/tests/application_intent_review.rs");
include!("../../dev/tests/application_intent_controls.rs");
include!("../../dev/tests/application_stale_review.rs");
include!("../../dev/tests/application_stale_controls.rs");
include!("../../dev/tests/playback_repair_controls.rs");
include!("../../dev/tests/successor_receipt_application.rs");

include!("../../dev/tests/playback_failure_owner.rs");

#[path = "../../dev/tests/final_lyrics_application.rs"]
mod final_lyrics_application;

#[path = "../../dev/tests/metadata_roles_application.rs"]
mod metadata_roles_application;

#[path = "empty_source_tests.rs"]
mod empty_source_generalization;
