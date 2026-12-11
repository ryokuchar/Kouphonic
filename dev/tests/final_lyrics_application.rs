//! Original application + generated source/sidecar + simulated output; no endpoint.
use super::*;
use crate::lyrics_contract::CueAction;
use slint::{ComponentHandle, Model};
use std::rc::Rc;

#[cfg(not(feature = "application-queue-tests"))]
fn terminal_lyric_case(label: &str) -> (Sandbox, Rc<Application>, Arc<Simulation>, TrackId) {
    let sandbox = Sandbox::new(label);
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
            ..Settings::default()
        },
    )
    .unwrap();
    let path = crate::import::tests::music(&sandbox).join("terminal.wav");
    wave(&path, "Generated terminal source", 48000, 2, 144000);
    fs::write(
        path.with_extension("lrc"),
        "[00:00]Start\n[00:01]Middle\n[00:02.900]Final consumed cue",
    )
    .unwrap();
    let simulation = Arc::new(Simulation::default());
    simulation.buffer_frames.store(512, Ordering::Release);
    let app = Rc::new(application(&sandbox, &simulation));
    let page = import(&app, &path, 1);
    let id = select(&app, &page, 0);
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Play);
    admitted(&app, id);
    simulation.credit.store(64, Ordering::Release);
    wait_view(&app, |s| {
        s.lyrics.payload.is_some() && s.lyrics.clock.is_some()
    });
    (sandbox, app, simulation, id)
}

#[cfg(not(feature = "application-queue-tests"))]
fn terminal_lyric_end(app: &Application, simulation: &Simulation) -> ApplicationSnapshot {
    let start = Instant::now();
    loop {
        let s = current_view(app);
        if s.playback.as_ref().is_some_and(|p| {
            p.state == DeviceState::Ended && p.worker_completed && p.output_stop_acknowledged
        }) {
            return s;
        }
        simulation.credit.store(simulation.buffer_frames(), Ordering::Release);
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            s.playback
        );
        thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(not(feature = "application-queue-tests"))]
fn terminal_lyric_view(view: &crate::ui::MainWindow) {
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_section(0);
    view.set_artwork_focus(true);
    view.set_motion_speed_index(3);
    view.set_collection_motion(false);
    view.set_shown_scene(view.get_target_scene());
    view.show().unwrap();
}

