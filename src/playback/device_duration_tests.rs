//! Production decoding with fake output; no physical endpoint is acquired.
use super::*;

fn wait_gate(gate: &crate::playback::test_hooks::Gate) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
}

fn unknown(name: &str) -> (PathBuf, DecoderFormat) {
    (
        crate::test_support::fixture_path(
            "dev/artifacts/unknown-duration-integration-20261012/fixtures",
        )
        .join(format!("{name}-unknown.flac")),
        DecoderFormat {
            sample_rate: 48_000,
            channels: 1,
            bits_per_sample: 16,
            total_frames: 0,
        },
    )
}

#[test]
fn duration_final_partial_read_and_empty_actual_eof_publish_source_units() {
    for (name, total) in [("partial", 173), ("empty", 0)] {
        let (path, format) = unknown(name);
        let simulation = Arc::new(Simulation::default());
        *simulation.target.lock().unwrap() = Some(AudioFormat::float32(44_100, 2, 3));
        let mut playback = player(
            &simulation,
            request(OutputMode::Shared, EndpointPolicy::Default),
        );
        let gate = playback.shared.duration_gate.clone();
        let hold = gate.arm();
        playback.play(&path, format).unwrap();
        wait_gate(&gate);
        assert_eq!(playback.snapshot().duration_frames, None);
        // 173 requires a final 45-frame read, not a later Ok(0).
        assert_eq!(
            playback
                .shared
                .duration_observed_position
                .load(Ordering::Acquire),
            total
        );
        drop(hold);
        let snapshot = until(&playback, |s| s.duration_frames == Some(total));
        assert_eq!(snapshot.source_sample_rate, 48_000);
        assert_eq!(snapshot.output.unwrap().format.sample_rate, 44_100);
        playback.join().unwrap();
    }
}

