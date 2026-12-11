//! Generated read-only sources; exact logical admission and original I/O owner.
use super::*;
use std::{fs, sync::atomic::Ordering};

fn generated() -> (
    crate::test_support::Sandbox,
    crate::import_source::IdentifiedSource,
    Vec<u8>,
) {
    let sandbox = crate::test_support::Sandbox::new("metadata-read-scheduling");
    let bytes: Vec<u8> = (0..4096).map(|n| (n * 37 % 251) as u8).collect();
    let path = sandbox.paths.root().join("雪-generated.bin");
    fs::write(&path, &bytes).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    (sandbox, source, bytes)
}

#[test]
fn exact_prefix_reuse_preserves_bytes_and_charges_each_request() {
    let (_sandbox, source, expected) = generated();
    let cancel = AtomicBool::new(false);
    let mut input = BufferedReader::open_source(&source, &cancel).unwrap();
    assert_eq!(input.region(0, 12).unwrap(), &expected[..12]);
    assert_eq!(input.region(4, 4).unwrap(), &expected[4..8]);
    assert_eq!(input.region(0, 12).unwrap(), &expected[..12]);
    assert_eq!(input.bytes_read, 28);
    assert_eq!(input.inner.operation.issued, 1);
    assert_eq!(input.used, 12);
    // Outside that exact acquired span, including a partly overlapping read,
    // acquisition remains exact; no unrequested gap or tail is read.
    assert_eq!(input.region(10, 8).unwrap(), &expected[10..18]);
    assert_eq!(input.region(12, 6).unwrap(), &expected[12..18]);
    assert_eq!(input.inner.operation.issued, 2);
    assert_eq!(input.bytes_read, 42);
    // Large reads retain only a bounded prefix; the tail is not cached.
    assert_eq!(input.region(100, 1024).unwrap(), &expected[100..1124]);
    assert_eq!(input.used, 64);
    assert_eq!(input.region(120, 44).unwrap(), &expected[120..164]);
    assert_eq!(input.inner.operation.issued, 3);
    assert_eq!(input.region(164, 1).unwrap(), &expected[164..165]);
    assert_eq!(input.inner.operation.issued, 4);
    assert_eq!(input.bytes_read, 1111);
    println!(
        "exact reuse: 9 logical requests, 4 issued reads, 1111 charged bytes, 64-byte inline prefix"
    );
}

#[test]
fn reuse_cannot_expand_original_input_admission_or_modify_destination() {
    let (_sandbox, source, expected) = generated();
    let cancel = AtomicBool::new(false);
    let mut input = BufferedReader::open_source(&source, &cancel).unwrap();
    assert_eq!(input.region(0, 64).unwrap(), &expected[..64]);
    input.inner.input_limit = 128;
    let mut bytes = [0xa5; 64];
    input.read(0, &mut bytes).unwrap();
    assert_eq!(bytes, expected[..64]);
    assert_eq!(input.bytes_read, 128);
    assert_eq!(input.inner.operation.issued, 1);
    bytes.fill(0xa5);
    assert!(matches!(
        input.read(0, &mut bytes),
        Err(MetadataError::Limit("input bytes"))
    ));
    assert_eq!(bytes, [0xa5; 64]);
    assert_eq!(input.bytes_read, 192); // Same refused-request charge as Reader.
    assert_eq!(input.inner.operation.issued, 1);
    assert!(matches!(
        input.region(0, 4096),
        Err(MetadataError::Limit("input bytes"))
    ));
    assert_eq!(input.inner.operation.issued, 1);
}

