use super::*;
use crate::playback::test_hooks::Gate;
#[path = "clock_tests.rs"]
mod bounded_clock;

pub(super) fn small(blocks: usize) -> PcmConfig {
    PcmConfig {
        frame_cap: blocks * 128,
        byte_cap: blocks * 1024,
        ..config()
    }
}
pub(super) fn wait_gate(gate: &Gate) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "scheduling gate was not reached");
        thread::yield_now();
    }
}
pub(super) fn assert_start(playback: &Playback, port: &mut RenderPort, target: u64) {
    let (out, report) = first_content(playback, port);
    assert_eq!(
        report.source_frame_end.unwrap() - report.content_frames as u64,
        target
    );
    for frame in 0..report.content_frames {
        for channel in 0..2 {
            assert_eq!(
                out[frame * 2 + channel],
                sample(target + frame as u64, channel)
            );
        }
    }
}

#[test]
fn reset_ack_uses_captured_generation_and_opening_preserves_first_pcm() {
    for blocks in [1, 2] {
        let sandbox = Sandbox::new("reset-captured");
        let path = sandbox.paths.data_dir().join("input.wav");
        fixture(&path, 20000);
        let (mut playback, mut port) = Playback::new(small(blocks)).unwrap();
        playback.set_gain(1.0).unwrap();
        playback.play(&path).unwrap();
        first_content(&playback, &mut port);
        let old = playback.seek(1000).unwrap();
        let gate = playback.shared.reset_gate.clone();
        let hold = gate.arm();
        let output = thread::spawn(move || {
            port.quiesce();
            port
        });
        wait_gate(&gate);
        let new = playback.seek(2000).unwrap();
        let activation = playback.shared.activation_gate.clone();
        let active_hold = activation.arm();
        drop(hold);
        let mut port = output.join().unwrap();
        assert_eq!(port.quiesced_generation, old);
        assert_eq!(playback.shared.acknowledged.load(Ordering::Acquire), old);
        assert!(!playback.snapshot().output_stop_acknowledged);
        let mut silent = [1.0; 256];
        pcm::assert_no_heap(|| port.render_into(&mut silent));
        assert_eq!(port.quiesced_generation, new);
        wait_gate(&activation);
        for _ in 0..8 {
            assert_eq!(
                pcm::assert_no_heap(|| port.render_into(&mut silent)).content_frames,
                0
            );
        }
        drop(active_hold);
        assert_start(&playback, &mut port, 2000);
        playback.join().unwrap();
    }
}

#[test]
fn late_stale_publication_recycles_minimum_pool_after_interrupted_controls() {
    for blocks in [1, 2] {
        let sandbox = Sandbox::new("late-publication");
        let path = sandbox.paths.data_dir().join("input.wav");
        fixture(&path, 20000);
        let (mut playback, mut port) = Playback::new(small(blocks)).unwrap();
        playback.set_gain(1.0).unwrap();
        let publication = playback.shared.publication_gate.clone();
        let hold = publication.arm();
        playback.play(&path).unwrap();
        port.quiesce();
        wait_gate(&publication);
        for target in [1000, 2000, 3001] {
            playback.seek(target).unwrap();
        }
        port.quiesce();
        assert!(playback.snapshot().output_stop_acknowledged);
        drop(hold);
        assert_start(&playback, &mut port, 3001);
        // Saturation must not strand ownership or make the next reset fail.
        for target in [4000, 5001] {
            playback.seek(target).unwrap();
            port.quiesce();
            assert_start(&playback, &mut port, target);
        }
        playback.join().unwrap();
    }
}

#[test]
fn coalesced_pause_resume_retains_final_inflight_consumption() {
    for blocks in [1, 2] {
        for publish_before_resume in [false, true] {
            for repeated_pause in [false, true] {
                let sandbox = Sandbox::new("pause-overtaken");
                let path = sandbox.paths.data_dir().join("input.wav");
                fixture(&path, 20000);
                let (mut playback, mut port) = Playback::new(small(blocks)).unwrap();
                playback.set_gain(1.0).unwrap();
                playback.play(&path).unwrap();
                first_content(&playback, &mut port);
                let initial = playback.snapshot().position_frames;
                let clock = playback.shared.clock_gate.clone();
                let hold = clock.arm();
                let output = thread::spawn(move || {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    loop {
                        let mut out = [0.0; 46];
                        let report = port.render_into(&mut out);
                        if report.content_frames > 0 {
                            return (port, report);
                        }
                        assert!(Instant::now() < deadline);
                        thread::yield_now();
                    }
                });
                wait_gate(&clock);
                playback.pause().unwrap();
                let mut pending_output = Some(output);
                let mut returned = None;
                if publish_before_resume {
                    drop(hold);
                    returned = Some(pending_output.take().unwrap().join().unwrap());
                } else {
                    // Keep the old callback in flight beyond the new commands.
                    playback.resume().unwrap();
                    if repeated_pause {
                        playback.pause().unwrap();
                        playback.resume().unwrap();
                    }
                    drop(hold);
                }
                if publish_before_resume {
                    playback.resume().unwrap();
                    if repeated_pause {
                        playback.pause().unwrap();
                        playback.resume().unwrap();
                    }
                }
                let (mut port, report) =
                    returned.unwrap_or_else(|| pending_output.take().unwrap().join().unwrap());
                let last = initial + report.content_frames as u64;
                assert_eq!(report.source_frame_end, Some(last));
                port.quiesce();
                assert_start(&playback, &mut port, last);
                playback.join().unwrap();
            }
        }
    }
}

