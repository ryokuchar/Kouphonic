//! Focused construction, ownership and exact admission boundaries for L1.
use super::*;
use crate::{
    database::metadata::TextFailure,
    eq_contract::{DomainRead, LoudnessReason, LoudnessSnapshot},
    library_fields::{FieldReadOutcome, FieldRegistry, FieldSnapshot},
    metadata::{
        loudness::tests::{facts, flac},
        technical::{Container, Facts},
        text::Snapshot,
    },
    test_support::Sandbox,
    worker::metadata::AttemptStatus,
};

// Independent expected carrier shape after configurable-field adoption. Both
// snapshots are inline alternatives; the static reader adapter owns no heap.
// Keep this oracle separate from TextAttempt::owned_bytes and its private enum.
#[allow(dead_code)]
enum ExpectedSnapshot {
    Legacy(Snapshot),
    Fields(FieldSnapshot),
}
#[allow(dead_code)]
struct ExpectedAttempt {
    loudness: Option<DomainRead<LoudnessSnapshot>>,
    mapping: u64,
    reader_adapter: &'static str,
    status: AttemptStatus,
    diagnostic: Option<Box<crate::library_fields::snapshot::NumberDiagnostic>>,
    snapshot: Option<ExpectedSnapshot>,
    source_guard: Option<std::fs::File>,
    technical: Option<Facts>,
}

fn row() -> ImportRow {
    ImportRow {
        path_key: vec![1],
        original_path: vec![b'a', 0],
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: String::new(),
        duration_frames: None,
        sample_rate: None,
        channels: None,
        file_bytes: None,
        modified_ns: None,
    }
}

fn complete(sandbox: &Sandbox) -> TextAttempt {
    complete_kind(sandbox, false)
}

fn complete_kind(sandbox: &Sandbox, fields: bool) -> TextAttempt {
    let path = sandbox.paths.root().join("generated.flac");
    flac(
        &path,
        &["TITLE=Generated Unicode 曲", "ARTIST=Generated Artist"],
    );
    let source = import_source::identify(&path).unwrap();
    let mut attempt = if fields {
        TextAttempt::read_fields(
            metadata::text::read_fields(
                &source,
                &FieldRegistry::default(),
                &AtomicBool::new(false),
            ),
            1,
        )
    } else {
        TextAttempt::read(
            metadata::text::read_source(
                &source,
                &metadata::text::Mapping::defaults(1).unwrap(),
                &AtomicBool::new(false),
            ),
            1,
        )
    };
    assert_eq!(attempt.status(), AttemptStatus::Complete);
    assert_eq!(attempt.snapshot().is_some(), !fields);
    assert_eq!(attempt.fields_snapshot().is_some(), fields);
    attempt.technical = Some(facts(&source, Container::Flac));
    attempt.source_guard = Some(import_source::open_verified(&source).unwrap());
    attempt.loudness = Some(DomainRead::Partial(LoudnessReason::UnsupportedCarrier));
    attempt
}

