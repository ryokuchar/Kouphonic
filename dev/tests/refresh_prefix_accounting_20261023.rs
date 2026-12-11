//! Generated fixture controls for acknowledged metadata-refresh counters.
use super::*;
use crate::{
    query::TrackId,
    test_support::Sandbox,
    worker::{
        LibraryWorker, SourceKind,
        metadata::{DetailsResponse, MetadataDetails},
    },
};
use std::time::Instant;

fn wait(mut predicate: impl FnMut() -> bool) {
    let started = Instant::now();
    while !predicate() {
        assert!(started.elapsed() < Duration::from_secs(20));
        thread::yield_now();
    }
}

fn retired(worker: &LibraryWorker, id: u64) -> ImportProgress {
    let mut progress = ImportProgress::default();
    wait(|| {
        progress = worker.metadata_refresh_progress();
        // Ordinary ingestion has no refresh snapshot; use its current owner.
        if progress.request_id != id {
            progress = worker.import_progress();
        }
        progress.request_id == id && progress.retired
    });
    progress
}

fn details(worker: &LibraryWorker, track: TrackId) -> MetadataDetails {
    worker.try_metadata_details(track, 0, None, 100).unwrap();
    let mut response = None;
    wait(|| {
        response = worker.poll_metadata_details();
        response.is_some()
    });
    let DetailsResponse::Page(page) = response.unwrap().result.unwrap() else {
        panic!("Fixture membership must remain available")
    };
    page
}

fn fixture(prefix: bool) -> (Sandbox, LibraryWorker, TrackId, MetadataDetails) {
    let sandbox = Sandbox::new("refresh-prefix-accounting");
    let root = crate::import::tests::music(&sandbox);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    super::tests::install_generated_probe(&worker);
    // Explicit file imports fix track ID ordering independently of ReadDir.
    let names: &[&str] = if prefix {
        &["prefix.wav", "offline.wav"]
    } else {
        &["offline.wav"]
    };
    for name in names {
        let file = root.join(name);
        crate::import::tests::tagged_wav(&file, "Original");
        let id = worker
            .try_import_source_with_mapping(
                SourceKind::File,
                &file,
                metadata::text::Mapping::defaults(1).unwrap(),
            )
            .unwrap();
        let imported = retired(&worker, id);
        assert_eq!(
            (imported.status, imported.committed),
            (ImportStatus::Completed, 1)
        );
    }
    let track = TrackId::new(if prefix { 2 } else { 1 }).unwrap();
    let original = details(&worker, track);
    assert_eq!(original.applied_mapping_revision, Some(1));
    // Only this test-owned generated file is moved; refresh does no discovery.
    std::fs::rename(root.join("offline.wav"), root.join("held-offline.wav")).unwrap();
    (sandbox, worker, track, original)
}

fn counts(progress: ImportProgress) -> (u64, u64, u64, u64, u64) {
    (
        progress.processed,
        progress.committed,
        progress.errors,
        progress.offline,
        progress.stale,
    )
}

fn preserved(actual: &MetadataDetails, original: &MetadataDetails) {
    assert_eq!(actual.metadata_revision, original.metadata_revision);
    assert_eq!(actual.snapshot_revision, original.snapshot_revision);
    assert_eq!(
        actual.applied_mapping_revision,
        original.applied_mapping_revision
    );
    assert_eq!(
        actual.attempted_mapping_revision,
        original.attempted_mapping_revision
    );
    assert_eq!(actual.attempt_status, original.attempt_status);
}

