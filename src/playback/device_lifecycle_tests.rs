//! Generated WAV and bounded per-instance native-operation fault gates only.
use super::*;
use crate::playback::test_hooks::Gate;

const CLEANUP_ERROR: NativeError = NativeError::Windows(-77);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Halt,
    Clock,
    Padding,
    Close,
    All,
}
struct Faults {
    phase: Option<Phase>,
    error: NativeError,
    cleanup: AtomicBool,
    halt_gate: Arc<Gate>,
    start_gate: Arc<Gate>,
    initial_clock_gate: Arc<Gate>,
    initial_clock_error: Mutex<Option<NativeError>>,
    close_error: Mutex<Option<NativeError>>,
    closes: AtomicU64,
}
impl Faults {
    fn new(phase: Option<Phase>, error: NativeError) -> Arc<Self> {
        Arc::new(Self {
            phase,
            error,
            cleanup: AtomicBool::new(false),
            halt_gate: Arc::default(),
            start_gate: Arc::default(),
            initial_clock_gate: Arc::default(),
            initial_clock_error: Mutex::new(None),
            close_error: Mutex::new(None),
            closes: AtomicU64::new(0),
        })
    }
    fn check(&self, phase: Phase) -> Result<(), NativeError> {
        if self.cleanup.load(Ordering::Acquire)
            && (self.phase == Some(phase) || self.phase == Some(Phase::All))
        {
            Err(self.error)
        } else {
            Ok(())
        }
    }
}
struct FaultDriver {
    inner: FakeDriver,
    faults: Arc<Faults>,
}
impl Driver for FaultDriver {
    fn info(&self) -> &OutputInfo {
        self.inner.info()
    }
    fn start(&mut self) -> Result<(), NativeError> {
        self.faults.start_gate.pass();
        self.inner.start()
    }
    fn halt(&mut self) -> Result<(), NativeError> {
        self.faults.cleanup.store(true, Ordering::Release);
        self.faults.halt_gate.pass();
        self.inner.halt()?;
        self.faults.check(Phase::Halt)
    }
    fn padding(&self) -> Result<u32, NativeError> {
        self.faults.check(Phase::Padding)?;
        self.inner.padding()
    }
    fn available_frames(&self) -> Result<u32, NativeError> {
        self.inner.available_frames()
    }
    fn clock(&self) -> Result<NativeClock, NativeError> {
        if !self.faults.cleanup.load(Ordering::Acquire) {
            self.faults.initial_clock_gate.pass();
            if let Some(error) = *self.faults.initial_clock_error.lock().unwrap() {
                return Err(error);
            }
        }
        self.faults.check(Phase::Clock)?;
        self.inner.clock()
    }
    fn write(&mut self, frames: u32, bytes: &[u8], silent: bool) -> Result<(), NativeError> {
        self.inner.write(frames, bytes, silent)
    }
    fn wait(&self, timeout: u32) -> Result<(), NativeError> {
        self.inner.wait(timeout)
    }
    fn events(&self) -> NativeEventFlags {
        self.inner.events()
    }
    fn close(self) -> Result<(), NativeError> {
        self.faults.closes.fetch_add(1, Ordering::Release);
        let result = self
            .faults
            .close_error
            .lock()
            .unwrap()
            .map_or_else(|| self.faults.check(Phase::Close), Err);
        self.inner.close()?;
        result
    }
}
fn fault_player(simulation: &Arc<Simulation>, faults: &Arc<Faults>) -> DevicePlayback {
    fault_player_mode(simulation, faults, OutputMode::Exclusive, false)
}
fn fault_player_mode(
    simulation: &Arc<Simulation>,
    faults: &Arc<Faults>,
    mode: OutputMode,
    zero_buffer: bool,
) -> DevicePlayback {
    let make = factory(simulation);
    let faults = faults.clone();
    DevicePlayback::with_driver(
        request(mode, EndpointPolicy::Default),
        move |request, wake| {
            make(request, wake).map(|mut inner| {
                if zero_buffer {
                    inner.info.buffer_frames = 0;
                }
                FaultDriver {
                    inner,
                    faults: faults.clone(),
                }
            })
        },
    )
    .unwrap()
}

