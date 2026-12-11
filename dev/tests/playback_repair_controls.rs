// GPL-3.0-only. P2 and P3 remain separate, with independent fake-device oracles.
#[test]
fn repair_p2_facade_terminal_padding_and_eof_preserve_final_totals() {
    let sandbox = Sandbox::new("repair-p2-eof");
    let path = sandbox.paths.root().join("short.wav");
    wave(&path, "Synthetic EOF", 48000, 2, 173);
    let mut owner = super::tests::owner(&sandbox);
    let source = register_test_source(&mut owner, &path, TrackId::new(1).unwrap());
    let (format, pin, _) = prepare(&source, &AtomicBool::new(false)).unwrap();
    let simulation = Arc::new(Simulation::default());
    simulation.buffer_frames.store(2048, Ordering::Release);
    let mut playback = create_playback(
        simulation.clone(),
        owner.audio_engine.handle(),
        OpenRequest {
            mode: OutputMode::Shared,
            endpoint: EndpointPolicy::Default,
            exclusive_format: None,
        },
    )
    .unwrap();
    playback.set_gain(0.0).unwrap();
    playback
        .play_source(&source, format, owner.library.database_generation(), 1)
        .unwrap();
    owner.selected_source = Some((source, format, pin));
    owner.playback = Some(playback);
    let submitted = boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Playing && s.submitted_content_frames == 173
    });
    assert_eq!(submitted.submitted_content_frames, 173);
    assert_eq!(
        (
            submitted.silent_frames,
            submitted.padding_frames,
            submitted.starvation_frames,
        ),
        (submitted.padding_frames, submitted.padding_frames, 0)
    );
    assert_eq!(submitted.played_position_frames, 0);
    simulation.credit.store(2048, Ordering::Release);
    let ended = boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Ended && s.worker_completed && s.output_stop_acknowledged
    });
    assert_eq!(ended.played_position_frames, 173);
    assert_eq!(ended.submitted_content_frames, 173);
    let actual = simulation.records.lock().unwrap()[0].submitted;
    assert_eq!(
        (
            ended.silent_frames,
            ended.padding_frames,
            ended.starvation_frames
        ),
        (actual - 173, actual - 173, 0)
    );
    assert!((173..=2048).contains(&actual));
    for _ in 0..8 {
        assert_eq!(
            owner.playback.as_ref().unwrap().snapshot().silent_frames,
            actual - 173
        );
    }
    println!(
        "P2 facade EOF content=173 padding={} starvation=0 consumed=173 actual_submitted={}",
        actual - 173,
        actual
    );
    boundary_close(owner);
}

fn repair_pause(owner: &mut Owner) -> DeviceSnapshot {
    owner.playback.as_mut().unwrap().pause().unwrap();
    boundary_wait(owner, |s| {
        s.state == DeviceState::Paused && s.worker_completed && s.output_stop_acknowledged
    })
}
fn repair_resume_one(owner: &mut Owner, simulation: &Simulation, origin: u64) {
    owner.playback.as_mut().unwrap().resume().unwrap();
    let started = boundary_wait(owner, |s| s.state == DeviceState::Playing);
    assert_eq!(started.position_frames, origin);
    simulation.credit.store(1, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(5);
    while simulation.records.lock().unwrap().last().unwrap().consumed == 0 {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    let resumed = boundary_wait(owner, |s| s.played_position_frames == origin + 1);
    assert_eq!(resumed.played_position_frames, origin + 1);
}

#[test]
fn repair_p2_positive_content_final_receipt_and_new_output_reset() {
    let sandbox = Sandbox::new("repair-p2-content");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    let initial = boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Playing && s.submitted_content_frames > 0
    });
    let startup = initial.submitted_content_frames;
    assert!((1..=2048).contains(&startup));
    assert!(simulation.records.lock().unwrap()[0].submitted >= startup);
    assert_eq!(initial.silent_frames, 0);
    assert_eq!(initial.played_position_frames, 0);
    // No facade polls: saturate four telemetry entries while content advances.
    for step in 1..=12 {
        simulation.credit.store(128, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(5);
        while simulation.records.lock().unwrap()[0].consumed < step * 128 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
    }
    let paused = repair_pause(&mut owner);
    let submitted = simulation.records.lock().unwrap()[0].submitted;
    assert!(submitted > startup);
    assert_eq!(paused.submitted_content_frames, submitted);
    assert_eq!(paused.played_position_frames, 1536);
    assert_eq!(paused.silent_frames, 0);
    for _ in 0..8 {
        assert_eq!(
            owner
                .playback
                .as_ref()
                .unwrap()
                .snapshot()
                .submitted_content_frames,
            submitted
        );
    }
    repair_resume_one(&mut owner, &simulation, 1536);
    let resumed = repair_pause(&mut owner);
    assert_ne!(resumed.device_generation, initial.device_generation);
    assert_eq!(
        resumed.submitted_content_frames,
        simulation.records.lock().unwrap()[1].submitted
    );
    assert!(resumed.submitted_content_frames < submitted);
    println!(
        "P2 initial={startup} saturated_final={submitted} consumed=1536 resumed_count={}",
        resumed.submitted_content_frames
    );
    boundary_close(owner);
}

#[test]
fn repair_p2_failed_native_write_retains_only_prior_successful_submissions() {
    let sandbox = Sandbox::new("repair-p2-write-failure");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Playing && s.submitted_content_frames == 2048
    });
    simulation.fail_write.store(true, Ordering::Release);
    simulation.credit.store(128, Ordering::Release);
    let failed = boundary_wait_error(&mut owner);
    assert_eq!(failed.submitted_content_frames, 2048);
    assert_eq!(simulation.records.lock().unwrap()[0].submitted, 2048);
    assert_eq!(failed.silent_frames, 0);
    assert_eq!(failed.played_position_frames, 128);
    boundary_close(owner);
}

