//! Independent absolute-sample oracles over retained hour-scale inputs.
use super::*;
use crate::playback::{Playback, PlaybackState, RenderPort, pcm::PcmConfig};
use std::{path::PathBuf, thread, time::Instant};

const RATE: u32 = 48_000;
const TOTAL: u64 = 172_800_000;
const LATE: u64 = TOTAL - 48_001;
// Local positioning/probe ceilings, independent of target position. Approved
// prefix preparation/retraversal is separately accounted in cumulative totals;
// see dev/artifacts/production-flac-independent-review-20261012/DECISION.md.
const MAX_READ_BYTES: u64 = 8 * 1024 * 1024;
const MAX_DECODE_FRAMES: u64 = 131_072 + 65_536;

fn path(extension: &str) -> PathBuf {
    let path = crate::test_support::fixture_path("dev/target/seek-fixtures")
        .join(format!("hour-48000-stereo16.{extension}"));
    assert!(
        path.is_file(),
        "Generate retained deterministic seek inputs with dev/scripts/generate-seek-fixtures.ps1"
    );
    path
}
fn cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
fn oracle(frame: u64, channel: usize) -> f32 {
    let value = match channel {
        0 => (frame * 73 + (frame / 60_001) * 211) % 60_001,
        1 => (frame * 53 + (frame / 65_521) * 307 + 17_011) % 60_001,
        _ => unreachable!(),
    };
    (value as i32 - 30_000) as f32 / 32_768.0
}
fn delta(after: DecoderWork, before: DecoderWork) -> DecoderWork {
    after.since(before)
}
fn assert_work(work: DecoderWork, target: u64) {
    assert_eq!(work.file_bytes_read, work.io.total().completed_bytes);
    assert_eq!(work.read_calls, work.io.total().completed_calls);
    let local = work.io.positioning();
    assert!(
        local.issued_bytes <= MAX_READ_BYTES,
        "target={target}: {work:?}"
    );
    assert!(local.issued_calls <= 512, "target={target}: {work:?}");
    assert!(work.packets_read <= 64, "target={target}: {work:?}");
    assert!(
        work.frames_decoded <= MAX_DECODE_FRAMES,
        "target={target}: {work:?}"
    );
}
fn probe(decoder: &mut Decoder, from: u64, frames: u64) {
    // Odd caller blocks cross native packet boundaries and leave partial
    // consumption, so subsequent seek cannot rely on exhausting old PCM.
    let mut out = [f32::NAN; 274];
    let mut cursor = from;
    let end = from + frames.min(TOTAL - from);
    while cursor < end {
        let wanted = (end - cursor).min(137) as usize;
        let count = decoder.read(&mut out[..wanted * 2]).unwrap();
        assert_eq!(count, wanted, "unexpected EOF at source frame {cursor}");
        for frame in 0..count {
            for channel in 0..2 {
                assert_eq!(
                    out[frame * 2 + channel].to_bits(),
                    oracle(cursor + frame as u64, channel).to_bits(),
                    "absolute source frame={}, channel={channel}",
                    cursor + frame as u64
                );
            }
        }
        cursor += count as u64;
    }
    assert_eq!(decoder.position(), end);
    if end == TOTAL {
        assert_eq!(decoder.read(&mut out).unwrap(), 0);
        assert!(decoder.decoder_eof, "actual codec EOF required");
        assert_eq!(decoder.read(&mut out).unwrap(), 0);
    }
}
fn open(extension: &str) -> Decoder {
    let decoder = Decoder::open(&path(extension), cancel()).unwrap();
    assert_eq!(
        decoder.format(),
        DecoderFormat {
            sample_rate: RATE,
            channels: 2,
            bits_per_sample: 16,
            total_frames: TOTAL
        }
    );
    decoder
}

