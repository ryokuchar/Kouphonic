//! Command-owner responsiveness and current-source retargeting with simulated output.
use super::*;
use crate::playback::device::DeviceTestGate as Gate;

type Gates = Arc<Mutex<Option<(Arc<Gate>, Arc<Gate>)>>>;
fn gated_application(sandbox: &Sandbox, simulation: &Arc<Simulation>) -> (Application, Gates) {
    let gates: Gates = Arc::default();
    let captured = gates.clone();
    let output = simulation.clone();
    let app = Application::spawn_with_factory(sandbox.paths.clone(), move |engine, request| {
        let playback = create_playback(output.clone(), engine, request)?;
        let mut gates = captured.lock().unwrap();
        if gates.is_none() {
            *gates = Some((output.setup_gate.clone(), output.halt_gate.clone()));
        }
        Ok(playback)
    })
    .unwrap();
    wait_view(&app, |v| v.state == ApplicationState::Ready);
    command(&app, || Command::Gain(0.0));
    wait_view(&app, |v| v.gain == 0.0);
    (app, gates)
}
fn gate_reached(gate: &Gate) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
}
fn seek(app: &Application, id: TrackId, frame: u64) -> u64 {
    let snapshot = current_view(app).playback.unwrap();
    let generation = snapshot.generation;
    command(app, || Command::Seek {
        seconds: frame as f64 / f64::from(snapshot.source_sample_rate),
        track: id,
        generation,
        source_session: snapshot.source_session,
    });
    generation
}

#[test]
fn preparation_integration_application_retargets_current_opening_and_coalesces_only_latest() {
    let sandbox = Sandbox::new("preparation-app-retarget");
    let path = crate::test_support::fixture_path(
        "dev/artifacts/decoder-application-root-review-20261018-r1/review-unknown.mp3",
    );
    let simulation = Arc::new(Simulation::default());
    let (app, gates) = gated_application(&sandbox, &simulation);
    let page = import(&app, &path, 1);
    let id = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Float32);
    command(&app, || Command::Play);
    admitted(&app, id);
    let progress_gate = gates.lock().unwrap().clone().unwrap().0;
    let progress_hold = progress_gate.arm();
    let old = seek(&app, id, 24_000);
    gate_reached(&progress_gate);
    let pending = wait_view(&app, |v| {
        v.seek_action.is_some() && v.playback.as_ref().is_some_and(|p| {
            p.generation > old
                && matches!(p.state, DeviceState::Opening | DeviceState::StoppingIO)
        })
    });
    assert!(pending.playback.as_ref().unwrap().seek_available);
    assert_eq!(pending.duration_frames, None);
    seek(&app, id, 12_000);
    let replacement = app.transport_intent_epoch();
    wait_view(&app, |v| v.seek_action == Some(replacement));
    seek(&app, id, 6_000);
    let latest = app.transport_intent_epoch();
    wait_view(&app, |v| v.seek_action == Some(latest));
    // The canceled pending open cannot acquire another endpoint while held.
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    drop(progress_hold);
    let winning = wait_view(&app, |v| {
        v.playback.as_ref().is_some_and(|p| {
            matches!(p.state, DeviceState::Playing | DeviceState::Draining)
                && p.device_generation == p.generation
                && p.requested_position_frames.is_none()
        })
    });
    assert_eq!(winning.playback.as_ref().unwrap().position_frames, 6_000);
    // A late old request remains rejected despite matching track/session.
    wait_view(&app, |_| match app.try_command(Command::Seek {
        seconds: 0.0, track: id, generation: old,
        source_session: winning.playback.as_ref().unwrap().source_session,
    }) {
        Err(CommandAdmission::Busy) => false,
        Err(CommandAdmission::Superseded) => true,
        other => panic!("Unexpected stale Seek admission: {other:?}"),
    });
    command(&app, || Command::Gain(0.001));
    let acknowledged = wait_view(&app, |v| v.gain == 0.001);
    assert_eq!(
        acknowledged.playback.unwrap().generation,
        winning.playback.unwrap().generation
    );
    finish(app);
}

