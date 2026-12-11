//! Retained lawful-input framing, unknown duration and extended-number gates.
use super::*;
use serde::Deserialize;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
};

fn fixture(name: &str) -> PathBuf {
    crate::test_support::fixture_path("dev/artifacts/decoder-correctness-20261011/fixtures")
        .join(name)
}
fn open(name: &str) -> Decoder {
    Decoder::open(&fixture(name), Arc::new(AtomicBool::new(false))).unwrap()
}
fn constant(decoder: &mut Decoder, target: u64, total: u64) {
    let before = decoder.work();
    decoder.seek_frame(target).unwrap();
    assert!(decoder.work().file_bytes_read - before.file_bytes_read <= MAX_SEEK_SEARCH_BYTES);
    assert!(
        decoder.work().validation_attempts - before.validation_attempts <= MAX_SEEK_PROBES as u64
    );
    let mut output = [0.0; 137];
    let count = decoder.read(&mut output).unwrap();
    assert_eq!(count as u64, (total - target).min(137));
    assert!(
        output[..count]
            .iter()
            .all(|value| *value == 1234.0 / 32768.0)
    );
    assert_eq!(decoder.position(), target + count as u64);
    if target == total {
        assert!(decoder.decoder_eof);
    }
}

#[derive(Deserialize)]
struct OracleCase {
    file: String,
    oracle: String,
    frames: u64,
    channels: u16,
    #[serde(default)]
    targets: Vec<u64>,
}
#[derive(Deserialize)]
struct OracleManifest {
    root: Option<PathBuf>,
    cases: Vec<OracleCase>,
}

#[test]
fn independent_official_and_ambiguity_full_pcm_fresh_unknown_reused_seek_eof() {
    for manifest_path in [
        "dev/target/flac-boundary-native-limitations/manifest.json",
        "dev/artifacts/decoder-correctness-20261011/reference/official-manifest.json",
    ] {
        let path = crate::test_support::fixture_path(manifest_path);
        let manifest: OracleManifest = serde_json::from_reader(File::open(&path).unwrap()).unwrap();
        let root = manifest
            .root
            .map(crate::test_support::fixture_path)
            .unwrap_or_else(|| path.parent().unwrap().to_path_buf());
        for case in manifest.cases {
            let mut decoder =
                Decoder::open(&root.join(&case.file), Arc::new(AtomicBool::new(false))).unwrap();
            let mut oracle = File::open(root.join(&case.oracle)).unwrap();
            let mut output = vec![0.0f32; 137 * usize::from(case.channels)];
            let mut expected = vec![0u8; output.len() * 4];
            if !decoder.total_frames_known() {
                decoder.seek_frame(case.frames).unwrap();
                assert_eq!(decoder.read(&mut output).unwrap(), 0);
                assert!(decoder.decoder_eof);
                assert!(!decoder.total_frames_known());
                assert_eq!(decoder.format().total_frames, 0);
                decoder.seek_frame(0).unwrap();
            }
            let mut frames = 0;
            loop {
                let count = decoder.read(&mut output).unwrap();
                if count == 0 {
                    break;
                }
                let samples = count * usize::from(case.channels);
                oracle.read_exact(&mut expected[..samples * 4]).unwrap();
                for (actual, bytes) in output[..samples].iter().zip(expected.as_chunks::<4>().0) {
                    assert_eq!(
                        actual.to_bits(),
                        u32::from_le_bytes(*bytes),
                        "{} frame{}",
                        case.file,
                        frames
                    );
                }
                frames += count as u64;
            }
            assert_eq!(frames, case.frames);
            assert!(decoder.decoder_eof);
            assert!(decoder.total_frames_known());
            assert_eq!(decoder.format().total_frames, case.frames);
            assert_eq!(oracle.read(&mut expected[..1]).unwrap(), 0);
            for target in case.targets.iter().copied().chain([
                0,
                case.frames / 2,
                case.frames - 1,
                case.frames,
                0,
            ]) {
                let before = decoder.work();
                decoder.seek_frame(target).unwrap();
                assert!(
                    decoder.work().file_bytes_read - before.file_bytes_read
                        <= MAX_SEEK_SEARCH_BYTES
                );
                assert!(
                    decoder.work().validation_attempts - before.validation_attempts
                        <= MAX_SEEK_PROBES as u64
                );
                oracle
                    .seek(SeekFrom::Start(target * u64::from(case.channels) * 4))
                    .unwrap();
                let count = decoder.read(&mut output).unwrap();
                assert_eq!(count as u64, (case.frames - target).min(137));
                let samples = count * usize::from(case.channels);
                oracle.read_exact(&mut expected[..samples * 4]).unwrap();
                for (actual, bytes) in output[..samples].iter().zip(expected.as_chunks::<4>().0) {
                    assert_eq!(
                        actual.to_bits(),
                        u32::from_le_bytes(*bytes),
                        "{} seek{}",
                        case.file,
                        target
                    );
                }
            }
        }
    }
}

