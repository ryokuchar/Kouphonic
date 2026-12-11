use super::*;
use crate::{
    import::ReadMapping,
    query::TrackId,
    worker::{Admission, SourceId, SourceResponse},
};
use std::sync::Arc;

fn cursor_at_ceiling(with_track: bool) {
    let sb = Sandbox::new("refresh-captured-ceiling");
    let (w, _guard) = worker(&sb);
    let registry = FieldRegistry::default();
    if with_track {
        let root = crate::import::tests::music(&sb);
        crate::import::tests::tagged_wav(&root.join("one.wav"), "Generated title");
        let id = w
            .try_import_source_with_fields(SourceKind::Folder, &root, registry.clone())
            .unwrap();
        assert_eq!(finish(&w, id).status, ImportStatus::Completed);
    }
    let (_, control) = w.import_test_owners();
    let before = control.refresh_target_queries.load(Ordering::Relaxed);
    let id = w.try_refresh_fields(registry).unwrap();
    let result = finish(&w, id);
    let queries = control.refresh_target_queries.load(Ordering::Relaxed) - before;
    w.shutdown().unwrap();
    assert_eq!(
        (
            result.status,
            result.target,
            result.processed,
            result.committed,
            result.errors
        ),
        (
            ImportStatus::Completed,
            u64::from(with_track),
            u64::from(with_track),
            u64::from(with_track),
            0
        )
    );
    eprintln!("captured ceiling: with_track={with_track}, target_queries={queries}");
    assert_eq!(
        queries,
        u64::from(with_track),
        "The captured maximum ID already proves cursor exhaustion"
    );
}

#[test]
fn refresh_retirement_empty_cursor_needs_no_target_query() {
    cursor_at_ceiling(false);
}

#[test]
fn refresh_retirement_final_target_needs_no_exhaustion_query() {
    cursor_at_ceiling(true);
}

#[test]
fn refresh_retirement_queued_cancel_does_not_finalize_an_unstarted_summary() {
    let sb = Sandbox::new("refresh-queued-cancel-summary");
    let (w, guard) = worker(&sb);
    let registry = FieldRegistry::default();
    let (_, control) = w.import_test_owners();
    let held = control.terminal_after_gate.arm();
    let first = w.try_refresh_fields(registry.clone()).unwrap();
    assert_eq!(finish(&w, first).status, ImportStatus::Completed);
    wait(|| control.terminal_after_gate.reached.load(Ordering::Acquire));
    let before = control.rpc_counts().1;
    let second = w.try_refresh_fields(registry.clone()).unwrap();
    assert!(w.cancel_metadata_refresh(second));
    assert!(!w.import_progress().retired);
    assert_eq!(w.try_refresh_fields(registry), Err(Admission::ImportBusy));
    drop(held);
    let result = finish(&w, second);
    let calls = control.rpc_counts().1 - before;
    w.shutdown().unwrap();
    drop(guard);
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    let summary = db.metadata_summary().unwrap().unwrap();
    db.close().unwrap();
    assert_eq!(
        (
            result.status,
            result.processed,
            result.committed,
            result.errors
        ),
        (ImportStatus::Cancelled, 0, 0, 0)
    );
    assert_eq!(
        (summary.job_id, summary.status),
        (first, 1),
        "Unstarted work must retain the prior durable summary"
    );
    eprintln!("queued cancelled refresh: SQL calls={calls}");
    assert_eq!(
        calls, 0,
        "Cancellation before RefreshBegin needs no summary transaction or view query"
    );
}

#[test]
fn refresh_retirement_releases_job_mapping_before_final_sql_cleanup() {
    let sb = Sandbox::new("refresh-mapping-retention");
    let (w, _guard) = worker(&sb);
    let (_, control) = w.import_test_owners();
    let registry = Arc::new(FieldRegistry::default());
    let owner = Arc::downgrade(&registry);
    let held = control.result_gate.arm();
    let id = w
        .try_refresh_read_mapping(ReadMapping::Fields(registry))
        .unwrap();
    wait(|| control.result_gate.reached.load(Ordering::Acquire));
    let mapping_released = owner.upgrade().is_none();
    let still_busy = control.busy_for_test();
    let progress = w.import_progress();
    drop(held);
    let result = finish(&w, id);
    w.shutdown().unwrap();
    assert!(
        still_busy && !progress.retired,
        "Payload release must not release original job admission"
    );
    assert_eq!(result.status, ImportStatus::Completed);
    assert!(
        mapping_released,
        "The queue-owned registry is unnecessary after the read returns"
    );
}