#[cfg(not(feature = "application-queue-tests"))]
fn terminal_lyric_snapshot(view: &crate::ui::MainWindow, name: &str) {
    slint::platform::update_timers_and_animations();
    let actual = view.window().take_snapshot().unwrap();
    if let Some(folder) = std::env::var_os("KOUPHONIC_ROOT_RENDER_ROOT") {
        let path = std::path::PathBuf::from(folder).join(format!("{name}.png"));
        assert!(!path.exists());
        image::save_buffer(
            path,
            actual.as_bytes(),
            actual.width(),
            actual.height(),
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
}

#[test]
#[cfg(not(feature = "application-queue-tests"))]
fn native_r3_lyrics_natural_end_keeps_final_consumed_cue_without_seeking() {
    terminal_lyric_end_case(false);
}

#[test]
#[cfg(not(feature = "application-queue-tests"))]
fn native_r3_lyrics_end_after_paused_seek_keeps_consumed_basis_and_stale_fence() {
    terminal_lyric_end_case(true);
}

#[cfg(not(feature = "application-queue-tests"))]
fn terminal_lyric_end_case(seek: bool) {
    use crate::lyrics::state::{Mode, PositionBasis};
    let (_sandbox, app, simulation, id) = terminal_lyric_case("native-r3-terminal-lyrics");
    crate::ui::with_lyric_projection_integration(app.clone(), |view, present, _| {
        terminal_lyric_view(view);
        let loaded = current_view(&app);
        let identity = loaded.lyrics.identity.unwrap();
        let payload = loaded.lyrics.payload.clone().unwrap();
        present(&loaded);
        let mut stale = CueAction {
            document: identity,
            generation: loaded.playback.as_ref().unwrap().generation,
            cue_id: payload.document.cues[1].id,
            effective_ms: 1000,
        };
        if seek {
            command(&app, || Command::Pause);
            let paused = wait_view(&app, |s| s.lyrics.position_ack.is_some());
            stale.generation = paused.playback.as_ref().unwrap().generation;
            let ticket = app.try_lyric_seek(stale).unwrap();
            let sought = wait_view(&app, |s| {
                s.transport_settled(ticket)
                    && s.lyrics.position_ack.is_some_and(|a| a.frames == 48000)
            });
            assert_eq!(sought.playback.as_ref().unwrap().state, DeviceState::Paused);
            present(&sought);
            command(&app, || Command::Play);
            admitted(&app, id);
        }
        // Deliberately omit intermediate UI clocks: only the final consumed
        // sample can select the last cue, rather than retaining a lucky highlight.
        let ended = terminal_lyric_end(&app, &simulation);
        assert_eq!(ended.lyrics.mode, Mode::Running);
        assert_eq!(ended.lyrics.identity, Some(identity));
        assert!(Arc::ptr_eq(
            ended.lyrics.payload.as_ref().unwrap(),
            &payload
        ));
        assert_eq!(ended.lyrics.position_ack, None);
        let clock = ended
            .lyrics
            .clock
            .expect("Ended retains a verified final consumed sample");
        assert_eq!(clock.played_position_frames, 144000);
        let mut follow = crate::lyrics::state::FollowState::new(identity);
        assert!(follow.admit_transport(clock.transport, ended.lyrics.mode));
        assert!(follow.observe_clock(&payload.document, clock));
        assert_eq!(follow.basis, Some(PositionBasis::Consumed));
        present(&ended);
        assert!(!ended.lyrics.actionable);
        assert!(
            view.get_lyric_rows()
                .iter()
                .all(|r| !r.seekable && r.token.is_empty())
        );
        assert!(
            view.get_lyric_rows()
                .iter()
                .any(|r| r.active && r.text == "Final consumed cue")
        );
        terminal_lyric_snapshot(
            view,
            if seek {
                "ended-after-seek"
            } else {
                "natural-ended"
            },
        );
        if seek {
            let ticket = app.try_lyric_seek(stale).unwrap();
            let rejected = wait_view(&app, |s| s.transport_settled(ticket));
            assert_eq!(
                rejected.transport_ack.unwrap().outcome,
                TransportOutcome::Rejected(TransportRejection::Stale)
            );
            assert_eq!(rejected.lyrics.transport, ended.lyrics.transport);
            present(&rejected);
        }
        view.hide().unwrap();
    });
    finish(Rc::try_unwrap(app).ok().unwrap());
}

#[test]
#[cfg(not(feature = "application-queue-tests"))]
fn native_r3_lyrics_explicit_replay_restarts_consumed_follow_and_rejects_old_action() {
    let (_sandbox, app, simulation, id) = terminal_lyric_case("native-r3-replay-lyrics");
    let ended = terminal_lyric_end(&app, &simulation);
    let doc = ended.lyrics.payload.as_ref().unwrap().document.clone();
    let stale = CueAction {
        document: ended.lyrics.identity.unwrap(),
        generation: ended.playback.as_ref().unwrap().generation,
        cue_id: doc.cues[1].id,
        effective_ms: 1000,
    };
    crate::ui::with_lyric_projection_integration(app.clone(), |view, present, _| {
        terminal_lyric_view(view);
        present(&ended);
        // This is a fresh, valid document/cue/generation while still Ended,
        // not merely the old action checked after replay below.
        let output_count = simulation.records.lock().unwrap().len();
        let terminal_ticket = app.try_lyric_seek(stale).unwrap();
        let terminal_rejected = wait_view(&app, |s| s.transport_settled(terminal_ticket));
        assert_eq!(
            terminal_rejected.transport_ack.unwrap().outcome,
            TransportOutcome::Rejected(TransportRejection::Stale)
        );
        assert_eq!(
            terminal_rejected.playback.as_ref().unwrap().state,
            DeviceState::Ended
        );
        assert_eq!(
            terminal_rejected.playback.as_ref().unwrap().generation,
            stale.generation
        );
        assert_eq!(
            terminal_rejected
                .playback
                .as_ref()
                .unwrap()
                .played_position_frames,
            144000
        );
        assert!(
            terminal_rejected
                .playback
                .as_ref()
                .unwrap()
                .requested_position_frames
                .is_none()
        );
        assert_eq!(terminal_rejected.lyrics.transport, ended.lyrics.transport);
        assert_eq!(
            terminal_rejected.lyrics.mode,
            crate::lyrics::state::Mode::Running
        );
        assert!(!terminal_rejected.lyrics.actionable);
        assert_eq!(simulation.records.lock().unwrap().len(), output_count);
        present(&terminal_rejected);
        assert!(
            view.get_lyric_rows()
                .iter()
                .all(|r| !r.seekable && r.token.is_empty())
        );
        assert!(
            view.get_lyric_rows()
                .iter()
                .any(|r| r.active && r.text == "Final consumed cue")
        );
        command(&app, || Command::Play);
        admitted(&app, id);
        let replay = wait_view(&app, |s| {
            let ready = s.lyrics.payload.is_some()
                && s.lyrics
                    .clock
                    .is_some_and(|c| c.transport.generation > stale.generation);
            // Output admission is not a consumed clock. Let the fake hardware
            // actually consume frames after replay before expecting follow.
            if !ready {
                simulation.credit.store(64, Ordering::Release);
            }
            ready
        });
        assert!(replay.lyrics.clock.unwrap().played_position_frames < 48000);
        present(&replay);
        assert!(replay.lyrics.actionable);
        assert!(
            view.get_lyric_rows()
                .iter()
                .any(|r| r.seekable && !r.token.is_empty())
        );
        assert!(
            view.get_lyric_rows()
                .iter()
                .any(|r| r.active && r.text == "Start")
        );
        terminal_lyric_snapshot(view, "explicit-replay");
        let ticket = app.try_lyric_seek(stale).unwrap();
        let rejected = wait_view(&app, |s| s.transport_settled(ticket));
        assert_eq!(
            rejected.transport_ack.unwrap().outcome,
            TransportOutcome::Rejected(TransportRejection::Stale)
        );
        assert_eq!(rejected.lyrics.transport, replay.lyrics.transport);
        view.hide().unwrap();
    });
    finish(Rc::try_unwrap(app).ok().unwrap());
}

#[test]
#[cfg(not(feature = "application-queue-tests"))]
fn native_r3_lyrics_real_pending_seek_keeps_previous_cue_without_actions() {
    use crate::lyrics::state::Mode;
    let (_sandbox, app, simulation, id) = terminal_lyric_case("native-r3-pending-lyrics");
    crate::ui::with_lyric_projection_integration(app.clone(), |view, present, _| {
        terminal_lyric_view(view);
        let initial = current_view(&app);
        present(&initial);
        let old_token = view
            .get_lyric_rows()
            .iter()
            .find(|r| r.active)
            .unwrap()
            .token;
        let cue = initial.lyrics.payload.as_ref().unwrap().document.cues[1];
        let action = CueAction {
            document: initial.lyrics.identity.unwrap(),
            generation: initial.playback.as_ref().unwrap().generation,
            cue_id: cue.id,
            effective_ms: cue.effective_ms,
        };
        let hold = simulation.setup_gate.arm();
        let ticket = app.try_lyric_seek(action).unwrap();
        let pending = wait_view(&app, |s| {
            s.lyrics.mode == Mode::PendingSeek
                && simulation.setup_gate.reached.load(Ordering::Acquire)
        });
        present(&pending);
        assert!(
            view.get_lyric_rows()
                .iter()
                .any(|r| r.active && r.text == "Start")
        );
        assert!(view.get_lyric_rows().iter().all(|r| !r.seekable));
        terminal_lyric_snapshot(view, "real-pending-seek");
        view.invoke_lyric_activated(old_token);
        assert_eq!(
            current_view(&app).lyrics.transport,
            pending.lyrics.transport
        );
        drop(hold);
        wait_view(&app, |s| s.transport_settled(ticket));
        admitted(&app, id);
        let completed = wait_view(&app, |s| {
            let ready = s.lyrics.mode == Mode::Running
                && s.lyrics
                    .clock
                    .is_some_and(|c| c.played_position_frames >= 48000);
            if !ready {
                simulation.credit.store(64, Ordering::Release);
            }
            ready
        });
        present(&completed);
        assert!(
            view.get_lyric_rows()
                .iter()
                .any(|r| r.active && r.text == "Middle")
        );
        view.hide().unwrap();
    });
    finish(Rc::try_unwrap(app).ok().unwrap());
}
#[test]
#[cfg(not(feature = "application-queue-tests"))]
fn final_integration_lyrics_real_source_pause_exact_active_seek_stale_reject_and_resume() {
    let sandbox = Sandbox::new("final-lyrics-application");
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
            ..Settings::default()
        },
    )
    .unwrap();
    let root = crate::import::tests::music(&sandbox);
    let path = root.join("cue.wav");
    wave(&path, "Cue source", 48000, 2, 480000);
    let mut lrc =
        String::from("[offset:1000]\n[00:00.000]Start\n[00:02.000]Later 日本語\n[00:04.000]End");
    for _ in 0..100 {
        lrc.push_str("\n[00:06.000]A bounded scrollable lyric row");
    }
    std::fs::write(path.with_extension("lrc"), lrc).unwrap();
    let simulation = Arc::new(Simulation::default());
    let app = Rc::new(application(&sandbox, &simulation));
    let imported = import(&app, &path, 1);
    let id = select(&app, &imported, 0);
    drop(imported);
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Play);
    admitted(&app, id);
    simulation.credit.store(64, Ordering::Release);
    let loaded = wait_view(&app, |s| {
        s.lyrics.payload.is_some() && s.lyrics.clock.is_some()
    });
    let identity = loaded.lyrics.identity.unwrap();
    let cue = loaded.lyrics.payload.as_ref().unwrap().document.cues[1];
    assert_eq!(cue.effective_ms, 1000);
    assert_eq!(
        loaded.lyrics.clock.unwrap().played_position_frames,
        loaded.playback.as_ref().unwrap().played_position_frames
    );
    drop(loaded);
    crate::ui::with_lyric_projection_integration(app.clone(), |view, present, timer_running| {
        view.window().set_size(slint::PhysicalSize::new(1100, 800));
        view.set_section(0);
        view.set_artwork_focus(true);
        view.set_motion_speed_index(3);
        view.set_lyric_follow_seconds(1);
        view.invoke_lyric_geometry_changed(400.0, 60.0);
        command(&app, || Command::Pause);
        let paused = wait_view(&app, |s| {
            s.lyrics.position_ack.is_some()
                && s.playback
                    .as_ref()
                    .is_some_and(|p| p.state == DeviceState::Paused)
        });
        assert_eq!(paused.lyrics.identity, Some(identity));
        let generation = paused.playback.as_ref().unwrap().generation;
        drop(paused);
        let held = CueAction {
            document: identity,
            generation,
            cue_id: cue.id,
            effective_ms: cue.effective_ms,
        };
        let ticket = app.try_lyric_seek(held).unwrap();
        let sought = wait_view(&app, |s| {
            s.transport_settled(ticket)
                && s.lyrics
                    .position_ack
                    .is_some_and(|p| p.transport.generation > generation && p.frames == 48000)
        });
        assert_eq!(sought.playback.as_ref().unwrap().state, DeviceState::Paused);
        assert_eq!(sought.lyrics.identity, Some(identity));
        assert_eq!(
            sought.transport_ack.unwrap().outcome,
            TransportOutcome::Accepted
        );
        let current = sought.playback.as_ref().unwrap().generation;
        let paused_transport = sought.lyrics.transport;
        present(&sought);
        drop(sought);
        let stale = app.try_lyric_seek(held).unwrap();
        let rejected = wait_view(&app, |s| s.transport_settled(stale));
        assert_eq!(
            rejected.transport_ack.unwrap().outcome,
            TransportOutcome::Rejected(TransportRejection::Stale)
        );
        assert_eq!(rejected.playback.as_ref().unwrap().generation, current);
        assert_eq!(rejected.lyrics.transport, paused_transport);
        assert_eq!(rejected.lyrics.position_ack.unwrap().frames, 48000);
        present(&rejected);
        assert!(
            view.get_lyric_rows()
                .iter()
                .any(|r| r.active && r.text.contains("Later"))
        );
        drop(rejected);
        // The actual MainWindow callback resolves the freshly renewed active-row token.
        let current_view = wait_view(&app, |s| s.lyrics.actionable);
        present(&current_view);
        drop(current_view);
        let rows = view.get_lyric_rows();
        let active = (0..rows.row_count())
            .filter_map(|i| rows.row_data(i))
            .find(|r| r.active && r.seekable)
            .expect("Renewed active lyric row");
        let original_token = active.token;
        view.invoke_lyric_activated(original_token.clone());
        let again = wait_view(&app, |s| {
            s.lyrics
                .position_ack
                .is_some_and(|p| p.transport.generation > current && p.frames == 48000)
        });
        assert_eq!(again.lyrics.identity, Some(identity));
        assert_eq!(again.playback.as_ref().unwrap().state, DeviceState::Paused);
        let renewed = again.playback.as_ref().unwrap().generation;
        present(&again);
        drop(again);
        view.invoke_lyric_activated(original_token);
        let unchanged = wait_view(&app, |_| true);
        assert_eq!(unchanged.playback.as_ref().unwrap().generation, renewed);
        drop(unchanged);
        // A single-shot deadline returns to the latest group without another snapshot/cue.
        view.invoke_lyric_manual_position(1000.0);
        slint::platform::update_timers_and_animations();
        let manual = view.get_lyric_scroll_y();
        assert!(manual > 0.0);
        assert!(timer_running());
        let start = std::time::Instant::now();
        while view.get_lyric_scroll_y() >= manual - 1.0 || timer_running() {
            assert!(start.elapsed() < std::time::Duration::from_secs(3));
            std::thread::sleep(std::time::Duration::from_millis(5));
            slint::platform::update_timers_and_animations();
        }
        view.set_artwork_focus(false);
        assert!(!view.get_lyrics_visible());
        assert!(!timer_running());
        command(&app, || Command::Play);
        let resumed = wait_view(&app, |s| {
            s.playback
                .as_ref()
                .is_some_and(|p| p.state == DeviceState::Playing)
        });
        assert_eq!(resumed.lyrics.identity, Some(identity));
        view.set_artwork_focus(true);
        present(&resumed);
        let running = resumed.lyrics.transport.unwrap();
        let payload = resumed.lyrics.payload.clone().unwrap();
        let attempts = simulation.attempts.lock().unwrap().len();
        drop(resumed);
        // Reject both an old gesture and a tracked control without any successful
        // transport command to repair the presenter's generation afterward.
        let stale = app.try_lyric_seek(held).unwrap();
        let rejected = wait_view(&app, |s| s.transport_settled(stale));
        assert_eq!(
            rejected.transport_ack.unwrap().outcome,
            TransportOutcome::Rejected(TransportRejection::Stale)
        );
        assert_eq!(rejected.lyrics.transport, Some(running));
        present(&rejected);
        let stale_control = app.try_play_pause(false, 0, None).unwrap();
        let rejected = wait_view(&app, |s| s.transport_settled(stale_control));
        assert_ne!(
            rejected.transport_ack.unwrap().outcome,
            TransportOutcome::Accepted
        );
        assert_eq!(rejected.lyrics.transport, Some(running));
        present(&rejected);
        let start = Instant::now();
        loop {
            let s = wait_view(&app, |_| true);
            present(&s);
            assert_eq!(s.lyrics.identity, Some(identity));
            assert!(Arc::ptr_eq(s.lyrics.payload.as_ref().unwrap(), &payload));
            assert_eq!(s.playback.as_ref().unwrap().generation, running.generation);
            if s.lyrics
                .clock
                .is_some_and(|c| c.played_position_frames >= 144000)
            {
                assert!(
                    view.get_lyric_rows()
                        .iter()
                        .any(|r| r.active && r.text == "End")
                );
                break;
            }
            simulation.credit.fetch_add(PERIOD, Ordering::AcqRel);
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(simulation.attempts.lock().unwrap().len(), attempts);
        // Exercise ordinary motion after the reduced-motion deadline. A real
        // manual scroll moves the viewport while the owner snapshot stays equal.
        let previous_scroll = view.get_lyric_scroll_y();
        view.set_motion_speed_index(0);
        view.set_collection_motion(true);
        let snapshot = wait_view(&app, |_| true);
        present(&snapshot);
        view.set_lyric_follow_seconds(2);
        present(&snapshot);
        view.invoke_lyric_manual_scroll(160.0);
        let animation = Instant::now();
        let mut next_snapshot = Duration::from_millis(100);
        assert!(timer_running());
        while (view.get_lyric_scroll_y() - previous_scroll).abs() < 150.0 {
            if animation.elapsed() >= next_snapshot {
                present(&snapshot);
                next_snapshot += Duration::from_millis(100);
            }
            slint::platform::update_timers_and_animations();
            assert!(animation.elapsed() < Duration::from_millis(650));
            thread::sleep(Duration::from_millis(2));
        }
        assert!(view.get_lyric_scroll_y() > previous_scroll);
    });
    app.set_lyric_preferences(settings::LyricPreferences {
        active_opacity: 91,
        inactive_opacity: 45,
        follow_inactivity_seconds: 7,
    });
    finish(Rc::try_unwrap(app).ok().unwrap());
    assert_eq!(
        settings::load_settings(&sandbox.paths)
            .unwrap()
            .lyrics
            .follow_inactivity_seconds,
        7
    );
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
fn final_integration_lyrics_reread_requires_active_track_complete_commit() {
    for failed_active in [false, true] {
        let sandbox = Sandbox::new("repair-active-lyric-reread");
        std::fs::write(
            sandbox.paths.root().join("b.txt"),
            "Retained original plain lyrics",
        )
        .unwrap();
        let (mut owner, simulation, session, frames) = boundary_pair(&sandbox, false);
        boundary_before_cross(&mut owner, &simulation, frames);
        let hold = simulation.halt_gate.arm();
        owner.command(Command::Pause);
        boundary_cross_during_halt(&simulation, frames);
        drop(hold);
        boundary_wait(&mut owner, |p| {
            p.state == DeviceState::Paused && p.worker_completed
        });
        boundary_assert_b(&mut owner, session);
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            owner.metadata_tick();
            owner.lyrics_tick();
            if owner.view.fields.ready() && owner.view.lyrics.payload.is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "{:?}", owner.view);
            thread::yield_now();
        }
        let identity = owner.view.lyrics.identity.unwrap();
        let payload = owner.view.lyrics.payload.clone().unwrap();
        assert!(!payload.document.synchronized);
        // Add a new candidate without touching the pinned media/old sidecar.
        std::fs::write(
            sandbox.paths.root().join("b.lrc"),
            "[00:00]New synchronized candidate",
        )
        .unwrap();
        let (_, control) = owner.library.import_test_owners();
        if failed_active {
            control.fail_refresh_track_for_test(owner.view.playing);
        }
        let gate = control.hold_refresh_for_test(1);
        let hold = gate.arm();
        owner.refresh_metadata(1);
        while !gate.reached.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        let progress = owner.library.metadata_refresh_progress();
        assert_eq!((progress.processed, progress.committed), (1, 1));
        assert_eq!(progress.refreshed_track, None);
        if !failed_active {
            owner.cancel_metadata(progress.request_id);
        }
        drop(hold);
        loop {
            owner.metadata_tick();
            owner.lyrics_tick();
            if owner.view.metadata.refresh.retired {
                break;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert_eq!(
            owner.view.metadata.refresh.committed,
            if failed_active { 2 } else { 1 }
        );
        if failed_active {
            assert_eq!(owner.view.metadata.refresh.errors, 1);
        }
        assert_eq!(owner.view.metadata.refresh.refreshed_track, None);
        for _ in 0..100 {
            owner.metadata_tick();
            owner.lyrics_tick();
            assert_eq!(owner.view.lyrics.identity, Some(identity));
            assert!(Arc::ptr_eq(
                owner.view.lyrics.payload.as_ref().unwrap(),
                &payload
            ));
        }
        control.fail_refresh_track_for_test(None);
        owner.refresh_metadata(1);
        let successful = owner.library.metadata_refresh_progress().request_id;
        assert!(successful > progress.request_id);
        loop {
            owner.metadata_tick();
            owner.lyrics_tick();
            if owner.view.lyrics.identity != Some(identity)
                && owner
                    .view
                    .lyrics
                    .payload
                    .as_ref()
                    .is_some_and(|p| p.document.synchronized)
            {
                break;
            }
            assert!(Instant::now() < deadline, "{:?}", owner.view);
            thread::yield_now();
        }
        let fresh = owner.view.lyrics.identity;
        assert_eq!(
            owner.view.metadata.refresh.refreshed_track,
            owner.view.playing
        );
        assert!(owner.view.metadata.refresh.retired);
        for _ in 0..100 {
            owner.metadata_tick();
            owner.lyrics_tick();
            assert_eq!(owner.view.lyrics.identity, fresh);
        }
        drop(payload);
        boundary_close(owner);
    }
}

fn lifecycle_tick(owner: &mut Owner) {
    owner.refresh_playback_snapshot();
    while let Some(reply) = owner.library.try_result() {
        owner.result(reply);
    }
    let prepared = owner.preparation.results.lock().unwrap().take();
    if let Some(prepared) = prepared {
        owner.prepared(prepared);
    }
    owner.poll_retirement();
    owner.retries();
    owner.eq_tick();
    owner.collection_tick();
    owner.refresh_playback_snapshot();
    owner.metadata_tick();
    owner.lyrics_tick();
}
fn lifecycle_wait(owner: &mut Owner, predicate: impl Fn(&Owner) -> bool) {
    let start = Instant::now();
    loop {
        lifecycle_tick(owner);
        if predicate(owner) { break; }
        assert!(start.elapsed() < Duration::from_secs(15), "{:?}", owner.view);
        thread::yield_now();
    }
}
fn lifecycle_fixture(label: &str) -> (Sandbox, Owner, Arc<Simulation>, u64, u64) {
    let sb = Sandbox::new(label);
    for name in ["a", "b"] {
        fs::write(sb.paths.root().join(format!("{name}.lrc")),
            format!("[00:00]Generated {name}\n[00:00.100]Later {name}")).unwrap();
    }
    let (mut owner, simulation, session, frames) = boundary_pair(&sb, false);
    boundary_wait(&mut owner, |p| p.state == DeviceState::Playing);
    (sb, owner, simulation, session, frames)
}
fn lifecycle_source_reply(owner: &Owner) -> crate::worker::SourceResult {
    let start = Instant::now();
    loop {
        if let Some(reply) = owner.library.poll_source_result() { return reply; }
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
}
fn lifecycle_add_folder(owner: &mut Owner, path: &std::path::Path) {
    let id = owner.library.try_import_source(crate::worker::SourceKind::Folder, path).unwrap();
    lifecycle_wait(owner, |o| {
        let p = o.library.import_progress();
        p.request_id == id && p.retired
    });
    assert_eq!(owner.library.import_progress().errors, 0);
}
fn lifecycle_folder_confirmation(owner: &mut Owner) -> u64 {
    let start = Instant::now();
    loop {
        owner.list_sources(0);
        let reply = lifecycle_source_reply(owner);
        owner.source_result(reply);
        if owner.view.sources.page.as_ref().is_some_and(|p| p.db_generation == owner.library.database_generation()) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
    }
    let page = owner.view.sources.page.as_ref().unwrap();
    let id = page.sources.iter().find(|r| r.kind == crate::worker::SourceKind::Folder).unwrap().id;
    owner.request_source_removal(id, owner.view.sources.page_request);
    owner.view.sources.confirmation.as_ref().unwrap().token
}

#[test]
fn state_semantics_lyrics_l2_unrelated_and_shared_removal_preserve_accepted_document() {
    for shared in [false, true] {
        let (sb, mut owner, _simulation, _session, _frames) = lifecycle_fixture("lyric-source-retention");
        lifecycle_wait(&mut owner, |o| o.view.lyrics.payload.is_some());
        let empty = sb.paths.root().join("unrelated-empty");
        fs::create_dir(&empty).unwrap();
        lifecycle_add_folder(&mut owner, if shared { sb.paths.root() } else { &empty });
        let token = lifecycle_folder_confirmation(&mut owner);
        let identity = owner.view.lyrics.identity;
        let payload = owner.view.lyrics.payload.clone().unwrap();
        let transport = owner.view.playback.as_ref().unwrap().clone();
        owner.confirm_source_removal(token);
        assert!(owner.view.sources.removing);
        owner.lyrics_tick();
        let retained_while_pending = owner.view.lyrics.identity == identity
            && owner.view.lyrics.payload.as_ref().is_some_and(|p| Arc::ptr_eq(p, &payload));
        assert!(!owner.view.lyrics.actionable);
        let reply = lifecycle_source_reply(&owner);
        assert!(reply.result.is_ok());
        owner.source_result(reply);
        lifecycle_wait(&mut owner, |o| o.view.lyrics.payload.is_some());
        let retained_after = owner.view.lyrics.identity == identity
            && Arc::ptr_eq(owner.view.lyrics.payload.as_ref().unwrap(), &payload);
        assert_eq!(owner.view.playback.as_ref().unwrap().source_session, transport.source_session);
        assert_eq!(owner.view.playback.as_ref().unwrap().generation, transport.generation);
        drop(payload);
        boundary_close(owner);
        assert!(retained_while_pending, "Removal admission discarded accepted lyrics, shared={shared}");
        assert!(retained_after, "Retained source must preserve its document, shared={shared}");
    }
}

#[test]
fn state_semantics_lyrics_a3_obsolete_panic_cannot_replace_new_loading_and_survives_close() {
    let (sb, mut owner, simulation, session, frames) = lifecycle_fixture("lyric-obsolete-panic");
    let old_gate = owner.lyrics.read_gate.clone();
    let old_hold = old_gate.arm();
    lifecycle_wait(&mut owner, |_| old_gate.reached.load(Ordering::Acquire));
    let old_identity = owner.view.lyrics.identity.unwrap();
    owner.lyrics.panic_after_read.store(true, Ordering::Release);
    boundary_before_cross(&mut owner, &simulation, frames);
    let halt = simulation.halt_gate.arm();
    owner.command(Command::Pause);
    boundary_cross_during_halt(&simulation, frames);
    drop(halt);
    boundary_wait(&mut owner, |p| p.state == DeviceState::Paused && p.worker_completed);
    boundary_assert_b(&mut owner, session);
    owner.lyrics_tick();
    let replacement = owner.view.lyrics.identity.unwrap();
    assert_ne!(replacement, old_identity);
    let new_gate = Arc::new(crate::playback::device::DeviceTestGate::default());
    let new_hold = new_gate.arm();
    owner.lyrics.read_gate = new_gate.clone();
    drop(old_hold);
    lifecycle_wait(&mut owner, |_| new_gate.reached.load(Ordering::Acquire));
    let loading = owner.view.lyrics.loading;
    let message = owner.view.lyrics.message.clone();
    assert_eq!(owner.view.lyrics.identity, Some(replacement));
    drop(new_hold);
    lifecycle_wait(&mut owner, |o| o.view.lyrics.payload.is_some());
    assert!(owner.view.lyrics.payload.as_ref().unwrap().document.rows.iter().any(|r| r.text == "Generated b"));
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    let failure = owner.view.shutdown_error.clone();
    let facade = Application { shared: owner.shared.clone(), owner: std::sync::Mutex::new((None, false)) };
    let close = facade.join();
    drop(owner);
    drop(sb);
    assert!(loading, "Obsolete panic replaced new Loading: {message}");
    assert_eq!(message.as_ref(), "Loading lyrics…");
    assert!(failure.as_ref().is_some_and(|m| m.contains("Lyric source owner")));
    assert!(close.is_err(), "Consumed panic must remain a failed original-owner close");
}

#[test]
fn state_semantics_lyrics_l2_failed_sql_removal_preserves_accepted_document() {
    let (sb, mut owner, _simulation, _session, _frames) = lifecycle_fixture("lyric-refused-removal");
    lifecycle_wait(&mut owner, |o| o.view.lyrics.payload.is_some());
    let empty = sb.paths.root().join("unrelated");
    fs::create_dir(&empty).unwrap();
    lifecycle_add_folder(&mut owner, &empty);
    // Capture real catalog/window authority before a separate registration
    // invalidates SQL currency. The original Remove then rejects before commit.
    while owner.maintenance.is_some() {
        let reply = lifecycle_source_reply(&owner);
        owner.source_result(reply);
    }
    owner.source_catalog();
    let reply = lifecycle_source_reply(&owner);
    owner.source_result(reply);
    let mut viewport = crate::source_viewport::SourceViewport::new(owner.view.sources.catalog.unwrap());
    viewport.demand(0, 16);
    owner.source_window(viewport.next_request().unwrap());
    let reply = lifecycle_source_reply(&owner);
    owner.source_result(reply);
    let window = owner.view.sources.windows.last().unwrap();
    let id = crate::worker::SourceId::new(window.rows.iter().find(|r| r.kind == "Folder").unwrap().id).unwrap();
    let serial = window.request.fetch.serial;
    owner.request_source_removal(id, serial);
    let token = owner.view.sources.confirmation.as_ref().unwrap().token;
    let extra = sb.paths.root().join("later-registration");
    fs::create_dir(&extra).unwrap();
    let request = owner.library.try_import_source(crate::worker::SourceKind::Folder, &extra).unwrap();
    let start = Instant::now();
    while owner.library.import_progress().request_id != request || !owner.library.import_progress().retired {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    let identity = owner.view.lyrics.identity;
    let payload = owner.view.lyrics.payload.clone().unwrap();
    owner.confirm_source_removal(token);
    assert!(owner.view.sources.removing);
    owner.lyrics_tick();
    let retained = owner.view.lyrics.identity == identity;
    let reply = lifecycle_source_reply(&owner);
    assert!(reply.result.is_err(), "Stale SQL catalog must reject removal");
    owner.source_result(reply);
    owner.lyrics_tick();
    let same = owner.view.lyrics.identity == identity
        && owner.view.lyrics.payload.as_ref().is_some_and(|p| Arc::ptr_eq(p, &payload));
    drop(payload);
    boundary_close(owner);
    assert!(retained && same, "Failed unrelated removal must not replace accepted lyrics");
}

#[test]
fn state_semantics_lyrics_l2_inflight_completion_waits_for_source_removal_authority() {
    let (sb, mut owner, _simulation, _session, _frames) = lifecycle_fixture("lyric-publish-removal");
    let gate = owner.lyrics.publish_gate.clone();
    let hold = gate.arm();
    lifecycle_wait(&mut owner, |_| gate.reached.load(Ordering::Acquire));
    let identity = owner.view.lyrics.identity;
    let empty = sb.paths.root().join("empty");
    fs::create_dir(&empty).unwrap();
    lifecycle_add_folder(&mut owner, &empty);
    let token = lifecycle_folder_confirmation(&mut owner);
    owner.confirm_source_removal(token);
    drop(hold);
    let start = Instant::now();
    while !owner.lyrics.job_finished_for_test() {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    owner.lyrics_tick();
    assert!(owner.view.sources.removing);
    let retained_wait = owner.view.lyrics.identity == identity && owner.view.lyrics.loading
        && owner.view.lyrics.payload.is_none() && owner.lyrics.job_finished_for_test();
    let reply = lifecycle_source_reply(&owner);
    owner.source_result(reply);
    lifecycle_wait(&mut owner, |o| o.view.lyrics.payload.is_some());
    assert_eq!(owner.view.lyrics.identity, identity);
    boundary_close(owner);
    assert!(retained_wait, "A completed source job must wait behind unresolved removal publication");
}

#[test]
fn state_semantics_lyrics_l2_final_membership_loss_still_clears_document_and_held_cue() {
    let (_sb, mut owner, _simulation, _session, _frames) = lifecycle_fixture("lyric-final-source-loss");
    lifecycle_wait(&mut owner, |o| o.view.lyrics.payload.is_some());
    let payload = owner.view.lyrics.payload.clone().unwrap();
    let cue = payload.document.cues[0];
    let held = CueAction {
        document: owner.view.lyrics.identity.unwrap(),
        generation: owner.view.playback.as_ref().unwrap().generation,
        cue_id: cue.id, effective_ms: cue.effective_ms,
    };
    assert!(owner.lyric_action_current(held));
    owner.list_sources(0);
    loop {
        let reply = lifecycle_source_reply(&owner);
        owner.source_result(reply);
        if owner.view.sources.page.is_some() { break; }
        owner.list_sources(0);
    }
    let page = owner.view.sources.page.as_ref().unwrap();
    let id = page.sources.iter().find(|r| r.path.ends_with("a.wav")).unwrap().id;
    owner.request_source_removal(id, owner.view.sources.page_request);
    owner.confirm_source_removal(owner.view.sources.confirmation.as_ref().unwrap().token);
    owner.lyrics_tick();
    assert!(!owner.lyric_action_current(held));
    let reply = lifecycle_source_reply(&owner);
    owner.source_result(reply);
    lifecycle_wait(&mut owner, |o| o.view.playing.is_none() && o.view.lyrics.identity.is_none());
    assert!(owner.view.lyrics.payload.is_none());
    assert!(!owner.lyric_action_current(held));
    drop(payload);
    boundary_close(owner);
}

#[test]
fn state_semantics_lyrics_a3_current_panic_still_reports_failure_and_failed_close() {
    let (_sb, mut owner, _simulation, _session, _frames) = lifecycle_fixture("lyric-current-panic");
    owner.lyrics.panic_after_read.store(true, Ordering::Release);
    lifecycle_wait(&mut owner, |o| !o.view.lyrics.loading && o.view.lyrics.message.as_ref() == "Lyric source owner failed.");
    assert!(owner.view.lyrics.payload.is_none());
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    let failed = owner.view.shutdown_error.as_ref().is_some_and(|s| s.contains("Lyric source owner"));
    let facade = Application { shared: owner.shared.clone(), owner: std::sync::Mutex::new((None, false)) };
    assert!(facade.join().is_err());
    assert!(failed, "A joined current panic must remain observable at Close");
}

#[test]
fn state_semantics_lyrics_a3_close_joins_original_pending_panic_and_normal_cancel_distinctly() {
    for panic in [false, true] {
        let (_sb, mut owner, _simulation, _session, _frames) = lifecycle_fixture("lyric-close-owner");
        let gate = owner.lyrics.read_gate.clone();
        let hold = gate.arm();
        owner.lyrics.panic_after_read.store(panic, Ordering::Release);
        lifecycle_wait(&mut owner, |_| gate.reached.load(Ordering::Acquire));
        owner.shared.closing.store(true, Ordering::Release);
        drop(hold);
        owner.run();
        let facade = Application { shared: owner.shared.clone(), owner: std::sync::Mutex::new((None, false)) };
        assert_eq!(facade.join().is_err(), panic);
        assert_eq!(owner.view.shutdown_error.is_some(), panic);
        assert_eq!(owner.view.lyrics.budget.used(), 0);
    }
}

#[test]
fn shutdown_lyrics_keeps_publishing_until_original_cancelled_owner_exits() {
    struct ClosingRun(Option<JoinHandle<Owner>>);
    impl Drop for ClosingRun {
        fn drop(&mut self) {
            if let Some(owner) = self.0.take() {
                drop(owner.join());
            }
        }
    }
    for panic in [false, true] {
        let (_sb, mut owner, _simulation, _session, _frames) =
            lifecycle_fixture("shutdown-lyrics-poll");
        // Unwind releases the read barrier, then joins before sandbox cleanup.
        let mut run = ClosingRun(None);
        let gate = owner.lyrics.read_gate.clone();
        let hold = gate.arm();
        owner.lyrics.panic_after_read.store(panic, Ordering::Release);
        lifecycle_wait(&mut owner, |_| gate.reached.load(Ordering::Acquire));
        let shared = owner.shared.clone();
        shared.closing.store(true, Ordering::Release);
        run.0 = Some(thread::spawn(move || {
            owner.run();
            owner
        }));
        let initial = shared.closing_publications.load(Ordering::Acquire);
        let deadline = Instant::now() + Duration::from_secs(3);
        while shared.closing_publications.load(Ordering::Acquire) < initial + 30 {
            assert!(Instant::now() < deadline,
                "Closing progress blocked on the cancelled lyric owner");
            assert!(!run.0.as_ref().unwrap().is_finished());
            thread::yield_now();
        }
        assert_eq!(shared.snapshot.lock().unwrap().state, ApplicationState::Closing);
        drop(hold);
        let mut owner = run.0.take().unwrap().join().unwrap();
        assert_eq!(owner.view.state, ApplicationState::Closed);
        assert_eq!(owner.view.shutdown_error.is_some(), panic);
        if panic {
            assert!(owner.view.shutdown_error.as_ref().unwrap().contains("Lyric source owner"));
        }
        assert_eq!(owner.view.lyrics.budget.used(), 0);
        assert!(!owner.lyrics.job_finished_for_test(), "Original handle must be joined");
        assert_eq!(owner.lyrics.join(), !panic, "Join failure stays sticky");
        let facade = Application { shared, owner: Mutex::new((None, false)) };
        assert_eq!(facade.join().is_err(), panic);
    }
}