#[test]
fn canceled_hits_misses_and_regions_issue_nothing_and_preserve_typed_failure() {
    let (_sandbox, source, expected) = generated();
    let cancel = AtomicBool::new(false);
    let mut input = BufferedReader::open_source(&source, &cancel).unwrap();
    assert_eq!(input.region(0, 12).unwrap(), &expected[..12]);
    cancel.store(true, Ordering::Release);
    let mut bytes = [0xa5; 4];
    for offset in [4, 200, u64::MAX] {
        assert!(matches!(
            input.read(offset, &mut bytes),
            Err(MetadataError::Canceled)
        ));
        assert_eq!(bytes, [0xa5; 4]);
        assert!(matches!(
            input.region(offset, 4096),
            Err(MetadataError::Canceled)
        ));
    }
    assert_eq!(input.bytes_read, 12);
    assert_eq!(input.inner.operation.issued, 1);
    drop(input);
    // Original verified source ownership retires before another writer opens.
    fs::write(&source.path, &expected).unwrap();
}

#[test]
fn extents_overflow_failed_reads_and_new_sources_cannot_reuse_old_bytes() {
    let (_sandbox, source, expected) = generated();
    let cancel = AtomicBool::new(false);
    let mut input = BufferedReader::open_source(&source, &cancel).unwrap();
    input.region(0, 12).unwrap();
    for (offset, len) in [(4095, 2), (u64::MAX, 1)] {
        assert!(matches!(
            input.region(offset, len),
            Err(MetadataError::Invalid("truncated header"))
        ));
    }
    assert_eq!(input.bytes_read, 12);
    assert_eq!(input.inner.operation.issued, 1);
    // Simulate a permitted extent becoming unreadable without touching a live
    // library: the real handle reaches EOF and must not cache destination bytes.
    input.inner.len += 1;
    assert!(input.region(expected.len() as u64, 1).is_err());
    assert_eq!(input.used, 0);
    assert_eq!(input.region(0, 12).unwrap(), &expected[..12]);
    assert_eq!(input.inner.operation.issued, 3);
    drop(input);
    let mut replacement = expected;
    replacement[..12].fill(0xee);
    fs::write(&source.path, &replacement).unwrap();
    let next = crate::import_source::identify(&source.path).unwrap();
    let mut input = BufferedReader::open_source(&next, &cancel).unwrap();
    assert_eq!(input.used, 0);
    assert_eq!(input.region(0, 12).unwrap(), [0xee; 12]);
    assert_eq!(input.inner.operation.issued, 1);
}

#[test]
fn selected_flac_header_reuse_preserves_native_values_and_read_budget() {
    let sandbox = crate::test_support::Sandbox::new("metadata-read-flac");
    let path = sandbox.paths.root().join("generated.flac");
    let mut bytes = b"fLaC\0\0\0\x22".to_vec();
    bytes.extend_from_slice(&[0; 34]);
    let tag = "TITLE=雪 🎵".as_bytes();
    let mut payload = vec![0; 4]; // Empty vendor.
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&(tag.len() as u32).to_le_bytes());
    payload.extend_from_slice(tag);
    bytes.extend_from_slice(&[0x84, 0, 0, payload.len() as u8]);
    bytes.extend_from_slice(&payload);
    fs::write(&path, &bytes).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    let cancel = AtomicBool::new(false);
    let mut input = BufferedReader::open_source(&source, &cancel).unwrap();
    input.region(0, 12).unwrap();
    input.region(4, 4).unwrap();
    input.region(42, 4).unwrap();
    input.region(46, payload.len()).unwrap();
    assert_eq!(input.bytes_read, 20 + payload.len());
    assert_eq!(input.inner.operation.issued, 3); // Previously four exact reads.
    drop(input);
    let outcome = crate::metadata::text::read_fields(
        &source,
        &crate::library_fields::FieldRegistry::default(),
        &cancel,
    );
    let crate::library_fields::FieldReadOutcome::Complete { snapshot, stats } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        snapshot
            .fields
            .iter()
            .find(|f| f.id == crate::library_fields::FieldId::TITLE)
            .unwrap()
            .values[0]
            .text,
        "雪 🎵"
    );
    assert_eq!(stats.source_bytes_requested, 20 + payload.len());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}