#[test]
fn explicit_seek_stop_and_replacement_supersede_deferred_pause_capture() {
    for command in 0..3 {
        let sandbox = Sandbox::new("pause-exact");
        let path = sandbox.paths.data_dir().join("input.wav");
        fixture(&path, 20000);
        let (mut playback, mut port) = Playback::new(small(1)).unwrap();
        playback.set_gain(1.0).unwrap();
        playback.play(&path).unwrap();
        first_content(&playback, &mut port);
        let old = playback.snapshot().generation;
        playback.pause().unwrap();
        let target = match command {
            0 => {
                playback.seek(2001).unwrap();
                playback.resume().unwrap();
                2001
            }
            1 => {
                playback.stop().unwrap();
                playback.resume().unwrap();
                0
            }
            _ => {
                playback.play(&path).unwrap();
                0
            }
        };
        // Old callback publishes after the explicit newer origin was chosen.
        playback.shared.publish_clock(old, 151);
        port.quiesce();
        assert_start(&playback, &mut port, target);
        playback.join().unwrap();
    }
}

#[test]
fn old_eof_callback_cannot_end_or_stop_new_requested_generation() {
    let sandbox = Sandbox::new("eof-generation");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 128);
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    playback.set_gain(1.0).unwrap();
    playback.play(&path).unwrap();
    port.quiesce();
    let eof = playback.shared.eof_gate.clone();
    let hold = eof.arm();
    let output = thread::spawn(move || {
        first_content_dummy(&mut port);
        port
    });
    wait_gate(&eof);
    let new = playback.seek(1).unwrap();
    drop(hold);
    let mut port = output.join().unwrap();
    assert_eq!(playback.snapshot().generation, new);
    assert_eq!(playback.snapshot().state, PlaybackState::StoppingIO);
    assert!(!playback.snapshot().output_stop_acknowledged);
    port.quiesce();
    assert_start(&playback, &mut port, 1);
    until(&playback, &mut port, |s| s.state == PlaybackState::Ended);
    assert_eq!(playback.snapshot().position_frames, 128);
    playback.join().unwrap();
}
fn first_content_dummy(port: &mut RenderPort) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut out = [0.0; 256];
        if port.render_into(&mut out).content_frames > 0 {
            return;
        }
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
}

#[test]
fn zero_content_eof_and_reused_minimum_pool_are_terminal() {
    let sandbox = Sandbox::new("zero-eof");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 0);
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    for _ in 0..8 {
        playback.play(&path).unwrap();
        until(&playback, &mut port, |s| s.worker_completed);
        assert_eq!(playback.snapshot().state, PlaybackState::Ended);
        assert_eq!(playback.snapshot().position_frames, 0);
        assert_eq!(playback.snapshot().failure, None);
    }
    playback.join().unwrap();
}

#[test]
fn worker_unwind_publishes_terminal_failure_and_rejects_commands() {
    for before_open in [true, false] {
        let sandbox = Sandbox::new("worker-unwind");
        let path = sandbox.paths.data_dir().join("input.wav");
        fixture(&path, 20000);
        let (mut playback, mut port) = Playback::new(small(1)).unwrap();
        playback
            .shared
            .panic_worker
            .store(before_open, Ordering::Release);
        playback.play(&path).unwrap();
        if !before_open {
            first_content(&playback, &mut port);
            playback.shared.panic_worker.store(true, Ordering::Release);
        }
        until(&playback, &mut port, |s| s.worker_completed);
        let snapshot = playback.snapshot();
        assert_eq!(snapshot.state, PlaybackState::Error);
        assert_eq!(snapshot.failure, Some(PlaybackFailure::WorkerPanicked));
        for result in [
            playback.pause(),
            playback.resume(),
            playback.stop(),
            playback.seek(3),
            playback.play(&path),
            playback.set_gain(0.5).map(|()| 0),
        ] {
            assert_eq!(result, Err(PlaybackError::WorkerPanicked));
        }
        assert!(playback.shared.desired.lock().unwrap().request.is_none());
        playback.request_close();
        port.quiesce();
        assert_eq!(playback.snapshot().state, PlaybackState::Closed);
        assert!(playback.snapshot().worker_completed);
        assert_eq!(playback.join(), Err(PlaybackError::WorkerPanicked));
        // Recovery is a new owned instance; no in-place decoder resurrection.
        let (mut fresh, mut output) = Playback::new(small(1)).unwrap();
        fresh.play(&path).unwrap();
        first_content(&fresh, &mut output);
        fresh.join().unwrap();
    }
}

