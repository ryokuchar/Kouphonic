//! Generated ownership/capacity controls; no timing or whole-import RAM claim.
use super::*;

fn generated_key(capacity: usize, value: u8) -> Vec<u8> {
    let mut key = Vec::with_capacity(capacity);
    key.push(value);
    key
}
fn capacity_oracle(keys: &[Vec<u8>]) -> usize {
    keys.iter().map(Vec::capacity).sum()
}

#[test]
fn check_buffers_return_same_allocations_on_hits_and_misses_without_clone_payloads() {
    use crate::performance_support::allocations;
    let sandbox = Sandbox::new("check-buffer-roundtrip");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let mut original_key = Vec::with_capacity(80);
    original_key.extend_from_slice(b"generated-object-key");
    let mut units: Vec<u16> = "D:\\Generated\\Unicode-".encode_utf16().collect();
    units.extend([0x65e5, 0xd800]); // Non-lossy path bytes, no filesystem operation.
    units.extend(".wav".encode_utf16());
    let original_path: Vec<u8> = units.into_iter().flat_map(u16::to_le_bytes).collect();
    let row = ImportRow {
        path_key: original_key.clone(),
        original_path: original_path.clone(),
        title: "Generated".into(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: "generated".into(),
        search_key: "generated\n\n".into(),
        duration_frames: Some(1),
        sample_rate: Some(44_100),
        channels: Some(2),
        file_bytes: Some(48),
        modified_ns: Some(7),
    };
    db.apply_batch(std::slice::from_ref(&row), None, &AtomicBool::new(false))
        .unwrap();
    // A raw row alone is deliberately not an unchanged cache hit. Seed the
    // canonical, projection-consistent technical record through the normal
    // selected-domain transaction while retaining the synthetic UTF16 spelling.
    assert!(!db.unchanged(&original_key, 48, 7, &original_path).unwrap());
    let probe_path = sandbox.paths.root().join("generated-facts.wav");
    wav(&probe_path);
    let source = import_source::identify(&probe_path).unwrap();
    let mut facts = crate::metadata::technical::Probe::probe(
        &ScannerCompanionRealProbe,
        &source,
        &AtomicBool::new(false),
    )
    .unwrap();
    facts.object_key = original_key.clone();
    facts.modified_ns = 7;
    assert_eq!(facts.file_bytes, 48);
    let mut attempt = crate::database::metadata::TextAttempt::unavailable(
        1,
        crate::database::metadata::TextFailure::Partial,
    );
    attempt.technical = Some(facts);
    db.apply_text_batch(&[row], &[attempt], None, &AtomicBool::new(false))
        .unwrap();
    let control = ImportControl::new();
    for expected_hit in [false, true] {
        let mut key = Vec::with_capacity(80);
        key.extend_from_slice(&original_key);
        let mut path = Vec::with_capacity(256);
        path.extend_from_slice(&original_path);
        let key_pointer = key.as_ptr();
        let path_pointer = path.as_ptr();
        let capacities = (key.capacity(), path.capacity());
        let (clones, clone_calls, clone_bytes) = allocations(|| (key.clone(), path.clone()));
        assert_eq!(clone_calls, 2);
        assert_eq!(clone_bytes, (key.len() + path.len()) as u64);
        std::hint::black_box(&clones);
        drop(clones);
        let size = if expected_hit { 48 } else { 49 };
        let (action, move_calls, move_bytes) = allocations(|| Action::Check {
            key,
            path,
            size,
            mtime: 7,
        });
        assert_eq!((move_calls, move_bytes), (0, 0));
        let (reply, received) = mpsc::sync_channel(1);
        let response = execute(&db, ImportCommand { action, reply }, &control)
            .checked_cleanup()
            .unwrap();
        assert!(!response.revision_required());
        let published = AtomicU64::new(0);
        response.deliver(&published, 123); // Existing worker-established scalar.
        let Reply::Unchanged {
            unchanged,
            key,
            path,
        } = received.recv().unwrap().unwrap()
        else {
            panic!("Expected checked buffers");
        };
        assert_eq!(unchanged, expected_hit);
        assert_eq!((key.as_ptr(), path.as_ptr()), (key_pointer, path_pointer));
        assert_eq!((key.capacity(), path.capacity()), capacities);
        assert_eq!(
            (key.as_slice(), path.as_slice()),
            (original_key.as_slice(), original_path.as_slice())
        );
        assert_eq!(published.load(Ordering::Acquire), 123);
        println!(
            "CHECK_BUFFERS hit={expected_hit} clone_calls={clone_calls} clone_bytes={clone_bytes} move_calls={move_calls} move_bytes={move_bytes} reply_size={}",
            std::mem::size_of::<Reply>()
        );
    }
    db.close().unwrap();
}

#[test]
fn seen_charge_matches_capacity_oracle_every_prefix_and_reset_without_growth() {
    let mut batch = SeenBatch::new();
    let outer = batch.keys_for_test().as_ptr();
    let mut old_retained_visits = 0;
    for index in 0..MAX_IMPORT_ROWS {
        let key = generated_key(40 + index * 13, index as u8);
        old_retained_visits += batch.keys_for_test().len();
        assert_eq!(batch.bytes(), capacity_oracle(batch.keys_for_test()));
        assert_eq!(
            batch.needs_flush(key.capacity()).unwrap(),
            capacity_oracle(batch.keys_for_test()) + key.capacity() > MAX_SEEN_KEY_BYTES
        );
        crate::playback::pcm::assert_no_heap(|| batch.push(key)).unwrap();
        assert_eq!(batch.bytes(), capacity_oracle(batch.keys_for_test()));
        assert_eq!(batch.keys_for_test().as_ptr(), outer);
    }
    assert_eq!(old_retained_visits, 496);
    assert!(batch.needs_flush(usize::MAX).unwrap());
    let old_charge = batch.bytes();
    let payload = batch.take();
    assert_eq!(payload.as_ptr(), outer);
    assert_eq!(capacity_oracle(&payload), old_charge);
    assert!(batch.keys_for_test().is_empty());
    assert_eq!(batch.bytes(), 0);
    assert!(batch.keys_for_test().capacity() >= MAX_IMPORT_ROWS);
    drop(payload);
    assert_eq!(batch.bytes(), capacity_oracle(batch.keys_for_test()));
    println!(
        "SEEN_CHARGE keys=32 legacy_retained_capacity_visits={old_retained_visits} candidate_charge_uses_no_retained_traversal; every-prefix charge/no-growth/reset verified"
    );
}

#[test]
fn seen_charge_preserves_exact_limits_and_rejects_overflow_oversize_or_outer_growth() {
    let mut batch = SeenBatch::new();
    let exact = generated_key(MAX_SEEN_KEY_BYTES, 1);
    assert_eq!(exact.capacity(), MAX_SEEN_KEY_BYTES);
    assert!(!batch.needs_flush(exact.capacity()).unwrap());
    batch.push(exact).unwrap();
    assert_eq!(batch.bytes(), MAX_SEEN_KEY_BYTES);
    assert!(!batch.needs_flush(0).unwrap());
    assert!(batch.needs_flush(1).unwrap());
    let state = (
        batch.bytes(),
        batch.keys_for_test().len(),
        batch.keys_for_test().as_ptr(),
    );
    assert!(matches!(
        batch.push(generated_key(1, 2)),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!(
        (
            batch.bytes(),
            batch.keys_for_test().len(),
            batch.keys_for_test().as_ptr()
        ),
        state
    );
    drop(batch.take());
    assert!(matches!(
        batch.push(generated_key(MAX_SEEN_KEY_BYTES + 1, 3)),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!((batch.bytes(), batch.keys_for_test().len()), (0, 0));
    batch.set_bytes_for_test(usize::MAX); // Numeric fault injection, no impossible allocation.
    assert!(matches!(
        batch.needs_flush(1),
        Err(LibraryError::InvalidImport)
    ));
    assert!(matches!(
        batch.push(generated_key(1, 4)),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!(
        (batch.bytes(), batch.keys_for_test().len()),
        (usize::MAX, 0)
    );
    batch.set_bytes_for_test(0);
    batch.set_keys_for_test(Vec::new());
    assert!(matches!(
        batch.push(generated_key(1, 5)),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!((batch.bytes(), batch.keys_for_test().capacity()), (0, 0));
    let mut batch = SeenBatch::new();
    for index in 0..MAX_IMPORT_ROWS {
        batch.push(generated_key(40, index as u8)).unwrap();
    }
    assert!(batch.needs_flush(usize::MAX).unwrap()); // Row fence precedes addition.
    assert!(matches!(
        batch.push(generated_key(1, 6)),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!(batch.keys_for_test().len(), MAX_IMPORT_ROWS);
    assert_eq!(batch.bytes(), capacity_oracle(batch.keys_for_test()));
}

#[test]
fn seen_take_reset_survives_database_refusal_and_cancelled_payload() {
    for cancelled in [false, true] {
        let sandbox = Sandbox::new("seen-reset-error");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let control = ImportControl::new();
        let mut batch = SeenBatch::new();
        let key = if cancelled {
            generated_key(40, 1)
        } else {
            Vec::with_capacity(7)
        };
        batch.push(key).unwrap();
        let keys = batch.take(); // Same reset-before-call path as flush_seen.
        assert_eq!((batch.bytes(), batch.keys_for_test().len()), (0, 0));
        if cancelled {
            control.cancel();
        }
        let (reply, received) = mpsc::sync_channel(1);
        let response = execute(
            &db,
            ImportCommand {
                action: Action::Seen { keys, scan: None },
                reply,
            },
            &control,
        )
        .checked_cleanup()
        .unwrap();
        assert!(response.revision_required());
        response.deliver(&AtomicU64::new(0), db.revision().unwrap());
        let result = received.recv().unwrap();
        if cancelled {
            assert!(matches!(result, Err(LibraryError::ImportCancelled)));
        } else {
            assert!(matches!(result, Err(LibraryError::InvalidImport)));
        }
        assert_eq!((batch.bytes(), batch.keys_for_test().len()), (0, 0));
        batch.push(generated_key(40, 2)).unwrap();
        assert_eq!(batch.bytes(), capacity_oracle(batch.keys_for_test()));
        db.close().unwrap();
    }
}
