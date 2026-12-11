//! Independent valid FLAC header/blocking and exact-cursor regressions.
use super::*;
use crate::playback::{Playback, PlaybackState, RenderPort, pcm::PcmConfig};
use serde::Deserialize;
use std::{fs, path::PathBuf, thread, time::Instant};

#[derive(Deserialize)]
struct Case {
    name: String,
    file: String,
    rate: u32,
    frames: u64,
    long: bool,
    targets: Vec<u64>,
}
#[derive(Deserialize)]
struct Manifest {
    cases: Vec<Case>,
}
fn root() -> PathBuf {
    crate::test_support::fixture_path("dev/target/flac-seek-fixtures")
}
fn cases() -> Vec<Case> {
    let manifest = root().join("manifest.json");
    assert!(
        manifest.is_file(),
        "Run python dev/scripts/generate-flac-seek-fixtures.py before FLAC regressions"
    );
    serde_json::from_slice::<Manifest>(&fs::read(manifest).unwrap())
        .unwrap()
        .cases
}
fn token() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
fn oracle(frame: u64) -> f32 {
    let integer = ((frame * 104_729 + (frame / 65_521) * 15_485_863) % 65_536) as i32 - 32_768;
    integer as f32 / 32_768.0
}
fn open(case: &Case) -> Decoder {
    let path = root().join(&case.file);
    let metadata = crate::metadata::probe(&path, &token()).unwrap();
    assert_eq!(metadata.duration_frames, case.frames, "{}", case.name);
    assert_eq!(metadata.sample_rate, case.rate, "{}", case.name);
    assert_eq!(metadata.bits_per_sample, 16, "{}", case.name);
    let decoder = Decoder::open(&path, token())
        .unwrap_or_else(|error| panic!("{}: open failed: {error}", case.name));
    assert_eq!(
        decoder.format(),
        DecoderFormat {
            sample_rate: case.rate,
            channels: 1,
            bits_per_sample: 16,
            total_frames: case.frames,
        },
        "{}",
        case.name
    );
    decoder
}
fn probe(case: &Case, decoder: &mut Decoder, from: u64, count: u64) {
    let mut out = [f32::NAN; 137];
    let end = from + count.min(case.frames - from);
    let mut cursor = from;
    while cursor < end {
        let wanted = (end - cursor).min(out.len() as u64) as usize;
        let got = decoder
            .read(&mut out[..wanted])
            .unwrap_or_else(|error| panic!("{}: read at {cursor}: {error}", case.name));
        assert_eq!(got, wanted, "{}: premature EOF at {cursor}", case.name);
        for (offset, value) in out[..got].iter().enumerate() {
            assert_eq!(
                value.to_bits(),
                oracle(cursor + offset as u64).to_bits(),
                "{}: exact source frame {}",
                case.name,
                cursor + offset as u64
            );
        }
        cursor += got as u64;
    }
    assert_eq!(decoder.position(), end, "{}", case.name);
    if end == case.frames {
        assert_eq!(decoder.read(&mut out).unwrap(), 0, "{}", case.name);
        assert!(
            decoder.decoder_eof,
            "{}: actual codec EOF required",
            case.name
        );
        assert_eq!(decoder.read(&mut out).unwrap(), 0, "{}", case.name);
    }
}
fn work(after: DecoderWork, before: DecoderWork) -> DecoderWork {
    after.since(before)
}
fn bounded(case: &Case, work: DecoderWork, target: u64) {
    // Only the incompatible total first-use I/O expectation changes. Retain
    // local ceilings and every PCM/cursor/EOF/native-work assertion; the new
    // cooperative-prefix gates independently bound and account preparation.
    assert_eq!(work.file_bytes_read, work.io.total().completed_bytes);
    assert_eq!(work.read_calls, work.io.total().completed_calls);
    let local = work.io.positioning();
    assert!(
        local.issued_bytes <= 16 * 1024 * 1024,
        "{} target {target}: {work:?}",
        case.name
    );
    assert!(
        local.issued_calls <= 1024,
        "{} target {target}: {work:?}",
        case.name
    );
    let packets = if case.long { 128 } else { 16_512 };
    assert!(
        work.packets_read <= packets,
        "{} target {target}: {work:?}",
        case.name
    );
    let frames = if case.long {
        131_072 + 65_536
    } else {
        262_144 + 65_536
    };
    assert!(
        work.frames_decoded <= frames,
        "{} target {target}: {work:?}",
        case.name
    );
}
fn seek(case: &Case, decoder: &mut Decoder, target: u64, probe_frames: u64) -> DecoderWork {
    let before = decoder.work();
    decoder.seek_frame(target).unwrap_or_else(|error| {
        panic!(
            "{}: seek {target}: {error}; completed work={:?}",
            case.name,
            work(decoder.work(), before)
        )
    });
    assert_eq!(decoder.position(), target, "{}", case.name);
    probe(case, decoder, target, probe_frames);
    let measured = work(decoder.work(), before);
    bounded(case, measured, target);
    measured
}

