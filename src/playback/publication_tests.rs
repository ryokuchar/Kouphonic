use super::transitions::{assert_start, small, wait_gate};
use super::*;

#[test]
fn publication_precommit_supersession_never_pushes_old_pcm_in_one_block_pool() {
    for action in 0..5 {
        let sandbox = Sandbox::new("publication-controller");
        let path = sandbox.paths.data_dir().join("generated.wav");
        fixture(&path, 20000);
        let (mut playback, mut port) = Playback::new(small(1)).unwrap();
        playback.set_gain(1.0).unwrap();
        let gate = playback.shared.publication_gate.clone();
        let hold = gate.arm();
        let old = playback.play(&path).unwrap();
        port.quiesce();
        wait_gate(&gate);
        assert_eq!(playback.shared.first_publication.load(Ordering::Acquire), 0);
        assert!(
            playback.shared.desired.try_lock().is_ok(),
            "fill never owns admission"
        );
        let new = match action {
            0 => playback.seek(3001).unwrap(),
            1 => playback.stop().unwrap(),
            2 => {
                playback.request_close();
                playback.snapshot().generation
            }
            3 => playback.play(&path).unwrap(),
            _ => playback.pause().unwrap(),
        };
        port.quiesce();
        assert!(playback.snapshot().output_stop_acknowledged);
        assert!(!playback.snapshot().worker_completed);
        drop(hold);
        let deadline = Instant::now() + Duration::from_secs(5);
        while playback.shared.abort_count.load(Ordering::Acquire) == 0 {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        if action == 0 || action == 3 {
            assert_start(&playback, &mut port, if action == 0 { 3001 } else { 0 });
            assert_eq!(
                playback.shared.first_publication.load(Ordering::Acquire),
                new
            );
        } else {
            until(&playback, &mut port, |s| s.worker_completed);
            assert_eq!(playback.shared.first_publication.load(Ordering::Acquire), 0);
            assert_ne!(playback.shared.eof.load(Ordering::Acquire), old);
            if action != 2 {
                playback.resume().unwrap();
                port.quiesce();
                assert_start(&playback, &mut port, 0);
            }
        }
        assert_ne!(
            playback.shared.first_publication.load(Ordering::Acquire),
            old
        );
        playback.join().unwrap();
    }
}

#[test]
fn publication_failed_commit_never_activates_and_reuses_reserved_block() {
    let sandbox = Sandbox::new("publication-controller-commit-failure");
    let path = sandbox.paths.data_dir().join("generated.wav");
    fixture(&path, 1000);
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    playback.shared.fail_commit.store(true, Ordering::Release);
    playback.play(&path).unwrap();
    port.quiesce();
    until(&playback, &mut port, |s| {
        s.worker_completed && s.state == PlaybackState::Error
    });
    assert_eq!(playback.shared.first_publication.load(Ordering::Acquire), 0);
    assert_eq!(playback.shared.active.load(Ordering::Acquire), u64::MAX);
    assert_eq!(
        playback.snapshot().failure,
        Some(PlaybackFailure::Transport)
    );
    playback.set_gain(1.0).unwrap();
    playback.seek(17).unwrap();
    port.quiesce();
    assert_start(&playback, &mut port, 17);
    playback.join().unwrap();
}

#[test]
fn publication_old_decoder_eof_cannot_overwrite_new_command() {
    let sandbox = Sandbox::new("publication-controller-eof");
    let path = sandbox.paths.data_dir().join("generated.wav");
    fixture(&path, 0);
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    let gate = playback.shared.decoder_eof_gate.clone();
    let hold = gate.arm();
    let old = playback.play(&path).unwrap();
    port.quiesce();
    wait_gate(&gate);
    let new = playback.stop().unwrap();
    port.quiesce();
    drop(hold);
    until(&playback, &mut port, |s| s.worker_completed);
    assert_eq!(playback.snapshot().generation, new);
    assert_eq!(playback.snapshot().state, PlaybackState::Stopped);
    assert_ne!(playback.shared.eof.load(Ordering::Acquire), old);
    assert_eq!(playback.shared.first_publication.load(Ordering::Acquire), 0);
    playback.join().unwrap();
}