// These oracles distinguish consuming close from the fake's fallback Drop.
// The opening matrix contains seven legs; it is one registered test per outcome.
fn rejected_player(
    simulation: &Arc<Simulation>,
    faults: &Arc<Faults>,
    case: u8,
) -> (DevicePlayback, DeviceFailure) {
    let mode = if case < 2 {
        OutputMode::Exclusive
    } else {
        OutputMode::Shared
    };
    let error = match case {
        0 | 1 => {
            *simulation.target.lock().unwrap() = Some(if case == 0 {
                AudioFormat::float32(48_000, 2, 3)
            } else {
                AudioFormat::float32(44_100, 1, 4)
            });
            DeviceFailure::Native(NativeError::UnsupportedFormat)
        }
        2 => {
            simulation
                .buffer_frames
                .store((OUTPUT_BYTES / 8 + 1) as u32, Ordering::Release);
            DeviceFailure::Transport
        }
        3 | 6 => DeviceFailure::Transport,
        4 => {
            *simulation.target.lock().unwrap() = Some(AudioFormat::float32(0, 2, 3));
            DeviceFailure::Conversion
        }
        5 => {
            *faults.initial_clock_error.lock().unwrap() = Some(NativeError::Windows(-78));
            DeviceFailure::Native(NativeError::Windows(-78))
        }
        _ => unreachable!(),
    };
    let playback = fault_player_mode(simulation, faults, mode, case == 3);
    if case == 6 {
        playback
            .shared
            .device_generation
            .store(u64::MAX, Ordering::Release);
    }
    (playback, error)
}
fn rejected_record_is_explicitly_closed(simulation: &Simulation) -> bool {
    let records = simulation.records.lock().unwrap();
    let record = &records[0];
    println!(
        "early owner: halts={} closes={} drops={} starts={} writes={}",
        record.halts, record.closes, record.drops, record.starts, record.write_calls
    );
    record.halts == 1
        && record.closes == 1
        && record.drops == 1
        && record.starts == 0
        && record.write_calls == 0
        && record.released
}

#[test]
fn lifecycle_rejected_open_retains_close_error() {
    let sandbox = Sandbox::new("lifecycle-rejected-open");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let mut outcomes = Vec::new();
    for case in 0..7 {
        let simulation = Arc::new(Simulation::default());
        let faults = Faults::new(Some(Phase::Close), CLEANUP_ERROR);
        let (mut playback, expected) = rejected_player(&simulation, &faults, case);
        playback.set_gain(0.0).unwrap();
        let generation = playback.play(&path, format).unwrap();
        let snapshot = until(&playback, |s| {
            s.failure.is_some()
                && s.worker_completed
                && playback.shared.acknowledged.load(Ordering::Acquire) == generation
        });
        let resume = playback.resume();
        let replay = playback.play(&path, format);
        let (closed, joined) = playback.join_with_snapshot();
        let failure = DeviceTeardownFailure {
            stream_generation: generation,
            halt_error: None,
            clock_error: None,
            close_error: Some(CLEANUP_ERROR),
        };
        println!("rejection case={case} snapshot={snapshot:?} joined={joined:?}");
        outcomes.push(
            snapshot.failure == Some(expected)
                && snapshot.teardown_failure == Some(failure)
                && !snapshot.output_stop_acknowledged
                && matches!(resume, Err(DeviceControlError::Teardown(value)) if value == failure)
                && matches!(replay, Err(DeviceControlError::Teardown(value)) if value == failure)
                && matches!(joined, Err(DeviceControlError::Teardown(value)) if value == failure)
                && closed.teardown_failure == Some(failure)
                && closed.worker_completed
                && !closed.output_stop_acknowledged
                && simulation.attempts.load(Ordering::Acquire) == 1
                && faults.closes.load(Ordering::Acquire) == 1
                && rejected_record_is_explicitly_closed(&simulation),
        );
    }
    assert!(
        outcomes.iter().all(|passed| *passed),
        "rejection legs: {outcomes:?}"
    );
}

