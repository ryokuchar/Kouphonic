// GPL-3.0-only. Actual Application/provider/decoder path, deterministic output.
// Included in application::correction_tests to reuse its isolated fixtures.
fn boundary_pair(sandbox: &Sandbox, unknown: bool) -> (Owner, Arc<Simulation>, u64, u64) {
    let a = sandbox
        .paths
        .root()
        .join(if unknown { "a.mp3" } else { "a.wav" });
    let b = sandbox.paths.root().join("b.wav");
    let rate = if unknown { 44100 } else { 48000 };
    let frames = if unknown { 34560 } else { 8193 };
    if unknown {
        fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/dev/artifacts/decoder-application-root-review-20261018-r1/review-unknown.mp3"
            ),
            &a,
        )
        .unwrap();
    } else {
        wave(&a, "A boundary", rate, 2, frames as u32);
    }
    wave(&b, "B boundary", rate, 2, 8195);
    let mut owner = super::tests::owner(sandbox);
    owner.query = Query::new("", Direction::Ascending).unwrap();
    owner.token = owner.library.select_query(owner.query.clone()).unwrap();
    let sa = register_test_source(&mut owner, &a, TrackId::new(1).unwrap());
    let sb = register_test_source(&mut owner, &b, TrackId::new(2).unwrap());
    let c = sandbox.paths.root().join("c.wav");
    wave(&c, "C boundary", rate, 2, 8197);
    let _ = register_test_source(&mut owner, &c, TrackId::new(3).unwrap());
    owner.initialize_boundary_fixture_queue();
    assert_eq!(sa.duration_frames.is_none(), unknown);
    let (format, apin, _) = prepare(&sa, &AtomicBool::new(false)).unwrap();
    let (bformat, pin, _) = prepare(&sb, &AtomicBool::new(false)).unwrap();
    let simulation = Arc::new(Simulation::default());
    simulation.buffer_frames.store(2048, Ordering::Release);
    let output = simulation.clone();
    owner.playback_factory = Some(Box::new(move |engine, request| {
        create_playback(output.clone(), engine, request)
    }));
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
    playback.enable_continuous();
    playback.enable_eq_lifecycle().unwrap();
    playback.set_gain(0.0).unwrap();
    playback
        .play_source(&sa, format, owner.library.database_generation(), 1)
        .unwrap();
    let session = playback
        .queue_successor(Some(&sb), owner.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    owner.view.selected = Some(sa.anchor.id());
    owner.view.playing = Some(sa.anchor.id());
    owner.view.playing_title = sa.title.clone();
    owner.view.playing_artist = sa.artist.clone();
    owner.frozen = Some((owner.query.clone(), sa.anchor.clone()));
    let capture = owner.view.audio.session.begin_explicit().unwrap();
    owner
        .view
        .audio
        .session
        .acknowledge_applied(capture)
        .unwrap();
    owner.selected_source = Some((sa, format, apin));
    owner.successor_projection = Some(SuccessorProjection {
        action: owner.action,
        epoch: owner.epoch,
        session,
        source: sb,
        format: bformat,
        pin,
    });
    owner.playback = Some(playback);
    owner.playback_intent = PlaybackIntent::Playing;
    owner.bind_playback_operation(owner.playback.as_ref().unwrap().snapshot().generation);
    owner.refresh_playback_snapshot();
    (owner, simulation, session, frames)
}
fn boundary_command(app: &Application, owner: &mut Owner, command: Command) {
    owner.refresh_playback_snapshot();
    owner.publish();
    app.try_command(command).unwrap();
    let (action, command) = owner.shared.commands.lock().unwrap().pop_front().unwrap();
    owner.process_command(action, command);
}
fn boundary_play(app: &Application, owner: &mut Owner) -> TransportOutcome {
    let ticket = app.try_play_pause(false, owner.epoch, None).unwrap();
    let (action, command) = owner.shared.commands.lock().unwrap().pop_front().unwrap();
    owner.process_command(action, command);
    let ack = owner.view.transport_ack.unwrap();
    assert_eq!(ack.ticket, ticket);
    ack.outcome
}
fn boundary_turn(owner: &mut Owner) {
    owner.poll_retirement();
    owner.retries();
    if let Some(reply) = owner.library.poll_source_result() {
        owner.source_result(reply);
    }
    while let Some(result) = owner.library.try_result() {
        owner.result(result);
    }
    let prepared = owner.preparation.results.lock().unwrap().take();
    if let Some(prepared) = prepared {
        owner.prepared(prepared);
    }
    owner.eq_tick();
    owner.queue_tick();
}
#[track_caller]
fn boundary_wait(owner: &mut Owner, predicate: impl Fn(&DeviceSnapshot) -> bool) -> DeviceSnapshot {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = owner.refresh_playback_snapshot().unwrap();
        assert!(snapshot.failure.is_none(), "{snapshot:?}");
        if predicate(&snapshot) {
            return snapshot;
        }
        // Pump original queue/SQL/preparation owners while waiting for facade
        // output; Play acceptance alone no longer opens output synchronously.
        boundary_turn(owner);
        assert!(Instant::now() < deadline, "{snapshot:?}");
        thread::sleep(Duration::from_millis(1));
    }
}
fn boundary_before_cross(
    owner: &mut Owner,
    simulation: &Simulation,
    frames: u64,
) -> DeviceSnapshot {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = owner.refresh_playback_snapshot().unwrap();
        assert!(snapshot.failure.is_none(), "{snapshot:?}");
        let (consumed, submitted) = simulation
            .records
            .lock()
            .unwrap()
            .first()
            .map_or((0, 0), |r| (r.consumed, r.submitted));
        if consumed == frames - 1 && submitted >= frames + 64 {
            return snapshot;
        }
        if consumed < frames - 1 {
            simulation
                .credit
                .store((frames - 1 - consumed).min(128) as u32, Ordering::Release);
        }
        assert!(
            Instant::now() < deadline,
            "before boundary {consumed}/{submitted}: {snapshot:?}"
        );
        thread::sleep(Duration::from_millis(3));
    }
}
fn boundary_cross_during_halt(simulation: &Simulation, frames: u64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !simulation.halt_gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "Halt barrier not reached");
        thread::yield_now();
    }
    // Model the hardware consuming already submitted B while Stop is in flight.
    // No render write, decoder, SQL or Application projection occurs here.
    let mut records = simulation.records.lock().unwrap();
    let record = &mut records[0];
    let additional = frames + 64 - record.consumed;
    assert!(additional <= u64::from(record.padding));
    record.padding -= additional as u32;
    record.consumed += additional;
}
fn boundary_assert_b(owner: &mut Owner, session: u64) {
    owner.publish();
    let view = owner.shared.snapshot.lock().unwrap().clone();
    let snapshot = view.playback.as_ref().unwrap();
    assert_eq!(snapshot.source_session, session);
    assert_eq!(view.playing, Some(TrackId::new(2).unwrap()));
    assert_eq!(snapshot.played_position_frames, 64);
    assert_eq!(view.duration_frames, Some(8195));
    assert_eq!(owner.frozen.as_ref().unwrap().1.id(), view.playing.unwrap());
    let source = &owner.selected_source.as_ref().unwrap().0;
    assert_eq!(source.anchor.id(), view.playing.unwrap());
    assert_eq!(view.playing_title, source.title);
    assert_eq!(view.playing_artist, source.artist);
    assert_eq!(view.sample_rate, source.sample_rate);
    assert!(owner.successor_projection.is_none());
}
fn boundary_close(mut owner: Owner) {
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert!(
        owner.view.shutdown_error.is_none(),
        "{:?}",
        owner.view.shutdown_error
    );
}
#[test]
fn boundary_pause_final_halt_adopts_b_and_resume_uses_b() {
    let sandbox = Sandbox::new("boundary-pause-final");
    let (mut owner, simulation, session, frames) = boundary_pair(&sandbox, false);
    let app = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    boundary_before_cross(&mut owner, &simulation, frames);
    let hold = simulation.halt_gate.arm();
    boundary_command(&app, &mut owner, Command::Pause);
    owner.publish();
    assert_eq!(owner.view.playing, Some(TrackId::new(1).unwrap()));
    boundary_cross_during_halt(&simulation, frames);
    drop(hold);
    boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Paused && s.worker_completed && s.output_stop_acknowledged
    });
    boundary_assert_b(&mut owner, session);
    boundary_command(&app, &mut owner, Command::Play);
    let resumed = boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    assert_eq!(resumed.source_session, session);
    assert_eq!(resumed.played_position_frames, 64);
    assert_eq!(simulation.records.lock().unwrap().len(), 2);
    boundary_close(owner);
}
#[test]
fn boundary_seek_a_crossing_halt_is_superseded_without_seeking_b() {
    let sandbox = Sandbox::new("boundary-seek-final");
    let (mut owner, simulation, session, frames) = boundary_pair(&sandbox, false);
    let before = boundary_before_cross(&mut owner, &simulation, frames);
    let hold = simulation.halt_gate.arm();
    owner.command(Command::Seek {
        seconds: 0.02,
        track: owner.view.playing.unwrap(),
        generation: before.generation,
        source_session: before.source_session,
    });
    assert!(owner.pending_seek.is_some());
    boundary_cross_during_halt(&simulation, frames);
    drop(hold);
    boundary_wait(&mut owner, |s| {
        s.worker_completed && s.output_stop_acknowledged
    });
    owner.retries();
    boundary_assert_b(&mut owner, session);
    assert!(owner.pending_seek.is_none());
    assert!(
        owner
            .view
            .error
            .as_deref()
            .unwrap()
            .contains("Seek superseded")
    );
    assert_eq!(simulation.records.lock().unwrap().len(), 1);
    assert_eq!(
        owner.view.playback.as_ref().unwrap().state,
        DeviceState::Paused
    );
    // A fresh B-stamped paused seek is accepted and preserves B identity.
    let b = owner.view.playback.clone().unwrap();
    owner.command(Command::Seek {
        seconds: 0.01,
        track: owner.view.playing.unwrap(),
        generation: b.generation,
        source_session: session,
    });
    owner.retries();
    owner.command(Command::Play);
    let resumed = boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    assert_eq!(resumed.source_session, session);
    assert_eq!(resumed.position_frames, 480);
    simulation.credit.store(64, Ordering::Release);
    let consumed = boundary_wait(&mut owner, |s| s.played_position_frames >= 480);
    assert_eq!(consumed.played_position_frames, 544);
    boundary_close(owner);
}
#[test]
fn boundary_coalesced_seek_pause_keeps_final_b_and_independent_selection() {
    let sandbox = Sandbox::new("boundary-coalesced");
    let (mut owner, simulation, session, frames) = boundary_pair(&sandbox, false);
    let before = boundary_before_cross(&mut owner, &simulation, frames);
    let hold = simulation.halt_gate.arm();
    owner.command(Command::Seek {
        seconds: 0.02,
        track: owner.view.playing.unwrap(),
        generation: before.generation,
        source_session: before.source_session,
    });
    owner.command(Command::Pause);
    assert!(owner.pending_seek.is_none());
    owner.view.selected = Some(TrackId::new(3).unwrap());
    boundary_cross_during_halt(&simulation, frames);
    drop(hold);
    boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Paused && s.worker_completed && s.output_stop_acknowledged
    });
    boundary_assert_b(&mut owner, session);
    assert_eq!(owner.view.selected, Some(TrackId::new(3).unwrap()));
    assert_eq!(simulation.records.lock().unwrap().len(), 1);
    boundary_close(owner);
}
#[test]
fn boundary_next_waits_for_final_b_anchor_then_selects_c() {
    let sandbox = Sandbox::new("boundary-next-final");
    let (mut owner, simulation, session, frames) = boundary_pair(&sandbox, false);
    let app = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    // The navigation request must not be dispatched against A's anchor.
    boundary_before_cross(&mut owner, &simulation, frames);
    let hold = simulation.halt_gate.arm();
    boundary_command(&app, &mut owner, Command::Next);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !simulation.halt_gate.reached.load(Ordering::Acquire) {
        boundary_turn(&mut owner);
        assert!(Instant::now() < deadline, "Next did not retire the original output");
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        owner.frozen.as_ref().unwrap().1.id(),
        TrackId::new(1).unwrap()
    );
    boundary_cross_during_halt(&simulation, frames);
    drop(hold);
    let next = boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Playing && s.source_session != session
    });
    let retirement = owner.view.queues.last_retirement.unwrap();
    assert_eq!(retirement.consumed_identity.unwrap().source_generation, session);
    assert_eq!(retirement.consumed_frame, Some(64));
    assert!(retirement.output_stop_acknowledged && retirement.io_completed && retirement.output_owner_joined);
    assert_eq!(owner.view.playing, Some(TrackId::new(3).unwrap()));
    assert_eq!(next.position_frames, 0);
    assert_eq!(simulation.records.lock().unwrap().len(), 2);
    boundary_close(owner);
}
#[test]
fn boundary_stop_cannot_request_another_successor_during_final_b_halt() {
    let sandbox = Sandbox::new("boundary-stop-final");
    let (mut owner, simulation, session, frames) = boundary_pair(&sandbox, false);
    boundary_before_cross(&mut owner, &simulation, frames);
    let hold = simulation.halt_gate.arm();
    owner.command(Command::Stop);
    boundary_cross_during_halt(&simulation, frames);
    owner.publish();
    assert!(!owner.playback.as_ref().unwrap().needs_successor());
    drop(hold);
    let stopped = boundary_wait(&mut owner, |s| {
        s.worker_completed
            && s.output_stop_acknowledged
            && s.state == DeviceState::Stopped
            && s.played_position_frames == 0
    });
    assert_eq!(stopped.source_session, session);
    assert_eq!(stopped.state, DeviceState::Stopped);
    assert_eq!(stopped.played_position_frames, 0);
    assert_eq!(owner.view.playing, Some(TrackId::new(2).unwrap()));
    assert!(!owner.playback.as_ref().unwrap().needs_successor());
    assert_eq!(simulation.records.lock().unwrap().len(), 1);
    boundary_close(owner);
}
#[test]
fn boundary_unknown_trim_is_qualified_while_consumed_b_is_playing() {
    let sandbox = Sandbox::new("boundary-unknown-live");
    let (mut owner, simulation, session, frames) = boundary_pair(&sandbox, true);
    boundary_before_cross(&mut owner, &simulation, frames);
    simulation.credit.store(65, Ordering::Release);
    boundary_wait(&mut owner, |s| {
        s.source_session == session && s.played_position_frames == 64
    });
    boundary_assert_b(&mut owner, session);
    assert!(
        owner
            .view
            .audio
            .active_source
            .contains("Trim unknown: intended gapless boundary unverified")
    );
    assert_eq!(simulation.records.lock().unwrap().len(), 1);
    boundary_close(owner);
}
#[test]
fn boundary_unknown_trim_qualification_reaches_consumed_and_paused_presentation() {
    let sandbox = Sandbox::new("boundary-unknown-trim");
    let (mut owner, simulation, session, frames) = boundary_pair(&sandbox, true);
    boundary_before_cross(&mut owner, &simulation, frames);
    assert!(!owner.view.audio.active_source.contains("Trim unknown"));
    let hold = simulation.halt_gate.arm();
    owner.command(Command::Pause);
    boundary_cross_during_halt(&simulation, frames);
    drop(hold);
    boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Paused && s.worker_completed && s.output_stop_acknowledged
    });
    boundary_assert_b(&mut owner, session);
    assert!(
        owner
            .view
            .audio
            .active_source
            .contains("Trim unknown: intended gapless boundary unverified")
    );
    // Fresh standalone B has no inherited A/B boundary qualification.
    owner.command(Command::Play);
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    assert!(!owner.view.audio.active_source.contains("Trim unknown"));
    boundary_close(owner);
}
#[test]
fn boundary_supported_trim_has_no_unknown_qualification() {
    let sandbox = Sandbox::new("boundary-supported-trim");
    let (mut owner, simulation, session, frames) = boundary_pair(&sandbox, false);
    boundary_before_cross(&mut owner, &simulation, frames);
    simulation.credit.store(65, Ordering::Release);
    boundary_wait(&mut owner, |s| {
        s.source_session == session && s.played_position_frames == 64
    });
    boundary_assert_b(&mut owner, session);
    assert!(!owner.view.audio.active_source.contains("Trim unknown"));
    assert_eq!(simulation.records.lock().unwrap().len(), 1);
    boundary_close(owner);
}