fn removal(
    w: &crate::worker::LibraryWorker,
    source: i64,
    track: TrackId,
) -> crate::worker::SourceRemoval {
    w.try_remove_source(SourceId::new(source).unwrap(), Some(track), 401)
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = w.poll_source_result();
        reply.is_some()
    });
    let SourceResponse::Removed(removed) = reply.unwrap().result.unwrap() else {
        panic!("Expected removal ACK")
    };
    removed
}

#[test]
fn refresh_retirement_file_cancel_keeps_acknowledged_enumeration_fence_and_union() {
    let sb = Sandbox::new("file-finalize-cancel-fence");
    let (w, _guard) = worker(&sb);
    let root = crate::import::tests::music(&sb);
    let file = root.join("one.wav");
    crate::import::tests::tagged_wav(&file, "Generated retained title");
    let original = std::fs::read(&file).unwrap();
    let registry = FieldRegistry::default();
    let first = w
        .try_import_source_with_fields(SourceKind::Folder, &root, registry.clone())
        .unwrap();
    assert_eq!(finish(&w, first).status, ImportStatus::Completed);
    w.try_source_catalog(402, None).unwrap();
    let mut catalog_reply = None;
    wait(|| {
        catalog_reply = w.poll_source_result();
        catalog_reply.is_some()
    });
    let SourceResponse::Catalog(old_catalog, _, _) = catalog_reply.unwrap().result.unwrap() else {
        panic!("Expected captured source catalog")
    };
    let (_, control) = w.import_test_owners();
    let held = control.source_finalize_gate.arm();
    let second = w
        .try_import_source_with_fields(SourceKind::File, &file, registry.clone())
        .unwrap();
    wait(|| control.source_finalize_gate.reached.load(Ordering::Acquire));
    let at_finalize = w.import_progress();
    assert_eq!(
        w.try_remove_source(
            SourceId::new(1).unwrap(),
            Some(TrackId::new(1).unwrap()),
            400
        ),
        Err(Admission::ImportBusy)
    );
    w.cancel_import();
    drop(held);
    let cancelled = finish(&w, second);
    let track = TrackId::new(1).unwrap();
    w.try_remove_source_captured(
        SourceId::new(1).unwrap(),
        Some(track),
        403,
        Some(old_catalog),
    )
    .unwrap();
    let mut stale_reply = None;
    wait(|| {
        stale_reply = w.poll_source_result();
        stale_reply.is_some()
    });
    assert!(
        matches!(
            stale_reply.unwrap().result,
            Err(crate::worker::LibraryError::InvalidSource)
        ),
        "A confirmation captured before the new registration must preserve both registrations"
    );
    // Both registrations already acknowledged this same object. Retirement of
    // the cancelled scanner must precede removal; overlap retains the TrackId.
    let shared = removal(&w, 1, track);
    assert!(shared.existed && shared.watched_track_available);
    assert_eq!(shared.deleted_tracks, 0);
    let resumed = w
        .try_import_source_with_fields(SourceKind::File, &file, registry)
        .unwrap();
    assert_eq!(finish(&w, resumed).status, ImportStatus::Completed);
    let last = removal(&w, 2, track);
    assert!(last.existed && !last.watched_track_available);
    assert_eq!(last.deleted_tracks, 1);
    w.shutdown().unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), original);
    assert!(
        at_finalize.completion_fence,
        "Complete already acknowledged enumeration before Finalize"
    );
    assert_eq!(at_finalize.status, ImportStatus::Reconciling);
    assert_eq!(cancelled.status, ImportStatus::ReconciliationCancelled);
    assert!(cancelled.completion_fence && !cancelled.reconciliation_complete);
    assert_eq!((cancelled.errors, cancelled.marked_missing), (0, 0));
}
