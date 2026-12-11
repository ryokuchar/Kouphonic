// GPL-3.0-only. Generation/operation freshness with actual owners and fake output.
fn stale_wait_loss(owner: &mut Owner) -> DeviceSnapshot {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let s = owner.refresh_playback_snapshot().unwrap();
        if s.state == DeviceState::DeviceLost && s.worker_completed && s.output_stop_acknowledged {
            assert_eq!(
                s.failure,
                Some(DeviceFailure::Native(NativeError::DeviceLost))
            );
            assert!(s.teardown_failure.is_none());
            return s;
        }
        assert!(Instant::now() < deadline, "{s:?}");
        thread::yield_now();
    }
}
fn stale_replay_terminals(owner: &mut Owner, old: &DeviceSnapshot) {
    let intent = owner.playback_intent;
    let operation = owner.playback_operation;
    let source = owner.source.as_ref().map(|s| (s.epoch, s.request, s.track));
    let seek = owner
        .pending_seek
        .as_ref()
        .map(|s| (s.epoch, s.session, s.frame, s.resume));
    let epoch = owner.epoch;
    for state in [
        DeviceState::DeviceLost,
        DeviceState::Error,
        DeviceState::Ended,
        DeviceState::Paused,
        DeviceState::Stopped,
        DeviceState::Closed,
    ] {
        let mut event = old.clone();
        event.state = state;
        event.failure = match state {
            DeviceState::DeviceLost => Some(DeviceFailure::Native(NativeError::DeviceLost)),
            DeviceState::Error => Some(DeviceFailure::Source(
                crate::playback::PlaybackFailure::InvalidInput,
            )),
            _ => None,
        };
        for _ in 0..3 {
            owner.observe_playback_terminal(&event);
        }
        assert_eq!(owner.playback_intent, intent, "stale {state:?}");
        assert_eq!(owner.playback_operation, operation);
        assert_eq!(owner.epoch, epoch);
        assert_eq!(
            owner.source.as_ref().map(|s| (s.epoch, s.request, s.track)),
            source
        );
        assert_eq!(
            owner
                .pending_seek
                .as_ref()
                .map(|s| (s.epoch, s.session, s.frame, s.resume)),
            seek
        );
    }
}
#[test]
fn stale_terminal_variants_cannot_revoke_newer_play_resume_or_seek() {
    let sandbox = Sandbox::new("stale-event-operations");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    simulation
        .review_device_changed
        .store(true, Ordering::Release);
    let old = stale_wait_loss(&mut owner);
    owner.view.selected = Some(TrackId::new(3).unwrap());
    // Explicit row activation replaces the selected queue. Toolbar Play now
    // resumes that queue independently of library selection.
    let app = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    app.try_queue_command(QueueCommand::PlayRow(owner.view.selected.unwrap()))
        .unwrap();
    let (action, command) = owner.shared.commands.lock().unwrap().pop_front().unwrap();
    owner.process_command(action, command);
    assert_eq!(owner.playback_intent, PlaybackIntent::Playing);
    assert!(owner.playback_operation.is_none()); // C lookup is not old A output.
    stale_replay_terminals(&mut owner, &old);
    intent_drive(&mut owner, |o| {
        !o.view.queues.busy
            && o.view.queues.operation == o.view.queues.completed
            && o.view.playing == Some(TrackId::new(3).unwrap())
            && o.view
                .playback
                .as_ref()
                .is_some_and(|s| s.state == DeviceState::Playing)
    });
    let c = owner.view.playback.clone().unwrap();
    assert!(c.generation > old.generation);
    stale_replay_terminals(&mut owner, &old);
    assert_eq!(simulation.records.lock().unwrap().len(), 2);
    // An already-playing seek owns another epoch, then another output generation.
    let hold = simulation.halt_gate.arm();
    let track = owner.view.playing.unwrap();
    boundary_command(
        &app,
        &mut owner,
        Command::Seek {
            seconds: 0.01,
            track,
            generation: c.generation,
            source_session: c.source_session,
        },
    );
    assert!(owner.pending_seek.as_ref().unwrap().resume);
    stale_replay_terminals(&mut owner, &old);
    drop(hold);
    boundary_wait(&mut owner, |s| {
        s.worker_completed && s.output_stop_acknowledged
    });
    owner.retries();
    let sought = boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    assert_eq!(sought.position_frames, 480);
    assert!(sought.generation > c.generation);
    assert_eq!(simulation.records.lock().unwrap().len(), 3);
    boundary_command(&app, &mut owner, Command::Pause);
    boundary_wait(&mut owner, |s| {
        s.state == DeviceState::Paused && s.worker_completed
    });
    let hold = simulation.setup_gate.arm();
    assert_eq!(boundary_play(&app, &mut owner), TransportOutcome::Accepted);
    stale_replay_terminals(&mut owner, &old);
    drop(hold);
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    assert_eq!(owner.playback_intent, PlaybackIntent::Playing);
    assert_eq!(simulation.records.lock().unwrap().len(), 4);
    println!(
        "STALE six terminal variants x four newer-operation phases x three deliveries preserve intent; outputs=4 after explicit Play/seek/Resume"
    );
    boundary_close(owner);
}
#[test]
fn stale_first_loss_after_replacement_acceptance_is_bound_to_old_operation() {
    let sandbox = Sandbox::new("stale-first-late-loss");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    let a = boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    let app = fixture_application(&owner);
    fixture_replace_row(&app, &mut owner, 3);
    assert!(owner.playback_operation.is_none());
    // No prior loss receipt exists. Operation identity, not only a seen flag,
    // prevents the first late A event from revoking accepted C intent.
    assert!(owner.terminal_generation < a.generation);
    simulation
        .review_device_changed
        .store(true, Ordering::Release);
    let lost = stale_wait_loss(&mut owner);
    assert_eq!(lost.generation, a.generation);
    assert_eq!(owner.playback_intent, PlaybackIntent::Playing);
    assert_eq!(owner.terminal_generation, a.generation);
    intent_drive(&mut owner, |o| {
        o.view.playing == Some(TrackId::new(3).unwrap())
            && o.view
                .playback
                .as_ref()
                .is_some_and(|s| s.state == DeviceState::Playing)
    });
    assert_eq!(simulation.records.lock().unwrap().len(), 2);
    println!("STALE first late old loss ignored for C epoch; C Playing outputs=2");
    boundary_close(owner);
}
#[test]
fn stale_new_loss_still_pauses_reaffirmed_replacement_and_consumed_successor() {
    for phase in 0..3 {
        let sandbox = Sandbox::new("stale-genuine-new-loss");
        let (mut owner, simulation, bsession, frames) = boundary_pair(&sandbox, false);
        let app = fixture_application(&owner);
        let first = boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
        let expected_outputs = if phase == 1 {
            simulation
                .review_device_changed
                .store(true, Ordering::Release);
            stale_wait_loss(&mut owner);
            fixture_replace_row(&app, &mut owner, 3);
            intent_drive(&mut owner, |o| {
                o.view.playing == Some(TrackId::new(3).unwrap())
                    && o.view
                        .playback
                        .as_ref()
                        .is_some_and(|s| s.state == DeviceState::Playing)
            });
            2
        } else if phase == 2 {
            boundary_before_cross(&mut owner, &simulation, frames);
            simulation.credit.store(65, Ordering::Release);
            boundary_wait(&mut owner, |s| {
                s.source_session == bsession && s.played_position_frames == 64
            });
            1
        } else {
            // Media Play is a no-op while this original output is still live.
            app.try_media_command(MediaCommand::Play).unwrap();
            let (action, command) = owner.shared.take_command().unwrap();
            owner.process_command(action, command);
            assert_eq!(
                owner.playback.as_ref().unwrap().snapshot().generation,
                first.generation
            );
            1
        };
        let current = owner.refresh_playback_snapshot().unwrap();
        assert_eq!(
            owner.playback_operation,
            Some(PlaybackOperation {
                epoch: owner.epoch,
                generation: current.generation
            })
        );
        simulation
            .review_device_changed
            .store(true, Ordering::Release);
        let lost = stale_wait_loss(&mut owner);
        assert_eq!(lost.generation, current.generation);
        assert_eq!(lost.source_session, current.source_session);
        assert_eq!(owner.playback_intent, PlaybackIntent::Paused);
        for _ in 0..8 {
            owner.refresh_playback_snapshot();
            owner.retries();
        }
        assert_eq!(owner.playback_intent, PlaybackIntent::Paused);
        assert_eq!(simulation.records.lock().unwrap().len(), expected_outputs);
        println!(
            "STALE genuine current loss phase={} Paused outputs={} no automatic reopen",
            phase, expected_outputs
        );
        boundary_close(owner);
    }
}
#[test]
fn stale_repeated_released_write_error_allows_new_explicit_replacement() {
    let sandbox = Sandbox::new("stale-released-error");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    simulation.fail_write.store(true, Ordering::Release);
    simulation.credit.store(128, Ordering::Release);
    let old = boundary_wait_error(&mut owner);
    assert!(old.teardown_failure.is_none());
    assert!(old.output_stop_acknowledged);
    simulation.fail_write.store(false, Ordering::Release);
    let app = fixture_application(&owner);
    fixture_replace_row(&app, &mut owner, 3);
    for _ in 0..8 {
        owner.refresh_playback_snapshot();
        owner.observe_playback_terminal(&old);
    }
    assert_eq!(owner.playback_intent, PlaybackIntent::Playing);
    intent_drive(&mut owner, |o| {
        o.view.playing == Some(TrackId::new(3).unwrap())
            && o.view
                .playback
                .as_ref()
                .is_some_and(|s| s.state == DeviceState::Playing)
    });
    assert_eq!(simulation.records.lock().unwrap().len(), 2);
    println!("STALE old released write Error repeated; explicit C Playing outputs=2");
    boundary_close(owner);
}
fn boundary_wait_error(owner: &mut Owner) -> DeviceSnapshot {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let s = owner.refresh_playback_snapshot().unwrap();
        if (s.failure.is_some() || s.teardown_failure.is_some()) && s.worker_completed {
            return s;
        }
        assert!(Instant::now() < deadline, "{s:?}");
        thread::yield_now();
    }
}
#[test]
fn stale_failed_cleanup_blocks_reuse_before_and_after_new_play_acceptance() {
    for late in [false, true] {
        let sandbox = Sandbox::new("stale-failed-cleanup");
        let (mut owner, simulation, _, frames) = boundary_pair(&sandbox, false);
        boundary_before_cross(&mut owner, &simulation, frames);
        if late {
            let app = fixture_application(&owner);
            let hold = simulation.halt_gate.arm();
            fixture_replace_row(&app, &mut owner, 3);
            intent_drive(&mut owner, |o| {
                o.view.queues.busy && simulation.halt_gate.reached.load(Ordering::Acquire)
            });
            simulation.fail_close.store(true, Ordering::Release);
            drop(hold);
            intent_drive(&mut owner, |o| {
                !o.view.queues.busy && o.view.playback.as_ref().is_some_and(|p| {
                    p.worker_completed && p.teardown_failure.is_some_and(|f| f.release_failed())
                })
            });
            assert!(owner.source.is_none() && owner.pending_start.is_none());
            assert!(owner.view.error.as_deref().unwrap().contains("retirement failed"));
        } else {
            simulation.fail_close.store(true, Ordering::Release);
            simulation
                .review_device_changed
                .store(true, Ordering::Release);
            let old = boundary_wait_error(&mut owner);
            let failure = old.teardown_failure.unwrap();
            assert_eq!(failure.stream_generation, old.generation);
            assert!(failure.release_failed());
            owner.view.selected = Some(TrackId::new(3).unwrap());
            assert_eq!(
                owner.play_selected_outcome(),
                TransportOutcome::Rejected(TransportRejection::Unavailable)
            );
            for _ in 0..8 {
                owner.observe_playback_terminal(&old);
                owner.refresh_playback_snapshot();
            }
            assert_eq!(
                owner.view.playback.as_ref().unwrap().teardown_failure,
                Some(failure)
            );
            assert!(
                owner
                    .view
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("Close and restart")
            );
        }
        assert_eq!(simulation.records.lock().unwrap().len(), 1);
        owner.shared.closing.store(true, Ordering::Release);
        owner.run();
        assert!(owner.view.shutdown_error.is_some());
        assert_eq!(simulation.records.lock().unwrap().len(), 1);
        println!(
            "STALE cleanup late={} original failure retained, new acquisition blocked, original owners joined",
            late
        );
    }
}
