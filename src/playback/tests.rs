use super::*;
use crate::test_support::Sandbox;
use std::{fs, time::Instant};
#[path = "diagnostic_tests.rs"]
mod diagnostics;
#[path = "publication_tests.rs"]
mod publication;
#[path = "transition_tests.rs"]
mod transitions;
fn config() -> PcmConfig {
    PcmConfig {
        sample_rate: 44100,
        channels: 2,
        block_frames: 128,
        lookahead_ms: 50,
        frame_cap: 2048,
        byte_cap: 16384,
    }
}
fn sample(frame: u64, channel: usize) -> f32 {
    ((frame as i32 * 37 + channel as i32 * 101) % 30001 - 15000) as f32 / 32768.0
}
fn fixture(path: &Path, frames: u32) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + frames * 4).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&44100u32.to_le_bytes());
    bytes.extend_from_slice(&176400u32.to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(frames * 4).to_le_bytes());
    for frame in 0..frames {
        for channel in 0..2 {
            let value = (i64::from(frame) * 37 + channel * 101) % 30001 - 15000;
            bytes.extend_from_slice(&(value as i16).to_le_bytes());
        }
    }
    fs::write(path, bytes).unwrap();
}
fn until(playback: &Playback, port: &mut RenderPort, mut predicate: impl FnMut(Snapshot) -> bool) {
    let start = Instant::now();
    let mut out = [0.0; 256];
    loop {
        port.render_into(&mut out);
        if predicate(playback.snapshot()) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            playback.snapshot()
        );
        thread::sleep(Duration::from_millis(1));
    }
}
fn first_content(playback: &Playback, port: &mut RenderPort) -> ([f32; 256], RenderReport) {
    let start = Instant::now();
    loop {
        let mut out = [0.0; 256];
        let report = pcm::assert_no_heap(|| port.render_into(&mut out));
        if report.content_frames > 0 {
            return (out, report);
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            playback.snapshot()
        );
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn actual_decode_seek_pause_resume_stop_and_consumed_clock() {
    let sandbox = Sandbox::new("playback");
    let path = sandbox.paths.data_dir().join("oracle-日本語.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(config()).unwrap();
    playback.set_gain(0.5).unwrap();
    playback.play(&path).unwrap();
    let (out, report) = first_content(&playback, &mut port);
    for frame in 0..report.content_frames {
        for channel in 0..2 {
            assert_eq!(
                out[frame * 2 + channel],
                sample(frame as u64, channel) * 0.5
            );
        }
    }
    assert_eq!(
        playback.snapshot().position_frames,
        report.content_frames as u64
    );
    // Decode-ahead is bounded; it cannot advance this output-owned clock.
    thread::sleep(Duration::from_millis(30));
    assert_eq!(
        playback.snapshot().position_frames,
        report.content_frames as u64
    );
    let seek = playback.seek(3001).unwrap();
    port.quiesce();
    assert!(playback.snapshot().output_stop_acknowledged);
    let (out, report) = first_content(&playback, &mut port);
    assert_eq!(playback.snapshot().generation, seek);
    for frame in 0..report.content_frames {
        assert_eq!(out[frame * 2], sample(3001 + frame as u64, 0) * 0.5);
    }
    let paused_position = playback.snapshot().position_frames;
    playback.pause().unwrap();
    port.quiesce();
    until(&playback, &mut port, |s| s.worker_completed);
    assert_eq!(playback.snapshot().state, PlaybackState::Paused);
    assert_eq!(playback.snapshot().position_frames, paused_position);
    playback.resume().unwrap();
    port.quiesce();
    let (out, _) = first_content(&playback, &mut port);
    assert_eq!(out[0], sample(paused_position, 0) * 0.5);
    playback.stop().unwrap();
    port.quiesce();
    until(&playback, &mut port, |s| s.worker_completed);
    assert_eq!(playback.snapshot().position_frames, 0);
    let mut out = [1.0; 256];
    assert_eq!(port.render_into(&mut out).content_frames, 0);
    assert!(out.iter().all(|v| *v == 0.0));
    playback.join().unwrap();
}
#[test]
fn rapid_requests_coalesce_and_old_pcm_never_follows_ack() {
    let sandbox = Sandbox::new("coalesced");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(config()).unwrap();
    playback.set_gain(1.0).unwrap();
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    for target in 1000..1100 {
        playback.seek(target).unwrap();
    }
    port.quiesce();
    let (out, _) = first_content(&playback, &mut port);
    assert_eq!(out[0], sample(1099, 0));
    playback.join().unwrap();
}
#[test]
fn eof_counts_actual_content_and_silence_does_not_advance() {
    let sandbox = Sandbox::new("eof");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 521);
    let (mut playback, mut port) = Playback::new(config()).unwrap();
    playback.play(&path).unwrap();
    let start = Instant::now();
    let mut total = 0;
    let mut out = [0.0; 146];
    loop {
        total += port.render_into(&mut out).content_frames;
        if playback.snapshot().state == PlaybackState::Ended {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(total, 521);
    assert_eq!(playback.snapshot().position_frames, 521);
    for _ in 0..10 {
        port.render_into(&mut out);
    }
    assert_eq!(playback.snapshot().position_frames, 521);
    playback.join().unwrap();
}
#[test]
fn incompatible_format_and_invalid_source_fail_visibly() {
    let sandbox = Sandbox::new("mismatch");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 512);
    let mut cfg = config();
    cfg.sample_rate = 48000;
    let (mut playback, mut port) = Playback::new(cfg).unwrap();
    playback.play(&path).unwrap();
    until(&playback, &mut port, |s| s.worker_completed);
    assert!(playback.snapshot().format_mismatch);
    assert_eq!(playback.snapshot().state, PlaybackState::Error);
    let bad = sandbox.paths.data_dir().join("bad.wav");
    fs::write(&bad, b"invalid").unwrap();
    playback.play(&bad).unwrap();
    until(&playback, &mut port, |s| s.worker_completed);
    assert!(playback.snapshot().source_failed);
    assert!(!playback.snapshot().format_mismatch);
    playback.join().unwrap();
}
#[test]
fn stopped_full_pool_close_and_gain_validation() {
    let sandbox = Sandbox::new("close-full");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(config()).unwrap();
    assert_eq!(playback.resume(), Err(PlaybackError::NoTrack));
    assert_eq!(playback.set_gain(f32::NAN), Err(PlaybackError::InvalidGain));
    assert_eq!(playback.set_gain(1.1), Err(PlaybackError::InvalidGain));
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    thread::sleep(Duration::from_millis(30));
    playback.request_close();
    port.quiesce();
    playback.join().unwrap();
}
#[test]
fn seek_at_eof_completes_without_first_content() {
    let sandbox = Sandbox::new("seek-eof");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 521);
    let (mut playback, mut port) = Playback::new(config()).unwrap();
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    playback.seek(521).unwrap();
    port.quiesce();
    until(&playback, &mut port, |s| s.state == PlaybackState::Ended);
    assert_eq!(playback.snapshot().position_frames, 521);
    playback.join().unwrap();
}
#[test]
fn output_ack_precedes_stalled_owner_completion_and_only_latest_request_survives() {
    let sandbox = Sandbox::new("held-owner");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(config()).unwrap();
    playback.shared.hold_worker.store(true, Ordering::Release);
    struct Release(Arc<Shared>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.hold_worker.store(false, Ordering::Release);
            self.0.wake.notify_one();
        }
    }
    let release = Release(playback.shared.clone());
    playback.play(&path).unwrap();
    port.quiesce();
    let start = Instant::now();
    while !playback.shared.worker_held.load(Ordering::Acquire) {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
    playback.stop().unwrap();
    assert!(!playback.snapshot().output_stop_acknowledged);
    port.quiesce();
    assert!(playback.snapshot().output_stop_acknowledged);
    assert!(!playback.snapshot().worker_completed);
    for target in 1000..1100 {
        playback.seek(target).unwrap();
    }
    port.quiesce();
    assert!(playback.snapshot().output_stop_acknowledged);
    assert!(!playback.snapshot().worker_completed);
    {
        let desired = playback.shared.desired.lock().unwrap();
        assert_eq!(
            desired.request.as_ref().unwrap().position,
            Position::Exact(1099)
        );
    }
    drop(release);
    playback.set_gain(1.0).unwrap();
    let (out, _) = first_content(&playback, &mut port);
    assert_eq!(out[0], sample(1099, 0));
    playback.join().unwrap();
}
#[test]
fn close_requires_new_output_ack_and_marks_final_completion() {
    let sandbox = Sandbox::new("close-ack");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(config()).unwrap();
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    let generation = playback.snapshot().generation;
    assert!(!playback.snapshot().output_stop_acknowledged);
    playback.request_close();
    assert_eq!(playback.snapshot().generation, generation + 1);
    assert!(!playback.snapshot().output_stop_acknowledged);
    port.quiesce();
    assert!(playback.snapshot().output_stop_acknowledged);
    let start = Instant::now();
    while playback.snapshot().state != PlaybackState::Closed {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
    assert!(playback.snapshot().worker_completed);
    assert_eq!(playback.stop(), Err(PlaybackError::Closed));
    playback.join().unwrap();
}
#[test]
fn repeated_seek_and_track_replace_preserve_first_new_sample() {
    let sandbox = Sandbox::new("repeated-seek");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let other = sandbox.paths.data_dir().join("other.wav");
    let mut bytes = fs::read(&path).unwrap();
    for chunk in bytes[44..].as_chunks_mut::<2>().0 {
        let value = i16::from_le_bytes(*chunk);
        chunk.copy_from_slice(&(-value).to_le_bytes());
    }
    fs::write(&other, bytes).unwrap();
    let (mut playback, mut port) = Playback::new(config()).unwrap();
    playback.set_gain(1.0).unwrap();
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    for target in (333..733).step_by(20) {
        playback.seek(target).unwrap();
        port.quiesce();
        let (out, _) = first_content(&playback, &mut port);
        assert_eq!(out[0], sample(target, 0));
    }
    playback.play(&other).unwrap();
    port.quiesce();
    let (out, _) = first_content(&playback, &mut port);
    assert_eq!(out[0], -sample(0, 0));
    playback.join().unwrap();
}
#[test]
fn pause_ack_includes_last_completed_old_generation_clock() {
    let sandbox = Sandbox::new("pause-final-clock");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(config()).unwrap();
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    let old = playback.snapshot().generation;
    let last = playback.snapshot().position_frames + 23;
    playback.pause().unwrap();
    // Inject the exact race boundary: the prior output callback publishes its
    // final consumed clock after Pause but before the owner acknowledges reset.
    playback.shared.publish_clock(old, last);
    port.quiesce();
    assert_eq!(playback.snapshot().position_frames, last);
    playback.seek(2001).unwrap();
    port.quiesce();
    assert_eq!(playback.snapshot().position_frames, 2001);
    playback.join().unwrap();
}
