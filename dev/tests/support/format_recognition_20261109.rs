//! Actual recognition reads on synthetic, pinned inputs; no runtime admission.
use super::*;
use crate::test_support::Sandbox;

fn reads() -> Vec<(u64, usize)> {
    D12_RECOGNITION_READS.with(|reads| reads.borrow().clone())
}
fn inspect_bytes(sandbox: &Sandbox, bytes: &[u8]) -> Result<Inspection> {
    let path = sandbox.paths.root().join("recognition.data");
    std::fs::write(&path, bytes).unwrap();
    let source = import_source::identify(&path).unwrap();
    D12_RECOGNITION_READS.with(|reads| reads.borrow_mut().clear());
    inspect(source, Default::default())
}
#[test]
fn compact_prefix_preserves_optional_routes_and_source_pin() {
    let sandbox = Sandbox::new("compact-recognition");
    let mut adts = vec![0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc];
    adts.resize(11, 0);
    for (bytes, expected) in [
        (
            [b"fLaC".as_slice(), &[0; 50]].concat(),
            OptionalFormat::NativeFlac,
        ),
        (
            [b"wvpk".as_slice(), &[0; 50]].concat(),
            OptionalFormat::WavPack,
        ),
        (
            [16u32.to_be_bytes().as_slice(), b"ftyp", &[0; 8]].concat(),
            OptionalFormat::Mp4Audio,
        ),
        (adts, OptionalFormat::AdtsAac),
    ] {
        let inspection = inspect_bytes(&sandbox, &bytes).unwrap();
        assert_eq!(
            inspection.availability(),
            Availability::PendingOptionalFfmpeg(expected)
        );
        assert_eq!(reads(), [(0, 10)]);
        let path = sandbox.paths.root().join("recognition.data");
        assert!(std::fs::write(&path, &bytes).is_err());
        drop(inspection);
        std::fs::write(&path, &bytes).unwrap();
    }
}
#[test]
fn compact_prefix_retains_extended_and_padded_bmff_boundaries() {
    let sandbox = Sandbox::new("compact-bmff");
    let extended = [
        1u32.to_be_bytes().as_slice(),
        b"ftyp",
        &24u64.to_be_bytes(),
        &[0; 8],
    ]
    .concat();
    let inspection = inspect_bytes(&sandbox, &extended).unwrap();
    assert_eq!(
        inspection.availability(),
        Availability::PendingOptionalFfmpeg(OptionalFormat::Mp4Audio)
    );
    assert_eq!(reads(), [(0, 10), (8, 8)]);
    drop(inspection);
    let padded = [
        8u32.to_be_bytes().as_slice(),
        b"free",
        &16u32.to_be_bytes(),
        b"ftyp",
        &[0; 8],
    ]
    .concat();
    let inspection = inspect_bytes(&sandbox, &padded).unwrap();
    assert_eq!(
        inspection.availability(),
        Availability::PendingOptionalFfmpeg(OptionalFormat::Mp4Audio)
    );
    assert_eq!(reads(), [(0, 10), (8, 8)]);
}
#[test]
fn compact_prefix_keeps_the_exact_sixty_four_box_limit() {
    let sandbox = Sandbox::new("compact-bmff-limit");
    let skip = [1u32.to_be_bytes().as_slice(), b"skip", &16u64.to_be_bytes()].concat();
    let anchor = [
        1u32.to_be_bytes().as_slice(),
        b"ftyp",
        &24u64.to_be_bytes(),
        &[0; 8],
    ]
    .concat();
    let mut bytes = skip.repeat(63);
    bytes.extend(&anchor);
    let inspection = inspect_bytes(&sandbox, &bytes).unwrap();
    assert_eq!(
        inspection.availability(),
        Availability::PendingOptionalFfmpeg(OptionalFormat::Mp4Audio)
    );
    assert_eq!(reads().len(), 128);
    assert_eq!(reads().iter().map(|(_, n)| n).sum::<usize>(), 1026);
    drop(inspection);
    let mut bytes = skip.repeat(64);
    bytes.extend(anchor);
    assert_eq!(
        inspect_bytes(&sandbox, &bytes)
            .err()
            .unwrap()
            .diagnostic
            .cause,
        Cause::Limit
    );
    assert_eq!(reads().len(), 128);
    assert_eq!(reads().iter().map(|(_, n)| n).sum::<usize>(), 1026);
}
#[test]
fn compact_prefix_reads_full_riff_form_signatures_and_preserves_refusal() {
    let sandbox = Sandbox::new("compact-riff-form");
    let mut wave = b"RIFF".to_vec();
    wave.extend(38u32.to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(8000u32.to_le_bytes());
    wave.extend(16000u32.to_le_bytes());
    wave.extend(2u16.to_le_bytes());
    wave.extend(16u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(2u32.to_le_bytes());
    wave.extend([0; 2]);
    let inspection = inspect_bytes(&sandbox, &wave).unwrap();
    assert_eq!(inspection.availability(), Availability::Symphonia);
    assert_eq!(reads(), [(0, 10), (10, 2)]);
    drop(inspection);
    for bytes in [
        b"RIFF\x04\0\0\0WAVE",
        b"RF64\xff\xff\xff\xffWAVE",
        b"FORM\0\0\0\x04AIFF",
    ] {
        assert!(inspect_bytes(&sandbox, bytes).is_err());
        assert_eq!(reads(), [(0, 10), (10, 2)]);
    }
}
#[test]
fn compact_prefix_ogg_route_and_cancellation_keep_original_reads() {
    let sandbox = Sandbox::new("compact-ogg");
    let mut bytes = vec![0; 47];
    bytes[..4].copy_from_slice(b"OggS");
    bytes[26] = 1;
    bytes[27] = 19;
    bytes[28..36].copy_from_slice(b"OpusHead");
    let inspection = inspect_bytes(&sandbox, &bytes).unwrap();
    assert_eq!(
        inspection.availability(),
        Availability::PendingOptionalFfmpeg(OptionalFormat::OggOpus)
    );
    assert_eq!(reads(), [(0, 10), (10, 17), (28, 8)]);
    drop(inspection);
    for len in [4, 9, 10, 26, 27, 28, 35] {
        let error = inspect_bytes(&sandbox, &bytes[..len]).err().unwrap();
        assert_eq!(error.diagnostic.cause, Cause::Malformed);
    }
    std::fs::write(sandbox.paths.root().join("recognition.data"), &bytes).unwrap();
    let path = sandbox.paths.root().join("recognition.data");
    let source = import_source::identify(&path).unwrap();
    let cancel = decode::Cancellation::default();
    cancel.request();
    D12_RECOGNITION_READS.with(|reads| reads.borrow_mut().clear());
    let error = inspect(source, cancel).err().unwrap();
    assert_eq!(error.diagnostic.cause, Cause::Canceled);
    assert!(reads().is_empty());
    std::fs::write(path, bytes).unwrap();
}
#[test]
fn compact_prefix_retains_id3_malformed_and_unsupported_refusals() {
    let sandbox = Sandbox::new("compact-id3-refusal");
    let mut bytes = b"ID3\x04\0\0\0\0\0\0".to_vec();
    bytes.extend([0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc, 0, 0, 0, 0]);
    for (at, value, cause) in [
        (3, 5, Cause::Unsupported),
        (4, 255, Cause::Unsupported),
        (5, 1, Cause::Malformed),
        (6, 128, Cause::Unsupported),
        (9, 127, Cause::Malformed),
        (5, 0x10, Cause::Malformed),
    ] {
        let mut invalid = bytes.clone();
        invalid[at] = value;
        assert_eq!(
            inspect_bytes(&sandbox, &invalid)
                .err()
                .unwrap()
                .diagnostic
                .cause,
            cause
        );
    }
}