#[test]
fn attempt_layout_and_all_last_good_transitions_preserve_independent_owners() {
    assert_eq!(
        std::mem::size_of::<TextAttempt>(),
        std::mem::size_of::<ExpectedAttempt>()
    );
    assert_eq!(
        std::mem::align_of::<TextAttempt>(),
        std::mem::align_of::<ExpectedAttempt>()
    );
    let sandbox = Sandbox::new("astra-attempt-transition");
    for fields in [false, true] {
        for (failure, expected) in [
            (TextFailure::Partial, AttemptStatus::Partial),
            (TextFailure::Failed, AttemptStatus::Failed),
            (TextFailure::Offline, AttemptStatus::Offline),
            (TextFailure::SourceChanged, AttemptStatus::SourceChanged),
            (TextFailure::Limit, AttemptStatus::Limit),
        ] {
            let fresh = TextAttempt::unavailable(1, failure);
            assert_eq!(fresh.status(), expected);
            assert!(fresh.snapshot().is_none());
            assert!(fresh.fields_snapshot().is_none());
            let mut attempt = complete_kind(&sandbox, fields);
            let key = attempt.technical.as_ref().unwrap().object_key.as_ptr();
            let adapter = attempt.reader_adapter();
            let before = attempt.owned_bytes();
            let released = if fields {
                attempt.fields_snapshot().unwrap().retained_capacity_bytes()
            } else {
                attempt.snapshot().unwrap().retained_capacity_bytes()
            };
            assert!(released > 0);
            attempt.refuse(failure);
            assert_eq!(attempt.status(), expected);
            assert!(attempt.snapshot().is_none());
            assert!(attempt.fields_snapshot().is_none());
            assert_eq!(attempt.reader_adapter(), adapter);
            assert_eq!(attempt.owned_bytes(), before - released);
            assert_eq!(attempt.technical.as_ref().unwrap().object_key.as_ptr(), key);
            assert!(attempt.source_guard.as_ref().unwrap().metadata().is_ok());
            assert!(matches!(
                attempt.loudness,
                Some(DomainRead::Partial(LoudnessReason::UnsupportedCarrier))
            ));
            assert!(
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(sandbox.paths.root().join("generated.flac"))
                    .is_err()
            );
        }
    }
}

#[test]
fn attempt_exact_row_limit_then_text_and_loudness_downgrades_preserve_pin_and_facts() {
    use crate::database::import::MAX_IMPORT_ROW_BYTES;
    let sandbox = Sandbox::new("astra-attempt-limit");
    for fields in [false, true] {
        let mut attempt = complete_kind(&sandbox, fields);
        let mut row = row();
        let remaining = MAX_IMPORT_ROW_BYTES - row.owned_bytes() - attempt.owned_bytes();
        row.title = String::with_capacity(remaining);
        assert_eq!(
            row.owned_bytes() + attempt.owned_bytes(),
            MAX_IMPORT_ROW_BYTES
        );
        attempt.bound_for_commit(Some(&row));
        assert_eq!(attempt.status(), AttemptStatus::Complete);
        assert_eq!(attempt.fields_snapshot().is_some(), fields);
        row.title = String::with_capacity(remaining + 1);
        attempt.bound_for_commit(Some(&row));
        assert_eq!(attempt.status(), AttemptStatus::Limit);
        assert!(attempt.snapshot().is_none());
        assert!(attempt.fields_snapshot().is_none());
        assert!(matches!(
            attempt.loudness,
            Some(DomainRead::Partial(LoudnessReason::UnsupportedCarrier))
        ));
        assert!(attempt.technical.is_some());
        assert!(attempt.source_guard.as_ref().unwrap().metadata().is_ok());
        // If text removal alone cannot fit, preserve the original independent-domain
        // limit outcome. SQL still refuses an irreducibly oversized technical row.
        row.title = String::with_capacity(MAX_IMPORT_ROW_BYTES);
        attempt.bound_for_commit(Some(&row));
        assert!(matches!(
            attempt.loudness,
            Some(DomainRead::Failed(LoudnessReason::Limit))
        ));
        assert!(attempt.technical.is_some());
        assert!(attempt.source_guard.as_ref().unwrap().metadata().is_ok());
    }
}

fn entry_with_charge(owned: usize) -> ImportEntry {
    let mut row = row();
    let attempt = TextAttempt::unavailable(1, TextFailure::Partial);
    let base = row.owned_bytes() + attempt.owned_bytes();
    row.title =
        String::with_capacity(owned.checked_sub(base).expect(
            "Synthetic entry charge must cover the current mandatory row and attempt owners",
        ));
    let entry = ImportEntry::new(row, attempt);
    assert_eq!(entry.owned, owned);
    entry
}

