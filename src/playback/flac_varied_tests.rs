//! Exact independent varied-format FLAC regressions for review R4/R5/R6.
use super::*;
use crate::playback::{Playback, PlaybackState, RenderPort, pcm::PcmConfig};
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    thread,
};

#[derive(Clone, Deserialize)]
struct Case {
    name: String,
    file: String,
    oracle: String,
    bits: u16,
    channels: u16,
    rate: u32,
    frames: u64,
    targets: Vec<u64>,
    valid: bool,
}
#[derive(Deserialize)]
struct Manifest {
    cases: Vec<Case>,
}
fn root() -> PathBuf {
    crate::test_support::fixture_path("dev/target/flac-varied-fixtures")
}
fn cases() -> Vec<Case> {
    let path = root().join("manifest.json");
    assert!(
        path.is_file(),
        "Run python dev/scripts/generate-flac-varied-fixtures.py first"
    );
    serde_json::from_slice::<Manifest>(&fs::read(path).unwrap())
        .unwrap()
        .cases
}
fn case(name: &str) -> Case {
    cases().into_iter().find(|case| case.name == name).unwrap()
}
fn token() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
fn open(case: &Case) -> Decoder {
    let path = root().join(&case.file);
    let metadata = crate::metadata::probe(&path, &token()).unwrap();
    assert_eq!(
        (
            metadata.duration_frames,
            metadata.sample_rate,
            metadata.channels,
            metadata.bits_per_sample
        ),
        (case.frames, case.rate, case.channels, case.bits),
        "{}",
        case.name
    );
    let decoder = Decoder::open(&path, token()).unwrap();
    assert_eq!(
        decoder.format(),
        DecoderFormat {
            sample_rate: case.rate,
            channels: case.channels,
            bits_per_sample: case.bits,
            total_frames: case.frames
        },
        "{}",
        case.name
    );
    decoder
}
fn expected(case: &Case, frame: u64, count: usize) -> Vec<u8> {
    let mut source = File::open(root().join(&case.oracle)).unwrap();
    source
        .seek(SeekFrom::Start(frame * u64::from(case.channels) * 4))
        .unwrap();
    let mut bytes = vec![0; count * usize::from(case.channels) * 4];
    source.read_exact(&mut bytes).unwrap();
    bytes
}
fn probe(case: &Case, decoder: &mut Decoder, from: u64, count: u64) {
    let channels = usize::from(case.channels);
    let mut actual = vec![f32::NAN; 137 * channels];
    let mut oracle = File::open(root().join(&case.oracle)).unwrap();
    oracle
        .seek(SeekFrom::Start(from * channels as u64 * 4))
        .unwrap();
    let mut bytes = vec![0; actual.len() * 4];
    let end = from + count.min(case.frames - from);
    let mut cursor = from;
    while cursor < end {
        let want = (end - cursor).min(137) as usize;
        let got = decoder
            .read(&mut actual[..want * channels])
            .unwrap_or_else(|error| panic!("{} read at {cursor}: {error}", case.name));
        assert_eq!(got, want, "{} early EOF at{cursor}", case.name);
        oracle.read_exact(&mut bytes[..got * channels * 4]).unwrap();
        for (index, sample) in actual[..got * channels].iter().enumerate() {
            let bit_pattern =
                u32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap());
            assert_eq!(
                sample.to_bits(),
                bit_pattern,
                "{} exact frame{} channel{}",
                case.name,
                cursor + (index / channels) as u64,
                index % channels
            );
        }
        cursor += got as u64;
        assert_eq!(decoder.position(), cursor, "{}", case.name);
    }
    if end == case.frames {
        assert_eq!(decoder.read(&mut actual).unwrap(), 0, "{}", case.name);
        assert!(
            decoder.decoder_eof,
            "{} actual native EOF required",
            case.name
        );
        assert_eq!(
            decoder.read(&mut actual).unwrap(),
            0,
            "{} repeated EOF",
            case.name
        );
    }
}
fn delta(after: DecoderWork, before: DecoderWork) -> DecoderWork {
    after.since(before)
}
fn bounded(case: &Case, target: u64, work: DecoderWork) {
    assert!(
        work.file_bytes_read <= 16 * 1024 * 1024,
        "{} target{target}: {work:?}",
        case.name
    );
    assert!(
        work.read_calls <= 1024,
        "{} target{target}: {work:?}",
        case.name
    );
    assert!(
        work.frames_decoded <= 196_608,
        "{} target{target}: {work:?}",
        case.name
    );
}
fn seek(case: &Case, decoder: &mut Decoder, target: u64) -> DecoderWork {
    let before = decoder.work();
    decoder.seek_frame(target).unwrap_or_else(|error| {
        panic!(
            "{} seek{target}: {error}; {:?}",
            case.name,
            delta(decoder.work(), before)
        )
    });
    assert_eq!(decoder.position(), target, "{}", case.name);
    let work = delta(decoder.work(), before);
    bounded(case, target, work);
    // Observe first output and partial frame consumption independently of the
    // seek-only budget. Full-stream decode necessarily has a different scope.
    probe(case, decoder, target, 8_193);
    work
}