#[test]
fn lawful_seven_byte_sample_numbers_known_and_unknown_bounded_late_seek() {
    let total = 32770 * 65535;
    for name in ["constant-number36.flac", "constant-number36-unknown.flac"] {
        let mut decoder = open(name);
        let known = !name.contains("unknown");
        assert_eq!(decoder.total_frames_known(), known);
        for target in [2147516415, total - 1, total, 2147516432, 0] {
            let before = decoder.work();
            constant(&mut decoder, target, total);
            let work = decoder.work();
            assert!(
                work.file_bytes_read - before.file_bytes_read
                    <= MAX_SEEK_SEARCH_BYTES + 2 * IO_BYTES as u64
            );
            assert!(
                work.validation_attempts - before.validation_attempts <= MAX_SEEK_PROBES as u64 + 4
            );
            assert_eq!(decoder.total_frames_known(), known);
        }
    }
}

#[test]
fn unknown_total_discovered_only_by_complete_origin_decode() {
    let total = 3 * 65535;
    let mut decoder = open("constant-unknown.flac");
    assert!(!decoder.total_frames_known());
    constant(&mut decoder, total, total);
    assert!(!decoder.total_frames_known());
    assert_eq!(decoder.format().total_frames, 0);
    decoder.seek_frame(0).unwrap();
    let mut output = [0.0; 137];
    let mut frames = 0;
    loop {
        let count = decoder.read(&mut output).unwrap();
        if count == 0 {
            break;
        }
        assert!(
            output[..count]
                .iter()
                .all(|value| *value == 1234.0 / 32768.0)
        );
        frames += count as u64;
    }
    assert_eq!(frames, total);
    assert!(decoder.total_frames_known());
    assert_eq!(decoder.format().total_frames, total);
    assert!(decoder.decoder_eof);
    constant(&mut decoder, total, total);
}

#[test]
fn embedded_complete_chain_and_dense_prefixes_use_physical_frames_and_exact_pcm() {
    let root = crate::test_support::fixture_path(
        "dev/artifacts/decoder-independent-review-20261011/fixtures-authentic",
    );
    for name in [
        "complete-fake-chain",
        "complete-fake-chain-unknown",
        "dense-crc-prefixes",
    ] {
        let path = root.join(format!("{name}.flac"));
        let oracle_path = root.join(format!("{name}.f32"));
        let total = 262140u64;
        for reused in [false, true] {
            let mut decoder = Decoder::open(&path, Arc::new(AtomicBool::new(false))).unwrap();
            let mut oracle = File::open(&oracle_path).unwrap();
            let mut output = [f32::NAN; 137];
            let mut expected = [0u8; 137 * 4];
            if reused {
                let mut frames = 0;
                loop {
                    let count = decoder.read(&mut output).unwrap();
                    if count == 0 {
                        break;
                    }
                    oracle.read_exact(&mut expected[..count * 4]).unwrap();
                    for (actual, bytes) in output[..count].iter().zip(expected.as_chunks::<4>().0) {
                        assert_eq!(
                            actual.to_bits(),
                            u32::from_le_bytes(*bytes),
                            "{name} full frame{frames}"
                        );
                    }
                    frames += count as u64;
                }
                assert_eq!(frames, total);
                assert!(decoder.decoder_eof);
                assert_eq!(oracle.read(&mut expected[..1]).unwrap(), 0);
                // Exactly two native validation calls per real source frame;
                // embedded CRC-zero prefixes cause no additional submissions.
                assert_eq!(decoder.work().validation_attempts, 8);
            }
            for target in [90000, 130000, 65535, 196605, total - 1, total, 0, 90000] {
                let before = decoder.work();
                decoder.seek_frame(target).unwrap();
                assert!(
                    decoder.work().file_bytes_read - before.file_bytes_read
                        <= MAX_SEEK_SEARCH_BYTES
                );
                assert!(decoder.work().validation_attempts - before.validation_attempts <= 4);
                let count = decoder.read(&mut output).unwrap();
                assert_eq!(count as u64, (total - target).min(137));
                oracle.seek(SeekFrom::Start(target * 4)).unwrap();
                oracle.read_exact(&mut expected[..count * 4]).unwrap();
                for (actual, bytes) in output[..count].iter().zip(expected.as_chunks::<4>().0) {
                    assert_eq!(
                        actual.to_bits(),
                        u32::from_le_bytes(*bytes),
                        "{name} seek{target}"
                    );
                }
                assert_eq!(decoder.position(), target + count as u64);
            }
        }
    }
}