fn cancelled_offline(prefix: bool) {
    let (sandbox, worker, track, original) = fixture(prefix);
    let (_, control) = worker.import_test_owners();
    let prefix_gate = control.hold_refresh_for_test(1);
    let prefix_hold = prefix.then(|| prefix_gate.arm());
    let commit_gate = control.refresh_commit_gate.clone();
    // With a prefix, arm this only after its first successful acknowledgement.
    let mut commit_hold = (!prefix).then(|| commit_gate.arm());
    let id = worker
        .try_refresh_metadata(metadata::text::Mapping::defaults(2).unwrap())
        .unwrap();
    if prefix {
        wait(|| prefix_gate.reached.load(Ordering::Acquire));
        assert_eq!(counts(worker.metadata_refresh_progress()), (1, 1, 0, 0, 0));
        commit_hold = Some(commit_gate.arm());
    }
    drop(prefix_hold);
    wait(|| commit_gate.reached.load(Ordering::Acquire));
    let expected = u64::from(prefix);
    assert_eq!(
        counts(worker.metadata_refresh_progress()),
        (expected, expected, 0, 0, 0)
    );
    assert!(worker.cancel_metadata_refresh(id));
    assert!(!worker.metadata_refresh_progress().retired);
    assert_eq!(
        worker.try_refresh_metadata(metadata::text::Mapping::defaults(3).unwrap()),
        Err(Admission::ImportBusy)
    );
    drop(commit_hold);
    let terminal = retired(&worker, id);
    assert_eq!(terminal.status, ImportStatus::Cancelled);
    assert_eq!(counts(terminal), (expected, expected, 0, 0, 0));
    assert_eq!(terminal.last_issue, ImportIssue::None);
    worker.shutdown().unwrap();

    // Reopen only after both original worker owners joined.
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let summary = db.metadata_summary().unwrap().unwrap();
    assert_eq!(
        (summary.job_id, summary.status, summary.target),
        (id, 2, expected + 1)
    );
    assert_eq!(
        (
            summary.processed,
            summary.committed,
            summary.errors,
            summary.offline,
            summary.stale
        ),
        (expected, expected, 0, 0, 0)
    );
    preserved(
        &db.metadata_details(track, 0, None).unwrap().unwrap(),
        &original,
    );
    if prefix {
        let first = db
            .metadata_details(TrackId::new(1).unwrap(), 0, None)
            .unwrap()
            .unwrap();
        assert_eq!(first.applied_mapping_revision, Some(2));
        assert_eq!(first.attempt_status, Some(AttemptStatus::Complete));
    }
    db.close().unwrap();
}

#[test]
fn offline_precommit_cancel_preserves_zero_acknowledged_counters() {
    cancelled_offline(false);
}

#[test]
fn offline_precommit_cancel_preserves_preceding_success_prefix() {
    cancelled_offline(true);
}

#[test]
fn uncancelled_offline_commit_records_exactly_one_failed_target() {
    let (sandbox, worker, track, original) = fixture(false);
    let (_, control) = worker.import_test_owners();
    let gate = control.refresh_commit_gate.clone();
    let held = gate.arm();
    let id = worker
        .try_refresh_metadata(metadata::text::Mapping::defaults(2).unwrap())
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    assert_eq!(counts(worker.metadata_refresh_progress()), (0, 0, 0, 0, 0));
    drop(held);
    let terminal = retired(&worker, id);
    assert_eq!(terminal.status, ImportStatus::Incomplete);
    assert_eq!(counts(terminal), (1, 0, 1, 1, 0));
    assert_eq!(terminal.last_issue, ImportIssue::Metadata);
    worker.shutdown().unwrap();

    let db = Database::open(sandbox.paths.clone()).unwrap();
    let summary = db.metadata_summary().unwrap().unwrap();
    assert_eq!((summary.job_id, summary.status, summary.target), (id, 3, 1));
    assert_eq!(
        (
            summary.processed,
            summary.committed,
            summary.errors,
            summary.offline,
            summary.stale
        ),
        (1, 0, 1, 1, 0)
    );
    let after = db.metadata_details(track, 0, None).unwrap().unwrap();
    assert_eq!(after.snapshot_revision, original.snapshot_revision);
    assert_eq!(
        after.applied_mapping_revision,
        original.applied_mapping_revision
    );
    assert_eq!(after.attempted_mapping_revision, Some(2));
    assert_eq!(after.attempt_status, Some(AttemptStatus::Offline));
    assert!(after.metadata_revision > original.metadata_revision);
    db.close().unwrap();
}