#[test]
fn duration_discovery_survives_pause_resume_stop_and_replay_without_unknown_downgrade() {
    let (path, format) = unknown("partial");
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    let found = until(&playback, |s| {
        s.duration_frames == Some(173) && s.submitted_content_frames > 0
    });
    let session = found.source_session;
    for (index, paused) in [true, false].into_iter().enumerate() {
        if paused {
            simulation.consume(37);
            until(&playback, |s| s.position_frames > 0);
        }
        if paused {
            playback.pause().unwrap();
        } else {
            playback.stop().unwrap();
        }
        let snapshot = until(&playback, |s| {
            s.output_stop_acknowledged && s.worker_completed
        });
        assert_eq!(snapshot.duration_frames, Some(173));
        assert_eq!(snapshot.source_session, session);
        let gate = playback.shared.decoder_gate.clone();
        let hold = gate.arm();
        if paused {
            playback.resume().unwrap();
        } else {
            playback.replay().unwrap();
        }
        wait_gate(&gate);
        let reopening = playback.snapshot();
        assert_eq!(reopening.duration_frames, Some(173));
        assert_eq!(reopening.source_session, session);
        drop(hold);
        first_write(&playback, &simulation, index + 1);
        assert_eq!(playback.snapshot().duration_frames, Some(173));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while playback.snapshot().state != DeviceState::Ended {
        simulation.consume(BUFFER);
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    playback.replay().unwrap();
    assert_eq!(playback.snapshot().source_session, session);
    assert_eq!(playback.snapshot().duration_frames, Some(173));
    first_write(&playback, &simulation, 3);
    playback.join().unwrap();
}

#[test]
fn duration_stale_read_stop_pause_seek_replacement_close_and_loss_are_rejected() {
    for action in 0..6 {
        let (path, format) = unknown("partial");
        let simulation = Arc::new(Simulation::default());
        let mut playback = player(
            &simulation,
            request(OutputMode::Shared, EndpointPolicy::Default),
        );
        let gate = playback.shared.duration_gate.clone();
        let hold = gate.arm();
        let old = playback.play(&path, format).unwrap();
        let old_session = playback.snapshot().source_session;
        wait_gate(&gate);
        let generation = match action {
            0 => playback.stop().unwrap(),
            1 => playback.pause().unwrap(),
            2 => playback.seek(100).unwrap(),
            3 => {
                let (path, format) = unknown("pool-long");
                playback.play(&path, format).unwrap()
            }
            4 => {
                playback.request_close();
                playback.snapshot().generation
            }
            _ => {
                simulation.notify(1);
                until(&playback, |s| s.state == DeviceState::DeviceLost);
                old
            }
        };
        drop(hold);
        until(&playback, |s| {
            s.worker_completed || action == 3 && s.submitted_content_frames > 0
        });
        let snapshot = playback.snapshot();
        assert_eq!(snapshot.generation, generation);
        assert_eq!(snapshot.duration_frames, None);
        if action == 3 {
            assert_ne!(snapshot.source_session, old_session);
        }
        playback.join().unwrap();
    }
}

#[test]
fn duration_new_admission_same_path_cannot_reuse_previous_discovery_and_unknown_seek_is_absolute() {
    let sandbox = Sandbox::new("duration-identity");
    let path = sandbox.paths.data_dir().join("same.flac");
    let (input, format) = unknown("partial");
    fs::copy(input, &path).unwrap();
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    let old = until(&playback, |s| s.duration_frames == Some(173)).source_session;
    playback.stop().unwrap();
    until(&playback, |s| {
        s.worker_completed && s.output_stop_acknowledged
    });
    assert!(
        fs::remove_file(&path).is_err(),
        "Stop retains the verified current source pin"
    );
    let gate = playback.shared.decoder_gate.clone();
    let hold = gate.arm();
    playback.play(&path, format).unwrap(); // New admission retires the prior identity.
    wait_gate(&gate);
    assert_eq!(playback.snapshot().duration_frames, None);
    // Before the replacement owner opens, replace the object at the same path.
    fs::remove_file(&path).unwrap();
    fs::copy(unknown("pool-long").0, &path).unwrap();
    drop(hold);
    first_write(&playback, &simulation, 1);
    assert_eq!(playback.snapshot().duration_frames, None);
    assert_ne!(playback.snapshot().source_session, old);
    playback.seek(4001).unwrap();
    first_write(&playback, &simulation, 2);
    assert_eq!(playback.snapshot().position_frames, 4001);
    assert_eq!(playback.snapshot().duration_frames, None);
    playback.join().unwrap();
}

#[test]
fn duration_worker_panic_at_discovery_barrier_rejects_publication_and_retains_join_failure() {
    terminal_duration_race(true);
}

#[test]
fn duration_teardown_failure_at_discovery_barrier_rejects_publication_and_retains_join_failure() {
    terminal_duration_race(false);
}

fn terminal_duration_race(panic: bool) {
    let (path, format) = unknown("partial");
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    let shared = playback.shared.clone();
    let hold = shared.duration_gate.arm();
    let generation = playback.play(&path, format).unwrap();
    wait_gate(&shared.duration_gate);
    // Actual origin EOF was discovered in the final nonzero read. Neither
    // duration nor that prepared PCM has passed its publication fence yet.
    assert_eq!(
        shared.duration_observed_position.load(Ordering::Acquire),
        173
    );
    assert_eq!(playback.snapshot().duration_frames, None);
    assert_eq!(shared.first_publication.load(Ordering::Acquire), 0);
    let failure = DeviceTeardownFailure {
        stream_generation: generation,
        halt_error: Some(NativeError::Windows(-173)),
        clock_error: None,
        close_error: Some(NativeError::Windows(-174)),
    };
    // Exercise the exact production terminal publishers in the same transport
    // generation. Existing lifecycle tests separately cause actual unwinds and
    // driver errors; this test isolates their race with duration publication.
    if panic {
        shared.panic(false);
    } else {
        shared.teardown_failed(failure);
    }
    let terminal = playback.snapshot();
    assert_eq!(terminal.generation, generation);
    assert_eq!(terminal.state, DeviceState::Error);
    assert_eq!(terminal.duration_frames, None);
    assert!(
        !terminal.worker_completed,
        "held preparation is still owned"
    );
    if panic {
        assert_eq!(terminal.failure, Some(DeviceFailure::WorkerPanicked));
    } else {
        assert_eq!(terminal.teardown_failure, Some(failure));
        assert!(!terminal.output_stop_acknowledged);
    }
    drop(hold);
    let rejected = until(&playback, |snapshot| {
        snapshot.worker_completed && simulation.records.lock().unwrap()[0].released
    });
    assert_eq!(rejected.generation, generation);
    assert_eq!(rejected.state, DeviceState::Error);
    assert_eq!(rejected.duration_frames, None);
    assert_eq!(rejected.submitted_content_frames, 0);
    assert_eq!(shared.first_publication.load(Ordering::Acquire), 0);
    assert_ne!(shared.eof.load(Ordering::Acquire), generation);
    assert_eq!(shared.active.load(Ordering::Acquire), u64::MAX);
    if panic {
        assert_eq!(rejected.failure, Some(DeviceFailure::WorkerPanicked));
        assert!(matches!(
            playback.resume(),
            Err(DeviceControlError::WorkerPanicked)
        ));
        assert!(matches!(
            playback.play(&path, format),
            Err(DeviceControlError::WorkerPanicked)
        ));
    } else {
        assert_eq!(rejected.teardown_failure, Some(failure));
        assert!(!rejected.output_stop_acknowledged);
        assert!(
            matches!(playback.resume(), Err(DeviceControlError::Teardown(value)) if value == failure)
        );
        assert!(
            matches!(playback.play(&path, format), Err(DeviceControlError::Teardown(value)) if value == failure)
        );
    }
    assert_eq!(playback.snapshot().generation, generation);
    assert_eq!(playback.snapshot().state, DeviceState::Error);
    assert_eq!(simulation.attempts.load(Ordering::Acquire), 1);
    let (closed, result) = playback.join_with_snapshot();
    assert_eq!(closed.state, DeviceState::Closed);
    assert!(closed.worker_completed);
    assert_eq!(closed.duration_frames, None);
    assert_eq!(closed.submitted_content_frames, 0);
    if panic {
        assert!(matches!(result, Err(DeviceControlError::WorkerPanicked)));
        assert_eq!(
            shared.desired.lock().unwrap().failure,
            Some((generation, DeviceFailure::WorkerPanicked))
        );
    } else {
        assert!(matches!(result, Err(DeviceControlError::Teardown(value)) if value == failure));
        assert_eq!(closed.teardown_failure, Some(failure));
        assert!(!closed.output_stop_acknowledged);
    }
    let records = simulation.records.lock().unwrap();
    assert_eq!(records.len(), 1);
    assert!(records.iter().all(|record| record.released
        && record.halted
        && !record.started
        && record.writes.is_empty()
        && record.raw_writes.is_empty()));
}

#[test]
fn retained_pin_facts_are_rechecked_on_device_resume_without_publication() {
    let sandbox = Sandbox::new("device-pin-recheck");
    let (path, format) = fixture(&sandbox, 4097, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Shared, EndpointPolicy::Default),
    );
    playback.play(&path, format).unwrap();
    first_write(&playback, &simulation, 0);
    playback.pause().unwrap();
    let paused = until(&playback, |s| {
        s.output_stop_acknowledged && s.worker_completed
    });
    assert_eq!(paused.state, DeviceState::Paused);
    let writes_before = simulation
        .records
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.raw_writes.len())
        .sum::<usize>();
    {
        let mut desired = playback.shared.desired.lock().unwrap();
        let source = desired.source.as_mut().unwrap();
        let pin = source.pin.as_ref().unwrap();
        let file = crate::import_source::open_verified(&pin.identity).unwrap();
        let mut stale = pin.identity.clone();
        stale.size += 1; // A false retained fact must not be ignored on reopen.
        source.pin = Some(Arc::new(SourcePin {
            identity: stale,
            _file: file,
        }));
    }
    let resumed = playback.resume().unwrap();
    let terminal = until(&playback, |s| {
        s.generation == resumed
            && s.state == DeviceState::Error
            && s.worker_completed
            && s.output_stop_acknowledged
    });
    assert_eq!(terminal.source_session, paused.source_session);
    assert_eq!(
        terminal.failure,
        Some(DeviceFailure::Source(
            crate::playback::PlaybackFailure::Storage
        ))
    );
    assert_ne!(playback.shared.active.load(Ordering::Acquire), resumed);
    assert_ne!(
        playback.shared.first_publication.load(Ordering::Acquire),
        resumed
    );
    let writes_after = simulation
        .records
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.raw_writes.len())
        .sum::<usize>();
    assert_eq!(writes_after, writes_before);
    playback.join().unwrap();
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.released)
    );
}
