// GPL-3.0-only. Scalar progress must not wait on unrelated artwork bookkeeping.
use super::*;

#[test]
fn counter_publication_does_not_reacquire_artwork_transition_lock() {
    for refresh in [false, true] {
        let control = Arc::new(ImportControl::new());
        let request_id = control.begin_metadata(7, refresh).unwrap();
        let admitted_epoch = control.artwork_epoch();
        let artwork = control.artwork_request.lock().unwrap();
        let (done, receipt) = mpsc::sync_channel(1);
        let owner = control.clone();
        let worker = thread::spawn(move || {
            let progress = ImportProgress {
                request_id,
                metadata_refresh: refresh,
                mapping_revision: 7,
                status: ImportStatus::Scanning,
                discovered: 50_000,
                committed: 49_997,
                errors: 3,
                last_issue: ImportIssue::Metadata,
                ..Default::default()
            };
            owner.publish(progress);
            done.send(()).unwrap();
        });
        let published_without_artwork = receipt.recv_timeout(Duration::from_secs(2)).is_ok();
        // Always release the original owner and join, including the old path.
        drop(artwork);
        worker.join().unwrap();
        assert!(published_without_artwork, "counter publication waited for artwork lock");
        let progress = control.progress();
        assert_eq!(progress.request_id, request_id);
        assert_eq!((progress.discovered, progress.committed, progress.errors), (50_000, 49_997, 3));
        assert_eq!(control.artwork_epoch(), admitted_epoch);
        if refresh {
            assert_eq!(control.refresh_progress().errors, 3);
        }
    }
}

#[test]
fn large_progress_sequence_preserves_failure_retirement_and_successor_fences() {
    let control = ImportControl::new();
    let request_id = control.begin_metadata(7, true).unwrap();
    let admitted_epoch = control.artwork_epoch();
    let mut progress = control.progress();
    progress.status = ImportStatus::Scanning;
    for count in 1..=50_000 {
        progress.discovered = count;
        progress.processed = count;
        progress.errors = count / 100;
        progress.committed = count - progress.errors;
        progress.last_issue = ImportIssue::Metadata;
        control.publish(progress);
    }
    assert_eq!(control.artwork_epoch(), admitted_epoch);
    control.worker_failed();
    progress.status = ImportStatus::Cancelled;
    progress.completion_fence = true;
    progress.reconciliation_complete = false;
    control.publish(progress);
    let failed = control.progress();
    assert_eq!(failed.status, ImportStatus::Failed);
    assert_eq!(failed.errors, 501);
    assert_eq!(failed.last_issue, ImportIssue::Database);
    assert_eq!(failed.committed, 49_500);
    assert!(failed.completion_fence);
    assert!(!failed.reconciliation_complete);
    // worker_failed already retired artwork. Terminal publication is idempotent.
    assert_eq!(control.artwork_epoch(), admitted_epoch + 1);
    progress.retired = true;
    control.publish(progress);
    assert!(control.refresh_progress().retired);
    assert_eq!(control.refresh_progress().errors, 501);
    assert_eq!(control.artwork_epoch(), admitted_epoch + 1);
    let successor = control.begin_metadata(8, true).unwrap();
    assert!(successor > request_id);
    control.publish(progress);
    assert_eq!(control.progress().request_id, successor);
    assert_eq!(control.refresh_progress().request_id, successor);
    assert_eq!(control.progress().errors, 0);
    assert_eq!(control.artwork_epoch(), admitted_epoch + 2);
    let mut completed = control.progress();
    completed.status = ImportStatus::Completed;
    completed.completion_fence = true;
    completed.reconciliation_complete = true;
    completed.retired = true;
    control.publish(completed);
    control.abandon();
    assert_eq!(control.progress().status, ImportStatus::Completed);
    assert!(control.progress().reconciliation_complete);
    assert_eq!(control.artwork_epoch(), admitted_epoch + 3);
}