#[test]
fn valid_flac_matrix_full_ordered_decode_fresh_and_reused_seek_actual_eof() {
    let cases = cases();
    let mut count = 0;
    let mut seeks = 0;
    for case in cases.iter().filter(|case| !case.long) {
        count += 1;
        let mut decoder = open(case);
        probe(case, &mut decoder, 0, case.frames);
        // EOF first, then backward reuse around every declared frame boundary.
        // Partial probes preserve caller-held/native partial consumption before
        // the next command, rather than always exhausting each old source.
        for &target in &case.targets {
            seek(case, &mut decoder, target, 8_193);
            seeks += 1;
        }
        for target in [case.frames, case.frames - 1, 1, case.frames / 2, 0] {
            let mut decoder = open(case);
            seek(case, &mut decoder, target, 8_193);
            seeks += 1;
        }
    }
    assert!(
        count >= 85,
        "expected the complete valid fixed/variable/rate matrix"
    );
    println!(
        "M2S_FLAC_MATRIX {}",
        serde_json::json!({
            "cases":count,"fresh_and_reused_seeks":seeks,
            "oracle":"absolute integer PCM formula; exact f32 bits; independent CRC-protected verbatim and CLI FLAC inputs",
            "coverage":"rate code0 and explicit rates; short fixed/variable blocks; full native EOF; boundary plus/minus1; backward reuse; partial consumption; no seek tables"
        })
    );
}

#[test]
fn hour_variable_flac_rate0_exact_late_seek_is_bounded_independent_of_origin() {
    let cases = cases();
    let case = cases
        .iter()
        .find(|case| case.long)
        .expect("Generate the default hour fixture; --short-only does not satisfy this regression");
    assert!(case.frames >= u64::from(case.rate) * 3600);
    let mut decoder = open(case);
    probe(case, &mut decoder, 0, 23);
    let mut observations = Vec::new();
    for &target in &case.targets {
        let started = Instant::now();
        let measured = seek(case, &mut decoder, target, 137);
        observations.push(serde_json::json!({
            "target":target,"fresh":false,"file_bytes_read":measured.file_bytes_read,
            "preparation_bytes":measured.io.preparation.completed_bytes,"retraversal_bytes":measured.io.retraversal.completed_bytes,
            "local_positioning_probe_bytes":measured.io.positioning().completed_bytes,
            "read_calls":measured.read_calls,"packets_read":measured.packets_read,
            "received_frames":measured.frames_decoded,"validation_received_frames":measured.validation_frames_decoded,"validation_native_attempts":measured.validation_attempts,"total_received_frames":measured.frames_decoded+measured.validation_frames_decoded,"elapsed_ms":started.elapsed().as_secs_f64()*1000.0
        }));
    }
    for target in [
        case.frames,
        case.frames - 1,
        case.frames - 65_537,
        case.frames / 2 + 1,
        1,
    ] {
        let mut decoder = open(case);
        let started = Instant::now();
        let measured = seek(case, &mut decoder, target, 137);
        observations.push(serde_json::json!({
            "target":target,"fresh":true,"file_bytes_read":measured.file_bytes_read,
            "preparation_bytes":measured.io.preparation.completed_bytes,"retraversal_bytes":measured.io.retraversal.completed_bytes,
            "local_positioning_probe_bytes":measured.io.positioning().completed_bytes,
            "read_calls":measured.read_calls,"packets_read":measured.packets_read,
            "received_frames":measured.frames_decoded,"validation_received_frames":measured.validation_frames_decoded,"validation_native_attempts":measured.validation_attempts,"total_received_frames":measured.frames_decoded+measured.validation_frames_decoded,"elapsed_ms":started.elapsed().as_secs_f64()*1000.0
        }));
    }
    println!(
        "M2S_FLAC_VARIABLE_HOUR {}",
        serde_json::json!({
            "frames":case.frames,"rate":case.rate,"observations":observations,
            "scope":"deterministic varied-block mono hour source; exact137-frame probes and actual tail EOF, not full hour PCM playback; warm uncontrolled host; no device/sustained/low-spec claim"
        })
    );
}