#[test]
fn lifecycle_superseded_open_retains_old_close_error() {
    superseded_open(true);
}
fn superseded_open(failing_close: bool) {
    let sandbox = Sandbox::new("lifecycle-superseded-open");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let (replacement, replacement_format) = fixture(&sandbox, 21_000, 11);
    let mut outcomes = Vec::new();
    for action in 0..3 {
        let simulation = Arc::new(Simulation::default());
        let faults = Faults::new(failing_close.then_some(Phase::Close), CLEANUP_ERROR);
        let mut playback = fault_player(&simulation, &faults);
        playback.set_gain(0.0).unwrap();
        // Playback precedes Hold so unwinding releases the gate before join.
        let hold = faults.initial_clock_gate.arm();
        let old = playback.play(&path, format).unwrap();
        gate_reached(&faults.initial_clock_gate);
        let next = match action {
            0 => playback.stop().unwrap(),
            1 => playback.play(&replacement, replacement_format).unwrap(),
            _ => {
                playback.request_close();
                playback.snapshot().generation
            }
        };
        drop(hold);
        until(&playback, |_| {
            playback.shared.acknowledged.load(Ordering::Acquire) == next
        });
        if !failing_close && action == 1 {
            first_write(&playback, &simulation, 1);
        }
        let snapshot = playback.snapshot();
        let (closed, joined) = playback.join_with_snapshot();
        let failure = DeviceTeardownFailure {
            stream_generation: old,
            halt_error: None,
            clock_error: None,
            close_error: Some(CLEANUP_ERROR),
        };
        let cleanup_ok = if failing_close {
            snapshot.teardown_failure == Some(failure)
                && snapshot.failure.is_none()
                && !snapshot.output_stop_acknowledged
                && matches!(joined, Err(DeviceControlError::Teardown(value)) if value == failure)
                && closed.teardown_failure == Some(failure)
                && simulation.attempts.load(Ordering::Acquire) == 1
        } else {
            snapshot.teardown_failure.is_none()
                && snapshot.failure.is_none()
                && joined.is_ok()
                && closed.output_stop_acknowledged
                && simulation.attempts.load(Ordering::Acquire) == if action == 1 { 2 } else { 1 }
        };
        println!(
            "superseded failing={failing_close} action={action} old={old} next={next} snapshot={snapshot:?} joined={joined:?}"
        );
        outcomes.push(
            cleanup_ok
                && closed.worker_completed
                && rejected_record_is_explicitly_closed(&simulation),
        );
    }
    assert!(
        outcomes.iter().all(|passed| *passed),
        "superseded legs: {outcomes:?}"
    );
}

#[test]
fn lifecycle_rejected_open_clean_cleanup_remains_recoverable() {
    let sandbox = Sandbox::new("lifecycle-rejected-open-clean");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let mut outcomes = Vec::new();
    for case in 0..7 {
        let simulation = Arc::new(Simulation::default());
        let faults = Faults::new(None, CLEANUP_ERROR);
        let (mut playback, expected) = rejected_player(&simulation, &faults, case);
        playback.set_gain(0.0).unwrap();
        playback.play(&path, format).unwrap();
        let snapshot = until(&playback, |s| {
            s.failure.is_some() && s.worker_completed && s.output_stop_acknowledged
        });
        let explicit = rejected_record_is_explicitly_closed(&simulation);
        *simulation.target.lock().unwrap() = None;
        simulation.buffer_frames.store(0, Ordering::Release);
        *faults.initial_clock_error.lock().unwrap() = None;
        // Zero-buffer factory and exhausted generation are fixed per instance;
        // clean rejection still permits Resume without a teardown error.
        if case == 6 {
            playback
                .shared
                .device_generation
                .store(0, Ordering::Release);
        }
        playback.resume().unwrap();
        if case != 3 {
            first_write(&playback, &simulation, 1);
        }
        let (closed, joined) = playback.join_with_snapshot();
        println!("clean rejection case={case} snapshot={snapshot:?} joined={joined:?}");
        outcomes.push(
            explicit
                && snapshot.failure == Some(expected)
                && snapshot.teardown_failure.is_none()
                && joined.is_ok()
                && closed.worker_completed
                && closed.output_stop_acknowledged,
        );
    }
    assert!(
        outcomes.iter().all(|passed| *passed),
        "clean rejection legs: {outcomes:?}"
    );
    superseded_open(false);
}
fn gate_reached(gate: &Gate) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "lifecycle gate not reached");
        thread::sleep(Duration::from_millis(1));
    }
}