#[test]
fn repeated_reset_service_does_not_halt_an_activated_generation() {
    let sandbox = Sandbox::new("idempotent-reset");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    playback.set_gain(1.0).unwrap();
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    let target = playback.snapshot().position_frames;
    for _ in 0..8 {
        pcm::assert_no_heap(|| port.quiesce());
    }
    assert_start(&playback, &mut port, target);
    playback.join().unwrap();
}

#[test]
fn terminal_failure_waits_for_inflight_callback_before_output_stop_ack() {
    let sandbox = Sandbox::new("failure-output-fence");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    let initial = playback.snapshot().position_frames;
    let clock = playback.shared.clock_gate.clone();
    let hold = clock.arm();
    let output = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut out = [0.0; 46];
            if port.render_into(&mut out).content_frames > 0 {
                return port;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
    });
    wait_gate(&clock);
    playback.shared.panic_worker.store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !playback.snapshot().worker_completed {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    assert_eq!(
        playback.snapshot().failure,
        Some(PlaybackFailure::WorkerPanicked)
    );
    assert!(!playback.snapshot().output_stop_acknowledged);
    drop(hold);
    let mut port = output.join().unwrap();
    assert_eq!(playback.snapshot().position_frames, initial + 23);
    assert!(!playback.snapshot().output_stop_acknowledged);
    pcm::assert_no_heap(|| port.quiesce());
    assert!(playback.snapshot().output_stop_acknowledged);
    assert_eq!(playback.join(), Err(PlaybackError::WorkerPanicked));
}

#[test]
fn continuation_selection_and_publication_exclude_intermediate_activation() {
    let sandbox = Sandbox::new("continuation-activation");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    playback.set_gain(1.0).unwrap();
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    let origin = playback.snapshot().position_frames;
    playback.pause().unwrap();
    port.quiesce();
    let shared = playback.shared.clone();
    let activation_hold = shared.activation_gate.arm();
    playback.resume().unwrap();
    port.quiesce();
    wait_gate(&shared.activation_gate);
    let position_hold = shared.position_gate.arm();
    let lock_hold = shared.activation_lock_gate.arm();
    let control = thread::spawn(move || {
        playback.pause().unwrap();
        playback
    });
    wait_gate(&shared.position_gate);
    drop(activation_hold);
    wait_gate(&shared.activation_lock_gate);
    drop(lock_hold);
    // At the actual position decision boundary, activation's lock is held by
    // control. Output keeps servicing without taking it or consuming new PCM.
    assert!(shared.desired.try_lock().is_err());
    let mut silent = [1.0; 256];
    for _ in 0..8 {
        assert_eq!(
            pcm::assert_no_heap(|| port.render_into(&mut silent)).content_frames,
            0
        );
    }
    drop(position_hold);
    let mut playback = control.join().unwrap();
    port.quiesce();
    assert_eq!(playback.snapshot().position_frames, origin);
    playback.resume().unwrap();
    port.quiesce();
    assert_start(&playback, &mut port, origin);
    playback.join().unwrap();
}

#[test]
fn recoverable_failure_before_first_clock_keeps_inflight_consumed_capture() {
    let sandbox = Sandbox::new("first-clock-source-error");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    playback.set_gain(1.0).unwrap();
    let clock = playback.shared.clock_gate.clone();
    let hold = clock.arm();
    let generation = playback.play(&path).unwrap();
    let output = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut out = [0.0; 46];
            let report = port.render_into(&mut out);
            if report.content_frames > 0 {
                return (port, report);
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
    });
    wait_gate(&clock);
    // Fault-inject the decoder's terminal Result publication boundary while
    // actual first-content consumption is in flight. PCM is not fabricated.
    playback
        .shared
        .failure(generation, PlaybackFailure::Storage);
    playback.shared.active.store(u64::MAX, Ordering::Release);
    playback.shared.state(generation, PlaybackState::Error);
    assert_eq!(playback.shared.try_clock().unwrap().0, u64::MAX);
    playback.pause().unwrap();
    playback.resume().unwrap();
    drop(hold);
    let (mut port, report) = output.join().unwrap();
    assert_eq!(report.source_frame_end, Some(23));
    port.quiesce();
    assert_start(&playback, &mut port, 23);
    assert_eq!(playback.snapshot().failure, None);
    playback.join().unwrap();
}

