//! Preparation integration uses production decoding with generated inputs/fake output.
use super::*;

fn unknown() -> (PathBuf, DecoderFormat) {
    (
        crate::test_support::fixture_path(
            "dev/artifacts/production-flac-checkpoints-20261012/fixtures/checkpoint-unknown.flac",
        ),
        DecoderFormat {
            sample_rate: 48_000,
            channels: 1,
            bits_per_sample: 16,
            total_frames: 0,
        },
    )
}
fn sample(frame: u64) -> f32 {
    (((frame * 104729 + (frame / 65521) * 15485863) % 65536) as i32 - 32768) as f32 / 32768.0
}
fn gate_reached(gate: &crate::playback::test_hooks::Gate) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
}
fn prepared_player(simulation: &Arc<Simulation>) -> DevicePlayback {
    *simulation.target.lock().unwrap() = Some(AudioFormat::float32(48_000, 1, 4));
    let playback = player(
        simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.set_gain(1.0).unwrap();
    playback
}

#[test]
fn preparation_integration_requested_played_split_later_progress_and_exact_winning_pcm() {
    let (path, format) = unknown();
    let simulation = Arc::new(Simulation::default());
    let mut playback = prepared_player(&simulation);
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    simulation.consume(40);
    until(&playback, |s| s.played_position_frames == 40);
    let gate = playback.shared.preparation_gate.clone();
    let hold = gate.arm();
    let first = playback.seek(6_000_003).unwrap();
    gate_reached(&gate);
    let pending = playback.snapshot();
    assert_eq!(pending.generation, first);
    assert_eq!(pending.requested_position_frames, Some(6_000_003));
    assert_eq!(pending.played_position_frames, 40);
    assert!(!pending.clock_available);
    assert!(pending.seek_available);
    assert_eq!(pending.duration_frames, None);
    let progress = pending.preparation.unwrap();
    assert_eq!(progress.target_frame, 6_000_003);
    assert_eq!(progress.source_session, pending.source_session);
    assert!(progress.prefix.unwrap().newly_verified_bytes > 0);
    assert!(progress.io.preparation.completed_bytes > 0);
    assert_eq!(
        progress.io.total().issued_bytes,
        progress.io.playback.issued_bytes
            + progress.io.preparation.issued_bytes
            + progress.io.retraversal.issued_bytes
            + progress.io.local_seek.issued_bytes
    );
    assert!(simulation.records.lock().unwrap()[1].writes.is_empty());
    let winning = playback.seek(3_000_017).unwrap();
    let superseding = playback.snapshot();
    assert!(superseding.preparation.is_none());
    assert_eq!(superseding.requested_position_frames, Some(3_000_017));
    assert_eq!(superseding.played_position_frames, 40);
    assert!(!superseding.worker_completed);
    drop(hold);
    first_write(&playback, &simulation, 2);
    let current = playback.snapshot();
    assert_eq!(current.generation, winning);
    assert!(current.preparation.is_none());
    assert!(current.requested_position_frames.is_none());
    let records = simulation.records.lock().unwrap();
    assert!(records[1].writes.is_empty());
    for (offset, value) in records[2].writes[0].iter().enumerate() {
        assert_eq!(*value, sample(3_000_017 + offset as u64));
    }
    drop(records);
    playback.join().unwrap();
}

#[test]
fn preparation_integration_late_progress_supersession_cancel_and_terminal_matrix() {
    for action in 0..7 {
        let (path, format) = unknown();
        let simulation = Arc::new(Simulation::default());
        let mut playback = prepared_player(&simulation);
        playback.play(&path, format).unwrap();
        first_write(&playback, &simulation, 0);
        let gate = playback.shared.preparation_gate.clone();
        let hold = gate.arm();
        let old = playback.seek(6_000_003).unwrap();
        gate_reached(&gate);
        assert!(playback.snapshot().preparation.is_some());
        let failure = DeviceTeardownFailure {
            stream_generation: old,
            halt_error: Some(NativeError::Windows(-77)),
            clock_error: None,
            close_error: None,
        };
        match action {
            0 => {
                playback.stop().unwrap();
            }
            1 => {
                playback.pause().unwrap();
            }
            2 => {
                playback.play(&path, format).unwrap();
            }
            3 => playback.request_close(),
            4 => {
                simulation.notify(1);
                until(&playback, |s| s.state == DeviceState::DeviceLost);
            }
            5 => playback.shared.panic(false),
            _ => playback.shared.teardown_failed(failure),
        }
        assert!(playback.snapshot().preparation.is_none());
        drop(hold);
        until(&playback, |s| {
            s.worker_completed
                || action == 2 && s.submitted_content_frames > 0 && s.state == DeviceState::Playing
        });
        let snapshot = playback.snapshot();
        assert_eq!(snapshot.duration_frames, None);
        assert!(snapshot.preparation.is_none());
        assert!(simulation.records.lock().unwrap()[1].writes.is_empty());
        if action != 2 {
            assert!(!snapshot.seek_available || action == 1);
        }
        if action == 0 {
            assert_eq!(snapshot.played_position_frames, 0);
        }
        let (closed, joined) = playback.join_with_snapshot();
        assert!(closed.preparation.is_none());
        match action {
            5 => assert!(matches!(joined, Err(DeviceControlError::WorkerPanicked))),
            6 => assert!(matches!(joined, Err(DeviceControlError::Teardown(v)) if v == failure)),
            _ => joined.unwrap(),
        }
    }
}

#[test]
fn preparation_integration_unstarted_new_stream_teardown_never_publishes_requested_as_consumed() {
    let sandbox = Sandbox::new("preparation-unplayed-clock");
    let (path, format) = fixture(&sandbox, 20000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    simulation.consume(40);
    until(&playback, |s| s.played_position_frames == 40);
    let hold = playback.shared.decoder_gate.arm();
    playback.seek(7003).unwrap();
    gate_reached(&playback.shared.decoder_gate);
    assert_eq!(playback.snapshot().played_position_frames, 40);
    assert_eq!(playback.snapshot().requested_position_frames, Some(7003));
    assert!(!playback.snapshot().clock_available);
    playback.pause().unwrap();
    until(&playback, |s| s.output_stop_acknowledged);
    assert_eq!(playback.snapshot().played_position_frames, 40);
    drop(hold);
    until(&playback, |s| s.worker_completed);
    playback.join().unwrap();
}

#[test]
fn preparation_integration_requested_and_consumed_cursors_use_source_not_output_rate() {
    let sandbox = Sandbox::new("preparation-rate-clock");
    let (path, format) = fixture(&sandbox, 20000, 0);
    let simulation = Arc::new(Simulation::default());
    *simulation.target.lock().unwrap() = Some(AudioFormat::float32(48000, 2, 3));
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    simulation.consume(48);
    until(&playback, |s| s.played_position_frames == 44);
    let hold = playback.shared.decoder_gate.arm();
    playback.seek(7003).unwrap();
    gate_reached(&playback.shared.decoder_gate);
    let pending = playback.snapshot();
    assert_eq!(pending.source_sample_rate, 44100);
    assert_eq!(pending.output.unwrap().format.sample_rate, 48000);
    assert_eq!(pending.played_position_frames, 44);
    assert_eq!(pending.requested_position_frames, Some(7003));
    assert!(!pending.clock_available);
    drop(hold);
    first_write(&playback, &simulation, 1);
    simulation.consume(48);
    until(&playback, |s| s.played_position_frames == 7047);
    playback.join().unwrap();
}

#[test]
fn coverage_progress_isolated_negotiated_current_output_and_control_ack_fences() {
    for gate_kind in 0..3 {
        let (path, format) = unknown();
        let simulation = Arc::new(Simulation::default());
        let mut playback = prepared_player(&simulation);
        playback.play(&path, format).unwrap();
        first_write(&playback, &simulation, 0);
        let gate = playback.shared.preparation_gate.clone();
        let hold = gate.arm();
        let generation = playback.seek(6000003).unwrap();
        gate_reached(&gate);
        let (device_generation, cancel) = {
            let mut desired = playback.shared.desired.lock().unwrap();
            let update = desired.preparation.unwrap();
            assert_eq!(update.generation, generation);
            assert_eq!(
                desired.source.as_ref().unwrap().session,
                update.source_session
            );
            assert!(desired.source.as_ref().unwrap().pin.is_some());
            assert!(!desired.cancel.load(Ordering::Acquire));
            assert!(desired.play && !desired.closed && desired.teardown_failure.is_none());
            assert_eq!(desired.negotiated.unwrap().0, update.device_generation);
            assert_eq!(
                playback.shared.device_generation.load(Ordering::Acquire),
                update.device_generation
            );
            assert_eq!(
                playback.shared.acknowledged.load(Ordering::Acquire),
                generation
            );
            // Retire the previous valid step solely to observe whether the new
            // completed step passes one independently mismatched output gate.
            desired.preparation = None;
            if gate_kind == 0 {
                desired.negotiated.as_mut().unwrap().0 += 1;
            }
            (update.device_generation, desired.cancel.clone())
        };
        match gate_kind {
            1 => playback
                .shared
                .device_generation
                .store(device_generation + 1, Ordering::Release),
            2 => playback
                .shared
                .acknowledged
                .store(generation - 1, Ordering::Release),
            _ => (),
        }
        drop(hold);
        until(&playback, |s| s.worker_completed);
        let rejected = playback.snapshot();
        assert_eq!(rejected.generation, generation);
        assert!(rejected.preparation.is_none());
        assert_eq!(rejected.requested_position_frames, Some(6000003));
        assert_eq!(rejected.duration_frames, None);
        assert!(rejected.failure.is_none() && rejected.teardown_failure.is_none());
        assert!(
            !cancel.load(Ordering::Acquire),
            "only output predicate must reject publication"
        );
        assert_eq!(playback.shared.active.load(Ordering::Acquire), u64::MAX);
        assert_ne!(playback.shared.eof.load(Ordering::Acquire), generation);
        assert!(simulation.records.lock().unwrap()[1].writes.is_empty());
        // Restore only the test-injected mismatch before normal close/join.
        {
            let mut desired = playback.shared.desired.lock().unwrap();
            desired.negotiated.as_mut().unwrap().0 = device_generation;
        }
        playback
            .shared
            .device_generation
            .store(device_generation, Ordering::Release);
        playback
            .shared
            .acknowledged
            .store(generation, Ordering::Release);
        let (closed, result) = playback.join_with_snapshot();
        result.unwrap();
        assert_eq!(closed.state, DeviceState::Closed);
        assert!(closed.worker_completed && closed.output_stop_acknowledged);
        assert!(closed.preparation.is_none());
        assert!(
            simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .all(|r| r.released)
        );
    }
}