fn teardown_join(phase: Phase) {
    let sandbox = Sandbox::new("lifecycle-join-error");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let faults = Faults::new(Some(phase), CLEANUP_ERROR);
    let mut playback = fault_player(&simulation, &faults);
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    let (closed, result) = playback.join_with_snapshot();
    assert_eq!(faults.closes.load(Ordering::Acquire), 1);
    assert!(simulation.records.lock().unwrap()[0].released);
    let Err(DeviceControlError::Teardown(failure)) = result else {
        panic!("native teardown error lost: {result:?}");
    };
    assert_eq!(closed.teardown_failure, Some(failure));
    assert_eq!(closed.state, DeviceState::Closed);
    assert!(closed.worker_completed);
    assert_eq!(closed.output_stop_acknowledged, !failure.release_failed());
    assert_eq!(
        failure.halt_error.is_some(),
        matches!(phase, Phase::Halt | Phase::All)
    );
    assert_eq!(
        failure.clock_error.is_some(),
        matches!(phase, Phase::Clock | Phase::Padding | Phase::All)
    );
    assert_eq!(
        failure.close_error.is_some(),
        matches!(phase, Phase::Close | Phase::All)
    );
}

#[test]
fn lifecycle_native_halt_failure_must_reach_join() {
    teardown_join(Phase::Halt);
}
#[test]
fn lifecycle_native_clock_failure_must_reach_join() {
    teardown_join(Phase::Clock);
}
#[test]
fn lifecycle_native_padding_failure_must_reach_join() {
    teardown_join(Phase::Padding);
}
#[test]
fn lifecycle_native_close_failure_must_reach_join() {
    teardown_join(Phase::Close);
}
#[test]
fn lifecycle_native_simultaneous_errors_are_retained_and_all_cleanup_attempted() {
    teardown_join(Phase::All);
}

#[test]
fn native_close_batch_pair_survives_stop_rejection_and_original_owner_join() {
    let sandbox = Sandbox::new("native-close-pair");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let faults = Faults::new(Some(Phase::Halt), CLEANUP_ERROR);
    let paired = NativeError::StopAndReset {
        stop: -201,
        reset: -202,
    };
    *faults.close_error.lock().unwrap() = Some(paired);
    let mut playback = fault_player(&simulation, &faults);
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    playback.stop().unwrap();
    let failed = until(&playback, |snapshot| {
        snapshot.teardown_failure.is_some() && snapshot.worker_completed
    });
    let failure = failed.teardown_failure.unwrap();
    assert_eq!(failure.halt_error, Some(CLEANUP_ERROR));
    assert_eq!(failure.close_error, Some(paired));
    assert!(!failed.output_stop_acknowledged);
    assert!(matches!(playback.resume(), Err(DeviceControlError::Teardown(v)) if v == failure));
    let (closed, joined) = playback.join_with_snapshot();
    assert!(matches!(joined, Err(DeviceControlError::Teardown(v)) if v == failure));
    assert_eq!(closed.teardown_failure, Some(failure));
    assert!(!closed.output_stop_acknowledged);
    assert_eq!(faults.closes.load(Ordering::Acquire), 1);
    assert!(simulation.records.lock().unwrap()[0].released);
}

#[test]
fn padding_batch_final_stopped_clock_is_fresh_and_resume_uses_it() {
    let sandbox = Sandbox::new("padding-stopped-clock");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let faults = Faults::new(None, CLEANUP_ERROR);
    let mut playback = fault_player_mode(&simulation, &faults, OutputMode::Shared, false);
    playback.set_gain(1.0).unwrap();
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    let hold = faults.halt_gate.arm();
    let pause = playback.pause().unwrap();
    gate_reached(&faults.halt_gate);
    let (clocks, paddings) = {
        let mut records = simulation.records.lock().unwrap();
        let record = &mut records[0];
        record.padding -= 37;
        record.consumed += 37;
        (record.clock_calls, record.padding_calls)
    };
    drop(hold);
    let paused = until(&playback, |snapshot| {
        snapshot.generation == pause
            && snapshot.output_stop_acknowledged
            && snapshot.worker_completed
    });
    assert_eq!(paused.position_frames, 37);
    {
        let records = simulation.records.lock().unwrap();
        assert!(records[0].clock_calls > clocks);
        assert!(records[0].padding_calls > paddings);
        assert!(records[0].released);
    }
    playback.resume().unwrap();
    first_write(&playback, &simulation, 1);
    assert_eq!(
        simulation.records.lock().unwrap()[1].writes[0][0],
        oracle(37, 0, 0)
    );
    playback.join().unwrap();
}

