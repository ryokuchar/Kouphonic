//! Differential capacity/call controls use the existing bounded fake owner.
use super::*;

fn driver(mode: OutputMode) -> (Arc<Simulation>, FakeDriver) {
    let simulation = Arc::new(Simulation::default());
    let driver = factory(&simulation)(
        &request(mode, EndpointPolicy::Default),
        ControlWake::new().unwrap(),
    )
    .unwrap();
    (simulation, driver)
}

#[test]
fn padding_batch_decreasing_padding_is_conservative_and_not_reused_after_write() {
    let (_, mut candidate) = driver(OutputMode::Shared);
    let (_, baseline) = driver(OutputMode::Shared);
    let buffer = candidate.info.buffer_frames;
    for padding in [0, 1, buffer / 2, buffer] {
        candidate.access(|record| record.padding = padding);
        baseline.access(|record| record.padding = padding);
        let sampled = candidate.padding().unwrap();
        let _ = baseline.padding().unwrap(); // Original clock-bound padding read.
        let remaining = padding / 2;
        candidate.access(|record| record.padding = remaining);
        baseline.access(|record| record.padding = remaining);
        let before = candidate.access(|record| record.padding_calls);
        let available = available_for_iteration(&candidate, 1, Some(sampled)).unwrap();
        let original = baseline.available_frames().unwrap();
        assert_eq!(available, buffer - padding);
        assert_eq!(original, buffer - remaining);
        assert!(available <= original);
        assert_eq!(candidate.access(|record| record.padding_calls), before);
        assert_eq!(baseline.access(|record| record.available_calls), 1);
        // Actual native-boundary fake admission proves the conservative write fits.
        if available != 0 {
            candidate
                .write(available, &vec![0; available as usize * 8], true)
                .unwrap();
        }
        let after_write = candidate.padding().unwrap();
        assert_eq!(after_write, remaining + available);
        let next = available_for_iteration(&candidate, 1, Some(after_write)).unwrap();
        assert_eq!(next, buffer - after_write);
        baseline.access(|record| record.available_calls = 0);
    }
}

#[test]
fn padding_batch_unchanged_sample_matches_original_with_one_padding_call() {
    let (_, candidate) = driver(OutputMode::Shared);
    let (_, baseline) = driver(OutputMode::Shared);
    for padding in [0, 17, candidate.info.buffer_frames] {
        candidate.access(|record| {
            record.padding = padding;
            record.padding_calls = 0;
        });
        baseline.access(|record| {
            record.padding = padding;
            record.padding_calls = 0;
        });
        let observed = candidate.padding().unwrap();
        let _ = baseline.padding().unwrap();
        let actual = available_for_iteration(&candidate, 64, Some(observed)).unwrap();
        assert_eq!(actual, baseline.available_frames().unwrap());
        assert_eq!(candidate.access(|record| record.padding_calls), 1);
        assert_eq!(baseline.access(|record| record.padding_calls), 2);
    }
}

