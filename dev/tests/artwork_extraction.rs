//! Synthetic carrier extraction controls; no music, UI, or audio device.
use super::*;

#[test]
fn oversized_native_flac_skips_payload_and_keeps_bounded_alternative() {
    let sandbox = crate::test_support::Sandbox::new("artwork-native-flac-oversize");
    let cancel = AtomicBool::new(false);
    let good = png(1, 1, [21, 42, 63, 84]);
    for len in [MAX_ENCODED_BYTES + 1, 12 * 1024 * 1024 + 1, 0xff_ff00] {
        let path = sandbox.paths.root().join(format!("oversized-{len}.flac"));
        std::fs::write(&path, flac(&[(3, vec![0; len]), (4, good.clone())])).unwrap();
        let source = crate::import_source::identify(&path).unwrap();
        let work = carriers::Work::default();
        let (candidate, calls, allocated) = crate::performance_support::allocations(|| {
            carriers::extract(&source, &cancel, &work, &[])
        });
        let candidate = candidate.unwrap().unwrap();
        assert_eq!(candidate.ordinal, 1);
        assert_eq!(candidate.bytes, good);
        assert!(work.bytes_read() < 4096, "oversized payload acquired");
        assert!(allocated < 65536, "oversized allocation: {allocated}");
        println!(
            "native FLAC payload={len}: read={}, allocations={calls}, requested bytes={allocated}",
            work.bytes_read()
        );
        assert_eq!(
            image(&Core::new().load(request(&path, 64), &cancel).unwrap()).rgba(),
            &[21, 42, 63, 84]
        );
    }
}

#[test]
fn native_flac_oversize_still_checks_exact_picture_extents() {
    let sandbox = crate::test_support::Sandbox::new("artwork-native-flac-extents");
    let cancel = AtomicBool::new(false);
    let len = MAX_ENCODED_BYTES + 1;
    let original = flac(&[(3, vec![0; len])]);
    // PICTURE begins at 46; fixed PNG MIME and empty description place the
    // encoded length at 83. Each invalid declaration must refuse before a body read.
    for (name, at, value) in [
        ("short-image", 83, len as u32 - 1),
        ("long-image", 83, len as u32 + 1),
        ("mime", 50, u32::MAX),
        ("description", 63, u32::MAX),
    ] {
        let mut bytes = original.clone();
        bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
        let path = sandbox.paths.root().join(name);
        std::fs::write(&path, bytes).unwrap();
        let source = crate::import_source::identify(&path).unwrap();
        let work = carriers::Work::default();
        assert!(
            matches!(
                carriers::extract(&source, &cancel, &work, &[]),
                Err(LoadError::Terminal(Terminal::Malformed))
            ),
            "{name}"
        );
        assert!(work.bytes_read() < 4096);
    }
    let path = sandbox.paths.root().join("only-oversized");
    std::fs::write(&path, original).unwrap();
    terminal(
        &Core::new().load(request(&path, 64), &cancel).unwrap(),
        Terminal::OverBudget,
    );
}

#[test]
fn native_flac_skipped_picture_preserves_retry_ordinals_and_front_priority() {
    let sandbox = crate::test_support::Sandbox::new("artwork-native-flac-retry");
    let path = sandbox.paths.root().join("retry.flac");
    let cancel = AtomicBool::new(false);
    let good = png(1, 1, [21, 42, 63, 84]);
    let mut bad = good.clone();
    bad[29] ^= 1; // Framing admits it; full decode rejects its IHDR CRC.
    std::fs::write(
        &path,
        flac(&[
            (3, vec![0; MAX_ENCODED_BYTES + 1]),
            (3, bad),
            (4, good.clone()),
        ]),
    )
    .unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    let work = carriers::Work::default();
    assert_eq!(
        carriers::extract(&source, &cancel, &work, &[])
            .unwrap()
            .unwrap()
            .ordinal,
        1
    );
    assert_eq!(
        carriers::extract(&source, &cancel, &work, &[1])
            .unwrap()
            .unwrap()
            .ordinal,
        2
    );
    assert!(work.bytes_read() < 4096);
    let mut core = Core::new();
    let result = core.load(request(&path, 64), &cancel).unwrap();
    assert_eq!(image(&result).rgba(), &[21, 42, 63, 84]);
    drop(result);
    core.clear();
    assert_eq!(core.usage().jobs, 0);
    assert_eq!(core.usage().retained, 0);

    let front = png(1, 1, [84, 63, 42, 21]);
    std::fs::write(&path, flac(&[(4, good), (3, front)])).unwrap();
    assert_eq!(
        image(&core.load(request(&path, 64), &cancel).unwrap()).rgba(),
        &[84, 63, 42, 21]
    );
}

