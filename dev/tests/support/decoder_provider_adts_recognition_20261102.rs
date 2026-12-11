// SPDX-License-Identifier: GPL-3.0-only
// Actual public recognition and original physical FileSource reads, no native admission.
use super::*;
use std::io::Write;
struct Fixture(std::path::PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}
fn file(bytes: &[u8]) -> (Fixture, IdentifiedSource) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let executable = std::env::current_exe().unwrap();
    let path = executable.parent().unwrap().join(format!(
        "d12-recognition-{}-{}.data",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    f.write_all(bytes).unwrap();
    f.sync_all().unwrap();
    drop(f);
    let source = import_source::identify(&path).unwrap();
    (Fixture(path), source)
}
fn tagged(version: u8, body: u32, audio: &[u8]) -> Vec<u8> {
    let mut h = [b'I', b'D', b'3', version, 0, 0, 0, 0, 0, 0];
    for i in 0..4 {
        h[9 - i] = ((body >> (i * 7)) & 127) as u8;
    }
    let mut out = h.to_vec();
    out.resize(10 + body as usize, 0);
    out.extend(audio);
    out
}
#[test]
fn d12_recognition_exact_ten_plus_seven_tag_reads_and_short_raw_observations() {
    let mut audio = vec![0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc];
    audio.resize(11, 0);
    for version in [2, 3, 4] {
        for body in [0, 1, 262144, 262145] {
            let bytes = tagged(version, body, &audio);
            let (_file, source) = file(&bytes);
            D12_RECOGNITION_READS.with(|r| r.borrow_mut().clear());
            let inspected = inspect(source, Default::default()).unwrap();
            assert_eq!(
                inspected.availability(),
                Availability::PendingOptionalFfmpeg(OptionalFormat::AdtsAac)
            );
            let observed = inspected.adts_origin.unwrap();
            assert!(matches!(
                observed,
                decode::source_envelope::Observation::Id3Adts { .. }
            ));
            assert_eq!(observed.view().audio_start(), u64::from(body) + 10);
            assert_eq!(observed.view().logical_length(), 11);
            assert_eq!(
                D12_RECOGNITION_READS.with(|r| r.borrow().clone()),
                vec![(0, 10), (u64::from(body) + 10, 7)]
            );
        }
    }
    for length in [7, 8, 9] {
        let (_file, source) = file(&audio[..length]);
        D12_RECOGNITION_READS.with(|r| r.borrow_mut().clear());
        let inspected = inspect(source, Default::default()).unwrap();
        assert!(matches!(
            inspected.adts_origin,
            Some(decode::source_envelope::Observation::RawAdts { .. })
        ));
        assert_eq!(
            D12_RECOGNITION_READS.with(|r| r.borrow().clone()),
            vec![(0, length)]
        );
    }
    println!(
        "D12_REAL_HOST_RECOGNITION tagged=12 short_raw=3 exact_tag_actual_read_bytes=17 opaque_body_reads=0 no_forced_ten_byte_short_raw_read=true"
    );
}
#[test]
fn d12_recognition_preserves_real_id3_mp3_and_terminal_error_classes() {
    let path=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/crc-witness-isolated-r1/fixtures/44100-j-cbr-12289.mp3");
    let mp3 = std::fs::read(path).unwrap();
    for version in [2, 3, 4] {
        for body in [0, 262145] {
            let bytes = tagged(version, body, &mp3);
            let (_file, source) = file(&bytes);
            let inspected = inspect(source, Default::default()).unwrap();
            assert_eq!(inspected.availability(), Availability::Symphonia);
            assert!(inspected.adts_origin.is_none());
            assert_eq!(
                inspected.technical().unwrap().stream.container,
                decode::Container::Mp3
            );
        }
    }
    let audio = [0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc];
    for mode in 0..6 {
        let mut bytes = tagged(4, 0, &audio);
        let expected = match mode {
            0 => {
                bytes[3] = 5;
                Cause::Unsupported
            }
            1 => {
                // Compatible revisions 0..=254 are accepted; FF is reserved.
                bytes[4] = 255;
                Cause::Unsupported
            }
            2 => {
                bytes[6] = 128;
                Cause::Unsupported
            }
            3 => {
                bytes[5] = 1;
                Cause::Malformed
            }
            4 => {
                // v2.4 supports footers, but these bytes contain none.
                bytes[5] = 0x10;
                Cause::Malformed
            }
            _ => {
                bytes.truncate(9);
                Cause::Malformed
            }
        };
        let (_file, source) = file(&bytes);
        let error = match inspect(source, Default::default()) {
            Err(error) => error,
            Ok(_) => panic!("Terminal malformed/profile envelope must not fall back: mode {mode}"),
        };
        assert_eq!(error.diagnostic.cause, expected, "mode {mode}");
        assert_eq!(
            error.fault,
            match expected {
                Cause::Unsupported => transport::SourceFault::Unsupported,
                Cause::Malformed => transport::SourceFault::Malformed,
                _ => unreachable!(),
            },
            "mode {mode}"
        );
    }
}

#[test]
fn d12_recognition_compatible_revisions_preserve_original_envelope_and_reads() {
    let audio = [0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc, 0, 0, 0, 0];
    for version in [2, 3, 4] {
        let frame: &[u8] = if version == 2 {
            b"TT2\0\0\x02\0A"
        } else {
            b"TIT2\0\0\0\x02\0\0\0A"
        };
        for revision in [0, 1, 73, 254] {
            let mut bytes = tagged(version, frame.len() as u32, &audio);
            bytes[4] = revision;
            bytes[10..10 + frame.len()].copy_from_slice(frame);
            let (_file, source) = file(&bytes);
            D12_RECOGNITION_READS.with(|r| r.borrow_mut().clear());
            let inspected = inspect(source, Default::default()).unwrap();
            assert_eq!(
                inspected.availability(),
                Availability::PendingOptionalFfmpeg(OptionalFormat::AdtsAac)
            );
            let Some(decode::source_envelope::Observation::Id3Adts {
                envelope,
                first_header,
            }) = inspected.adts_origin
            else {
                panic!("Expected the original ID3-ADTS observation");
            };
            assert_eq!(envelope.original_header().as_slice(), &bytes[..10]);
            assert_eq!(envelope.original_footer(), None);
            assert_eq!(envelope.audio_start(), 10 + frame.len() as u64);
            assert_eq!(envelope.view().logical_length(), audio.len() as u64);
            assert_eq!(first_header.as_slice(), &audio[..7]);
            assert_eq!(
                D12_RECOGNITION_READS.with(|r| r.borrow().clone()),
                [(0, 10), (envelope.audio_start(), 7)]
            );
        }
    }
}

#[test]
fn d12_recognition_authenticates_v24_footer_before_audio_and_refuses_corruption() {
    let frame = b"TIT2\0\0\0\x02\0\0\0A";
    let audio = [0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc, 0, 0, 0, 0];
    let footer_at = 10 + frame.len();
    for revision in [0, 1, 73, 254] {
        let mut bytes = tagged(4, frame.len() as u32, &[]);
        bytes[4] = revision;
        bytes[5] = 0x10;
        bytes[10..].copy_from_slice(frame);
        let mut footer: [u8; 10] = bytes[..10].try_into().unwrap();
        footer[..3].copy_from_slice(b"3DI");
        bytes.extend(footer);
        bytes.extend(audio);
        {
            let (_file, source) = file(&bytes);
            let path = source.path.clone();
            D12_RECOGNITION_READS.with(|r| r.borrow_mut().clear());
            let inspected = inspect(source, Default::default()).unwrap();
            assert_eq!(
                inspected.availability(),
                Availability::PendingOptionalFfmpeg(OptionalFormat::AdtsAac)
            );
            let Some(decode::source_envelope::Observation::Id3Adts {
                envelope,
                first_header,
            }) = inspected.adts_origin
            else {
                panic!("Expected the original footer-bearing ID3-ADTS observation");
            };
            assert_eq!(envelope.original_header().as_slice(), &bytes[..10]);
            assert_eq!(envelope.original_footer(), Some(footer));
            assert_eq!(envelope.footer_offset(), Some(footer_at as u64));
            assert_eq!(envelope.audio_start(), (footer_at + 10) as u64);
            assert_eq!(envelope.view().logical_length(), audio.len() as u64);
            assert_eq!(first_header.as_slice(), &audio[..7]);
            assert_eq!(
                D12_RECOGNITION_READS.with(|r| r.borrow().clone()),
                [
                    (0, 10),
                    (footer_at as u64, 10),
                    ((footer_at + 10) as u64, 7)
                ]
            );
            assert!(std::fs::write(&path, &bytes).is_err());
            drop(inspected);
            std::fs::write(path, &bytes).unwrap();
        }
        // Every authenticated footer byte matters. Refusal must happen before
        // reading the following audio, without changing backend or source owner.
        for index in 0..10 {
            let mut corrupt = bytes.clone();
            corrupt[footer_at + index] ^= 1;
            let (_file, source) = file(&corrupt);
            let path = source.path.clone();
            D12_RECOGNITION_READS.with(|r| r.borrow_mut().clear());
            let error = inspect(source, Default::default())
                .err()
                .expect("Corrupt footer must not be published");
            assert_eq!(
                error.diagnostic.cause,
                Cause::Malformed,
                "revision {revision}, footer byte {index}"
            );
            assert_eq!(error.fault, transport::SourceFault::Malformed);
            assert_eq!(
                D12_RECOGNITION_READS.with(|r| r.borrow().clone()),
                [(0, 10), (footer_at as u64, 10)]
            );
            std::fs::write(path, &corrupt).unwrap();
        }
    }
}
