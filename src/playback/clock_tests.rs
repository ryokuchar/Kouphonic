use super::*;
#[cfg(windows)]
use std::{os::windows::io::AsRawHandle, sync::mpsc};

fn wait_for_clock_deferral(shared: &Shared) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !shared.clock_waiting.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "worker did not defer unavailable clock"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

fn content_23(port: &mut RenderPort) -> RenderReport {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut out = [0.0; 46];
        let report = pcm::assert_no_heap(|| port.render_into(&mut out));
        if report.content_frames > 0 {
            return report;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(windows)]
#[test]
fn suspended_real_writer_keeps_controls_prompt_idle_and_resume_exact() {
    for blocks in [1, 2] {
        for primed in [false, true] {
            let sandbox = Sandbox::new("bounded-clock-suspension");
            let path = sandbox.paths.data_dir().join("input.wav");
            fixture(&path, 20000);
            let (mut playback, mut port) = Playback::new(small(blocks)).unwrap();
            playback.set_gain(1.0).unwrap();
            playback.play(&path).unwrap();
            if primed {
                first_content(&playback, &mut port);
            }
            let initial = playback.snapshot().position_frames;
            let shared = playback.shared.clone();
            let content_hold = shared.clock_gate.arm();
            let output = thread::spawn(move || {
                let report = content_23(&mut port);
                (port, report)
            });
            wait_gate(&shared.clock_gate);
            let pair_hold = shared.clock_pair_gate.arm();
            drop(content_hold);
            wait_gate(&shared.clock_pair_gate);
            assert_eq!(shared.try_clock(), None);
            let (done_tx, done_rx) = mpsc::sync_channel(1);
            let (release_tx, release_rx) = mpsc::sync_channel(1);
            let control = thread::spawn(move || {
                let start = Instant::now();
                for _ in 0..512 {
                    let snapshot = playback.snapshot();
                    assert!(!snapshot.clock_available);
                    assert_eq!(snapshot.position_frames, initial);
                }
                playback.pause().unwrap();
                playback.resume().unwrap();
                playback.pause().unwrap();
                playback.resume().unwrap();
                let snapshot = playback.snapshot();
                assert!(!snapshot.clock_available);
                assert_eq!(snapshot.position_frames, initial);
                done_tx.send(start.elapsed()).unwrap();
                // Block the test thread after return, rather than spin while
                // observing CPU. This channel is test-only and bounded to one.
                release_rx.recv().unwrap();
                playback
            });
            let returned = done_rx.recv_timeout(Duration::from_secs(1)).ok();
            let mutex_available = shared.desired.try_lock().is_ok();
            let before = crate::platform::thread_cpu_ticks(control.as_raw_handle()).unwrap();
            let start = Instant::now();
            thread::sleep(Duration::from_millis(200));
            let after = crate::platform::thread_cpu_ticks(control.as_raw_handle()).unwrap();
            let cpu_ms = (after - before) as f64 / 10000.0;
            let total_cpu_ms = after as f64 / 10000.0;
            let wall_ms = start.elapsed().as_secs_f64() * 1000.0;
            // Release/join every owned thread before reporting an assertion.
            drop(pair_hold);
            let (mut port, report) = output.join().unwrap();
            release_tx.send(()).unwrap();
            let playback = control.join().unwrap();
            println!(
                "M2A_BOUNDED_CLOCK blocks={blocks} primed={primed} commands_ms={:?} observation_wall_ms={wall_ms:.4} control_interval_cpu_ms={cpu_ms:.4} control_total_cpu_ms={total_cpu_ms:.4} desired_mutex_available={mutex_available}",
                returned.map(|time| time.as_secs_f64() * 1000.0)
            );
            assert!(
                returned.is_some(),
                "control did not return with writer suspended"
            );
            assert!(mutex_available, "clock read retained the control mutex");
            // Allow two coarse Windows CPU quanta; this excludes the reproduced
            // ~200ms busy core without pretending to be a product CPU budget.
            assert!(cpu_ms <= 31.25 && total_cpu_ms <= 31.25);
            assert_eq!(report.content_frames, 23);
            assert_eq!(report.source_frame_end, Some(initial + 23));
            port.quiesce();
            assert_start(&playback, &mut port, initial + 23);
            playback.join().unwrap();
        }
    }
}

#[test]
fn post_fence_unavailable_clock_keeps_capture_and_latest_request_pending() {
    for interrupted in [false, true] {
        let sandbox = Sandbox::new("clock-deferral");
        let path = sandbox.paths.data_dir().join("input.wav");
        fixture(&path, 20000);
        let (mut playback, mut port) = Playback::new(small(1)).unwrap();
        playback.set_gain(1.0).unwrap();
        playback.play(&path).unwrap();
        first_content(&playback, &mut port);
        let initial = playback.snapshot().position_frames;
        let generation = playback.snapshot().generation;
        assert_eq!(content_23(&mut port).source_frame_end, Some(initial + 23));
        // Simulate bounded-reader failure even after a real reset fence. This
        // probes defensive admission, not an old callback after acknowledgment.
        playback
            .shared
            .force_clock_unavailable
            .store(true, Ordering::Release);
        playback.pause().unwrap();
        playback.resume().unwrap();
        port.quiesce();
        wait_for_clock_deferral(&playback.shared);
        {
            let desired = playback.shared.desired.lock().unwrap();
            assert!(
                matches!(desired.position, Position::Consumed { generation: captured, .. } if captured == generation)
            );
            assert!(desired.request.is_some());
            assert_eq!(desired.last_clock, (generation, initial));
        }
        let snapshot = playback.snapshot();
        assert!(!snapshot.clock_available);
        assert_eq!(snapshot.position_frames, initial);
        assert!(!snapshot.worker_completed);
        let mut silent = [1.0; 256];
        for _ in 0..8 {
            assert_eq!(
                pcm::assert_no_heap(|| port.render_into(&mut silent)).content_frames,
                0
            );
        }
        let target = if interrupted {
            playback.seek(1001).unwrap();
            port.quiesce();
            1001
        } else {
            initial + 23
        };
        playback
            .shared
            .force_clock_unavailable
            .store(false, Ordering::Release);
        playback.shared.wake.notify_one();
        assert_start(&playback, &mut port, target);
        playback.join().unwrap();
    }
}

#[test]
fn unavailable_clock_admission_releases_mutex_and_close_wakes_worker() {
    let sandbox = Sandbox::new("clock-close");
    let path = sandbox.paths.data_dir().join("input.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(small(1)).unwrap();
    playback
        .shared
        .force_clock_unavailable
        .store(true, Ordering::Release);
    playback.play(&path).unwrap();
    port.quiesce();
    wait_for_clock_deferral(&playback.shared);
    assert!(playback.shared.desired.lock().unwrap().request.is_some());
    playback.stop().unwrap();
    port.quiesce();
    assert!(playback.snapshot().output_stop_acknowledged);
    playback.request_close();
    port.quiesce();
    until(&playback, &mut port, |snapshot| {
        snapshot.state == PlaybackState::Closed
    });
    assert!(playback.snapshot().worker_completed);
    playback.join().unwrap();
}
