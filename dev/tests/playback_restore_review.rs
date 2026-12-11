//! Actual lost-publication recovery, saved preferences and pre-restore controls.
use super::*;
#[path = "playback_restore_followup.rs"]
mod followup;

fn lost_publication(autoplay: bool) -> Sandbox {
    let mut h = Harness::new();
    h.preferences(settings::RepeatMode::Off, autoplay);
    let intent = h.begin(PreparedDestination::Temporary);
    let ticket = intent.ticket();
    let prepared = h.prepared_action(2);
    h.complete(intent, prepared);
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, phase)| *phase == Phase::Commit)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(
        reply.result().unwrap(),
        S::Action(w::actions::Response::Published(_))
    ));
    drop(reply);
    assert!(h.owner.queue_journal_path().exists());
    h.owner.queues.halted = true;
    h.preserve_lost_reply_failure(ticket, prepared.token)
}

// Same real owners and fake output as Harness::reopen, held before its first
// restoration tick so a real frontend command can precede journal recovery.
fn before_restore(root: Sandbox) -> Harness {
    let mut owner = tests::owner(&root);
    let saved = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
    owner.initialize_eq_coordinator(saved.eq).unwrap();
    owner.view.gain = f64::from(saved.volume_percent) / 100.0;
    owner.view.audio.session = settings::audio::AudioSession::new(saved.audio).unwrap();
    let simulation = Arc::new(correction_tests::Simulation::default());
    let sink = simulation.clone();
    owner.playback_factory = Some(Box::new(move |engine, request| {
        correction_tests::create_playback(sink.clone(), engine, request)
    }));
    Harness {
        app: Application {
            shared: owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        },
        owner,
        simulation,
        _root: root,
    }
}

fn preserves_control(pause: bool) {
    for autoplay in [false, true] {
        let mut h = before_restore(lost_publication(autoplay));
        h.send(if pause { Command::Pause } else { Command::Stop });
        let expected = if pause {
            DeviceState::Paused
        } else {
            DeviceState::Stopped
        };
        h.settle();
        let actual = h.state().state;
        let target = h.owner.view.queues.target;
        let restored = h.owner.view.queues.restored;
        let output_started = h.simulation.output_audit().2;
        assert!(!h.owner.queue_journal_path().exists());
        h.close();
        assert_eq!(actual, expected, "autoplay={autoplay}, pause={pause}");
        assert_eq!(target, Some(TrackId::new(2).unwrap()));
        assert!(restored);
        assert_eq!(output_started, 0, "a newer silent control started output");
    }
}

#[test]
fn recovered_launch_preserves_pause_processed_before_recovery() {
    preserves_control(true);
}

#[test]
fn recovered_launch_preserves_stop_processed_before_recovery() {
    preserves_control(false);
}

#[test]
fn recovered_launch_uses_saved_autoplay_without_a_new_control() {
    for autoplay in [false, true] {
        let mut h = before_restore(lost_publication(autoplay));
        assert_eq!(h.owner.shared.latest_action.load(Ordering::Acquire), 0);
        h.settle();
        let actual = h.state().state;
        let effective = h.owner.queues.effective;
        assert!(h.owner.view.queues.restored);
        assert!(!h.owner.queue_journal_path().exists());
        assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
        h.close();
        assert_eq!(
            actual,
            if autoplay {
                DeviceState::Playing
            } else {
                DeviceState::Stopped
            }
        );
        assert_eq!(
            effective,
            if autoplay {
                DesiredState::Playing
            } else {
                DesiredState::Stopped
            }
        );
    }
}