#[test]
fn membership_handoff_keeps_exact_payload_and_no_successor_allocation() {
    let mut rows = ImportBatch::new().unwrap();
    rows.push_text(entry_with_charge(4096)).unwrap();
    let deferred_row_bytes = rows.rows.capacity() * std::mem::size_of::<ImportRow>();
    let before = (rows.rows.as_ptr(), rows.text.as_ptr(), rows.bytes);
    let payload = crate::playback::pcm::assert_no_heap(|| rows.handoff());
    assert_eq!(
        (payload.rows.as_ptr(), payload.text.as_ptr(), payload.bytes),
        before
    );
    assert_eq!((payload.rows.len(), payload.text.len()), (1, 1));
    assert_eq!(
        (rows.rows.capacity(), rows.text.capacity(), rows.bytes),
        (0, 0, 0)
    );
    assert!(payload.rows[0].path_key == [1]);
    drop(payload);
    rows = ImportBatch::new().unwrap();
    rows.push_text(entry_with_charge(4096)).unwrap();
    assert_eq!((rows.rows.len(), rows.text.len()), (1, 1));

    let mut seen = SeenBatch::new();
    // Include unpaired UTF-16: identity and spelling are transferred byte-for-byte.
    let spelling = vec![65, 0, 0, 0xd8];
    seen.push_path(vec![1, 2], spelling.clone(), None).unwrap();
    let deferred_seen_bytes = seen.paths.capacity() * std::mem::size_of::<(Vec<u8>, Vec<u8>)>()
        + seen.guards.capacity() * std::mem::size_of::<std::fs::File>();
    let before = (seen.paths.as_ptr(), seen.guards.as_ptr(), seen.bytes);
    let payload = crate::playback::pcm::assert_no_heap(|| seen.handoff());
    assert_eq!(
        (
            payload.paths.as_ptr(),
            payload.guards.as_ptr(),
            payload.bytes
        ),
        before
    );
    assert_eq!(payload.paths, [(vec![1, 2], spelling)]);
    assert_eq!(
        (
            seen.paths.capacity(),
            seen.guards.capacity(),
            seen.keys.capacity(),
            seen.bytes
        ),
        (0, 0, 0, 0)
    );
    println!(
        "MEMBERSHIP_HANDOFF deferred_successor_row_bytes={deferred_row_bytes} deferred_successor_seen_bytes={deferred_seen_bytes} handoff_allocations=0 handoff_frees=0; production outer capacities only, no process-memory claim"
    );
}

#[test]
fn membership_text_handoff_waits_for_reply_preserves_error_and_refills() {
    use crate::worker::LibraryWorker;
    let sandbox = Sandbox::new("membership-text-handoff");
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let (owner, control) = worker.import_test_owners();
    for fail in [false, true] {
        let mut attempt = complete(&sandbox);
        let pin_path = sandbox.paths.root().join("generated.flac");
        // This tests the original transport owner; SQL transaction semantics
        // remain covered by the real database controls selected alongside it.
        attempt.technical = None;
        let mut batch = ImportBatch::new().unwrap();
        batch.push_text(ImportEntry::new(row(), attempt)).unwrap();
        let pointers = (batch.rows.as_ptr() as usize, batch.text.as_ptr() as usize);
        let (commands, pending) = mpsc::sync_channel(1);
        let client = Client::new(commands, owner.clone(), control.clone());
        struct Caller {
            thread: Option<JoinHandle<(Result<(), LibraryError>, ImportBatch, ImportProgress)>>,
            worker: Arc<Control>,
        }
        impl Drop for Caller {
            fn drop(&mut self) {
                if let Some(thread) = self.thread.take() {
                    self.worker.terminate(&LibraryError::Closed);
                    let _ = thread.join();
                }
            }
        }
        let mut caller = Caller {
            thread: Some(thread::spawn(move || {
                let mut progress = ImportProgress {
                    committed: 7,
                    ..Default::default()
                };
                let result = flush(&mut batch, None, &client, &mut progress);
                (result, batch, progress)
            })),
            worker: owner.clone(),
        };
        let command = pending.recv_timeout(Duration::from_secs(10)).unwrap();
        let Action::TextBatch { ref batch, .. } = command.action else {
            panic!("paired payload required")
        };
        assert_eq!(
            (batch.rows.as_ptr() as usize, batch.text.as_ptr() as usize),
            pointers
        );
        assert_eq!((batch.rows.len(), batch.text.len()), (1, 1));
        assert!(
            batch.text[0]
                .source_guard
                .as_ref()
                .unwrap()
                .metadata()
                .is_ok()
        );
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(&pin_path)
                .is_err()
        );
        assert!(!caller.thread.as_ref().unwrap().is_finished());
        let ImportCommand { action, reply } = command;
        drop(action); // Actual SQL owner retires the payload before its reply.
        ImportReply {
            reply,
            result: if fail {
                Err(LibraryError::InvalidImport)
            } else {
                Ok(Reply::Done(1))
            },
            revision_required: true,
        }
        .deliver(&AtomicU64::new(0), 1);
        let (result, reset, progress) = caller.thread.take().unwrap().join().unwrap();
        if fail {
            assert!(matches!(result, Err(LibraryError::InvalidImport)));
        } else {
            result.unwrap();
        }
        assert_eq!(progress.committed, if fail { 7 } else { 8 });
        assert_eq!((reset.rows.len(), reset.text.len()), (0, 0));
        assert_eq!(reset.rows.capacity(), MAX_IMPORT_ROWS);
        assert_eq!(
            reset.bytes,
            MAX_IMPORT_ROWS * std::mem::size_of::<ImportRow>()
        );
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(&pin_path)
                .is_ok()
        );
    }
    worker.request_shutdown();
    worker.finish_shutdown().unwrap();
}