fn first(playback: &Playback, port: &mut RenderPort, target: u64) {
    let start = Instant::now();
    let mut out = [f32::NAN; 1];
    loop {
        let report = crate::playback::pcm::assert_no_heap(|| port.render_into(&mut out));
        if report.content_frames == 1 {
            assert_eq!(report.source_frame_end, Some(target + 1));
            assert_eq!(out[0].to_bits(), oracle(target).to_bits());
            return;
        }
        assert_ne!(
            playback.snapshot().state,
            PlaybackState::Error,
            "{:?}",
            playback.snapshot()
        );
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            playback.snapshot()
        );
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn ordinary_short_flac_pause_release_and_resume_preserve_exact_consumed_frame() {
    for frames in [16, 257, 4096] {
        let cases = cases();
        let case = cases
            .iter()
            .find(|case| case.name == format!("cli-44100-{frames}"))
            .unwrap();
        let (mut playback, mut port) = Playback::new(PcmConfig {
            sample_rate: case.rate,
            channels: 1,
            block_frames: 128,
            lookahead_ms: 50,
            frame_cap: 256,
            byte_cap: 1024,
        })
        .unwrap();
        playback.set_gain(1.0).unwrap();
        playback.play(&root().join(&case.file)).unwrap();
        first(&playback, &mut port, 0);
        playback.pause().unwrap();
        port.quiesce();
        assert!(playback.snapshot().output_stop_acknowledged);
        let started = Instant::now();
        let mut out = [f32::NAN; 1];
        while !playback.snapshot().worker_completed {
            assert_eq!(port.render_into(&mut out).content_frames, 0);
            assert!(started.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(playback.snapshot().state, PlaybackState::Paused);
        assert_eq!(playback.snapshot().position_frames, 1);
        playback.resume().unwrap();
        port.quiesce();
        first(&playback, &mut port, 1);
        playback.join().unwrap();
    }
}

#[test]
fn received_native_frames_count_even_when_frame_validation_rejects_them() {
    let cases = cases();
    let case = cases
        .iter()
        .find(|case| case.name == "fixed-44100-rate0-many")
        .unwrap();
    let mut decoder = open(case);
    // Seek positioning retains a validated successor packet. Its queued
    // delivery uses ordinary native send/receive, not saved full-trial PCM.
    decoder.seek_frame(0).unwrap();
    probe(case, &mut decoder, 0, 4096);
    assert!(decoder.flac_queued.is_some());
    let rejected = reject_discontinuous_frame(&mut decoder);
    assert_eq!(rejected.frames_decoded, 4096);
    assert_eq!(rejected.validation_frames_decoded, 0);
    assert_eq!(rejected.validation_attempts, 0);
    assert_eq!(rejected.reused_frames, 0);
    assert_eq!(rejected.packets_read, 0); // Already counted when lookahead read it.
    assert_eq!(rejected.io.total().issued_bytes, 0);
    println!("FLAC_QUEUED_REJECTION {rejected:?}");
}

#[test]
fn full_trial_pcm_reuse_counts_only_successfully_admitted_frames() {
    let cases = cases();
    let case = cases
        .iter()
        .find(|case| case.name == "fixed-44100-rate0-many")
        .unwrap();
    let mut decoder = open(case);
    probe(case, &mut decoder, 0, 4096);
    let before = decoder.work();
    // Independent nonconstant PCM and exact position establish successful
    // delivery, not merely a nonzero work counter from a trial receive.
    probe(case, &mut decoder, 4096, 4096);
    let accepted = decoder.work().since(before);
    assert_eq!(accepted.frames_decoded, 0);
    assert_eq!(accepted.validation_frames_decoded, 4096);
    assert_eq!(accepted.validation_attempts, 2);
    assert_eq!(accepted.reused_frames, 4096);
    assert_eq!(accepted.packets_read, 1);
    // Reused frames are a subset of validation work, not another receive.
    assert_eq!(
        accepted.frames_decoded + accepted.validation_frames_decoded,
        4096
    );
    println!("FLAC_ACCEPTED_REUSE {accepted:?}");

    let rejected = reject_discontinuous_frame(&mut decoder);
    assert_eq!(rejected.frames_decoded, 0);
    assert_eq!(rejected.validation_frames_decoded, 4096);
    assert_eq!(rejected.validation_attempts, 2);
    assert_eq!(rejected.reused_frames, 0);
    assert_eq!(rejected.packets_read, 1);
    assert_eq!(
        rejected.frames_decoded + rejected.validation_frames_decoded,
        4096
    );
    println!("FLAC_FULL_TRIAL_REJECTION {rejected:?}");
}

fn reject_discontinuous_frame(decoder: &mut Decoder) -> DecoderWork {
    let before = decoder.work();
    let position = decoder.position();
    let decoded = decoder.decoded_frames;
    // Mutate only this test owner's expected cursor. Both receive paths must
    // finish native PCM work but reject continuity before copying any output.
    decoder.decoded_frames += 1;
    let mut output = [2.0; 17];
    let result = decoder.read(&mut output);
    assert!(
        matches!(
            result,
            Err(DecoderError::Invalid(
                "discontinuous source sample timestamp"
            ))
        ),
        "{result:?}"
    );
    assert_eq!(output, [2.0; 17]);
    assert_eq!(decoder.position(), position);
    assert_eq!(decoder.decoded_frames, decoded + 1);
    assert!(decoder.failed);
    assert_eq!(decoder.frame.samples(), 0);
    assert_eq!(decoder.flac_saved.as_ref().unwrap().samples(), 0);
    let after = decoder.work();
    assert!(matches!(
        decoder.read(&mut output),
        Err(DecoderError::Invalid("decoder failed; reopen required"))
    ));
    assert!(matches!(
        decoder.seek_frame(0),
        Err(DecoderError::Invalid("decoder failed; reopen required"))
    ));
    assert_eq!(output, [2.0; 17]);
    assert_eq!(decoder.position(), position);
    assert_eq!(decoder.work(), after); // Sticky failure issues no further I/O/native work.
    after.since(before)
}