#[test]
fn preparation_integration_retiring_mode_format_owner_keeps_commands_responsive_and_blocks_overlap()
{
    for closing in [false, true] {
        let sandbox = Sandbox::new("preparation-app-retirement");
        let path = sandbox.paths.root().join("generated.wav");
        wave(&path, "generated", 48000, 2, 100000);
        let simulation = Arc::new(Simulation::default());
        let (app, gates) = gated_application(&sandbox, &simulation);
        let page = import(&app, &path, 1);
        let id = select(&app, &page, 0);
        drop(page);
        mode_format(&app, ExclusiveFormat::Float32);
        command(&app, || Command::Play);
        admitted(&app, id);
        let gate = gates.lock().unwrap().as_ref().unwrap().1.clone();
        let hold = gate.arm();
        seek(&app, id, 4800);
        gate_reached(&gate);
        command(&app, || Command::Mode(OutputMode::Shared));
        command(&app, || Command::Gain(0.25));
        let retiring = wait_view(&app, |v| {
            saved_mode(v) == OutputMode::Shared
                && v.gain == 0.25
                && v.playback
                    .as_ref()
                    .is_some_and(|p| !p.output_stop_acknowledged && !p.worker_completed)
        });
        assert_eq!(retiring.state, ApplicationState::Ready);
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        for choice in [
            ExclusiveFormat::Pcm16,
            ExclusiveFormat::Pcm24,
            ExclusiveFormat::Pcm32,
        ] {
            command(&app, || Command::ExclusiveFormat(choice));
        }
        command(&app, || Command::Mode(OutputMode::Exclusive));
        command(&app, || Command::Play); // One deferred start, retired by Stop below.
        command(&app, || Command::Stop);
        command(&app, || Command::Gain(0.0));
        wait_view(&app, |v| {
            v.gain == 0.0
                && saved_format(v) == ExclusiveFormat::Pcm32
                && saved_mode(v) == OutputMode::Exclusive
        });
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        if closing {
            app.request_close();
            let closing = wait_view(&app, |v| v.state == ApplicationState::Closing);
            assert!(!closing.playback.unwrap().output_stop_acknowledged);
            assert!(!app.is_finished());
            drop(hold);
            finish(app);
        } else {
            command(&app, || Command::Play);
            drop(hold);
            let winning = admitted(&app, id);
            assert_actual(&winning, expected(48000, 2, 32, 32, false));
            assert_eq!(simulation.attempts.lock().unwrap().len(), 2);
            assert!(
                simulation.records.lock().unwrap()[..1]
                    .iter()
                    .all(|r| r.released)
            );
            finish(app);
        }
    }
}

