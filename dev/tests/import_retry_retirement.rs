// GPL-3.0-only. Composite scan outcomes retain original retry/SQL authority.
use super::*;
use crate::{
    library_fields::FieldRegistry,
    metadata::technical::{Availability, Facts, Probe, ProbeError, ProbePhase, ProbeStopReason},
    test_support::Sandbox,
    worker::{LibraryWorker, SourceKind},
};
use std::sync::atomic::AtomicUsize;

fn wait(mut predicate: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !predicate() {
        assert!(std::time::Instant::now() < deadline, "original import owner did not retire");
        thread::yield_now();
    }
}
fn finish(worker: &LibraryWorker, id: u64) -> ImportProgress {
    wait(|| {
        let p = worker.import_progress();
        p.request_id == id && p.retired
    });
    worker.import_progress()
}
fn import(worker: &LibraryWorker, kind: SourceKind, path: &Path) -> ImportProgress {
    finish(worker, worker.try_import_source_with_fields(kind, path, FieldRegistry::default()).unwrap())
}
fn read(worker: &LibraryWorker, intent: LibraryReadIntent) -> u64 {
    worker.try_library_read(intent, FieldRegistry::default(), None).unwrap()
}
fn retry(worker: &LibraryWorker) -> ImportProgress {
    let view = worker.library_read_view();
    finish(worker, read(worker, LibraryReadIntent::RetryRemaining(
        view.retained_work_token.expect("unfinished cohort must remain actionable"), view.saved_token,
    )))
}

struct ControlledProbe {
    mode: AtomicUsize,
    calls: AtomicUsize,
    reason: ProbeStopReason,
}
impl ControlledProbe {
    fn new(mode: usize, reason: ProbeStopReason) -> Self {
        Self { mode: AtomicUsize::new(mode), calls: AtomicUsize::new(0), reason }
    }
}
impl Probe for ControlledProbe {
    fn probe(&self, source: &IdentifiedSource, cancel: &AtomicBool) -> Result<Facts, ProbeError> {
        if cancel.load(Ordering::Acquire) { return Err(ProbeError::Canceled); }
        let inspected = crate::decoder_provider::inspect(
            source.clone(), crate::decoder_core::Cancellation::default(),
        ).map_err(|_| ProbeError::Backend)?;
        Facts::from_symphonia(source, inspected.technical().ok_or(ProbeError::Backend)?)
    }
    fn probe_when_available(
        &self, source: &IdentifiedSource, cancel: &AtomicBool, _: &mut Duration,
        _: &mut dyn FnMut(ProbePhase),
    ) -> Result<Availability, ProbeError> {
        let call = self.calls.fetch_add(1, Ordering::AcqRel);
        match self.mode.load(Ordering::Acquire) {
            1 if source.path.file_name().unwrap() == "deferred.wav" => Ok(Availability::Deferred(self.reason)),
            2 if call == 0 => Err(ProbeError::Unsupported),
            2 => Ok(Availability::UserCancelled),
            _ => self.probe(source, cancel).map(Availability::Ready),
        }
    }
}