#[test]
fn repair_p3_paused_seek_stop_direct_resume_starts_zero() {
    let sandbox = Sandbox::new("repair-p3-stopped");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    repair_pause(&mut owner);
    owner.playback.as_mut().unwrap().seek(480).unwrap();
    assert_eq!(
        owner
            .playback
            .as_ref()
            .unwrap()
            .snapshot()
            .requested_position_frames,
        Some(480)
    );
    owner.playback.as_mut().unwrap().stop().unwrap();
    let stopped = boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Stopped && s.worker_completed
    });
    assert_eq!(stopped.played_position_frames, 0);
    repair_resume_one(&mut owner, &simulation, 0);
    assert_eq!(simulation.records.lock().unwrap().len(), 2);
    boundary_close(owner);
}

#[test]
fn repair_p3_pause_preserves_progress_latest_seek_and_replay_discards_old_seek() {
    let sandbox = Sandbox::new("repair-p3-seek-resume");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    simulation.credit.store(128, Ordering::Release);
    boundary_wait(&mut owner, |s| s.played_position_frames == 128);
    assert_eq!(repair_pause(&mut owner).played_position_frames, 128);
    repair_resume_one(&mut owner, &simulation, 128);
    repair_pause(&mut owner);
    owner.playback.as_mut().unwrap().seek(480).unwrap();
    owner.playback.as_mut().unwrap().seek(960).unwrap();
    repair_resume_one(&mut owner, &simulation, 960);
    repair_pause(&mut owner);
    owner.playback.as_mut().unwrap().seek(480).unwrap();
    owner.playback.as_mut().unwrap().replay().unwrap();
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    // Replay's control origin is not consumed progress. Establish actual new
    // consumption before Pause, rather than expecting it to invent a zero clock.
    simulation.credit.store(1, Ordering::Release);
    boundary_wait(&mut owner, |s| s.played_position_frames == 1);
    repair_pause(&mut owner);
    repair_resume_one(&mut owner, &simulation, 1);
    boundary_close(owner);
}

#[test]
fn repair_p3_new_explicit_resume_and_play_survive_held_stop() {
    for play_new in [false, true] {
        let sandbox = Sandbox::new("repair-p3-held-stop");
        let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
        boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
        simulation.credit.store(128, Ordering::Release);
        boundary_wait(&mut owner, |s| s.played_position_frames == 128);
        let hold = simulation.halt_gate.arm();
        owner.playback.as_mut().unwrap().pause().unwrap();
        owner.playback.as_mut().unwrap().seek(480).unwrap();
        owner.playback.as_mut().unwrap().stop().unwrap();
        let source_before = owner.playback.as_ref().unwrap().snapshot().source_session;
        if play_new {
            let (source, format, _) = owner.selected_source.as_ref().unwrap();
            owner
                .playback
                .as_mut()
                .unwrap()
                .play_source(source, *format, owner.library.database_generation(), 1)
                .unwrap();
        } else {
            owner.playback.as_mut().unwrap().resume().unwrap();
        }
        assert_eq!(simulation.records.lock().unwrap().len(), 1);
        drop(hold);
        let started = boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
        assert_eq!(started.position_frames, 0);
        assert_eq!(started.source_session == source_before, !play_new);
        simulation.credit.store(1, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(5);
        while simulation.records.lock().unwrap().last().unwrap().consumed == 0 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        let consumed = boundary_wait(&mut owner, |s| s.played_position_frames == 1);
        assert_eq!(consumed.played_position_frames, 1);
        assert_eq!(simulation.records.lock().unwrap().len(), 2);
        boundary_close(owner);
    }
}

#[test]
fn repair_p3_application_play_after_stop_retains_zero_origin() {
    let sandbox = Sandbox::new("repair-p3-application");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    owner.command(Command::Pause);
    let paused = boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Paused && s.worker_completed
    });
    owner.command(Command::Seek {
        seconds: 0.01,
        track: owner.view.playing.unwrap(),
        generation: paused.generation,
        source_session: paused.source_session,
    });
    owner.retries();
    owner.command(Command::Stop);
    boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Stopped && s.worker_completed
    });
    owner.command(Command::Play);
    let resumed = boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    assert_eq!(resumed.position_frames, 0);
    simulation.credit.store(1, Ordering::Release);
    boundary_wait(&mut owner, |s| s.played_position_frames == 1);
    assert_eq!(simulation.records.lock().unwrap().len(), 2);
    boundary_close(owner);
}