#[test]
fn paired_batch_exact_byte_boundary_and_refusal_leave_pairs_and_allocations_intact() {
    use crate::database::import::MAX_IMPORT_ROW_BYTES;
    let mut batch = ImportBatch::new().unwrap();
    let first = entry_with_charge(MAX_IMPORT_ROW_BYTES);
    assert!(!batch.needs_flush_text(&first).unwrap());
    let pointers = (batch.rows.as_ptr(), batch.text.as_ptr());
    crate::playback::pcm::assert_no_heap(|| batch.push_text(first)).unwrap();
    batch
        .push_text(entry_with_charge(MAX_IMPORT_ROW_BYTES))
        .unwrap();
    let remaining = MAX_IMPORT_BATCH_BYTES - batch.bytes;
    let last = entry_with_charge(remaining);
    assert!(!batch.needs_flush_text(&last).unwrap());
    crate::playback::pcm::assert_no_heap(|| batch.push_text(last)).unwrap();
    assert_eq!(batch.bytes, MAX_IMPORT_BATCH_BYTES);
    assert!(!batch.needs_flush(0).unwrap());
    assert!(batch.needs_flush(1).unwrap());
    assert_eq!(batch.rows.len(), batch.text.len());
    let len = batch.len();
    assert!(matches!(
        batch.push_text(entry_with_charge(4096)),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!(
        (batch.rows.len(), batch.text.len(), batch.bytes),
        (len, len, MAX_IMPORT_BATCH_BYTES)
    );
    assert_eq!((batch.rows.as_ptr(), batch.text.as_ptr()), pointers);
    let payload = std::mem::replace(&mut batch, ImportBatch::new().unwrap());
    assert_eq!(payload.rows.len(), payload.text.len());
    assert_eq!((batch.rows.len(), batch.text.len()), (0, 0));
    assert_eq!(
        batch.bytes,
        MAX_IMPORT_ROWS * std::mem::size_of::<ImportRow>()
    );
}

#[test]
fn paired_batch_row_boundary_never_grows_either_outer_allocation() {
    let mut batch = ImportBatch::new().unwrap();
    // 4 KiB covers the current mandatory payload; 32 entries still fit well
    // below the byte ceiling, so this remains an independent row-limit test.
    let entry = entry_with_charge(4096);
    assert!(!batch.needs_flush_text(&entry).unwrap());
    let pointers = (batch.rows.as_ptr(), batch.text.as_ptr());
    for _ in 0..MAX_IMPORT_ROWS {
        let entry = entry_with_charge(4096);
        assert!(!batch.needs_flush_text(&entry).unwrap());
        crate::playback::pcm::assert_no_heap(|| batch.push_text(entry)).unwrap();
        assert_eq!(batch.rows.len(), batch.text.len());
    }
    assert!(batch.needs_flush(usize::MAX).unwrap());
    assert!(matches!(
        batch.push_text(entry_with_charge(4096)),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!((batch.rows.as_ptr(), batch.text.as_ptr()), pointers);
    assert_eq!(batch.len(), MAX_IMPORT_ROWS);
    assert!(batch.bytes < MAX_IMPORT_BATCH_BYTES);
}

#[test]
fn seen_pairs_admit_exact_capacity_and_reject_without_partial_insert() {
    let mut batch = SeenBatch::new();
    let key = Vec::with_capacity(1);
    let path = Vec::with_capacity(MAX_SEEN_KEY_BYTES - 1);
    assert!(!batch.needs_flush(key.capacity() + path.capacity()).unwrap());
    let outer = batch.paths.as_ptr();
    crate::playback::pcm::assert_no_heap(|| batch.push_path(key, path, None)).unwrap();
    assert_eq!(batch.bytes, MAX_SEEN_KEY_BYTES);
    assert!(matches!(
        batch.push_path(vec![2], vec![3], None),
        Err(LibraryError::InvalidImport)
    ));
    assert_eq!(
        (batch.paths.len(), batch.bytes, batch.paths.as_ptr()),
        (1, MAX_SEEN_KEY_BYTES, outer)
    );
}

#[test]
fn complete_payload_charge_matches_original_attempt_oracle() {
    let sandbox = Sandbox::new("astra-complete-charge");
    let path = sandbox.paths.root().join("complete.flac");
    flac(
        &path,
        &[
            "TITLE=Generated Unicode \u{65e5}",
            "ARTIST=Generated",
            "REPLAYGAIN_TRACK_GAIN=-7",
        ],
    );
    let source = import_source::identify(&path).unwrap();
    let facts = facts(&source, Container::Flac);
    let outcome = metadata::text::read_source(
        &source,
        &metadata::text::Mapping::defaults(1).unwrap(),
        &AtomicBool::new(false),
    );
    let metadata::text::ReadOutcome::Complete { ref snapshot, .. } = outcome else {
        panic!("complete text required")
    };
    assert!(
        snapshot
            .fields()
            .iter()
            .any(|field| !field.values.is_empty())
    );
    let text_bytes = snapshot.retained_capacity_bytes();
    let technical_bytes = facts.object_key.capacity();
    let loudness = metadata::loudness::read_source(&source, &facts, &AtomicBool::new(false));
    let DomainRead::Complete(ref snapshot) = loudness else {
        panic!("complete loudness required")
    };
    let loudness_bytes = snapshot.source.object_key.as_slice().len();
    assert!(text_bytes > 0 && technical_bytes > 0 && loudness_bytes > 0);
    // Independent current-layout/charge arithmetic; the text-snapshot
    // component supplies its own retained capacities, never attempt.owned_bytes().
    let expected =
        std::mem::size_of::<ExpectedAttempt>() + text_bytes + technical_bytes + loudness_bytes;
    let mut attempt = TextAttempt::read(outcome, 1);
    attempt.technical = Some(facts);
    attempt.loudness = Some(loudness);
    attempt.source_guard = Some(import_source::open_verified(&source).unwrap());
    assert_eq!(attempt.owned_bytes(), expected);
    let row = row();
    let row_bytes = row.owned_bytes();
    assert_eq!(ImportEntry::new(row, attempt).owned, row_bytes + expected);
}

#[test]
fn fields_payload_charge_includes_captured_registry_and_selected_values_once() {
    let sandbox = Sandbox::new("attempt-fields-charge");
    let path = sandbox.paths.root().join("fields.flac");
    flac(
        &path,
        &[
            "TITLE=Generated Unicode 曲",
            "ARTIST=First;Second",
            "REPLAYGAIN_TRACK_GAIN=-7",
        ],
    );
    let source = import_source::identify(&path).unwrap();
    let facts = facts(&source, Container::Flac);
    let outcome =
        metadata::text::read_fields(&source, &FieldRegistry::default(), &AtomicBool::new(false));
    let FieldReadOutcome::Complete { ref snapshot, .. } = outcome else {
        panic!("complete field snapshot required")
    };
    snapshot.validate().unwrap();
    let title = snapshot
        .fields
        .iter()
        .find(|f| f.id == crate::library_fields::FieldId::TITLE)
        .unwrap();
    assert_eq!(title.values[0].text, "Generated Unicode 曲");
    let artist = snapshot
        .fields
        .iter()
        .find(|f| f.id == crate::library_fields::FieldId::ARTIST)
        .unwrap();
    assert_eq!(
        artist
            .values
            .iter()
            .map(|v| v.text.as_str())
            .collect::<Vec<_>>(),
        ["First", "Second"]
    );
    let registry_bytes = snapshot.mapping.retained_capacity_bytes();
    let selected_bytes = snapshot.retained_capacity_bytes();
    assert!(registry_bytes > 0 && selected_bytes > registry_bytes);
    let technical_bytes = facts.object_key.capacity();
    let loudness = metadata::loudness::read_source(&source, &facts, &AtomicBool::new(false));
    let DomainRead::Complete(ref snapshot) = loudness else {
        panic!("complete loudness required")
    };
    let loudness_bytes = snapshot.source.object_key.as_slice().len();
    let expected =
        std::mem::size_of::<ExpectedAttempt>() + selected_bytes + technical_bytes + loudness_bytes;
    let mut attempt = TextAttempt::read_fields(outcome, 1);
    attempt.technical = Some(facts);
    attempt.loudness = Some(loudness);
    attempt.source_guard = Some(import_source::open_verified(&source).unwrap());
    assert!(attempt.snapshot().is_none());
    assert_eq!(
        attempt.reader_adapter(),
        crate::library_fields::FIELD_ADAPTER_ID
    );
    assert_eq!(attempt.owned_bytes(), expected);
    let row = row();
    let row_bytes = row.owned_bytes();
    assert_eq!(ImportEntry::new(row, attempt).owned, row_bytes + expected);
    println!(
        "ATTEMPT_FIELDS inline_bytes={} captured_registry_bytes={registry_bytes} selected_snapshot_bytes={selected_bytes} technical_key_bytes={technical_bytes} loudness_key_bytes={loudness_bytes} expected_charge={expected}",
        std::mem::size_of::<ExpectedAttempt>()
    );
}

#[test]
fn refresh_without_technical_row_enforces_attempt_budget() {
    use crate::database::import::MAX_IMPORT_ROW_BYTES;

    let sandbox = Sandbox::new("refresh-without-row-limit");
    let complete = complete_kind(&sandbox, true);
    let mut snapshot = complete.fields_snapshot().unwrap().clone();
    snapshot.adapter.reserve_exact(MAX_IMPORT_ROW_BYTES);
    let mut attempt = TextAttempt::read_fields(
        FieldReadOutcome::Complete { snapshot, stats: Default::default() },
        complete.mapping,
    );
    attempt.loudness = Some(DomainRead::Partial(LoudnessReason::UnsupportedCarrier));

    assert!(attempt.owned_bytes() > MAX_IMPORT_ROW_BYTES);
    attempt.bound_for_commit(None);
    assert_eq!(attempt.status(), AttemptStatus::Limit);
    assert!(attempt.fields_snapshot().is_none());
    assert!(attempt.owned_bytes() <= MAX_IMPORT_ROW_BYTES);
    assert!(matches!(attempt.loudness, Some(DomainRead::Partial(LoudnessReason::UnsupportedCarrier))));
}

#[test]
fn production_seen_32_pairs_keep_guards_until_consumed_success_or_error_reply() {
    use crate::worker::LibraryWorker;
    let sandbox = Sandbox::new("astra-seen-guards");
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let (owner, control) = worker.import_test_owners();
    for fail in [false, true] {
        let mut batch = SeenBatch::new();
        let mut files = Vec::new();
        let mut outer = (batch.paths.as_ptr(), batch.guards.as_ptr());
        let mut expected = 0;
        for index in 0..MAX_IMPORT_ROWS {
            let path = sandbox
                .paths
                .root()
                .join(format!("seen-{fail}-{index}.flac"));
            flac(&path, &[]);
            let source = import_source::identify(&path).unwrap();
            let guard = import_source::open_verified(&source).unwrap();
            expected += source.path_key.capacity() + source.path_bytes.capacity();
            if index == 0 {
                // The first real pin now acquires the bounded bank. Its exact
                // allocation is checked by metadata_job_backpressure; later
                // inserts must retain this bank without allocating or freeing.
                batch.push_path(source.path_key, source.path_bytes, Some(guard)).unwrap();
                outer.1 = batch.guards.as_ptr();
            } else {
                crate::playback::pcm::assert_no_heap(|| {
                    batch.push_path(source.path_key, source.path_bytes, Some(guard))
                })
                .unwrap();
            }
            assert_eq!(batch.bytes, expected);
            assert_eq!((batch.paths.as_ptr(), batch.guards.as_ptr()), outer);
            files.push(path);
        }
        assert_eq!((batch.paths.len(), batch.guards.len()), (32, 32));
        assert!(batch.needs_flush(0).unwrap());
        let (commands, pending) = mpsc::sync_channel(1);
        let client = Client::new(commands, owner.clone(), control.clone());
        // A scope guard always publishes worker termination before joining a
        // failed caller, so a test assertion cannot strand a retained reply.
        struct Caller {
            thread: Option<JoinHandle<(Result<(), LibraryError>, SeenBatch)>>,
            worker: Arc<Control>,
        }
        impl Drop for Caller {
            fn drop(&mut self) {
                if let Some(thread) = self.thread.take() {
                    self.worker.terminate(&LibraryError::Closed);
                    let _ = thread.join();
                }
            }
        }
        let mut caller = Caller {
            thread: Some(thread::spawn(move || {
                let result = flush_seen(&mut batch, None, &client);
                (result, batch)
            })),
            worker: owner.clone(),
        };
        let command = pending.recv_timeout(Duration::from_secs(10)).unwrap();
        let Action::SeenPaths { ref paths, .. } = command.action else {
            panic!("production path payload required")
        };
        assert_eq!(paths.len(), 32);
        for (pair, path) in paths.iter().zip(&files) {
            let source = import_source::identify(path).unwrap();
            assert_eq!(pair, &(source.path_key, source.path_bytes));
            assert!(
                std::fs::OpenOptions::new().write(true).open(path).is_err(),
                "pin must refuse a writer before reply"
            );
        }
        assert!(!caller.thread.as_ref().unwrap().is_finished());
        ImportReply {
            reply: command.reply,
            result: if fail {
                Err(LibraryError::InvalidImport)
            } else {
                Ok(Reply::Done(32))
            },
            revision_required: true,
        }
        .deliver(&AtomicU64::new(0), 1);
        let (result, reset) = caller.thread.take().unwrap().join().unwrap();
        assert_eq!(result.is_err(), fail);
        assert_eq!(
            (reset.paths.len(), reset.guards.len(), reset.bytes),
            (0, 0, 0)
        );
        for path in &files {
            assert!(
                std::fs::OpenOptions::new().write(true).open(path).is_ok(),
                "pin must retire after consumed reply"
            );
        }
    }
    worker.request_shutdown();
    worker.finish_shutdown().unwrap();
}