#[test]
fn varied_flac_full_oracle_fresh_reused_boundaries_origin_tail_and_actual_eof() {
    let mut count = 0;
    let mut seeks = 0;
    let mut maximum = DecoderWork::default();
    for case in cases().into_iter().filter(|case| case.valid) {
        count += 1;
        let mut decoder = open(&case);
        probe(&case, &mut decoder, 0, case.frames);
        for &target in &case.targets {
            let work = seek(&case, &mut decoder, target);
            maximum.file_bytes_read = maximum.file_bytes_read.max(work.file_bytes_read);
            maximum.read_calls = maximum.read_calls.max(work.read_calls);
            maximum.frames_decoded = maximum.frames_decoded.max(work.frames_decoded);
            maximum.validation_frames_decoded = maximum
                .validation_frames_decoded
                .max(work.validation_frames_decoded);
            maximum.validation_attempts = maximum.validation_attempts.max(work.validation_attempts);
            seeks += 1;
        }
        for target in [
            0,
            1,
            case.frames / 2,
            case.frames - 17,
            case.frames - 1,
            case.frames,
        ] {
            let mut decoder = open(&case);
            seek(&case, &mut decoder, target);
            seeks += 1;
        }
    }
    assert_eq!(count, 31);
    println!(
        "M2S_FLAC_VARIED {}",
        serde_json::json!({"valid_cases":count,"fresh_reused_seeks":seeks,
        "maximum_seek_bytes":maximum.file_bytes_read,"maximum_seek_reads":maximum.read_calls,
        "maximum_seek_received_frames":maximum.frames_decoded,
        "maximum_validation_received_frames":maximum.validation_frames_decoded,
        "maximum_validation_native_attempts":maximum.validation_attempts,
        "oracle":"Independent retained/generated interleaved f32 bits, bounded137-frame reads; actual native EOF"})
    );
}

#[test]
fn exact_r4_r5_fresh_reproductions_and_reused_origin_do_not_exhaust_limits() {
    let mut observations = Vec::new();
    for (name, targets) in [
        (
            "variable-16-2-48000",
            vec![107_279, 107_280, 107_281, 41_744, 1],
        ),
        ("variable-24-2-96000", vec![0, 1, 160_928, 107_279, 321_857]),
        ("variable-24-6-192000", vec![0, 1, 321_857]),
        ("variable-32-8-44100", vec![0, 1, 160_928, 321_857]),
        ("fixed-24-6-192000", vec![0, 1, 135_176]),
        ("fixed-32-8-44100", vec![249_855, 249_856, 249_857]),
    ] {
        let case = case(name);
        for target in targets {
            let mut decoder = open(&case);
            let work = seek(&case, &mut decoder, target);
            // The first post-seek output was compared before any reuse.
            for reused in [case.frames, 0, 1, case.frames - 1, 0] {
                seek(&case, &mut decoder, reused);
            }
            observations.push(serde_json::json!({"name":name,"fresh_target":target,
                "bytes":work.file_bytes_read,"reads":work.read_calls,"packets":work.packets_read,
                "received_frames":work.frames_decoded,"validation_received_frames":work.validation_frames_decoded,"validation_native_attempts":work.validation_attempts,"total_received_frames":work.frames_decoded+work.validation_frames_decoded}));
        }
    }
    println!(
        "M2S_FLAC_R4_R5 {}",
        serde_json::json!({"observations":observations})
    );
}

#[test]
fn r6_duplicate_local_anchor_cannot_return_successful_mispositioned_pcm() {
    let case = case("malformed-gap");
    for target in [12_288, 16_384, 16_385] {
        for reused in [false, true] {
            let mut decoder = open(&case);
            if reused {
                probe(&case, &mut decoder, 0, 137);
            }
            let before = decoder.work();
            let result = decoder.seek_frame(target);
            if result.is_ok() {
                let mut out = [f32::NAN; 1];
                let read = decoder.read(&mut out);
                // Successful wrong PCM cannot be repaired by a later rejection.
                if matches!(read, Ok(count) if count > 0) {
                    let bytes = expected(&case, target, 1);
                    panic!(
                        "R6 target{target}: seek succeeded and returned {read:?}; first actual{:08x} expected{:08x}",
                        out[0].to_bits(),
                        u32::from_le_bytes(bytes.try_into().unwrap())
                    );
                }
                assert!(
                    read.is_err(),
                    "R6 target{target} unexpectedly claimed clean EOF"
                );
            }
            bounded(&case, target, delta(decoder.work(), before));
        }
    }
    // Normal full playback remains a separate malformed-source rejection.
    let mut decoder = open(&case);
    let mut output = [f32::NAN; 137];
    loop {
        match decoder.read(&mut output) {
            Err(_) => break,
            Ok(0) => panic!("Malformed source reached clean EOF"),
            Ok(_) => {}
        }
    }
}