#[test]
fn import_retry_retirement_deferred_root_keeps_reason_and_successful_registration() {
    for reason in [ProbeStopReason::AvailabilityExpired, ProbeStopReason::DeliveryUnavailable] {
        let sb = Sandbox::new("maintenance-root-deferred");
        let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
        let ready = sb.paths.root().join("ready.wav");
        let deferred = sb.paths.root().join("deferred.wav");
        // Register offline selections in a fixed ID order, then make them available.
        for path in [&ready, &deferred] { assert_eq!(import(&worker, SourceKind::File, path).errors, 1); }
        crate::import::tests::tagged_wav(&ready, "Generated ready");
        crate::import::tests::tagged_wav(&deferred, "Generated deferred");
        let bytes = [std::fs::read(&ready).unwrap(), std::fs::read(&deferred).unwrap()];
        let probe = Arc::new(ControlledProbe::new(1, reason));
        worker.install_technical_probe(probe.clone()).unwrap();
        let p = finish(&worker, read(&worker, LibraryReadIntent::ForceAll(worker.library_read_view().saved_token)));
        assert_eq!(p.status, ImportStatus::Deferred);
        assert!(p.finished() && p.retired);
        assert_eq!(p.probe_stop_reason, reason);
        assert_eq!((p.errors, p.marked_missing), (0, 0));
        assert!(!p.completion_fence && !p.reconciliation_complete);
        assert_eq!(worker.library_read_view().remaining_roots, 1);
        assert_eq!(probe.calls.load(Ordering::Acquire), 2);
        probe.mode.store(0, Ordering::Release);
        let retried = retry(&worker);
        assert_eq!(retried.status, ImportStatus::Completed);
        assert_eq!(retried.errors, 0);
        assert_eq!(probe.calls.load(Ordering::Acquire), 3, "retry must skip the completed registration and reuse pinned facts for text");
        worker.shutdown().unwrap();
        let db = Database::open(sb.paths.clone()).unwrap();
        let sources = db.list_sources(0).unwrap();
        assert_eq!(sources.sources.len(), 2);
        assert!(sources.sources.iter().all(|s| s.status == crate::worker::SourceStatus::Ready && s.track_count == 1));
        assert_eq!(db.count(&crate::query::Query::new("", crate::query::Direction::Ascending).unwrap()).unwrap(), 2);
        db.close().unwrap();
        assert_eq!(std::fs::read(&ready).unwrap(), bytes[0]);
        assert_eq!(std::fs::read(&deferred).unwrap(), bytes[1]);
    }
}

#[test]
fn import_retry_retirement_cancel_keeps_prior_error_from_current_root() {
    let sb = Sandbox::new("maintenance-root-partial-cancel");
    let root = crate::import::tests::music(&sb);
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    assert_eq!(import(&worker, SourceKind::Folder, &root).errors, 0);
    for name in ["one.wav", "two.wav"] { crate::import::tests::tagged_wav(&root.join(name), "Generated"); }
    let probe = Arc::new(ControlledProbe::new(2, ProbeStopReason::None));
    worker.install_technical_probe(probe.clone()).unwrap();
    let p = finish(&worker, read(&worker, LibraryReadIntent::ForceAll(worker.library_read_view().saved_token)));
    assert_eq!(p.status, ImportStatus::Cancelled);
    assert_eq!(p.errors, 1, "cancellation cannot erase the earlier failed file");
    assert_eq!(p.last_issue, ImportIssue::TechnicalUnsupported);
    assert_eq!(p.probe_stop_reason, ProbeStopReason::UserCancel);
    assert!(!p.completion_fence && !p.reconciliation_complete);
    assert_eq!(worker.library_read_view().terminal_failure.as_ref().map(|f| f.0), Some(p.request_id));
    probe.mode.store(0, Ordering::Release);
    assert_eq!(retry(&worker).status, ImportStatus::Completed);
    worker.shutdown().unwrap();
}

#[test]
fn import_retry_retirement_cancel_after_root_completion_keeps_original_fence() {
    let sb = Sandbox::new("maintenance-root-reconcile-cancel");
    let path = sb.paths.root().join("generated.wav");
    crate::import::tests::tagged_wav(&path, "Generated retained");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    worker.install_technical_probe(Arc::new(ControlledProbe::new(0, ProbeStopReason::None))).unwrap();
    assert_eq!(import(&worker, SourceKind::File, &path).status, ImportStatus::Completed);
    let (_, control) = worker.import_test_owners();
    let hold = control.source_finalize_gate.arm();
    let id = read(&worker, LibraryReadIntent::ForceAll(worker.library_read_view().saved_token));
    wait(|| control.source_finalize_gate.reached.load(Ordering::Acquire));
    read(&worker, LibraryReadIntent::Cancel(id));
    drop(hold);
    let p = finish(&worker, id);
    assert_eq!(p.status, ImportStatus::ReconciliationCancelled);
    assert!(p.completion_fence && !p.reconciliation_complete);
    assert_eq!((p.errors, p.marked_missing), (0, 0));
    assert_eq!(retry(&worker).status, ImportStatus::Completed);
    worker.shutdown().unwrap();
    let db = Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.list_sources(0).unwrap().sources[0].track_count, 1);
    db.close().unwrap();
}
