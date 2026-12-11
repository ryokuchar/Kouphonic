//! Exact header owners and independent Ogg integrity controls.
use super::*;
use crate::test_support::Sandbox;
use std::sync::atomic::Ordering;

fn reference(bytes: &[u8]) -> u32 {
    let mut value = 0u32;
    for byte in bytes {
        value ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            value = (value << 1)
                ^ if value & 0x80000000 != 0 {
                    0x04c11db7
                } else {
                    0
                };
        }
    }
    value
}
#[test]
fn ogg_crc_matches_known_vector_and_every_split_without_heap() {
    assert_eq!(crc(0, b"123456789"), 0x89a1897f);
    assert_eq!(crc(0, &[]), 0);
    let bytes: Vec<_> = (0..4096).map(|i| (i * 37 + i / 17) as u8).collect();
    let expected = reference(&bytes);
    crate::playback::pcm::assert_no_heap(|| {
        for split in 0..=bytes.len() {
            assert_eq!(crc(crc(0, &bytes[..split]), &bytes[split..]), expected);
        }
    });
    for byte in 0..=255 {
        assert_eq!(crc(0, &[byte]), reference(&[byte]));
    }
}
#[test]
fn fixed_headers_have_exact_charges_no_heap_and_preserve_pin() {
    let sandbox = Sandbox::new("fixed-metadata-header");
    let path = sandbox.paths.root().join("headers.bin");
    let bytes: Vec<_> = (0..128).collect();
    std::fs::write(&path, &bytes).unwrap();
    let cancel = AtomicBool::new(false);
    let mut reader = Reader::open(&path, &cancel).unwrap();
    crate::playback::pcm::assert_no_heap(|| {
        assert_eq!(fixed_header::<4>(&mut reader, 0).unwrap(), [0, 1, 2, 3]);
        assert_eq!(fixed_header::<8>(&mut reader, 4).unwrap(), bytes[4..12]);
        assert_eq!(fixed_header::<12>(&mut reader, 12).unwrap(), bytes[12..24]);
        assert_eq!(fixed_header::<27>(&mut reader, 24).unwrap(), bytes[24..51]);
        assert_eq!(fixed_header::<32>(&mut reader, 51).unwrap(), bytes[51..83]);
    });
    assert_eq!(reader.bytes_read, 83);
    assert!(std::fs::write(&path, &bytes).is_err());
    for start in [127, u64::MAX] {
        assert!(matches!(
            fixed_header::<4>(&mut reader, start),
            Err(MetadataError::Invalid(_))
        ));
        assert_eq!(reader.bytes_read, 83);
    }
    cancel.store(true, Ordering::Release);
    assert!(matches!(
        fixed_header::<4>(&mut reader, 0),
        Err(MetadataError::Canceled)
    ));
    assert_eq!(reader.bytes_read, 83);
    drop(reader);
    std::fs::write(path, bytes).unwrap();
}

fn page(body: &[u8], flags: u8, sequence: u32, lacing: &[u8]) -> Vec<u8> {
    let mut bytes = b"OggS\0".to_vec();
    bytes.push(flags);
    bytes.extend([0; 8]);
    bytes.extend(7u32.to_le_bytes());
    bytes.extend(sequence.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.push(lacing.len() as u8);
    bytes.extend(lacing);
    bytes.extend(body);
    let crc = reference(&bytes);
    bytes[22..26].copy_from_slice(&crc.to_le_bytes());
    bytes
}
#[test]
fn maximum_lacing_and_continued_comments_preserve_crc_and_input_charge() {
    let sandbox = Sandbox::new("large-ogg-header");
    let path = sandbox.paths.root().join("headers.ogg");
    let mut head = b"OpusHead\x01\x02\0\0".to_vec();
    head.extend(48000u32.to_le_bytes());
    head.extend(1536i16.to_le_bytes());
    head.push(0);
    let first = page(&head, 2, 0, &[19]);
    let mut tags = b"OpusTags".to_vec();
    tags.extend(0u32.to_le_bytes());
    tags.extend(1u32.to_le_bytes());
    tags.extend(17u32.to_le_bytes());
    tags.extend(b"R128_TRACK_GAIN=0");
    // OpusTags permits opaque padding after its complete comments. Continue
    // through a maximum-size page to exercise all 255 stack lacing entries.
    tags.resize(255 * 255 + 19, 0);
    let middle = page(&tags[..255 * 255], 0, 1, &[255; 255]);
    let last = page(&tags[255 * 255..], 1, 2, &[19]);
    let bytes = [first, middle, last].concat();
    std::fs::write(&path, &bytes).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    let facts = super::super::tests::facts(&source, Container::Opus);
    let cancel = AtomicBool::new(false);
    let mut reader = Reader::open_source(&source, &cancel).unwrap();
    let (native, header) = ogg(&mut reader, &facts.stream, &cancel).unwrap();
    assert_eq!(header, Some(1536));
    assert_eq!(native.len(), 1);
    assert_eq!(reader.bytes_read, bytes.len());
    drop(reader);
    for at in [5, 22, 47 + 27, 47 + 27 + 255, bytes.len() - 1] {
        let mut corrupt = bytes.clone();
        corrupt[at] ^= 1;
        std::fs::write(&path, corrupt).unwrap();
        let source = crate::import_source::identify(&path).unwrap();
        let mut reader = Reader::open_source(&source, &cancel).unwrap();
        assert!(matches!(
            ogg(&mut reader, &facts.stream, &cancel),
            Err(MetadataError::Invalid(_))
        ));
    }
}