#[test]
fn varied_multichannel_seek_cancellation_retains_owner_until_join() {
    use crate::playback::test_hooks::Gate;
    for name in ["variable-24-6-192000", "variable-32-8-44100"] {
        let case = case(name);
        for target in [1, case.frames / 2, case.frames - 1] {
            let cancel = token();
            let mut decoder = Decoder::open(&root().join(&case.file), cancel.clone()).unwrap();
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
            let started = Instant::now();
            while !gate.reached.load(Ordering::Acquire) {
                if started.elapsed() >= Duration::from_secs(10) || worker.is_finished() {
                    break;
                }
                thread::yield_now();
            }
            let reached = gate.reached.load(Ordering::Acquire);
            cancel.store(true, Ordering::Release);
            drop(hold);
            let (result, work) = worker.join().unwrap();
            assert!(
                reached,
                "{name}: no active read callback, completed{result:?}"
            );
            assert!(
                matches!(result, Err(DecoderError::Canceled)),
                "{name}:{result:?}"
            );
            bounded(&case, target, work);
        }
    }
}

fn first(case: &Case, playback: &Playback, port: &mut RenderPort, target: u64) {
    let mut output = vec![f32::NAN; usize::from(case.channels)];
    let bytes = expected(case, target, 1);
    let started = Instant::now();
    loop {
        let report = crate::playback::pcm::assert_no_heap(|| port.render_into(&mut output));
        if report.content_frames == 1 {
            assert_eq!(report.source_frame_end, Some(target + 1));
            for (channel, sample) in output.iter().enumerate() {
                assert_eq!(
                    sample.to_bits(),
                    u32::from_le_bytes(bytes[channel * 4..channel * 4 + 4].try_into().unwrap()),
                    "{} resume frame{target} channel{channel}",
                    case.name
                );
            }
            return;
        }
        assert_ne!(
            playback.snapshot().state,
            PlaybackState::Error,
            "{:?}",
            playback.snapshot()
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            playback.snapshot()
        );
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn six_channel_public_pause_resume_returns_exact_first_and_late_consumed_frame() {
    let case = case("variable-24-6-192000");
    for origin in [0, case.frames / 2 + 17, case.frames - 19] {
        let (mut playback, mut port) = Playback::new(PcmConfig {
            sample_rate: case.rate,
            channels: usize::from(case.channels),
            block_frames: 128,
            lookahead_ms: 50,
            frame_cap: 256,
            byte_cap: 6 * 256 * 4,
        })
        .unwrap();
        playback.set_gain(1.0).unwrap();
        playback.play(&root().join(&case.file)).unwrap();
        if origin != 0 {
            playback.seek(origin).unwrap();
            port.quiesce();
        }
        first(&case, &playback, &mut port, origin);
        playback.pause().unwrap();
        port.quiesce();
        let started = Instant::now();
        let mut out = vec![0.0; usize::from(case.channels)];
        while !playback.snapshot().worker_completed {
            assert_eq!(port.render_into(&mut out).content_frames, 0);
            assert!(started.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(playback.snapshot().state, PlaybackState::Paused);
        assert_eq!(playback.snapshot().position_frames, origin + 1);
        assert!(playback.snapshot().output_stop_acknowledged);
        playback.resume().unwrap();
        port.quiesce();
        first(&case, &playback, &mut port, origin + 1);
        playback.join().unwrap();
    }
}

#[cfg(windows)]
fn process_sample() -> (usize, usize, u32, u64, usize, usize) {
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
        counters.PeakPagefileUsage,
        counters.PeakWorkingSetSize,
    )
}

#[test]
#[cfg(windows)]
#[ignore = "fresh-process varied FLAC resource observation; no native allocation peak or sustained acceptance"]
fn varied_multichannel_resource_diagnostic() {
    let start = Instant::now();
    let mut records = Vec::with_capacity(4);
    for name in [
        "variable-24-6-192000",
        "variable-32-8-44100",
        "fixed-24-6-192000",
        "fixed-32-8-44100",
    ] {
        let case = case(name);
        let mut reused = open(&case);
        for target in [0, case.frames / 2, case.frames - 1] {
            seek(&case, &mut reused, target);
        }
        let before = process_sample();
        let mut checkpoints = Vec::with_capacity(7);
        checkpoints.push(serde_json::json!({"cycle":0,"sample":before}));
        let mut observations = Vec::with_capacity(30);
        let case_start = Instant::now();
        let mut max_current_packet = 0;
        let mut max_queued_packet = 0;
        let mut max_frame_samples = 0;
        for cycle in 0..30 {
            let target = [
                0,
                1,
                case.frames / 2,
                case.frames - 17,
                case.frames - 1,
                case.frames,
            ][cycle % 6];
            // Rotate owner mode each six-target sweep so every target is
            // observed through both a fresh owner and a reused owner.
            let fresh = (cycle / 6) % 2 == 0;
            let mut new_owner = fresh.then(|| open(&case));
            let owner = new_owner.as_mut().unwrap_or(&mut reused);
            let before_work = owner.work();
            let seek_start = Instant::now();
            owner.seek_frame(target).unwrap();
            let seek_ms = seek_start.elapsed().as_secs_f64() * 1000.0;
            let seek_work = delta(owner.work(), before_work);
            bounded(&case, target, seek_work);
            max_current_packet = max_current_packet.max(owner.packet.size());
            max_queued_packet =
                max_queued_packet.max(owner.flac_queued.as_ref().map_or(0, ffmpeg::Packet::size));
            max_frame_samples = max_frame_samples.max(owner.frame.samples());
            assert!(owner.packet.size() <= MAX_PACKET_BYTES);
            assert!(
                owner
                    .flac_queued
                    .as_ref()
                    .is_none_or(|packet| packet.size() <= MAX_PACKET_BYTES)
            );
            assert!(owner.frame.samples() <= MAX_FRAME_FRAMES);
            probe(&case, owner, target, 137);
            let complete_work = delta(owner.work(), before_work);
            observations.push(serde_json::json!({"cycle":cycle+1,"fresh_owner":fresh,"target_frame":target,
                "seek_ms":seek_ms,"seek_work":{"bytes":seek_work.file_bytes_read,"reads":seek_work.read_calls,
                    "packets":seek_work.packets_read,"received_frames":seek_work.frames_decoded,"validation_received_frames":seek_work.validation_frames_decoded,"validation_native_attempts":seek_work.validation_attempts,"total_received_frames":seek_work.frames_decoded+seek_work.validation_frames_decoded},
                "seek_plus_exact137_probe_work":{"bytes":complete_work.file_bytes_read,"reads":complete_work.read_calls,
                    "packets":complete_work.packets_read,"received_frames":complete_work.frames_decoded,"validation_received_frames":complete_work.validation_frames_decoded,"validation_native_attempts":complete_work.validation_attempts,"total_received_frames":complete_work.frames_decoded+complete_work.validation_frames_decoded}}));
            drop(new_owner);
            if (cycle + 1) % 5 == 0 {
                checkpoints.push(serde_json::json!({"cycle":cycle+1,"sample":process_sample()}));
            }
        }
        let after = process_sample();
        assert_eq!(before.2, after.2, "{name}: fresh owner handles must retire");
        drop(reused);
        let after_drop = process_sample();
        records.push(serde_json::json!({"name":name,"rate":case.rate,"channels":case.channels,"bits":case.bits,
            "source_frames":case.frames,"cycles":30,"elapsed_ms":case_start.elapsed().as_secs_f64()*1000.0,
            "process_cpu_ms":(after.3-before.3) as f64/10000.0,"checkpoints":checkpoints,"after":after,"after_owner_drop":after_drop,
            "observed_held_payloads":{"current_packet_bytes":max_current_packet,"queued_packet_bytes":max_queued_packet,
                "received_frame_samples":max_frame_samples},"observations":observations}));
    }
    println!(
        "M2S_FLAC_VARIED_MEMORY {}",
        serde_json::json!({"cases":records,"elapsed_ms":start.elapsed().as_secs_f64()*1000.0,
        "build_context":{"debug_assertions":cfg!(debug_assertions),"basis":"rustc cfg(debug_assertions); Cargo profile name and optimization level are not inferred"},
        "resource_sample_columns":["private_bytes","working_set_bytes","handles","process_cpu_100ns","lifetime_peak_commit","lifetime_peak_working_set"],
        "logical_rust_ownership":{"current_packets":1,"queued_flac_packets":1,"received_frames":1,
            "each_packet_payload_cap":MAX_PACKET_BYTES,"received_frame_payload_cap":MAX_FRAME_BYTES,
            "avio_buffer_bytes":IO_BYTES,"seek_stack_window_bytes":IO_BYTES,"oracle_chunk_frames":137,"maximum_oracle_channels":8},
        "scope":"Fresh test process; warm uncontrolled host; exact seek plus bounded137-frame oracle; logical Rust ownership is separate from native parser/FIFO/codec allocations and whole-process lifetime peaks; no trimming, device, low-spec or sustained acceptance"})
    );
}
