//! Synthetic allocation and original-reply lifetime controls; no audio device.
use super::*;
use crate::{performance_support::allocations, test_support::Sandbox, worker::LibraryWorker};

#[test]
fn changed_presence_never_allocates_a_pin_bank_and_first_pin_stays_bounded() {
    let sandbox = Sandbox::new("metadata-presence-pin-bank");
    let path = sandbox.paths.root().join("generated-音楽.wav");
    std::fs::write(&path, []).unwrap();
    let source = import_source::identify(&path).unwrap();
    let mut batch = SeenBatch::new();
    let key = source.path_key.clone();
    let spelling = source.path_bytes.clone();
    let (result, calls, bytes) = allocations(|| batch.push_path(key, spelling, None));
    result.unwrap();
    assert_eq!((calls, bytes), (0, 0));
    assert_eq!(batch.guards.capacity(), 0);

    let pin = import_source::open_verified(&source).unwrap();
    let key = source.path_key.clone();
    let spelling = source.path_bytes.clone();
    let (result, calls, bytes) = allocations(|| batch.push_path(key, spelling, Some(pin)));
    result.unwrap();
    assert_eq!(calls, 1);
    assert_eq!(batch.guards.capacity(), MAX_IMPORT_ROWS);
    assert_eq!(
        bytes,
        (MAX_IMPORT_ROWS * std::mem::size_of::<std::fs::File>()) as u64
    );
    let bank = batch.guards.as_ptr();
    for _ in 2..MAX_IMPORT_ROWS {
        let key = source.path_key.clone();
        let spelling = source.path_bytes.clone();
        let pin = import_source::open_verified(&source).unwrap();
        let (result, calls, bytes) = allocations(|| batch.push_path(key, spelling, Some(pin)));
        result.unwrap();
        assert_eq!((calls, bytes), (0, 0));
        assert_eq!(batch.guards.as_ptr(), bank);
    }
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
    drop(batch);
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_ok());
    let mut refused = SeenBatch::new();
    let key = vec![0; MAX_SEEN_KEY_BYTES + 1];
    let pin = import_source::open_verified(&source).unwrap();
    let (result, calls, bytes) = allocations(|| refused.push_path(key, Vec::new(), Some(pin)));
    assert!(matches!(result, Err(LibraryError::InvalidImport)));
    assert_eq!((calls, bytes), (0, 0));
    assert_eq!(
        (refused.len(), refused.guards.capacity(), refused.bytes()),
        (0, 0, 0)
    );
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_ok());
    println!(
        "PRESENCE_BANK unpinned_push_allocations=0 first_pin_bank_slots={MAX_IMPORT_ROWS} later_pin_allocations=0"
    );
}

fn row() -> ImportRow {
    ImportRow {
        path_key: vec![1],
        original_path: vec![65, 0],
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

#[test]
fn final_flush_preserves_original_replies_pins_and_acknowledged_prefix() {
    let sandbox = Sandbox::new("metadata-final-flush");
    let text_path = sandbox.paths.root().join("generated-text.wav");
    let seen_path = sandbox.paths.root().join("generated-seen.wav");
    std::fs::write(&text_path, []).unwrap();
    std::fs::write(&seen_path, []).unwrap();
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let (owner, control) = worker.import_test_owners();
    for final_flush in [false, true] {
        for failed_stage in [0, 1, 2] {
            let mut rows = ImportBatch::new().unwrap();
            let mut attempt = crate::database::metadata::TextAttempt::unavailable(
                1,
                crate::database::metadata::TextFailure::Partial,
            );
            attempt.source_guard = Some(
                import_source::open_verified(&import_source::identify(&text_path).unwrap())
                    .unwrap(),
            );
            rows.push_text(ImportEntry::new(row(), attempt)).unwrap();
            let mut seen = SeenBatch::new();
            let source = import_source::identify(&seen_path).unwrap();
            let pin = import_source::open_verified(&source).unwrap();
            seen.push_path(source.path_key, source.path_bytes, Some(pin))
                .unwrap();
            let (commands, pending) = mpsc::sync_channel(1);
            let client = Client::new(commands, owner.clone(), control.clone());
            let caller = thread::spawn(move || {
                let mut progress = ImportProgress {
                    committed: 7,
                    ..Default::default()
                };
                let result = if final_flush {
                    flush_final(rows, seen, None, &client, &mut progress)
                } else {
                    flush(&mut rows, None, &client, &mut progress)
                        .and_then(|()| flush_seen(&mut seen, None, &client))
                };
                (result, progress)
            });
            for stage in 1..=2 {
                let command = pending.recv_timeout(Duration::from_secs(10)).unwrap();
                assert!(matches!(
                    (&command.action, stage),
                    (Action::TextBatch { .. }, 1) | (Action::SeenPaths { .. }, 2)
                ));
                let pinned_path = if stage == 1 { &text_path } else { &seen_path };
                assert!(
                    std::fs::OpenOptions::new()
                        .write(true)
                        .open(pinned_path)
                        .is_err()
                );
                assert!(!caller.is_finished(), "caller escaped its original reply");
                let ImportCommand { action, reply } = command;
                drop(action); // SQL payload release precedes its authoritative ACK.
                if stage == 2 {
                    assert!(
                        std::fs::OpenOptions::new()
                            .write(true)
                            .open(&seen_path)
                            .is_err(),
                        "the serial scanner must retain the seen pin through its reply"
                    );
                }
                ImportReply {
                    reply,
                    result: if failed_stage == stage {
                        Err(LibraryError::InvalidImport)
                    } else {
                        Ok(Reply::Done(1))
                    },
                    revision_required: true,
                }
                .deliver(&AtomicU64::new(0), stage);
                if failed_stage == stage {
                    break;
                }
            }
            let (result, progress) = caller.join().unwrap();
            assert_eq!(result.is_ok(), failed_stage == 0);
            if failed_stage != 0 {
                assert!(matches!(result, Err(LibraryError::InvalidImport)));
            }
            assert_eq!(progress.committed, if failed_stage == 1 { 7 } else { 8 });
            assert!(
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(&text_path)
                    .is_ok()
            );
            assert!(
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(&seen_path)
                    .is_ok()
            );
            println!(
                "FINAL_FLUSH consuming={final_flush} failed_stage={failed_stage} original_replies_and_pins_retired=true committed={}",
                progress.committed
            );
        }
    }
    worker.request_shutdown();
    worker.finish_shutdown().unwrap();
}