#[test]
fn reset_ack_crossing_continuation_read_preserves_the_final_old_clock() {
    let sandbox = Sandbox::new("capture-fence-order");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    playback.set_gain(1.0).unwrap();
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    let initial = playback.snapshot().position_frames;
    let shared = playback.shared.clone();
    let clock_hold = shared.clock_gate.arm();
    let output = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut out = [0.0; 46];
            if port.render_into(&mut out).content_frames > 0 {
                return port;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
    });
    wait_gate(&shared.clock_gate);
    let paused = playback.pause().unwrap();
    let capture_hold = shared.capture_gate.arm();
    let control = thread::spawn(move || {
        playback.resume().unwrap();
        playback
    });
    wait_gate(&shared.capture_gate);
    assert_ne!(shared.acknowledged.load(Ordering::Acquire), paused);
    drop(clock_hold);
    let mut port = output.join().unwrap();
    port.quiesce();
    assert_eq!(shared.acknowledged.load(Ordering::Acquire), paused);
    drop(capture_hold);
    let playback = control.join().unwrap();
    port.quiesce();
    assert_start(&playback, &mut port, initial + 23);
    playback.join().unwrap();
}

#[test]
fn typed_failures_do_not_leak_to_new_generation() {
    let sandbox = Sandbox::new("typed-failure");
    let invalid = sandbox.paths.data_dir().join("bad.wav");
    fs::write(&invalid, b"invalid").unwrap();
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    for (path, reason) in [
        (&invalid, PlaybackFailure::InvalidInput),
        (
            &sandbox.paths.data_dir().join("absent.wav"),
            PlaybackFailure::Storage,
        ),
    ] {
        playback.play(path).unwrap();
        until(&playback, &mut port, |s| s.worker_completed);
        assert_eq!(playback.snapshot().failure, Some(reason));
    }
    let unsupported = sandbox.paths.data_dir().join("alaw.wav");
    fixture(&unsupported, 256);
    let mut bytes = fs::read(&unsupported).unwrap();
    bytes.truncate(44 + 512);
    bytes[4..8].copy_from_slice(&(36u32 + 512).to_le_bytes());
    // PCM8 is supported by the M2s native tuple; A-law remains outside the
    // adopted integer PCM/FLAC set and exercises the same typed failure fence.
    bytes[20..22].copy_from_slice(&6u16.to_le_bytes());
    bytes[28..32].copy_from_slice(&88200u32.to_le_bytes());
    bytes[32..34].copy_from_slice(&2u16.to_le_bytes());
    bytes[34..36].copy_from_slice(&8u16.to_le_bytes());
    bytes[40..44].copy_from_slice(&512u32.to_le_bytes());
    bytes[44..].fill(128);
    fs::write(&unsupported, bytes).unwrap();
    playback.play(&unsupported).unwrap();
    until(&playback, &mut port, |s| s.worker_completed);
    assert_eq!(
        playback.snapshot().failure,
        Some(PlaybackFailure::Unsupported)
    );
    let good = sandbox.paths.data_dir().join("good.wav");
    fixture(&good, 1000);
    playback.play(&good).unwrap();
    first_content(&playback, &mut port);
    assert_eq!(playback.snapshot().failure, None);
    playback.join().unwrap();
    for (error, reason) in [
        (
            DecoderError::Unsupported("codec"),
            PlaybackFailure::Unsupported,
        ),
        (DecoderError::Limit("scan"), PlaybackFailure::Limit),
        (
            DecoderError::Native(ffmpeg_next::Error::Other { errno: 12 }),
            PlaybackFailure::Exhausted,
        ),
        (DecoderError::NativeVersion, PlaybackFailure::NativeVersion),
    ] {
        assert_eq!(PlaybackFailure::from(error), reason);
    }
}

#[test]
fn snapshot_never_combines_clock_generation_with_another_position() {
    let (playback, mut port) = Playback::new(small(1)).unwrap();
    let shared = playback.shared.clone();
    let pair = shared.clock_pair_gate.clone();
    let hold = pair.arm();
    let writer = thread::spawn(move || shared.publish_clock(1, 999));
    wait_gate(&pair);
    assert_eq!(playback.shared.try_clock(), None);
    drop(hold);
    writer.join().unwrap();
    assert_eq!(playback.shared.try_clock(), Some((1, 999)));
    port.quiesce();
    playback.join().unwrap();
}
