//! Independent application-level retained join-result review probes.
use super::*;

fn started_playback(
    owner: &mut Owner,
    simulation: &Arc<Simulation>,
    source: &LibrarySource,
    format: DecoderFormat,
    native: NativeFormat,
) -> DevicePlayback {
    let mut playback = create_playback(
        simulation.clone(),
        owner.audio_engine.handle(),
        OpenRequest {
            mode: OutputMode::Exclusive,
            endpoint: EndpointPolicy::Default,
            exclusive_format: Some(native),
        },
    )
    .unwrap();
    play_test_source(owner, &mut playback, &source.path, format);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !simulation
        .records
        .lock()
        .unwrap()
        .first()
        .is_some_and(|r| r.started)
    {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    playback
}

#[test]
fn owner_join_public_mode_and_format_replacements_keep_original_panic_and_block_reopen() {
    for format_reset in [false, true] {
        let sandbox = Sandbox::new("join-mode-format-replacement");
        let path = sandbox.paths.root().join("generated.wav");
        wave(&path, "generated", 44_100, 2, 20_000);
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let page = import(&app, &path, 1);
        let id = select(&app, &page, 0);
        drop(page);
        mode_format(&app, ExclusiveFormat::Pcm16);
        command(&app, || Command::Play);
        let generation = admitted(&app, id).playback.unwrap().generation;
        *simulation.close_hook.lock().unwrap() =
            Some(Box::new(|| panic!("injected reset close panic")));
        command(&app, || {
            if format_reset {
                Command::ExclusiveFormat(ExclusiveFormat::Pcm24)
            } else {
                Command::Mode(OutputMode::Shared)
            }
        });
        let failed = wait_view(&app, |v| v.error.as_deref().is_some_and(panic_diagnostic));
        assert!(
            failed
                .error
                .unwrap()
                .contains(&format!("generation {generation}"))
        );
        let failed_device = failed.playback.unwrap();
        assert_eq!(failed_device.state, DeviceState::Error);
        assert!(failed_device.worker_completed);
        assert!(!failed_device.output_stop_acknowledged);
        for mode in [
            OutputMode::Shared,
            OutputMode::Exclusive,
            OutputMode::Shared,
            OutputMode::Exclusive,
        ] {
            command(&app, || Command::Mode(mode));
            wait_view(&app, |v| saved_mode(v) == mode);
            command(&app, || Command::ExclusiveFormat(ExclusiveFormat::Pcm32));
            wait_view(&app, |v| saved_format(v) == ExclusiveFormat::Pcm32);
            command(&app, || Command::Play);
            let refused = same_gain_fence(&app);
            let output = refused.playback.as_ref().unwrap();
            assert_eq!(output.state, DeviceState::Error);
            assert_eq!(output.failure, Some(DeviceFailure::WorkerPanicked));
            assert_eq!(
                output.teardown_failure.unwrap().stream_generation,
                generation
            );
            assert!(panic_diagnostic(refused.error.as_deref().unwrap()));
            assert!(
                refused
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("Close and restart")
            );
            assert_eq!(
                simulation.attempts.lock().unwrap().len(),
                1,
                "Saved preferences and rejected Play cannot reopen unsafe output"
            );
        }
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        app.request_close();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !app.is_finished() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        let failed = current_view(&app).shutdown_error.unwrap();
        assert!(panic_diagnostic(&failed));
        assert!(failed.contains(&format!("generation {generation}")));
        assert!(matches!(
            app.join(),
            Err(ApplicationCloseError::Shutdown(_))
        ));
    }
}

#[test]
fn owner_join_prepared_format_change_retains_original_owner_failure() {
    let sandbox = Sandbox::new("join-prepared-format-panic");
    let mut owner = super::super::tests::owner(&sandbox);
    let source = super::super::tests::wav(&sandbox.paths.root().join("generated.wav"));
    let format = DecoderFormat {
        sample_rate: 48000,
        channels: 2,
        bits_per_sample: 16,
        total_frames: 64,
    };
    let old_native = ExclusiveFormat::Float32.native(format);
    let old = Arc::new(Simulation::default());
    let playback = started_playback(&mut owner, &old, &source, format, old_native);
    let generation = playback.snapshot().generation;
    *old.close_hook.lock().unwrap() = Some(Box::new(|| panic!("injected prepared close panic")));
    owner.playback = Some(playback);
    owner.engine_format = Some(old_native);
    configure_owner(&mut owner, ExclusiveFormat::Pcm16);
    let new = Arc::new(Simulation::default());
    let simulated = new.clone();
    owner.playback_factory = Some(Box::new(move |engine, request| {
        create_playback(simulated.clone(), engine, request)
    }));
    owner.resolve(source.anchor.id());
    let epoch = owner.epoch;
    let revision = owner.library.database_generation();
    let pin = fs::File::open(&source.path).unwrap();
    owner.prepared(Prepared {
        epoch,
        revision,
        result: Ok((source, format, pin, PreparedLabels::default())),
    });
    poll_retired(&mut owner);
    owner.close_output();
    poll_retired(&mut owner);
    assert!(owner.source.is_none());
    assert!(owner.playback.is_none());
    assert_eq!(
        owner.playback_join_failures.panic_generation,
        Some(generation)
    );
    assert!(owner.output_teardown_unavailable());
    assert!(new.attempts.lock().unwrap().is_empty());
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert!(
        owner
            .view
            .shutdown_error
            .as_deref()
            .unwrap()
            .contains(&format!("generation {generation}"))
    );
}

#[test]
fn owner_join_later_successful_owner_join_cannot_erase_prior_failure() {
    let sandbox = Sandbox::new("join-later-success");
    let mut owner = super::super::tests::owner(&sandbox);
    let source = super::super::tests::wav(&sandbox.paths.root().join("generated.wav"));
    let format = DecoderFormat {
        sample_rate: 48000,
        channels: 2,
        bits_per_sample: 16,
        total_frames: 64,
    };
    let native = ExclusiveFormat::Pcm16.native(format);
    let old = Arc::new(Simulation::default());
    let playback = started_playback(&mut owner, &old, &source, format, native);
    let generation = playback.snapshot().generation;
    *old.close_hook.lock().unwrap() = Some(Box::new(|| panic!("injected earlier owner panic")));
    owner.playback = Some(playback);
    owner.close_output();
    poll_retired(&mut owner);
    assert!(owner.output_teardown_unavailable());
    // This provider fails closed after unsafe cleanup. Joining a later idle
    // facade is still a clean join and must not erase the original failure.
    let later = Arc::new(Simulation::default());
    owner.playback = Some(
        create_playback(
            later.clone(),
            owner.audio_engine.handle(),
            OpenRequest {
                mode: OutputMode::Exclusive,
                endpoint: EndpointPolicy::Default,
                exclusive_format: Some(native),
            },
        )
        .unwrap(),
    );
    owner.close_output();
    poll_retired(&mut owner);
    assert!(later.records.lock().unwrap().is_empty());
    assert!(later.attempts.lock().unwrap().is_empty());
    assert_eq!(
        owner.playback_join_failures.panic_generation,
        Some(generation)
    );
    assert!(owner.output_teardown_unavailable());
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert!(
        owner
            .view
            .shutdown_error
            .as_deref()
            .unwrap()
            .contains("WorkerPanicked")
    );
}

#[test]
fn owner_join_panic_and_published_teardown_aggregate_first_origins_without_overwrite() {
    let teardown = DeviceTeardownFailure {
        stream_generation: 3,
        halt_error: Some(NativeError::Windows(-11)),
        clock_error: Some(DeviceFailure::Native(NativeError::Windows(-22))),
        close_error: Some(NativeError::Windows(-33)),
    };
    for order in 0..3 {
        let mut failures = PlaybackJoinFailures::default();
        match order {
            0 => {
                failures.record(5, DeviceControlError::Teardown(teardown), Some(teardown));
                failures.record(9, DeviceControlError::WorkerPanicked, None);
            }
            1 => {
                failures.record(9, DeviceControlError::WorkerPanicked, None);
                failures.record(5, DeviceControlError::Teardown(teardown), Some(teardown));
            }
            _ => failures.record(9, DeviceControlError::WorkerPanicked, Some(teardown)),
        }
        let first_generation = failures.first.as_ref().unwrap().0;
        failures.record(27, DeviceControlError::WorkerPanicked, None);
        failures.record(
            28,
            DeviceControlError::Teardown(DeviceTeardownFailure {
                stream_generation: 22,
                ..teardown
            }),
            None,
        );
        assert_eq!(failures.first.as_ref().unwrap().0, first_generation);
        let panic_generation = if order == 2 {
            teardown.stream_generation
        } else {
            9
        };
        assert_eq!(failures.panic_generation, Some(panic_generation));
        assert_eq!(
            failures.teardown,
            Some((teardown.stream_generation, teardown))
        );
        let description = failures.describe().unwrap();
        assert!(description.starts_with("WorkerPanicked"));
        assert!(description.contains(&format!("generation {panic_generation}")));
        for text in ["stream 3", "-11", "-22", "-33"] {
            assert!(description.contains(text));
        }
        assert!(
            description.len() < 384,
            "both classes fit the shutdown phase cap"
        );
    }
}

#[test]
fn owner_join_recoverable_output_error_allows_later_successful_playback_and_clean_shutdown() {
    let sandbox = Sandbox::new("join-recoverable-output");
    let path = sandbox.paths.root().join("generated.wav");
    wave(&path, "generated", 44_100, 2, 20_000);
    let simulation = Arc::new(Simulation::default());
    simulation.fail_write.store(true, Ordering::Release);
    let app = application(&sandbox, &simulation);
    let page = import(&app, &path, 1);
    let id = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Play);
    let failed = wait_view(&app, |v| {
        v.playback.as_ref().is_some_and(|p| {
            p.failure == Some(DeviceFailure::Native(NativeError::Windows(-91)))
                && p.output_stop_acknowledged
                && p.worker_completed
        })
    });
    assert!(failed.shutdown_error.is_none());
    assert!(failed.playback.unwrap().teardown_failure.is_none());
    simulation.fail_write.store(false, Ordering::Release);
    command(&app, || Command::ExclusiveFormat(ExclusiveFormat::Pcm24));
    wait_view(&app, |v| {
        saved_format(v) == ExclusiveFormat::Pcm24
            && v.playback
                .as_ref()
                .is_none_or(|p| p.output_stop_acknowledged)
    });
    command(&app, || Command::Play);
    admitted(&app, id);
    assert_eq!(simulation.attempts.lock().unwrap().len(), 2);
    let closed = finish(app);
    assert!(closed.shutdown_error.is_none());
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
fn owner_join_repro_direct_close_output_panic() {
    let sandbox = Sandbox::new("reviewer-app-reset-panic");
    let mut owner = super::super::tests::owner(&sandbox);
    let source = super::super::tests::wav(&sandbox.paths.root().join("generated.wav"));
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
    play_test_source(&mut owner, &mut playback, &source.path, format);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !simulation
        .records
        .lock()
        .unwrap()
        .first()
        .is_some_and(|r| r.started)
    {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    *simulation.close_hook.lock().unwrap() =
        Some(Box::new(|| panic!("reviewer injected close panic")));
    owner.playback = Some(playback);
    owner.close_output();
    poll_retired(&mut owner);
    assert!(owner.view.error.as_deref().is_some_and(panic_diagnostic));
    println!(
        "after reset playback={:?} error={:?}",
        owner.view.playback, owner.view.error
    );
    let gate = owner.output_teardown_unavailable();
    println!("restart blocked={gate}");
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    println!(
        "final shutdown_error={:?} playback={:?}",
        owner.view.shutdown_error, owner.view.playback
    );
    assert!(
        owner.view.shutdown_error.is_some(),
        "a failed joined output owner was forgotten before final shutdown"
    );
}

#[test]
fn owner_join_repro_public_mode_panic() {
    let sandbox = Sandbox::new("reviewer-app-public-mode-panic");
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
    *simulation.close_hook.lock().unwrap() =
        Some(Box::new(|| panic!("reviewer mode-command close panic")));
    command(&app, || Command::Mode(OutputMode::Shared));
    let after_reset = wait_view(&app, |v| {
        saved_mode(v) == OutputMode::Shared && v.error.as_deref().is_some_and(panic_diagnostic)
    });
    println!(
        "public reset snapshot={:?} error={:?}",
        after_reset.playback, after_reset.error
    );
    app.request_close();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.is_finished() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    let final_view = current_view(&app);
    let result = app.join();
    println!(
        "public final shutdown={:?} join={result:?}",
        final_view.shutdown_error
    );
    assert!(
        matches!(result, Err(ApplicationCloseError::Shutdown(_))),
        "failed output owner joined earlier yet close returned {result:?}"
    );
}