#[test]
fn lifecycle_source_error_cleanup_retains_both_source_and_old_release_failure() {
    let sandbox = Sandbox::new("lifecycle-source-error-cleanup");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    simulation.fail_on_write.store(1, Ordering::Release);
    let faults = Faults::new(Some(Phase::Close), CLEANUP_ERROR);
    let mut playback = fault_player(&simulation, &faults);
    let generation = playback.play(&path, format).unwrap();
    let snapshot = until(&playback, |s| {
        s.teardown_failure.is_some() && s.worker_completed
    });
    assert_eq!(
        snapshot.failure,
        Some(DeviceFailure::Native(NativeError::Windows(-1)))
    );
    assert_eq!(
        snapshot.teardown_failure.unwrap().stream_generation,
        generation
    );
    assert_eq!(faults.closes.load(Ordering::Acquire), 1);
    assert!(matches!(
        playback.join(),
        Err(DeviceControlError::Teardown(_))
    ));
}

#[test]
fn lifecycle_eof_cleanup_failure_remains_visible_after_consumption() {
    let sandbox = Sandbox::new("lifecycle-eof-cleanup");
    let (path, format) = fixture(&sandbox, 71, 0);
    let simulation = Arc::new(Simulation::default());
    let faults = Faults::new(Some(Phase::Close), CLEANUP_ERROR);
    let mut playback = fault_player(&simulation, &faults);
    let generation = playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    simulation.consume(BUFFER);
    let snapshot = until(&playback, |s| s.teardown_failure.is_some());
    assert_eq!(snapshot.position_frames, 71);
    assert_eq!(snapshot.state, DeviceState::Error);
    assert_eq!(
        snapshot.teardown_failure.unwrap().stream_generation,
        generation
    );
    assert!(!snapshot.output_stop_acknowledged);
    assert!(matches!(
        playback.join(),
        Err(DeviceControlError::Teardown(_))
    ));
}

#[test]
fn lifecycle_old_cleanup_must_not_become_new_source_failure() {
    let sandbox = Sandbox::new("lifecycle-generation-error");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let faults = Faults::new(Some(Phase::Close), CLEANUP_ERROR);
    let mut playback = fault_player(&simulation, &faults);
    let old = playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    let next = playback.seek(301).unwrap();
    let snapshot = until(&playback, |s| {
        s.teardown_failure.is_some() && s.worker_completed
    });
    println!("old={old} requested={next} outcome={snapshot:?}");
    assert_eq!(snapshot.generation, next);
    assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
    assert_eq!(snapshot.state, DeviceState::Error);
    assert_eq!(
        snapshot.failure, None,
        "old cleanup attributed to new source"
    );
    let failure = snapshot.teardown_failure.unwrap();
    assert_eq!(failure.stream_generation, old);
    assert_eq!(failure.close_error, Some(CLEANUP_ERROR));
    assert!(!snapshot.output_stop_acknowledged);
    assert!(
        matches!(playback.resume(), Err(DeviceControlError::Teardown(value)) if value == failure)
    );
    assert!(
        matches!(playback.join(), Err(DeviceControlError::Teardown(value)) if value == failure)
    );
}

#[test]
fn lifecycle_newest_stop_survives_blocked_old_teardown_and_stays_failed_closed() {
    let sandbox = Sandbox::new("lifecycle-superseded-teardown");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let faults = Faults::new(Some(Phase::Close), CLEANUP_ERROR);
    let mut playback = fault_player(&simulation, &faults);
    let old = playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    let hold = faults.halt_gate.arm();
    playback.pause().unwrap();
    gate_reached(&faults.halt_gate);
    playback.seek(401).unwrap();
    playback.resume().unwrap();
    let newest = playback.stop().unwrap();
    assert!(!playback.snapshot().output_stop_acknowledged);
    drop(hold);
    let snapshot = until(&playback, |s| {
        s.worker_completed && s.teardown_failure.is_some()
    });
    assert_eq!(snapshot.generation, newest);
    assert_eq!(snapshot.position_frames, 0);
    assert_eq!(snapshot.failure, None);
    assert_eq!(snapshot.teardown_failure.unwrap().stream_generation, old);
    assert_eq!(snapshot.state, DeviceState::Error);
    assert!(!snapshot.output_stop_acknowledged);
    assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
    assert!(matches!(
        playback.play(&path, format),
        Err(DeviceControlError::Teardown(_))
    ));
    let next = playback.pause().unwrap();
    assert_eq!(playback.snapshot().generation, next);
    assert_eq!(playback.snapshot().state, DeviceState::Error);
    assert!(matches!(
        playback.join(),
        Err(DeviceControlError::Teardown(_))
    ));
}