#[test]
fn padding_batch_running_shared_worker_uses_one_native_padding_read_per_clock() {
    let sandbox = Sandbox::new("padding-worker-counts");
    let (path, format) = fixture(&sandbox, 100_000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    until(&playback, |_| {
        simulation.records.lock().unwrap()[0].clock_calls >= 2
    });
    // The existing event gate freezes between iterations. Bit 8 is a fake-only
    // neutral notification, so it cannot trigger default migration or loss.
    let gate = capture_event(&playback, &simulation, 8);
    {
        let records = simulation.records.lock().unwrap();
        let record = &records[0];
        assert!(record.clock_calls >= 2);
        // Opening has one clock call; startup has one availability/padding call.
        // Every later queued running pass adds exactly one clock/padding pair.
        assert_eq!(record.padding_calls, record.clock_calls);
        assert_eq!(record.available_calls, 1);
        assert_eq!(record.write_calls, 1);
        assert_eq!(record.padding, BUFFER);
    }
    drop(gate);
    playback.join().unwrap();
}

#[test]
fn padding_batch_clock_precedes_padding_and_caps_at_its_earlier_position() {
    let (simulation, native) = driver(OutputMode::Shared);
    // A separate idle owner supplies publication state; it is never given Play.
    let idle_simulation = Arc::new(Simulation::default());
    let idle = player(
        &idle_simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    native.access(|record| {
        record.consumed = 48;
        record.padding = 80;
        record.drain_on_padding = 60;
    });
    let mut timeline = Timeline {
        ledger: ClockLedger::new(),
        clock_origin: CLOCK_ORIGIN,
        source_origin: 0,
        source_rate: 44_100,
        output_rate: 44_100,
        last_played: 0,
        last_source: 0,
        source_session: 1,
        started: true,
    };
    timeline.ledger.append(128, 128).unwrap();
    let padding = timeline.update(&native, &idle.shared, 1).unwrap();
    assert_eq!(padding, 20);
    assert_eq!(timeline.last_played, 48);
    let record = simulation.records.lock().unwrap();
    assert_eq!(record[0].clock_calls, 1);
    assert_eq!(record[0].padding_clock_calls, 1);
    assert_eq!(record[0].padding_calls, 1);
    drop(record);
    assert_eq!(
        available_for_iteration(&native, 64, Some(padding)).unwrap(),
        108
    );
    native.access(|record| record.padding_error = Some(NativeError::DeviceLost));
    assert_eq!(
        timeline.update(&native, &idle.shared, 1),
        Err(DeviceFailure::Native(NativeError::DeviceLost))
    );
    idle.join().unwrap();
}

#[test]
fn padding_batch_startup_empty_and_failure_keep_fresh_native_observations() {
    for (queued, sampled) in [(64, None), (0, Some(80)), (0, None)] {
        let (_, native) = driver(OutputMode::Shared);
        // The old sample was nonempty; the current endpoint has become empty.
        native.access(|record| record.padding = 0);
        assert_eq!(
            available_for_iteration(&native, queued, sampled).unwrap(),
            native.info.buffer_frames
        );
        assert_eq!(native.access(|record| record.available_calls), 1);
        assert_eq!(native.access(|record| record.padding_calls), 1);
        // The worker retains its separate fresh empty/starvation decision.
        assert_eq!(native.padding().unwrap(), 0);
        native.access(|record| record.padding_error = Some(NativeError::DeviceLost));
        assert_eq!(
            available_for_iteration(&native, queued, sampled),
            Err(NativeError::DeviceLost)
        );
    }
}

#[test]
fn padding_batch_exclusive_ignores_shared_sample_and_keeps_driver_credit() {
    let (_, native) = driver(OutputMode::Exclusive);
    native.access(|record| record.padding = native.info.buffer_frames);
    assert_eq!(available_for_iteration(&native, 64, Some(0)).unwrap(), 0);
    native.access(|record| record.padding = 0);
    assert_eq!(
        available_for_iteration(&native, 64, Some(native.info.buffer_frames)).unwrap(),
        native.info.buffer_frames
    );
    assert_eq!(native.access(|record| record.available_calls), 2);
}

#[test]
fn padding_batch_shared_eof_keeps_fresh_drain_before_release() {
    let sandbox = Sandbox::new("padding-shared-eof");
    let (path, format) = fixture(&sandbox, 173, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    until(&playback, |snapshot| snapshot.worker_completed);
    assert_ne!(playback.snapshot().state, DeviceState::Ended);
    simulation.consume(BUFFER);
    until(&playback, |_| simulation.writes(0) >= 2);
    assert_ne!(playback.snapshot().state, DeviceState::Ended);
    simulation.consume(45);
    let ended = until(&playback, |snapshot| {
        snapshot.state == DeviceState::Ended && snapshot.output_stop_acknowledged
    });
    assert_eq!(ended.position_frames, 173);
    assert_eq!(ended.starvation_frames, 0);
    assert!(simulation.records.lock().unwrap()[0].released);
    playback.join().unwrap();
}

#[test]
fn padding_batch_starvation_retains_fresh_empty_decision_and_stop_fence() {
    let sandbox = Sandbox::new("padding-starvation");
    let (path, format) = fixture(&sandbox, 100_000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    // Hold a later unpublished block, then consume the bounded existing queue.
    // Declaring Hold after playback releases it before owner join on unwind.
    let gate = playback.shared.publication_gate.clone();
    let hold = gate.arm();
    for _ in 0..200 {
        let writes = simulation.writes(0);
        simulation.consume(BUFFER);
        until(&playback, |_| simulation.writes(0) > writes);
        if playback.snapshot().starvation_frames != 0 {
            break;
        }
    }
    assert!(gate.reached.load(Ordering::Acquire));
    assert!(playback.snapshot().starvation_frames != 0);
    let stop = playback.stop().unwrap();
    until(&playback, |snapshot| {
        snapshot.generation == stop && snapshot.output_stop_acknowledged
    });
    let writes_at_stop = simulation.writes(0);
    assert!(!playback.snapshot().worker_completed);
    drop(hold);
    until(&playback, |snapshot| snapshot.worker_completed);
    assert_eq!(simulation.writes(0), writes_at_stop);
    playback.join().unwrap();
}