#[test]
fn hour_scale_reused_forward_backward_partial_and_eof_seeks_are_exact_and_bounded() {
    for extension in ["wav", "flac"] {
        let mut decoder = open(extension);
        probe(&mut decoder, 0, 23);
        for target in [
            LATE,
            1,
            48_001,
            TOTAL / 2 + 17,
            TOTAL - 5_003,
            TOTAL,
            4_095,
            4_096,
            4_097,
            TOTAL - 1,
            0,
            LATE + 19,
            97,
            TOTAL,
            1,
        ] {
            let before = decoder.work();
            decoder.seek_frame(target).unwrap();
            assert_eq!(decoder.position(), target);
            probe(
                &mut decoder,
                target,
                if target == TOTAL - 5_003 {
                    5_003
                } else {
                    4_103
                },
            );
            assert_work(delta(decoder.work(), before), target);
            if extension == "flac" {
                let work = delta(decoder.work(), before);
                println!(
                    "FLAC_HOUR_RESEEK_IO {}",
                    serde_json::json!({
                        "target":target,"cumulative_delta_bytes":work.file_bytes_read,
                        "preparation_bytes":work.io.preparation.completed_bytes,
                        "retraversal_bytes":work.io.retraversal.completed_bytes,
                        "local_seek_bytes":work.io.local_seek.completed_bytes,
                        "probe_playback_bytes":work.io.playback.completed_bytes,
                        "issued_bytes":work.io.total().issued_bytes,"completed_bytes":work.io.total().completed_bytes
                    })
                );
            }
        }
    }
}

#[test]
fn hour_scale_fresh_late_seek_and_reopen_after_eof_are_exact_and_bounded() {
    for extension in ["wav", "flac"] {
        for target in [LATE, TOTAL - 1, TOTAL, TOTAL / 2 + 17, 0] {
            let mut decoder = open(extension);
            let before = decoder.work();
            decoder.seek_frame(target).unwrap();
            probe(&mut decoder, target, 4_103);
            assert_work(delta(decoder.work(), before), target);
            if extension == "flac" {
                let work = delta(decoder.work(), before);
                println!(
                    "FLAC_HOUR_FRESH_IO {}",
                    serde_json::json!({
                        "target":target,"cumulative_delta_bytes":work.file_bytes_read,
                        "preparation_bytes":work.io.preparation.completed_bytes,
                        "retraversal_bytes":work.io.retraversal.completed_bytes,
                        "local_seek_bytes":work.io.local_seek.completed_bytes,
                        "probe_playback_bytes":work.io.playback.completed_bytes,
                        "issued_bytes":work.io.total().issued_bytes,"completed_bytes":work.io.total().completed_bytes
                    })
                );
            }
        }
    }
}

#[test]
fn hour_scale_active_seek_read_cancels_and_joins_owning_decoder() {
    use crate::playback::test_hooks::Gate;
    for extension in ["wav", "flac"] {
        for target in [TOTAL / 2 + 17, LATE] {
            let cancel = cancel();
            let mut decoder = Decoder::open(&path(extension), cancel.clone()).unwrap();
            let before = decoder.work();
            let gate = Arc::new(Gate::default());
            let hold = gate.arm();
            decoder.native.source.seek_read_gate = Some(gate.clone());
            let worker = thread::spawn(move || {
                let result = decoder.seek_frame(target);
                let work = delta(decoder.work(), before);
                drop(decoder);
                (result, work)
            });
            let deadline = Instant::now() + Duration::from_secs(10);
            while !gate.reached.load(Ordering::Acquire) {
                assert!(
                    Instant::now() < deadline,
                    "seek did not invoke an owning payload read"
                );
                thread::yield_now();
            }
            // Barrier is at the first owning seek payload read (native AVIO
            // for WAV, envelope window for FLAC), before its kernel read.
            // Pending-kernel CancelIoEx evidence is a
            // distinct existing reader test, not inferred from this barrier.
            let started = Instant::now();
            cancel.store(true, Ordering::Release);
            drop(hold);
            let (result, work) = worker.join().unwrap();
            assert!(matches!(result, Err(DecoderError::Canceled)), "{result:?}");
            assert_work(work, target);
            println!(
                "M2S_SEEK_CANCEL {}",
                serde_json::json!({
                    "format":extension,"target_frame":target,"active_owning_payload_read":true,
                    "cancel_request_through_owner_drop_and_join_ms":started.elapsed().as_secs_f64()*1000.0,
                    "file_bytes_read":work.file_bytes_read,"read_calls":work.read_calls,
                    "packets_read":work.packets_read,"frames_decoded":work.frames_decoded,"validation_received_frames":work.validation_frames_decoded,"validation_native_attempts":work.validation_attempts,"total_received_frames":work.frames_decoded+work.validation_frames_decoded,
                    "scope":"per-instance scheduling barrier at owning seek payload read before kernel read; owner canceled, dropped and joined; driver-stalled completion is not established"
                })
            );
        }
    }
}