#[test]
fn small_frames_reuse_one_encoded_window_without_per_frame_read_amplification() {
    let path = crate::test_support::fixture_path(
        "dev/artifacts/decoder-correctness-20261011/fixtures-small/small-constant.flac",
    );
    let bytes = std::fs::metadata(&path).unwrap().len();
    let mut decoder = Decoder::open(&path, Arc::new(AtomicBool::new(false))).unwrap();
    let mut output = [0.0; 137];
    let mut frames = 0;
    loop {
        let count = decoder.read(&mut output).unwrap();
        if count == 0 {
            break;
        }
        assert!(
            output[..count]
                .iter()
                .all(|value| *value == 1234.0 / 32768.0)
        );
        frames += count as u64;
    }
    assert_eq!(frames, 160000);
    assert_eq!(decoder.work().packets_read, 10000);
    assert!(decoder.work().file_bytes_read <= bytes * 2 + IO_BYTES as u64);
    assert!(decoder.work().read_calls <= 2 * bytes.div_ceil(IO_BYTES as u64) + 2);
    assert!(decoder.decoder_eof);
    println!(
        "DECODER_SMALL_WINDOW {}",
        serde_json::json!({"encoded_bytes":bytes,"work_bytes":decoder.work().file_bytes_read,"reads":decoder.work().read_calls,"packets":decoder.work().packets_read,"frames":frames,"persistent_encoded_cache_bytes":IO_BYTES})
    );
}

#[test]
fn physical_seek_prefix_budget_failure_cannot_publish_old_or_unproven_pcm() {
    let path =
        crate::test_support::fixture_path("dev/target/seek-fixtures/hour-48000-stereo16.flac");
    let mut decoder = Decoder::open(&path, Arc::new(AtomicBool::new(false))).unwrap();
    let before = decoder.work();
    let target = decoder.format().total_frames - 48001;
    // Preparation may exceed the old first-use cap. Preserve this test's
    // fail-closed budget intention at the unchanged, separate local boundary.
    decoder.native.source.local_seek_limit_override = Some(0);
    assert!(matches!(
        decoder.seek_frame(target),
        Err(DecoderError::Limit("FLAC seek total bytes"))
    ));
    let work = decoder.work();
    let delta = work.since(before);
    assert!(delta.io.local_seek.issued_bytes <= MAX_SEEK_SEARCH_BYTES);
    assert!(delta.io.preparation.completed_bytes > MAX_SEEK_SEARCH_BYTES);
    assert_eq!(delta.file_bytes_read, delta.io.total().completed_bytes);
    assert_eq!(work.frames_decoded, before.frames_decoded);
    assert_eq!(work.validation_attempts, before.validation_attempts);
    let mut output = [f32::from_bits(0x7fc00001); 274];
    let expected = output.map(f32::to_bits);
    assert!(decoder.read(&mut output).is_err());
    assert_eq!(output.map(f32::to_bits), expected);
    assert!(decoder.failed);
}

