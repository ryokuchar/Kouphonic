//! Direct issued-read controls; no native decoding or personal media.
use super::*;
use crate::metadata::{MAX_METADATA_BYTES, admission};
use std::{fs, sync::atomic::Ordering};

fn baseline() -> bool {
    std::env::var_os("KOUPHONIC_FLAC_READ_BASELINE").is_some()
}
fn streaminfo() -> Vec<u8> {
    let mut bytes = b"fLaC\x80\0\0\x22".to_vec();
    let mut info = [0; 34];
    info[..4].copy_from_slice(&[0, 16, 0, 16]);
    info[10..18].copy_from_slice(&((48_000u64 << 44) | (15 << 36) | 160).to_be_bytes());
    bytes.extend_from_slice(&info);
    bytes
}
fn comment(bytes: &mut Vec<u8>, vendor: usize, tag: Option<&[u8]>, last: bool) {
    let size = 8 + vendor + tag.map_or(0, |tag| 4 + tag.len());
    bytes.extend_from_slice(&[
        if last { 132 } else { 4 },
        (size >> 16) as u8,
        (size >> 8) as u8,
        size as u8,
    ]);
    bytes.extend_from_slice(&(vendor as u32).to_le_bytes());
    bytes.resize(bytes.len() + vendor, b'v');
    bytes.extend_from_slice(&u32::from(tag.is_some()).to_le_bytes());
    if let Some(tag) = tag {
        bytes.extend_from_slice(&(tag.len() as u32).to_le_bytes());
        bytes.extend_from_slice(tag);
    }
}

#[test]
fn flac_reads_signature_reuse_preserves_projection_and_imported_unicode() {
    let sandbox = crate::test_support::Sandbox::new("flac-admission-reads");
    for tag in [None, Some("TITLE=日本語 🎵".as_bytes())] {
        let mut bytes = streaminfo();
        if tag.is_some() {
            bytes[4] = 0;
            comment(&mut bytes, 0, tag, true);
        }
        let path = sandbox.paths.root().join("generated.flac");
        fs::write(&path, &bytes).unwrap();
        let cancel = AtomicBool::new(false);
        let mut expected = bytes.clone();
        // Admission always emits an empty comment block even for STREAMINFO-only input.
        if tag.is_none() {
            expected[4] = 0;
            comment(&mut expected, 0, None, true);
        }
        let mut playback_expected = expected[..42].to_vec();
        comment(&mut playback_expected, 0, None, true);
        for playback in [false, true] {
            let mut reader = Reader::open(&path, &cancel).unwrap();
            let projection = if playback {
                admission::admit_playback(&mut reader, &cancel)
            } else {
                admission::admit(&mut reader, &cancel)
            }
            .unwrap();
            assert_eq!(
                projection.bytes.as_slice(),
                if playback {
                    playback_expected.as_slice()
                } else {
                    expected.as_slice()
                }
            );
            assert_eq!(projection.audio_offset, bytes.len() as u64);
            assert_eq!(projection.audio_len, 0);
            assert_eq!(
                (
                    projection.rate,
                    projection.channels,
                    projection.bits,
                    projection.duration_frames
                ),
                (48_000, 1, 16, 160)
            );
            let calls = if tag.is_some() { 4 } else { 2 } + usize::from(baseline());
            assert_eq!(reader.operation.issued, calls);
            assert_eq!(
                reader.bytes_read,
                bytes.len() + if baseline() { 8 } else { 0 }
            );
            println!(
                "FLAC admission playback={playback} tagged={} issued={} bytes={}",
                tag.is_some(),
                reader.operation.issued,
                reader.bytes_read
            );
        }
        let metadata = crate::metadata::probe(&path, &cancel).unwrap();
        assert_eq!(metadata.title, if tag.is_some() { "日本語 🎵" } else { "" });
        assert_eq!(metadata.duration_frames, 160);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn flac_reads_truncation_ordering_duplicate_streaminfo_and_cancellation() {
    let sandbox = crate::test_support::Sandbox::new("flac-admission-errors");
    let path = sandbox.paths.root().join("generated.flac");
    let original = streaminfo();
    for len in 0..original.len() {
        fs::write(&path, &original[..len]).unwrap();
        let cancel = AtomicBool::new(false);
        let mut reader = Reader::open(&path, &cancel).unwrap();
        let result = admission::admit(&mut reader, &cancel);
        assert!(
            matches!(
                result,
                Err(MetadataError::Invalid("truncated header" | "chunk extent"))
            ),
            "len={len}"
        );
    }
    for (offset, value, message) in [
        (4, 129, "FLAC STREAMINFO ordering"),
        (7, 33, "FLAC STREAMINFO"),
        (9, 0, "FLAC block size"),
    ] {
        let mut bytes = original.clone();
        bytes[offset] = value;
        fs::write(&path, &bytes).unwrap();
        let cancel = AtomicBool::new(false);
        let mut reader = Reader::open(&path, &cancel).unwrap();
        assert!(
            matches!(admission::admit(&mut reader, &cancel), Err(MetadataError::Invalid(reason)) if reason == message)
        );
    }
    let mut duplicate = original.clone();
    duplicate[4] = 0;
    duplicate.extend_from_slice(&original[4..]);
    fs::write(&path, duplicate).unwrap();
    let cancel = AtomicBool::new(false);
    let mut reader = Reader::open(&path, &cancel).unwrap();
    assert!(matches!(
        admission::admit(&mut reader, &cancel),
        Err(MetadataError::Invalid("FLAC STREAMINFO"))
    ));
    cancel.store(true, Ordering::Release);
    let issued = reader.operation.issued;
    assert!(matches!(
        admission::admit_playback(&mut reader, &cancel),
        Err(MetadataError::Canceled)
    ));
    assert_eq!(reader.operation.issued, issued);
}

#[test]
fn flac_reads_actual_byte_budget_boundary_and_ignored_vendor_blocks() {
    let sandbox = crate::test_support::Sandbox::new("flac-admission-budget");
    let path = sandbox.paths.root().join("generated.flac");
    let cap = MAX_METADATA_BYTES + 16 * 1024;
    for difference in [-8isize, 0, 1] {
        let mut bytes = streaminfo();
        bytes[4] = 0;
        for _ in 0..35 {
            comment(&mut bytes, 4096, None, false);
        }
        let vendor = (cap as isize + difference - bytes.len() as isize - 12) as usize;
        comment(&mut bytes, vendor, None, true);
        assert_eq!(bytes.len(), (cap as isize + difference) as usize);
        fs::write(&path, &bytes).unwrap();
        let cancel = AtomicBool::new(false);
        let mut reader = Reader::open(&path, &cancel).unwrap();
        let result = admission::admit(&mut reader, &cancel);
        if difference > 0 || (baseline() && difference == 0) {
            assert!(matches!(result, Err(MetadataError::Limit("input bytes"))));
            assert_eq!(reader.operation.issued, 73 + usize::from(baseline()));
        } else {
            assert_eq!(result.unwrap().bytes.len(), 54);
            assert_eq!(reader.operation.issued, 74 + usize::from(baseline()));
        }
        assert_eq!(
            reader.bytes_read,
            bytes.len() + if baseline() { 8 } else { 0 }
        );
        println!(
            "FLAC admission budget delta={difference} baseline={} issued={} charged_bytes={}",
            baseline(),
            reader.operation.issued,
            reader.bytes_read
        );
    }
}
