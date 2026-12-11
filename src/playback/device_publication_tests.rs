use super::*;

fn wait_gate(gate: &crate::playback::test_hooks::Gate) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
}

#[test]
fn publication_device_precommit_commands_and_same_generation_loss_reject_old_push() {
    for action in 0..6 {
        let sandbox = Sandbox::new("publication-device");
        let (path, format) = fixture(&sandbox, 20000, 0);
        let simulation = Arc::new(Simulation::default());
        let mut playback = player(
            &simulation,
            request(OutputMode::Exclusive, EndpointPolicy::Default),
        );
        let gate = playback.shared.publication_gate.clone();
        let hold = gate.arm();
        let old = playback.play(&path, format).unwrap();
        wait_gate(&gate);
        assert_eq!(playback.shared.first_publication.load(Ordering::Acquire), 0);
        assert!(playback.shared.desired.try_lock().is_ok());
        let new = match action {
            0 => playback.seek(3001).unwrap(),
            1 => playback.stop().unwrap(),
            2 => {
                playback.request_close();
                playback.snapshot().generation
            }
            3 => playback.play(&path, format).unwrap(),
            4 => {
                simulation.notify(1);
                old
            }
            _ => playback.pause().unwrap(),
        };
        until(&playback, |s| {
            s.output_stop_acknowledged
                || (action == 0 || action == 3) && s.generation == new && s.output.is_some()
        });
        assert!(!playback.snapshot().worker_completed);
        if action == 4 {
            until(&playback, |s| {
                s.state == DeviceState::DeviceLost && s.output_stop_acknowledged
            });
        }
        drop(hold);
        let deadline = Instant::now() + Duration::from_secs(5);
        while playback.shared.abort_count.load(Ordering::Acquire) == 0 {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        if action == 0 || action == 3 {
            until(&playback, |_| {
                playback.shared.first_publication.load(Ordering::Acquire) != 0
            });
            assert_eq!(
                playback.shared.first_publication.load(Ordering::Acquire),
                new
            );
        } else {
            until(&playback, |s| s.worker_completed);
            assert_eq!(playback.shared.first_publication.load(Ordering::Acquire), 0);
            assert_ne!(playback.shared.eof.load(Ordering::Acquire), old);
            if action != 2 {
                let resumed = playback.play(&path, format).unwrap();
                until(&playback, |_| {
                    playback.shared.first_publication.load(Ordering::Acquire) != 0
                });
                assert_eq!(
                    playback.shared.first_publication.load(Ordering::Acquire),
                    resumed
                );
            }
        }
        assert_ne!(
            playback.shared.first_publication.load(Ordering::Acquire),
            old
        );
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
}

#[test]
fn publication_device_commit_rollback_cannot_activate_or_strand_next_play() {
    let sandbox = Sandbox::new("publication-device-rollback");
    let (path, format) = fixture(&sandbox, 1000, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Exclusive, EndpointPolicy::Default),
    );
    playback.shared.fail_commit.store(true, Ordering::Release);
    playback.play(&path, format).unwrap();
    until(&playback, |s| {
        s.worker_completed && s.output_stop_acknowledged && s.state == DeviceState::Error
    });
    assert_eq!(playback.snapshot().failure, Some(DeviceFailure::Transport));
    assert_eq!(playback.shared.first_publication.load(Ordering::Acquire), 0);
    assert_eq!(playback.shared.active.load(Ordering::Acquire), u64::MAX);
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.writes.is_empty())
    );
    let new = playback.play(&path, format).unwrap();
    until(&playback, |_| {
        playback.shared.first_publication.load(Ordering::Acquire) != 0
    });
    assert_eq!(
        playback.shared.first_publication.load(Ordering::Acquire),
        new
    );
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

#[test]
fn publication_device_stale_decoder_eof_does_not_end_stop_generation() {
    let sandbox = Sandbox::new("publication-device-eof");
    let (path, format) = fixture(&sandbox, 0, 0);
    let simulation = Arc::new(Simulation::default());
    let mut playback = player(
        &simulation,
        request(OutputMode::Exclusive, EndpointPolicy::Default),
    );
    let gate = playback.shared.decoder_eof_gate.clone();
    let hold = gate.arm();
    let old = playback.play(&path, format).unwrap();
    wait_gate(&gate);
    let new = playback.stop().unwrap();
    until(&playback, |s| s.output_stop_acknowledged);
    drop(hold);
    until(&playback, |s| s.worker_completed);
    assert_eq!(playback.snapshot().generation, new);
    assert_eq!(playback.snapshot().state, DeviceState::Stopped);
    assert_ne!(playback.shared.eof.load(Ordering::Acquire), old);
    assert_eq!(playback.shared.first_publication.load(Ordering::Acquire), 0);
    playback.join().unwrap();
}
