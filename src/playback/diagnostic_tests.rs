use super::*;
use std::time::Instant;
#[cfg(windows)]
#[test]
#[ignore = "short whole-process headless diagnostic; no device/performance acceptance"]
fn headless_resource_diagnostic() {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::{GetCurrentProcess, GetProcessHandleCount, GetProcessTimes},
    };
    fn sample() -> (usize, usize, u32, u64) {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let mut handles = 0;
        let mut creation = Default::default();
        let mut exit = Default::default();
        let mut kernel = windows_sys::Win32::Foundation::FILETIME::default();
        let mut user = windows_sys::Win32::Foundation::FILETIME::default();
        unsafe {
            assert_ne!(
                K32GetProcessMemoryInfo(
                    GetCurrentProcess(),
                    (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                    counters.cb
                ),
                0
            );
            assert_ne!(GetProcessHandleCount(GetCurrentProcess(), &mut handles), 0);
            assert_ne!(
                GetProcessTimes(
                    GetCurrentProcess(),
                    &mut creation,
                    &mut exit,
                    &mut kernel,
                    &mut user
                ),
                0
            );
        }
        let ticks = |v: windows_sys::Win32::Foundation::FILETIME| {
            (u64::from(v.dwHighDateTime) << 32) | u64::from(v.dwLowDateTime)
        };
        (
            counters.PrivateUsage,
            counters.WorkingSetSize,
            handles,
            ticks(kernel) + ticks(user),
        )
    }
    let sandbox = Sandbox::new("playback-resource");
    let path = sandbox.paths.data_dir().join("generated.wav");
    fixture(&path, 20000);
    let (mut playback, mut port) = Playback::new(config()).unwrap();
    playback.play(&path).unwrap();
    first_content(&playback, &mut port);
    playback.stop().unwrap();
    port.quiesce();
    until(&playback, &mut port, |s| s.worker_completed);
    let limits = port.consumer.limits();
    let before = sample();
    let mut checkpoints = vec![before];
    let mut seeks = Vec::with_capacity(100);
    let mut stops = Vec::with_capacity(100);
    let start = Instant::now();
    let mut old_content_after_ack = 0;
    for index in 0..100 {
        let target = 1000 + index * 71;
        let seek_start = Instant::now();
        playback.seek(target).unwrap();
        port.quiesce();
        let (_, report) = first_content(&playback, &mut port);
        assert_eq!(
            report.source_frame_end,
            Some(target + report.content_frames as u64)
        );
        seeks.push(seek_start.elapsed().as_secs_f64() * 1000.0);
        let stop_start = Instant::now();
        playback.stop().unwrap();
        port.quiesce();
        assert!(playback.snapshot().output_stop_acknowledged);
        stops.push(stop_start.elapsed().as_secs_f64() * 1000.0);
        let mut out = [0.0; 256];
        for _ in 0..16 {
            old_content_after_ack +=
                pcm::assert_no_heap(|| port.render_into(&mut out)).content_frames;
        }
        until(&playback, &mut port, |s| s.worker_completed);
        if (index + 1) % 25 == 0 {
            checkpoints.push(sample());
        }
    }
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    let after = sample();
    playback.join().unwrap();
    drop(port);
    let joined = sample();
    assert_eq!(
        before.2, after.2,
        "decoder file/event handles must return at stop completion"
    );
    assert_eq!(old_content_after_ack, 0);
    seeks.sort_by(f64::total_cmp);
    stops.sort_by(f64::total_cmp);
    println!(
        "M2A_HEADLESS {}",
        serde_json::json!({"cycles":100,"elapsed_ms":elapsed,"process_cpu_ms":(after.3-before.3) as f64/10000.0,"cpu_denominator":"one core = 100%; whole test process","seek_command_to_first_new_content_ms":{"median":seeks[49],"p95":seeks[94],"max":seeks[99],"samples":100},"active_stop_to_output_reset_ack_ms":{"median":stops[49],"p95":stops[94],"max":stops[99],"samples":100},"old_content_after_ack":old_content_after_ack,"private_workingset_handles_cpu_ticks":checkpoints,"after_join":joined,"pool_frames":limits.capacity_frames,"pool_pcm_bytes":limits.pcm_bytes,"pool_ring_slot_bytes":limits.ring_slot_bytes,"build_context":{"debug_assertions":cfg!(debug_assertions),"basis":"rustc cfg(debug_assertions); Cargo profile name and optimization level are not inferred"},"scope":"generated WAV stereo16/44100; native-format headless output copy, warm uncontrolled host; no WASAPI/device latency, low-spec, sustained or total native allocation guarantee; test allocator forwards System"})
    );
}