#[test]
fn physical_seek_rejects_corrupt_prefix_crc_before_returning_later_pcm() {
    let path = crate::test_support::fixture_path(
        "dev/artifacts/production-flac-correction-20261012/fixtures/prefix-crc-corrupt.flac",
    );
    let mut decoder = Decoder::open(&path, Arc::new(AtomicBool::new(false))).unwrap();
    assert!(matches!(
        decoder.seek_frame(131071),
        Err(DecoderError::Invalid("FLAC physical frame CRC16"))
    ));
    let mut output = [f32::from_bits(0x7fc00001); 137];
    let expected = output.map(f32::to_bits);
    assert!(decoder.read(&mut output).is_err());
    assert_eq!(output.map(f32::to_bits), expected);
    assert!(matches!(
        decoder.seek_frame(0),
        Err(DecoderError::Invalid("decoder failed; reopen required"))
    ));
}

#[test]
fn physical_checkpoints_reuse_only_proven_prefix_on_the_same_owner() {
    let path = crate::test_support::fixture_path(
        "dev/artifacts/production-flac-checkpoints-20261012/fixtures/checkpoint-unknown.flac",
    );
    let total = 160 * 65535u64;
    let oracle = |frame: u64| {
        (((frame * 104729 + (frame / 65521) * 15485863) % 65536) as i32 - 32768) as f32 / 32768.0
    };
    let token = Arc::new(AtomicBool::new(false));
    let mut decoder = Decoder::open(&path, token.clone()).unwrap();
    assert!(!decoder.total_frames_known());
    let mut output = [f32::NAN; 4096];
    let mut cursor = 0;
    loop {
        let count = decoder.read(&mut output).unwrap();
        if count == 0 {
            break;
        }
        for (index, value) in output[..count].iter().enumerate() {
            assert_eq!(value.to_bits(), oracle(cursor + index as u64).to_bits());
        }
        cursor += count as u64;
    }
    assert_eq!(cursor, total);
    assert_eq!(decoder.format().total_frames, total);
    assert!(decoder.total_frames_known());
    assert!(std::mem::size_of::<flac_search::Checkpoints>() <= 16 * 1024);
    for target in [total - 137, total / 2 + 19, 1, total - 1, total, 0] {
        let before = decoder.work();
        decoder.seek_frame(target).unwrap();
        let count = decoder.read(&mut output[..137]).unwrap();
        assert_eq!(count as u64, (total - target).min(137));
        for (index, value) in output[..count].iter().enumerate() {
            assert_eq!(value.to_bits(), oracle(target + index as u64).to_bits());
        }
        assert_eq!(decoder.position(), target + count as u64);
        assert!(decoder.work().file_bytes_read - before.file_bytes_read < 1024 * 1024);
    }
    // Reopening cannot inherit proof from a path or timestamp. First-use
    // preparation is charged again, with the local positioning cap retained.
    let mut fresh = Decoder::open(&path, token).unwrap();
    assert!(!fresh.total_frames_known());
    let before = fresh.work();
    fresh.seek_frame(total - 137).unwrap();
    assert_eq!(fresh.read(&mut output[..137]).unwrap(), 137);
    for (index, value) in output[..137].iter().enumerate() {
        assert_eq!(
            value.to_bits(),
            oracle(total - 137 + index as u64).to_bits()
        );
    }
    let delta = fresh.work().since(before);
    assert!(delta.io.preparation.completed_bytes > MAX_SEEK_SEARCH_BYTES);
    assert!(delta.io.local_seek.issued_bytes < 1024 * 1024);
    assert_eq!(delta.file_bytes_read, delta.io.total().completed_bytes);
    assert!(!fresh.total_frames_known());

    // Successful bounded forward traversals also extend proof. They do not
    // discover duration without continuous native origin-to-EOF decoding.
    let mut stepping = Decoder::open(&path, Arc::new(AtomicBool::new(false))).unwrap();
    for target in [3_000_000, 6_000_000, 9_000_000, total - 137, total / 2] {
        let before = stepping.work();
        stepping.seek_frame(target).unwrap();
        assert_eq!(stepping.read(&mut output[..137]).unwrap(), 137);
        for (index, value) in output[..137].iter().enumerate() {
            assert_eq!(value.to_bits(), oracle(target + index as u64).to_bits());
        }
        assert!(stepping.work().file_bytes_read - before.file_bytes_read < 8 * 1024 * 1024);
        assert!(!stepping.total_frames_known());
    }
}
