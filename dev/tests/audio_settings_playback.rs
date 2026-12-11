//! Generated WAV + existing simulated output owner. No physical audio endpoint.
use super::*;

#[test]
fn audio_settings_save_does_not_restart_seek_reopen_or_reread_playing_and_paused() {
    for paused in [false, true] {
        let sandbox = Sandbox::new("audio-save-session");
        neutral_transport_settings(&sandbox);
        let path = sandbox.paths.root().join("generated.wav");
        wave(&path, "Audio fixture", 48000, 2, 48000);
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let view = import(&app, &path, 1);
        let id = select(&app, &view, 0);
        mode_format(&app, ExclusiveFormat::Pcm16);
        command(&app, || Command::Play);
        admitted(&app, id);
        simulation.credit.store(64, Ordering::Release);
        wait_view(&app, |v| {
            v.playback
                .as_ref()
                .is_some_and(|p| p.played_position_frames >= 64)
        });
        if paused {
            command(&app, || Command::Pause);
            wait_view(&app, |v| {
                v.playback
                    .as_ref()
                    .is_some_and(|p| p.state == DeviceState::Paused && p.output_stop_acknowledged)
            });
        }
        let before = current_view(&app);
        let device = before.playback.as_ref().unwrap();
        let released_before = simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.released)
            .collect::<Vec<_>>();
        let mut draft = before.audio.session.saved();
        draft.config.force_f64 = true;
        draft.config.include_lfe_in_downmix = true;
        draft.config.mode = crate::settings::audio::AudioMode::Exclusive;
        draft.config.exclusive_rate = crate::settings::audio::ExclusiveRatePolicy::Fixed;
        draft.config.fixed_rate_hz = 96000;
        let request = next_audio_save_request();
        let start = Instant::now();
        loop {
            match app.try_save_audio(draft, before.audio.session.saved().revision, request) {
                Ok(()) => break,
                Err(CommandAdmission::Busy) => thread::yield_now(),
                other => panic!("{other:?}"),
            }
            assert!(start.elapsed() < Duration::from_secs(15));
        }
        let after = wait_view(&app, |v| {
            v.audio.save_request == request
                && !v.audio.save_pending
                && v.audio.session.saved().revision == before.audio.session.saved().revision + 1
        });
        let current = after.playback.as_ref().unwrap();
        assert_eq!(
            (
                current.generation,
                current.source_session,
                after.transport_epoch
            ),
            (
                device.generation,
                device.source_session,
                before.transport_epoch
            )
        );
        assert_eq!(
            current.played_position_frames,
            device.played_position_frames
        );
        assert_eq!(current.state, device.state);
        assert_eq!(after.playing, before.playing);
        assert_eq!(after.database_generation, before.database_generation);
        assert_eq!(after.metadata.refresh.request_id, 0);
        assert_eq!(after.import.request_id, before.import.request_id);
        assert_eq!(after.requested_mode, before.requested_mode);
        assert_eq!(after.exclusive_format, before.exclusive_format);
        assert_eq!(after.audio.session.active(), before.audio.session.active());
        assert!(after.audio.session.pending());
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        assert_eq!(
            simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.released)
                .collect::<Vec<_>>(),
            released_before
        );
        if !paused {
            command(&app, || Command::Pause);
            wait_view(&app, |v| {
                v.playback
                    .as_ref()
                    .is_some_and(|p| p.state == DeviceState::Paused && p.worker_completed)
            });
        }
        command(&app, || Command::Play);
        let resumed = admitted(&app, id);
        assert_eq!(
            resumed.audio.session.active().unwrap(),
            after.audio.session.saved()
        );
        assert!(!resumed.audio.session.pending());
        assert_eq!(
            resumed.playback.as_ref().unwrap().source_session,
            device.source_session
        );
        let output = resumed.playback.as_ref().unwrap().output.as_ref().unwrap();
        assert_eq!(output.actual_mode, OutputMode::Exclusive);
        assert_eq!(output.format.sample_rate, 96000);
        assert_eq!(simulation.attempts.lock().unwrap().len(), 2);
        finish(app);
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