#[test]
fn preparation_integration_delayed_retirement_retains_panic_teardown_and_cancels_deferred_start() {
    for panic in [false, true] {
        let sandbox = Sandbox::new("preparation-app-retirement-failure");
        let path = sandbox.paths.root().join("generated.wav");
        wave(&path, "generated", 48000, 2, 100000);
        let simulation = Arc::new(Simulation::default());
        let (app, gates) = gated_application(&sandbox, &simulation);
        let page = import(&app, &path, 1);
        let id = select(&app, &page, 0);
        drop(page);
        mode_format(&app, ExclusiveFormat::Float32);
        command(&app, || Command::Play);
        admitted(&app, id);
        let gate = gates.lock().unwrap().as_ref().unwrap().1.clone();
        let hold = gate.arm();
        seek(&app, id, 4800);
        gate_reached(&gate);
        let generation = current_view(&app).playback.unwrap().device_generation;
        if panic {
            *simulation.close_hook.lock().unwrap() =
                Some(Box::new(|| panic!("retiring output panic")));
        } else {
            simulation.fail_close.store(true, Ordering::Release);
        }
        command(&app, || Command::ExclusiveFormat(ExclusiveFormat::Pcm16));
        command(&app, || Command::Play);
        command(&app, || Command::Gain(0.005));
        let failed = wait_view(&app, |v| v.gain == 0.005);
        assert!(!failed.playback.unwrap().worker_completed);
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        app.request_close();
        wait_view(&app, |v| v.state == ApplicationState::Closing);
        assert!(!app.is_finished());
        drop(hold);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !app.is_finished() {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        let closed = current_view(&app);
        let error = closed.shutdown_error.unwrap();
        assert!(error.contains(if panic { "WorkerPanicked" } else { "Teardown" }));
        assert!(error.contains(&format!("generation {generation}")));
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        assert!(matches!(
            app.join(),
            Err(ApplicationCloseError::Shutdown(_))
        ));
    }
}

#[test]
fn preparation_integration_source_format_recreation_polls_until_old_decoder_exits() {
    let sandbox = Sandbox::new("preparation-source-format");
    let folder = sandbox.paths.root().join("generated");
    fs::create_dir(&folder).unwrap();
    wave(&folder.join("a.wav"), "a", 48000, 1, 100000);
    wave(&folder.join("z.wav"), "z", 44100, 2, 100000);
    let simulation = Arc::new(Simulation::default());
    let (app, gates) = gated_application(&sandbox, &simulation);
    let page = import(&app, &folder, 2);
    let first = select(&app, &page, 0);
    let second = page.page.as_ref().unwrap().rows()[1].id();
    let stamp = page.page.as_ref().unwrap().stamp();
    drop(page);
    mode_format(&app, ExclusiveFormat::Float32);
    command(&app, || Command::Play);
    let original = admitted(&app, first).playback.unwrap().source_session;
    let gate = gates.lock().unwrap().as_ref().unwrap().1.clone();
    let hold = gate.arm();
    seek(&app, first, 4800);
    gate_reached(&gate);
    command(&app, || Command::Activate { track: second, stamp });
    let waiting = wait_view(&app, |v| {
        v.selected == Some(second)
            && v.playback
                .as_ref()
                .is_some_and(|p| !p.output_stop_acknowledged && !p.worker_completed)
    });
    assert_eq!(waiting.selected, Some(second));
    command(&app, || Command::Gain(0.003));
    wait_view(&app, |v| v.gain == 0.003);
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    command(&app, || Command::Gain(0.0));
    wait_view(&app, |v| v.gain == 0.0);
    drop(hold);
    let replacement = admitted(&app, second);
    assert_ne!(
        replacement.playback.as_ref().unwrap().source_session,
        original
    );
    assert_actual(&replacement, expected(44100, 2, 32, 32, true));
    assert_eq!(simulation.attempts.lock().unwrap().len(), 2);
    assert!(
        simulation.records.lock().unwrap()[..1]
            .iter()
            .all(|r| r.released)
    );
    finish(app);
}

// Declared before gate holds so panic unwinding releases holds before joining.
struct ClosingRun(Option<JoinHandle<Owner>>);
impl Drop for ClosingRun {
    fn drop(&mut self) {
        if let Some(thread) = self.0.take() {
            drop(thread.join());
        }
    }
}
fn assert_closing_polls(shared: &Arc<Shared>, run: &ClosingRun) {
    let initial = shared.closing_publications.load(Ordering::Acquire);
    let deadline = Instant::now() + Duration::from_secs(5);
    while shared.closing_publications.load(Ordering::Acquire) < initial + 3 {
        assert!(
            Instant::now() < deadline,
            "Closing publication blocked in a premature join"
        );
        thread::yield_now();
    }
    assert_eq!(
        shared.snapshot.lock().unwrap().state,
        ApplicationState::Closing
    );
    assert!(!run.0.as_ref().unwrap().is_finished());
}
fn closing_leg(leg: u8) {
    let sandbox = Sandbox::new("coverage-closing-leg");
    let mut run = ClosingRun(None);
    let mut owner = super::super::tests::owner(&sandbox);
    let gate = match leg {
        0 => owner.library.exit_gate(false),
        1 => owner.library.exit_gate(true),
        _ => owner.preparation.exit_gate.clone(),
    };
    let hold = gate.arm();
    let shared = owner.shared.clone();
    shared.closing.store(true, Ordering::Release);
    run.0 = Some(thread::spawn(move || {
        owner.run();
        owner
    }));
    gate_reached(&gate);
    assert_closing_polls(&shared, &run);
    assert!(shared.snapshot.lock().unwrap().shutdown_error.is_none());
    drop(hold);
    let owner = run.0.take().unwrap().join().unwrap();
    assert_eq!(owner.view.state, ApplicationState::Closed);
    assert!(owner.view.shutdown_error.is_none());
    assert!(owner.preparation.owner.is_none());
    assert!(owner.library.shutdown_ready());
}
#[test]
fn coverage_closing_library_handle_is_held_without_blocking_publication_or_premature_join() {
    closing_leg(0);
}
#[test]
fn coverage_closing_importer_handle_is_held_without_blocking_publication_or_premature_join() {
    closing_leg(1);
}
#[test]
fn coverage_closing_source_check_handle_is_held_without_blocking_publication_or_premature_join() {
    closing_leg(2);
}

#[test]
fn coverage_closing_late_library_failure_is_visible_while_importer_remains_owned() {
    let sandbox = Sandbox::new("coverage-closing-library-failure");
    let mut run = ClosingRun(None);
    let mut owner = super::super::tests::owner(&sandbox);
    let gate = owner.library.exit_gate(false);
    let importer = owner.library.exit_gate(true);
    let hold = gate.arm();
    let importer_hold = importer.arm();
    owner.library.fail_after_exit_barrier();
    let shared = owner.shared.clone();
    shared.closing.store(true, Ordering::Release);
    run.0 = Some(thread::spawn(move || {
        owner.run();
        owner
    }));
    gate_reached(&gate);
    gate_reached(&importer);
    assert_closing_polls(&shared, &run);
    drop(hold);
    let deadline = Instant::now() + Duration::from_secs(2);
    while shared.snapshot.lock().unwrap().error.is_none() {
        assert!(
            Instant::now() < deadline,
            "late library failure hidden behind importer completion"
        );
        thread::yield_now();
    }
    assert_closing_polls(&shared, &run);
    assert!(shared.snapshot.lock().unwrap().library_failure.is_some());
    drop(importer_hold);
    let owner = run.0.take().unwrap().join().unwrap();
    assert_eq!(owner.view.state, ApplicationState::Closed);
    assert!(
        owner
            .view
            .shutdown_error
            .as_deref()
            .unwrap()
            .contains("Library owner")
    );
    assert!(owner.library.shutdown_ready());
}
#[test]
fn coverage_closing_late_source_panic_is_visible_while_importer_remains_owned() {
    let sandbox = Sandbox::new("coverage-closing-source-failure");
    let mut run = ClosingRun(None);
    let mut owner = super::super::tests::owner(&sandbox);
    let gate = owner.preparation.exit_gate.clone();
    let importer = owner.library.exit_gate(true);
    let hold = gate.arm();
    let importer_hold = importer.arm();
    owner
        .preparation
        .panic_on_exit
        .store(true, Ordering::Release);
    let shared = owner.shared.clone();
    shared.closing.store(true, Ordering::Release);
    run.0 = Some(thread::spawn(move || {
        owner.run();
        owner
    }));
    gate_reached(&gate);
    gate_reached(&importer);
    assert_closing_polls(&shared, &run);
    drop(hold);
    let deadline = Instant::now() + Duration::from_secs(2);
    while shared.snapshot.lock().unwrap().shutdown_error.is_none() {
        assert!(
            Instant::now() < deadline,
            "late source panic hidden behind importer completion"
        );
        thread::yield_now();
    }
    assert_closing_polls(&shared, &run);
    assert!(
        shared
            .snapshot
            .lock()
            .unwrap()
            .error
            .as_deref()
            .unwrap()
            .contains("Source owner")
    );
    drop(importer_hold);
    let owner = run.0.take().unwrap().join().unwrap();
    assert_eq!(owner.view.state, ApplicationState::Closed);
    assert!(
        owner
            .view
            .shutdown_error
            .as_deref()
            .unwrap()
            .contains("Source owner")
    );
    assert!(owner.preparation.owner.is_none());
    assert!(owner.library.shutdown_ready());
}
