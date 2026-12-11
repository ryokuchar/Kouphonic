// GPL-3.0-only. Synthetic files only; real import/SQL/metadata owners.
use super::*;
use crate::{
    metadata::text,
    test_support::Sandbox,
    worker::{LibraryWorker, SourceId, SourceKind},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

struct RealProbe;
impl metadata::technical::Probe for RealProbe {
    fn probe(
        &self,
        source: &import_source::IdentifiedSource,
        cancel: &AtomicBool,
    ) -> Result<metadata::technical::Facts, metadata::technical::ProbeError> {
        use metadata::technical::{Facts, ProbeError};
        if cancel.load(Ordering::Acquire) {
            return Err(ProbeError::Canceled);
        }
        let inspection = crate::decoder_provider::inspect(
            source.clone(),
            crate::decoder_core::Cancellation::default(),
        )
        .map_err(|_| ProbeError::Backend)?;
        Facts::from_symphonia(source, inspection.technical().ok_or(ProbeError::Backend)?)
    }
}
fn wait(mut predicate: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !predicate() {
        assert!(start.elapsed() < Duration::from_secs(20));
        thread::yield_now();
    }
}
fn retired(worker: &LibraryWorker, id: u64) -> ImportProgress {
    wait(|| {
        let p = worker.import_progress();
        p.request_id == id && p.retired
    });
    worker.import_progress()
}
fn details(worker: &LibraryWorker) -> crate::worker::MetadataDetails {
    worker
        .try_metadata_details(crate::query::TrackId::new(1).unwrap(), 0, None, 70)
        .unwrap();
    let mut result = None;
    wait(|| {
        result = worker.poll_metadata_details();
        result.is_some()
    });
    let crate::worker::DetailsResponse::Page(page) = result.unwrap().result.unwrap() else {
        panic!("Expected current page")
    };
    page
}
fn sources(worker: &LibraryWorker) -> Vec<(i64, u64)> {
    worker.try_list_sources(0, 71).unwrap();
    let mut result = None;
    wait(|| {
        result = worker.poll_source_result();
        result.is_some()
    });
    let crate::worker::SourceResponse::Page(page) = result.unwrap().result.unwrap() else {
        panic!("Expected source page")
    };
    assert!(page.next_after_id.is_none());
    page.sources
        .iter()
        .map(|s| (s.id.get(), s.track_count))
        .collect()
}
fn add(worker: &LibraryWorker, kind: SourceKind, path: &Path) {
    let p = retired(
        worker,
        worker
            .try_import_source_with_mapping(kind, path, text::Mapping::defaults(1).unwrap())
            .unwrap(),
    );
    assert_eq!(p.errors, 0);
}
fn setup(name: &str) -> (Sandbox, LibraryWorker, PathBuf, PathBuf) {
    let sandbox = Sandbox::new(name);
    let first = sandbox.paths.root().join("first.wav");
    let alias = sandbox.paths.root().join("alias.wav");
    crate::import::tests::tagged_wav(&first, "Shared original");
    std::fs::hard_link(&first, &alias).unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.install_technical_probe(Arc::new(RealProbe)).unwrap();
    add(&worker, SourceKind::File, &first);
    add(&worker, SourceKind::File, &alias);
    (sandbox, worker, first, alias)
}
fn refresh(worker: &LibraryWorker) -> ImportProgress {
    retired(
        worker,
        worker
            .try_refresh_metadata(text::Mapping::defaults(2).unwrap())
            .unwrap(),
    )
}
fn preserved(before: &crate::worker::MetadataDetails, after: &crate::worker::MetadataDetails) {
    assert_eq!(
        after.applied_mapping_revision,
        before.applied_mapping_revision
    );
    assert_eq!(after.snapshot_revision, before.snapshot_revision);
    assert_eq!(after.applied_file_bytes, before.applied_file_bytes);
    assert_eq!(after.applied_modified_ns, before.applied_modified_ns);
    assert_eq!(after.values.len(), before.values.len());
    for (a, b) in after.values.iter().zip(&before.values) {
        assert_eq!(a.value, b.value);
    }
}
#[test]
fn missing_and_replaced_first_alias_use_live_registered_object_once() {
    for replaced in [false, true] {
        let (_sandbox, worker, first, alias) = setup("metadata-alias-fallback");
        let bytes = std::fs::read(&alias).unwrap();
        let key = import_source::identify(&alias).unwrap().path_key;
        let memberships = sources(&worker);
        std::fs::remove_file(&first).unwrap();
        if replaced {
            crate::import::tests::tagged_wav(&first, "Replacement");
        }
        let p = refresh(&worker);
        assert_eq!(
            (
                p.status,
                p.target,
                p.processed,
                p.committed,
                p.errors,
                p.offline,
                p.stale
            ),
            (ImportStatus::Completed, 1, 1, 1, 0, 0, 0)
        );
        assert_eq!(details(&worker).applied_mapping_revision, Some(2));
        assert_eq!(sources(&worker), memberships);
        assert_eq!(key, import_source::identify(&alias).unwrap().path_key);
        let (_, c) = worker.import_test_owners();
        assert_eq!(c.refresh_alias_probes.load(Ordering::Relaxed), 2);
        // Retain the scout's causal removal control, now also green before removal.
        worker
            .try_remove_source(
                SourceId::new(1).unwrap(),
                Some(crate::query::TrackId::new(1).unwrap()),
                72,
            )
            .unwrap();
        let mut removal = None;
        wait(|| {
            removal = worker.poll_source_result();
            removal.is_some()
        });
        let crate::worker::SourceResponse::Removed(removed) = removal.unwrap().result.unwrap()
        else {
            panic!("Expected removal")
        };
        assert_eq!(removed.deleted_tracks, 0);
        assert!(removed.watched_track_available);
        let p = retired(
            &worker,
            worker
                .try_refresh_metadata(text::Mapping::defaults(3).unwrap())
                .unwrap(),
        );
        assert_eq!((p.target, p.committed, p.errors), (1, 1, 0));
        assert_eq!(details(&worker).applied_mapping_revision, Some(3));
        worker.shutdown().unwrap();
        assert_eq!(std::fs::read(&alias).unwrap(), bytes);
        println!(
            "fallback replaced={replaced}: one object committed; memberships/identity/bytes preserved; obsolete-source removal control passed"
        );
    }
}
#[test]
fn healthy_first_alias_keeps_registration_order_and_single_read() {
    let (_sandbox, worker, first, alias) = setup("metadata-alias-healthy");
    let bytes = std::fs::read(&first).unwrap();
    let p = refresh(&worker);
    assert_eq!((p.target, p.processed, p.committed, p.errors), (1, 1, 1, 0));
    assert_eq!(details(&worker).applied_mapping_revision, Some(2));
    let (_, c) = worker.import_test_owners();
    assert_eq!(c.refresh_alias_probes.load(Ordering::Relaxed), 1);
    worker.shutdown().unwrap();
    assert_eq!(std::fs::read(first).unwrap(), bytes);
    assert_eq!(std::fs::read(alias).unwrap(), bytes);
}
#[test]
fn all_registered_aliases_unusable_preserve_last_good_and_ignore_unregistered_link() {
    for replaced in [false, true] {
        let (sandbox, worker, first, alias) = setup("metadata-alias-exhausted");
        let unregistered = sandbox.paths.root().join("unregistered.wav");
        std::fs::hard_link(&alias, &unregistered).unwrap();
        let bytes = std::fs::read(&unregistered).unwrap();
        let old = details(&worker);
        let memberships = sources(&worker);
        std::fs::remove_file(&first).unwrap();
        std::fs::remove_file(&alias).unwrap();
        if replaced {
            crate::import::tests::tagged_wav(&alias, "Replacement");
        }
        let p = refresh(&worker);
        assert_eq!(
            (p.status, p.target, p.processed, p.committed, p.errors),
            (ImportStatus::Incomplete, 1, 1, 0, 1)
        );
        assert_eq!((p.offline, p.stale), if replaced { (0, 1) } else { (1, 0) });
        let after = details(&worker);
        preserved(&old, &after);
        assert_eq!(after.attempted_mapping_revision, Some(2));
        assert_eq!(
            after.attempt_status,
            Some(if replaced {
                AttemptStatus::SourceChanged
            } else {
                AttemptStatus::Offline
            })
        );
        assert_eq!(sources(&worker), memberships);
        let (_, c) = worker.import_test_owners();
        assert_eq!(c.refresh_alias_probes.load(Ordering::Relaxed), 2);
        worker.shutdown().unwrap();
        assert_eq!(std::fs::read(unregistered).unwrap(), bytes);
    }
}
#[test]
fn duplicate_membership_paths_are_skipped_across_single_candidate_pages() {
    let sandbox = Sandbox::new("metadata-alias-keyset");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker.install_technical_probe(Arc::new(RealProbe)).unwrap();
    let mut paths = Vec::new();
    for i in 0..6 {
        let folder = sandbox.paths.root().join(format!("folder-{i}"));
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("fixture.wav");
        if i == 0 {
            crate::import::tests::tagged_wav(&path, "Shared original");
        } else {
            std::fs::hard_link(&paths[0], &path).unwrap();
        }
        add(&worker, SourceKind::File, &path);
        add(&worker, SourceKind::Folder, &folder);
        paths.push(path);
    }
    let memberships = sources(&worker);
    assert_eq!(memberships.len(), 12);
    assert!(memberships.iter().all(|(_, count)| *count == 1));
    let bytes = std::fs::read(&paths[5]).unwrap();
    for path in &paths[..5] {
        std::fs::remove_file(path).unwrap();
    }
    let p = refresh(&worker);
    assert_eq!((p.target, p.processed, p.committed, p.errors), (1, 1, 1, 0));
    let (_, c) = worker.import_test_owners();
    assert_eq!(c.refresh_alias_probes.load(Ordering::Relaxed), 6);
    assert_eq!(sources(&worker), memberships);
    assert_eq!(details(&worker).applied_mapping_revision, Some(2));
    worker.shutdown().unwrap();
    assert_eq!(std::fs::read(&paths[5]).unwrap(), bytes);
}
#[test]
fn cancellation_between_candidates_preserves_snapshot_and_busy_until_retirement() {
    let (_sandbox, worker, first, _alias) = setup("metadata-alias-cancel");
    let old = details(&worker);
    std::fs::remove_file(first).unwrap();
    let (_, c) = worker.import_test_owners();
    let held = c.refresh_alias_gate.arm();
    let id = worker
        .try_refresh_metadata(text::Mapping::defaults(2).unwrap())
        .unwrap();
    wait(|| c.refresh_alias_gate.reached.load(Ordering::Acquire));
    assert_eq!(c.refresh_alias_probes.load(Ordering::Relaxed), 1);
    assert!(worker.cancel_metadata_refresh(id));
    assert_eq!(
        worker.try_refresh_metadata(text::Mapping::defaults(3).unwrap()),
        Err(Admission::ImportBusy)
    );
    assert_eq!(
        worker.try_remove_source(SourceId::new(1).unwrap(), None, 73),
        Err(Admission::ImportBusy)
    );
    assert!(!worker.import_progress().retired);
    drop(held);
    let p = retired(&worker, id);
    assert_eq!(
        (p.status, p.processed, p.committed, p.errors),
        (ImportStatus::Cancelled, 0, 0, 0)
    );
    assert_eq!(c.refresh_alias_probes.load(Ordering::Relaxed), 1);
    preserved(&old, &details(&worker));
    assert_eq!(refresh(&worker).committed, 1);
    worker.shutdown().unwrap();
}
#[test]
fn replacement_before_next_candidate_pin_is_rejected() {
    let (sandbox, worker, first, alias) = setup("metadata-alias-before-pin");
    let old = details(&worker);
    let unregistered = sandbox.paths.root().join("unregistered.wav");
    std::fs::hard_link(&alias, &unregistered).unwrap();
    std::fs::remove_file(first).unwrap();
    let (_, c) = worker.import_test_owners();
    let held = c.refresh_alias_gate.arm();
    let id = worker
        .try_refresh_metadata(text::Mapping::defaults(2).unwrap())
        .unwrap();
    wait(|| c.refresh_alias_gate.reached.load(Ordering::Acquire));
    std::fs::remove_file(&alias).unwrap();
    crate::import::tests::tagged_wav(&alias, "Replacement");
    drop(held);
    let p = retired(&worker, id);
    assert_eq!((p.processed, p.committed, p.errors, p.stale), (1, 0, 1, 1));
    preserved(&old, &details(&worker));
    worker.shutdown().unwrap();
}
#[test]
fn selected_alias_stays_pinned_through_commit_and_late_cancel() {
    let (_sandbox, worker, first, alias) = setup("metadata-alias-pinned");
    let old = details(&worker);
    std::fs::remove_file(first).unwrap();
    let (_, c) = worker.import_test_owners();
    for cancel in [false, true] {
        let held = c.refresh_commit_gate.arm();
        let id = worker
            .try_refresh_metadata(text::Mapping::defaults(if cancel { 3 } else { 2 }).unwrap())
            .unwrap();
        wait(|| c.refresh_commit_gate.reached.load(Ordering::Acquire));
        assert!(std::fs::remove_file(&alias).is_err());
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(&alias)
                .is_err()
        );
        if cancel {
            assert!(worker.cancel_metadata_refresh(id));
        }
        drop(held);
        let p = retired(&worker, id);
        assert_eq!(
            (p.processed, p.committed),
            if cancel { (0, 0) } else { (1, 1) }
        );
        assert_eq!(details(&worker).applied_mapping_revision, Some(2));
    }
    assert_ne!(details(&worker).snapshot_revision, old.snapshot_revision);
    worker.shutdown().unwrap();
}
struct FailingProbe(Arc<AtomicU64>);
impl metadata::technical::Probe for FailingProbe {
    fn probe(
        &self,
        _source: &import_source::IdentifiedSource,
        _cancel: &AtomicBool,
    ) -> Result<metadata::technical::Facts, metadata::technical::ProbeError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Err(metadata::technical::ProbeError::Backend)
    }
}
#[test]
fn pinned_object_probe_failure_is_final_and_preserves_last_good() {
    let (_sandbox, worker, first, _alias) = setup("metadata-alias-real-failure");
    let old = details(&worker);
    crate::import::tests::tagged_wav(&first, "Changed content with a new size");
    let probes = Arc::new(AtomicU64::new(0));
    worker
        .install_technical_probe(Arc::new(FailingProbe(probes.clone())))
        .unwrap();
    let p = refresh(&worker);
    assert_eq!((p.processed, p.committed, p.errors), (1, 0, 1));
    assert_eq!(probes.load(Ordering::Relaxed), 1);
    let (_, c) = worker.import_test_owners();
    assert_eq!(c.refresh_alias_probes.load(Ordering::Relaxed), 1);
    let after = details(&worker);
    assert_eq!(after.attempt_status, Some(AttemptStatus::Failed));
    preserved(&old, &after);
    worker.shutdown().unwrap();
}
#[test]
fn md_r1_02_mapper_retains_limit_and_other_outcome_classes() {
    use text::{ReadFailure, ReadOutcome};
    for (failure, status) in [
        (ReadFailure::Limit("value bytes"), AttemptStatus::Limit),
        (ReadFailure::Malformed("invalid"), AttemptStatus::Failed),
        (ReadFailure::Parser, AttemptStatus::Failed),
        (ReadFailure::IoOrSourceChanged, AttemptStatus::Failed),
        (ReadFailure::Canceled, AttemptStatus::Failed),
    ] {
        let attempt = TextAttempt::read(
            ReadOutcome::Failed {
                failure,
                stats: Default::default(),
            },
            7,
        );
        assert_eq!(attempt.status(), status);
        assert_eq!(attempt.mapping, 7);
        assert!(attempt.snapshot().is_none());
    }
    let partial = TextAttempt::read(
        ReadOutcome::Partial {
            reason: "unsupported",
            stats: Default::default(),
        },
        7,
    );
    assert_eq!(partial.status(), AttemptStatus::Partial);
    assert!(partial.snapshot().is_none());
    let (_sandbox, worker, first, _alias) = setup("metadata-limit-map-complete");
    let outcome = text::read_source(
        &import_source::identify(&first).unwrap(),
        &text::Mapping::defaults(7).unwrap(),
        &AtomicBool::new(false),
    );
    assert!(matches!(outcome, ReadOutcome::Complete { .. }));
    let complete = TextAttempt::read(outcome, 7);
    assert_eq!(complete.status(), AttemptStatus::Complete);
    assert!(complete.snapshot().is_some());
    worker.shutdown().unwrap();
}
#[test]
fn md_r1_02_real_oversized_timestamp_refresh_persists_limit_and_last_good() {
    let (sandbox, worker, first, _alias) = setup("metadata-limit-real-read");
    let old = details(&worker);
    let mut body = vec![3];
    body.extend(vec![b'x'; 4097]);
    let sync = |n: usize| {
        [
            ((n >> 21) & 127) as u8,
            ((n >> 14) & 127) as u8,
            ((n >> 7) & 127) as u8,
            (n & 127) as u8,
        ]
    };
    let mut frame = b"TDRC".to_vec();
    frame.extend(sync(body.len()));
    frame.extend([0, 0]);
    frame.extend(body);
    let mut tag = b"ID3\x04\0\0".to_vec();
    tag.extend(sync(frame.len()));
    tag.extend(frame);
    let mut bytes = std::fs::read(&first).unwrap();
    bytes.extend(b"id3 ");
    bytes.extend((tag.len() as u32).to_le_bytes());
    bytes.extend(&tag);
    if tag.len() % 2 == 1 {
        bytes.push(0);
    }
    let riff_size = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
    std::fs::write(&first, &bytes).unwrap();
    let source = import_source::identify(&first).unwrap();
    let outcome = text::read_source(
        &source,
        &text::Mapping::defaults(2).unwrap(),
        &AtomicBool::new(false),
    );
    assert!(matches!(
        outcome,
        text::ReadOutcome::Failed {
            failure: text::ReadFailure::Limit(_),
            ..
        }
    ));
    let p = refresh(&worker);
    assert_eq!((p.target, p.processed, p.committed, p.errors), (1, 1, 0, 1));
    let after = details(&worker);
    assert_eq!(after.attempt_status, Some(AttemptStatus::Limit));
    assert_eq!(after.attempted_mapping_revision, Some(2));
    preserved(&old, &after);
    worker.shutdown().unwrap();
    assert_eq!(std::fs::read(&first).unwrap(), bytes);
    // Reopen through normal database admission; the status survives restart.
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let after = db
        .metadata_details(crate::query::TrackId::new(1).unwrap(), 0, None)
        .unwrap()
        .unwrap();
    assert_eq!(after.attempt_status, Some(AttemptStatus::Limit));
    preserved(&old, &after);
    let query =
        crate::query::Query::new("Shared original", crate::query::Direction::Ascending).unwrap();
    assert_eq!(db.count(&query).unwrap(), 1);
    let budget = crate::page::PageBudget::new();
    let page = db.page(&query, 0, budget.reserve().unwrap(), 1).unwrap();
    assert_eq!(page.rows().len(), 1);
    assert_eq!(page.rows()[0].title(), "Shared original");
    assert_eq!(page.rows()[0].artist(), "");
    assert_eq!(page.rows()[0].album(), "");
    drop(page);
    db.close().unwrap();
}