#[test]
fn base64_keeps_canonical_bounds_and_observes_conversion_cancellation() {
    let cancel = AtomicBool::new(false);
    for (encoded, decoded) in [
        (b"".as_slice(), b"".as_slice()),
        (b"TQ==", b"M"),
        (b"TWE=", b"Ma"),
        (b"TWFu", b"Man"),
    ] {
        assert_eq!(carriers::base64(encoded, &cancel).unwrap(), decoded);
    }
    for encoded in [
        b"A===".as_slice(),
        b"AB==",
        b"AAB=",
        b"TQ==TQ==",
        b"T W=",
        b"TQ=",
    ] {
        assert_eq!(
            carriers::base64(encoded, &cancel),
            Err(LoadError::Terminal(Terminal::Malformed))
        );
    }
    let bytes = vec![b'A'; 256 * 1024];
    let canceled_flag = AtomicBool::new(true);
    let (result, calls, allocated) =
        crate::performance_support::allocations(|| carriers::base64(&bytes, &canceled_flag));
    assert_eq!(result, Err(LoadError::Canceled));
    assert_eq!((calls, allocated), (0, 0));
    let before = DECODE_EVENTS.with(|v| v.get()[9]);
    CANCEL_PHASE.with(|v| v.set(9));
    assert_eq!(carriers::base64(&bytes, &cancel), Err(LoadError::Canceled));
    assert_eq!(DECODE_EVENTS.with(|v| v.get()[9]), before + 1);
    assert!(cancel.load(Ordering::Acquire));
    let oversized = vec![b'A'; ((MAX_ENCODED_BYTES + 65536) / 3 + 1) * 4];
    assert_eq!(
        carriers::base64(&oversized, &AtomicBool::new(false)),
        Err(LoadError::Terminal(Terminal::OverBudget))
    );
}

#[test]
fn base64_cancellation_retires_original_owner_and_allows_uncached_retry() {
    let sandbox = crate::test_support::Sandbox::new("artwork-base64-cancel-owner");
    let path = sandbox.paths.root().join("comments.flac");
    let art = png(1, 1, [21, 42, 63, 84]);
    let mut annotated = art[..33].to_vec();
    annotated.extend(100_000u32.to_be_bytes());
    annotated.extend(b"tEXt");
    annotated.resize(annotated.len() + 100_000 + 4, 0);
    annotated.extend_from_slice(&art[33..]);
    let comments = comments(&[(3, annotated)]);
    let mut bytes = flac(&[]);
    bytes[4] = 0;
    bytes.push(132);
    bytes.extend(&(comments.len() as u32).to_be_bytes()[1..]);
    bytes.extend(comments);
    std::fs::write(&path, &bytes).unwrap();
    let mut core = Core::new();
    CANCEL_PHASE.with(|v| v.set(9));
    assert!(matches!(
        core.load(request(&path, 64), &AtomicBool::new(false)),
        Err(LoadError::Canceled)
    ));
    assert_eq!(core.usage().jobs, 0);
    assert_eq!(core.usage().retained, 0);
    drop(std::fs::OpenOptions::new().write(true).open(&path).unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let result = core
        .load(request(&path, 64), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(core.extractions(), 2);
    assert_eq!(core.cache_hits(), 0);
    assert_eq!(image(&result).rgba(), &[21, 42, 63, 84]);
    drop(result);
    core.clear();
    assert_eq!(core.usage().jobs, 0);
    assert_eq!(core.usage().retained, 0);
}