fn configuration() -> PcmConfig {
    PcmConfig {
        sample_rate: RATE,
        channels: 2,
        block_frames: 128,
        lookahead_ms: 50,
        frame_cap: 256,
        byte_cap: 2048,
    }
}
fn first_content(playback: &Playback, port: &mut RenderPort, target: u64, frames: usize) -> u64 {
    let start = Instant::now();
    let mut out = [f32::NAN; 256];
    loop {
        let report =
            crate::playback::pcm::assert_no_heap(|| port.render_into(&mut out[..frames * 2]));
        if report.content_frames != 0 {
            assert_eq!(
                report.source_frame_end,
                Some(target + report.content_frames as u64)
            );
            for frame in 0..report.content_frames {
                for channel in 0..2 {
                    assert_eq!(
                        out[frame * 2 + channel],
                        oracle(target + frame as u64, channel)
                    );
                }
            }
            return report.source_frame_end.unwrap();
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            playback.snapshot()
        );
        thread::sleep(Duration::from_millis(1));
    }
}
fn wait_stopped(playback: &Playback, port: &mut RenderPort) {
    let start = Instant::now();
    while !playback.snapshot().worker_completed {
        let report = port.render_into(&mut [0.0; 256]);
        assert_eq!(report.content_frames, 0);
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            playback.snapshot()
        );
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn hour_scale_late_pause_resume_coalesced_seek_and_stop_preserve_exact_origin() {
    for extension in ["wav", "flac"] {
        #[cfg(windows)]
        let resources_before = process_sample();
        let (mut playback, mut port) = Playback::new(configuration()).unwrap();
        playback.set_gain(1.0).unwrap();
        playback.play(&path(extension)).unwrap();
        first_content(&playback, &mut port, 0, 23);
        let late_seek_started = Instant::now();
        playback.seek(LATE).unwrap();
        port.quiesce();
        let consumed = first_content(&playback, &mut port, LATE, 23);
        let late_seek_ms = late_seek_started.elapsed().as_secs_f64() * 1000.0;
        let pause_started = Instant::now();
        playback.pause().unwrap();
        port.quiesce();
        let pause_ack_ms = pause_started.elapsed().as_secs_f64() * 1000.0;
        wait_stopped(&playback, &mut port);
        let pause_worker_ms = pause_started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(playback.snapshot().state, PlaybackState::Paused);
        assert_eq!(playback.snapshot().position_frames, consumed);
        let resume_started = Instant::now();
        playback.resume().unwrap();
        port.quiesce();
        first_content(&playback, &mut port, consumed, 23);
        let resume_ms = resume_started.elapsed().as_secs_f64() * 1000.0;
        // Public command cancellation/coalescence while old PCM is partially
        // consumed. Scheduling-barrier permutations stay in transition_tests.
        let coalesced_started = Instant::now();
        for target in [LATE - 1_000, 4_097, LATE + 1_337, TOTAL / 2, LATE + 19] {
            playback.seek(target).unwrap();
        }
        port.quiesce();
        assert!(playback.snapshot().output_stop_acknowledged);
        first_content(&playback, &mut port, LATE + 19, 128);
        let coalesced_ms = coalesced_started.elapsed().as_secs_f64() * 1000.0;
        let stop_started = Instant::now();
        playback.stop().unwrap();
        port.quiesce();
        assert!(playback.snapshot().output_stop_acknowledged);
        let stop_ack_ms = stop_started.elapsed().as_secs_f64() * 1000.0;
        wait_stopped(&playback, &mut port);
        let stop_worker_ms = stop_started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(playback.snapshot().position_frames, 0);
        playback.join().unwrap();
        let stop_join_ms = stop_started.elapsed().as_secs_f64() * 1000.0;
        drop(port);
        println!(
            "M2S_RESUME {}",
            serde_json::json!({
                "format":extension,"target_frame":LATE,"consumed_pause_origin":consumed,
                "late_seek_command_to_first_23_exact_content_ms":late_seek_ms,
                "pause_command_to_output_reset_ack_ms":pause_ack_ms,
                "pause_command_to_worker_completion_ms":pause_worker_ms,
                "resume_command_to_first_23_exact_content_ms":resume_ms,
                "five_coalesced_commands_to_first_128_final_origin_content_ms":coalesced_ms,
                "stop_command_to_output_reset_ack_ms":stop_ack_ms,
                "stop_command_to_worker_completion_ms":stop_worker_ms,
                "stop_command_through_close_join_ms":stop_join_ms,
                "pool_frames":256,"pool_pcm_bytes":2048,
                "scope":"headless public controller; warm uncontrolled host; partial source consumption; output acknowledgment, worker completion and final join separate; no device deadline claim"
            })
        );
        #[cfg(windows)]
        println!(
            "M2S_RESUME_RESOURCE {}",
            serde_json::json!({
                "format":extension,"before":resources_before,"after_join":process_sample(),
                "tuple":"Private Bytes, Working Set, process handles, process CPU ticks100ns"
            })
        );
    }
}

#[cfg(windows)]
fn process_sample() -> (usize, usize, u32, u64) {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::{GetCurrentProcess, GetProcessHandleCount, GetProcessTimes},
    };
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
    let ticks = |value: windows_sys::Win32::Foundation::FILETIME| {
        (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
    };
    (
        counters.PrivateUsage,
        counters.WorkingSetSize,
        handles,
        ticks(kernel) + ticks(user),
    )
}
#[cfg(windows)]
#[test]
#[ignore = "hour-input component diagnostic; no device or resource acceptance"]
fn hour_scale_seek_work_diagnostic() {
    let before = process_sample();
    let mut observations = Vec::new();
    for extension in ["wav", "flac"] {
        let source_bytes = std::fs::metadata(path(extension)).unwrap().len();
        for fresh in [false, true] {
            let mut decoder = open(extension);
            let opened_work = decoder.work();
            for repeat in 0..5 {
                for target in [48_001, TOTAL / 2 + 17, LATE, TOTAL] {
                    if fresh {
                        decoder = open(extension);
                    }
                    let work_before = decoder.work();
                    let started = Instant::now();
                    decoder.seek_frame(target).unwrap();
                    probe(&mut decoder, target, 137);
                    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
                    let work = delta(decoder.work(), work_before);
                    assert_work(work, target);
                    observations.push(serde_json::json!({
                        "format":extension,"source_bytes":source_bytes,"fresh":fresh,"repeat":repeat,
                        "target_frame":target,"first_content_frames":137u64.min(TOTAL-target),
                        "endpoint":"seek_frame call through 137 exact first source frames; EOF through actual codec drain",
                        "elapsed_ms":elapsed_ms,"file_bytes_read":work.file_bytes_read,"read_calls":work.read_calls,
                        "packets_read":work.packets_read,"frames_decoded":work.frames_decoded,"validation_received_frames":work.validation_frames_decoded,"validation_native_attempts":work.validation_attempts,"total_received_frames":work.frames_decoded+work.validation_frames_decoded,
                        "opened_work":{"file_bytes_read":opened_work.file_bytes_read,"read_calls":opened_work.read_calls,
                            "packets_read":opened_work.packets_read,"frames_decoded":opened_work.frames_decoded,"validation_received_frames":opened_work.validation_frames_decoded,"validation_native_attempts":opened_work.validation_attempts,"total_received_frames":opened_work.frames_decoded+opened_work.validation_frames_decoded},
                        "private_workingset_handles_cpu_ticks":process_sample()
                    }));
                }
            }
        }
    }
    let after = process_sample();
    assert_eq!(
        before.2, after.2,
        "all owning decoder file/event handles released"
    );
    println!(
        "M2S_SEEK {}",
        serde_json::json!({
            "observations":observations,"before":before,"after":after,
            "sample_rate":RATE,"source_frames":TOTAL,"source_seconds":3600,
            "build_context":{"debug_assertions":cfg!(debug_assertions),"basis":"rustc cfg(debug_assertions); Cargo profile name and optimization level are not inferred"},
            "work_limits":{"file_bytes_read":MAX_READ_BYTES,"read_calls":512,"packets_read":64,"frames_decoded":MAX_DECODE_FRAMES},
            "scope":"Component; absolute binary-exact stereo16 oracle; warm uncontrolled host cache; whole-process memory/CPU; no output device, sustained or low-spec acceptance; opening/header admission excluded from seek delta"
        })
    );
}