#[test]
fn lifecycle_default_change_cannot_reopen_after_failed_teardown() {
    let sandbox = Sandbox::new("lifecycle-default-teardown");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let faults = Faults::new(Some(Phase::Halt), CLEANUP_ERROR);
    let mut playback = fault_player(&simulation, &faults);
    let old = playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    simulation.notify(2);
    let snapshot = until(&playback, |s| {
        s.worker_completed && s.teardown_failure.is_some()
    });
    assert!(snapshot.generation > old);
    assert_eq!(snapshot.teardown_failure.unwrap().stream_generation, old);
    assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
    assert!(!snapshot.output_stop_acknowledged);
    assert_eq!(faults.closes.load(Ordering::Acquire), 1);
    assert!(matches!(
        playback.join(),
        Err(DeviceControlError::Teardown(_))
    ));
}

#[test]
fn lifecycle_clean_repeated_pause_resume_stop_does_not_retain_output() {
    let sandbox = Sandbox::new("lifecycle-repeated-release");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    let faults = Faults::new(None, CLEANUP_ERROR);
    let mut playback = fault_player(&simulation, &faults);
    playback.play(&path, format).unwrap();
    for index in 0..4 {
        first_write(&playback, &simulation, index);
        playback.pause().unwrap();
        let snapshot = until(&playback, |s| {
            s.output_stop_acknowledged && s.worker_completed
        });
        assert_eq!(snapshot.state, DeviceState::Paused);
        assert!(snapshot.teardown_failure.is_none());
        assert!(
            simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .all(|r| r.released)
        );
        if index < 3 {
            playback.resume().unwrap();
        }
    }
    playback.stop().unwrap();
    until(&playback, |s| {
        s.output_stop_acknowledged && s.worker_completed
    });
    assert_eq!(faults.closes.load(Ordering::Acquire), 4);
    assert!(playback.join().is_ok());
}

#[test]
fn lifecycle_panic_during_admitted_command_must_publish_current_terminal() {
    panic_publication(false, 0);
}
#[test]
fn lifecycle_panic_output_preserves_latest_stop_seek_replacement_close() {
    for action in 1..5 {
        panic_publication(false, action);
    }
}
#[test]
fn lifecycle_panic_decoder_preserves_latest_pause_stop_seek_replacement_close() {
    for action in 0..5 {
        panic_publication(true, action);
    }
}
fn panic_publication(decoder: bool, action: u8) {
    let sandbox = Sandbox::new("lifecycle-panic-admission");
    let (path, format) = fixture(&sandbox, 20_000, 0);
    let simulation = Arc::new(Simulation::default());
    simulation.panic_on_start.store(!decoder, Ordering::Release);
    let faults = Faults::new(None, CLEANUP_ERROR);
    let mut playback = fault_player(&simulation, &faults);
    let shared = playback.shared.clone();
    shared.panic_decoder.store(decoder, Ordering::Release);
    let panic_gate = if decoder {
        &shared.decoder_gate
    } else {
        &faults.start_gate
    };
    let start_hold = panic_gate.arm();
    playback.play(&path, format).unwrap();
    gate_reached(panic_gate);
    let command_hold = shared.command_gate.arm();
    let terminal_hold = shared.terminal_gate.arm();
    let command = thread::spawn(move || {
        let admitted = match action {
            0 => playback.pause(),
            1 => playback.stop(),
            2 => playback.seek(301),
            3 => playback.play(&path, format),
            _ => {
                playback.request_close();
                Ok(playback.snapshot().generation)
            }
        };
        (playback, admitted)
    });
    if action < 4 {
        gate_reached(&shared.command_gate);
    }
    drop(start_hold);
    gate_reached(&shared.terminal_gate);
    drop(command_hold);
    let (playback, admitted) = command.join().unwrap();
    assert!(admitted.is_ok());
    drop(terminal_hold);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !(if decoder {
        playback.decoder.as_ref().unwrap().is_finished()
    } else {
        playback.output.as_ref().unwrap().is_finished()
    }) {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    let snapshot = playback.snapshot();
    println!("admitted={admitted:?} terminal={snapshot:?}");
    assert_eq!(snapshot.failure, Some(DeviceFailure::WorkerPanicked));
    assert_eq!(snapshot.generation, admitted.unwrap());
    assert_eq!(snapshot.state, DeviceState::Error);
    let (closed, result) = playback.join_with_snapshot();
    assert_eq!(closed.state, DeviceState::Closed);
    assert!(closed.worker_completed);
    assert!(matches!(result, Err(DeviceControlError::WorkerPanicked)));
}
