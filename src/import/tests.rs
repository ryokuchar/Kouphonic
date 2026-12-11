use super::*;

#[path = "../../dev/tests/seen_revision_import.rs"]
mod seen_revision;

#[path = "../../dev/tests/import_accumulator.rs"]
mod accumulator;
#[path = "../../dev/tests/control_flow_import.rs"]
mod control_flow_import;
#[path = "../../dev/tests/import_reply_channel.rs"]
mod reply_channel;
#[cfg(windows)]
#[path = "../../dev/tests/import_rpc_seen.rs"]
mod rpc_seen;
use crate::{
    query::{Direction, Query},
    test_support::Sandbox,
    worker::{LibraryResult, LibraryWorker},
};
use std::{
    fs,
    sync::{Condvar, MutexGuard},
    time::Instant,
};

#[test]
fn revision_reads_startup_population_is_separate_from_import_rpc_boundaries() {
    for settled in [false, true] {
        let sandbox = Sandbox::new("revision-startup-population");
        if settled {
            let db = Database::open(sandbox.paths.clone()).unwrap();
            db.install_field_registry(&crate::settings::Settings::default()).unwrap();
            assert!(db.group_population_pending().unwrap());
            crate::database::tests::r1_settle_registry_fixture(&db);
            assert!(!db.group_population_pending().unwrap());
            db.close().unwrap();
        }
        let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        let control = worker.count_test_control();
        let (_, imports) = worker.import_test_owners();
        let token = worker
            .select_query(Query::new("", Direction::Ascending).unwrap())
            .unwrap();
        worker.try_count(&token).unwrap();
        let LibraryResult::Count {
            count,
            db_generation,
            ..
        } = receive(&worker)
        else {
            panic!("empty startup Count");
        };
        assert_eq!(count, 0);
        assert_eq!(db_generation, 0);
        assert_eq!(worker.database_generation(), 0);
        assert_eq!(imports.rpc_calls.load(Ordering::Acquire), 0);
        // Read totals start at the original SQL owner's counter installation:
        // startup and Count each read once. A fresh registry also authorizes
        // one empty population step, whose publication reads once, without an
        // import RPC or a library-revision advance. Count follows that lane.
        let reads = control.revision_executions();
        assert_eq!(reads, if settled { 2 } else { 3 });
        println!("REVISION_STARTUP settled={settled} revision_reads={reads} import_rpc_calls=0 library_revision=0");
        worker.request_shutdown();
        worker.finish_shutdown().unwrap();
        assert_eq!(worker.metrics().open_files, 0);
        assert_eq!(worker.metrics().factory_filenames, 0);
    }
}

#[test]
fn revision_reads_readonly_checks_reuse_last_committed_worker_revision() {
    let sandbox = Sandbox::new("revision-readonly-checks");
    let root = music(&sandbox);
    for (name, title) in [("a.wav", "Alpha"), ("b.wav", "Beta"), ("c.wav", "Gamma")] {
        tagged_wav(&root.join(name), title);
    }
    // Ready permits independently scheduled population for a fresh registry.
    // Complete that real SQL work before measuring import-only RPC boundaries.
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.install_field_registry(&crate::settings::Settings::default()).unwrap();
    assert!(db.group_population_pending().unwrap());
    crate::database::tests::r1_settle_registry_fixture(&db);
    assert!(!db.group_population_pending().unwrap());
    db.close().unwrap();
    let mut worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let control = worker.count_test_control();
    let (_, imports) = worker.import_test_owners();
    for unchanged in [false, true] {
        let before = control.revision_executions();
        let calls_before = imports.rpc_calls.load(Ordering::Acquire);
        let progress = add(&worker, &root);
        assert_eq!(progress.status, ImportStatus::Completed);
        assert!(progress.completion_fence && progress.reconciliation_complete);
        assert_eq!(progress.discovered, 3);
        assert_eq!(progress.unchanged, if unchanged { 3 } else { 0 });
        assert_eq!(
            (progress.parsed, progress.committed),
            if unchanged { (0, 0) } else { (3, 3) }
        );
        let calls = imports.rpc_calls.load(Ordering::Acquire) - calls_before;
        let reads = control.revision_executions() - before;
        // Begin, Batch/Seen, Complete, Candidates, Finalize and Finish account
        // for six ordinary boundary reads. Every fresh cache miss also sends
        // SeenPaths before probing, preserving presence even on probe failure.
        let presence_calls = progress.parsed;
        let check_calls = progress.discovered;
        // The original retirement path also captures one thumbnail-fill
        // scope. Like a successful Check, it reuses the committed revision.
        let readonly_calls = check_calls + 1;
        assert_eq!(calls - presence_calls - readonly_calls, 6);
        assert_eq!(reads, calls - readonly_calls);
        println!(
            "REVISION_MECHANISM readonly_checks={check_calls} readonly_thumbnail_scope=1 extra_revision_reads=0 boundary_reads=6 presence_reads={presence_calls} rpc_calls={calls} revision_reads={reads} unchanged={unchanged}"
        );
    }
    worker.request_shutdown();
    worker.finish_shutdown().unwrap();
    assert_eq!(worker.metrics().open_files, 0);
    assert_eq!(worker.metrics().factory_filenames, 0);
}

#[test]
fn revision_reads_failed_or_cancelled_check_keeps_authoritative_boundary() {
    for cancelled in [false, true] {
        let sandbox = Sandbox::new("revision-check-error");
        let mut db = Database::open(sandbox.paths.clone()).unwrap();
        let revisions = Arc::new(AtomicU64::new(0));
        db.count_revision_queries(revisions.clone());
        let control = ImportControl::new();
        if cancelled {
            control.cancel();
        }
        let (reply, received) = mpsc::sync_channel(1);
        let response = execute(
            &db,
            ImportCommand {
                action: Action::Check {
                    key: Vec::new(),
                    path: Vec::new(),
                    size: 0,
                    mtime: 0,
                },
                reply,
            },
            &control,
        )
        .checked_cleanup()
        .unwrap();
        assert!(response.revision_required());
        let published = AtomicU64::new(99);
        response.deliver(&published, db.revision().unwrap());
        let error = received.recv().unwrap();
        if cancelled {
            assert!(matches!(error, Err(LibraryError::ImportCancelled)));
        } else {
            assert!(matches!(error, Err(LibraryError::InvalidImport)));
        }
        assert_eq!(published.load(Ordering::Acquire), 0);
        assert_eq!(revisions.load(Ordering::Acquire), 1);
        db.close().unwrap();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReconciliationBoundary {
    BeforeEnumeration,
    AfterBeginQueued,
    BeforeCompletion,
    AfterCandidateProbe,
    AfterFirstGroup,
}

// One scoped registration, keyed to the generated root. Other import tests do
// not pause. The lease serializes only tests using these scanner boundaries.
static RECONCILIATION_LEASE: Mutex<()> = Mutex::new(());
static RECONCILIATION_HOLD: Mutex<Option<Arc<ReconciliationGate>>> = Mutex::new(None);

struct ReconciliationGate {
    root: PathBuf,
    boundary: ReconciliationBoundary,
    state: Mutex<(Option<ImportProgress>, bool)>,
    changed: Condvar,
    candidate_probes: AtomicU64,
}

pub(crate) struct ReconciliationHold {
    gate: Arc<ReconciliationGate>,
    _lease: MutexGuard<'static, ()>,
}
impl ReconciliationHold {
    pub(crate) fn new(root: &Path, boundary: ReconciliationBoundary) -> Self {
        let lease = RECONCILIATION_LEASE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let gate = Arc::new(ReconciliationGate {
            root: import_source::identify_directory(root).unwrap().path,
            boundary,
            state: Mutex::new((None, false)),
            changed: Condvar::new(),
            candidate_probes: AtomicU64::new(0),
        });
        *RECONCILIATION_HOLD.lock().unwrap() = Some(Arc::clone(&gate));
        Self {
            gate,
            _lease: lease,
        }
    }

    pub(crate) fn reached(&self) -> ImportProgress {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut state = self.gate.state.lock().unwrap();
        while state.0.is_none() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "Scanner did not reach the boundary");
            state = self.gate.changed.wait_timeout(state, remaining).unwrap().0;
        }
        state.0.unwrap()
    }

    // Install the next root-scoped boundary before releasing the old wait.
    // Keep the original lease, so no other test can steal this scanner fence.
    pub(crate) fn advance(&mut self, boundary: ReconciliationBoundary) {
        let next = Arc::new(ReconciliationGate {
            root: self.gate.root.clone(),
            boundary,
            state: Mutex::new((None, false)),
            changed: Condvar::new(),
            candidate_probes: AtomicU64::new(0),
        });
        *RECONCILIATION_HOLD.lock().unwrap() = Some(next.clone());
        self.gate.state.lock().unwrap_or_else(|e| e.into_inner()).1 = true;
        self.gate.changed.notify_all();
        self.gate = next;
    }
}
impl Drop for ReconciliationHold {
    fn drop(&mut self) {
        *RECONCILIATION_HOLD.lock().unwrap() = None;
        // Release on ordinary exit and panic before the worker's Drop joins.
        self.gate.state.lock().unwrap_or_else(|e| e.into_inner()).1 = true;
        self.gate.changed.notify_all();
    }
}

pub(super) fn hold_reconciliation_boundary(
    root: &Path,
    boundary: ReconciliationBoundary,
    client: &Client,
    progress: ImportProgress,
) {
    let gate = RECONCILIATION_HOLD
        .lock()
        .unwrap()
        .as_ref()
        .filter(|gate| gate.root == root && gate.boundary == boundary)
        .cloned();
    let Some(gate) = gate else { return };
    if boundary == ReconciliationBoundary::AfterCandidateProbe {
        gate.candidate_probes.fetch_add(1, Ordering::Release);
    }
    let mut state = gate.state.lock().unwrap();
    if state.0.is_some() {
        return;
    }
    state.0 = Some(progress);
    gate.changed.notify_all();
    while !state.1 && client.check().is_ok() {
        // cancel (also called by worker stop) and guard Drop both wake this
        // wait. Readiness, cancellation and release are causally ordered.
        state = gate.changed.wait(state).unwrap();
    }
}

pub(super) fn wake_reconciliation_hold() {
    let gate = RECONCILIATION_HOLD.lock().unwrap().clone();
    if let Some(gate) = gate {
        let _state = gate.state.lock().unwrap();
        gate.changed.notify_all();
    }
}

fn wav(path: &Path) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&40u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&44100u32.to_le_bytes());
    bytes.extend_from_slice(&176400u32.to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&4u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    fs::write(path, bytes).unwrap();
}
pub(crate) fn tagged_wav(path: &Path, title: &str) {
    wav(path);
    let mut bytes = fs::read(path).unwrap();
    let mut info = b"INFOINAM".to_vec();
    let size = title.len() + 1;
    info.extend_from_slice(&(size as u32).to_le_bytes());
    info.extend_from_slice(title.as_bytes());
    info.push(0);
    if !size.is_multiple_of(2) {
        info.push(0);
    }
    bytes.extend_from_slice(b"LIST");
    bytes.extend_from_slice(&(info.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&info);
    let riff_size = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
    fs::write(path, bytes).unwrap();
}

fn await_completions(worker: &LibraryWorker, completed: u64, pending: bool) {
    let started = Instant::now();
    while worker.metrics().completed_requests < completed
        || (pending && !worker.metrics().waiting_for_result)
    {
        assert!(started.elapsed().as_secs() < 5);
        thread::sleep(Duration::from_millis(1));
    }
}

fn receive(worker: &LibraryWorker) -> LibraryResult {
    let started = Instant::now();
    loop {
        if let Some(result) = worker.try_result() {
            return result;
        }
        assert!(started.elapsed().as_secs() < 5);
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn queued_neighbor_is_retired_after_missing_reconciliation_with_request_identity() {
    use crate::query::{Anchor, Navigation};
    let sandbox = Sandbox::new("queued-neighbor-missing");
    let root = music(&sandbox);
    tagged_wav(&root.join("a.wav"), "Alpha");
    tagged_wav(&root.join("b.wav"), "Beta");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    let query = Query::new("", Direction::Ascending).unwrap();
    let token = worker.select_query(query.clone()).unwrap();
    worker.try_page(&token, 0).unwrap();
    let LibraryResult::Page(page) = receive(&worker) else {
        panic!("page");
    };
    let anchor = Anchor::new("alpha", page.rows()[0].id()).unwrap();
    let old_revision = page.stamp().db_generation;
    drop(page);
    let target = worker.metrics().completed_requests + 1;
    worker
        .try_neighbor(&query, &anchor, crate::query::Navigation::Next, 17)
        .unwrap();
    await_completions(&worker, target, false);
    fs::remove_file(root.join("b.wav")).unwrap();
    assert_eq!(add(&worker, &root).marked_missing, 1);
    let LibraryResult::NavigationRetired {
        request_id,
        db_generation,
        current_db_generation,
    } = receive(&worker)
    else {
        panic!("expected retirement, never an old neighbor");
    };
    assert_eq!((request_id, db_generation), (17, old_revision));
    assert!(current_db_generation > db_generation);
    worker
        .try_neighbor(&query, &anchor, Navigation::Next, 17)
        .unwrap();
    assert!(
        matches!(receive(&worker), LibraryResult::Neighbor { request_id: 17, anchor: None, db_generation, } if db_generation == current_db_generation)
    );
    worker.shutdown().unwrap();
}

#[test]
fn pending_neighbor_is_retired_after_sort_change_under_full_results() {
    use crate::query::{Anchor, Navigation};
    let sandbox = Sandbox::new("pending-neighbor-sort");
    let root = music(&sandbox);
    tagged_wav(&root.join("a.wav"), "Alpha");
    tagged_wav(&root.join("b.wav"), "Beta");
    tagged_wav(&root.join("c.wav"), "Gamma");
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    let query = Query::new("", Direction::Ascending).unwrap();
    let token = worker.select_query(query.clone()).unwrap();
    worker.try_page(&token, 0).unwrap();
    let LibraryResult::Page(page) = receive(&worker) else {
        panic!("page");
    };
    let anchor = Anchor::new("alpha", page.rows()[0].id()).unwrap();
    let gamma = page.rows()[2].id();
    let old_revision = page.stamp().db_generation;
    drop(page);
    for _ in 0..4 {
        let target = worker.metrics().completed_requests + 1;
        worker.try_count(&token).unwrap();
        await_completions(&worker, target, false);
    }
    let target = worker.metrics().completed_requests + 1;
    worker
        .try_neighbor(&query, &anchor, Navigation::Next, 23)
        .unwrap();
    await_completions(&worker, target, true);
    tagged_wav(&root.join("b.wav"), "Zeta changed");
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    let LibraryResult::NavigationRetired {
        request_id,
        db_generation,
        current_db_generation,
    } = receive(&worker)
    else {
        panic!("expected pending retirement");
    };
    assert_eq!((request_id, db_generation), (23, old_revision));
    assert!(current_db_generation > db_generation);
    worker
        .try_neighbor(&query, &anchor, Navigation::Next, 23)
        .unwrap();
    let LibraryResult::Neighbor {
        request_id,
        anchor: Some(next),
        db_generation,
    } = receive(&worker)
    else {
        panic!("current neighbor");
    };
    assert_eq!((request_id, db_generation), (23, current_db_generation));
    assert_eq!(next.id(), gamma);
    worker.shutdown().unwrap();
}
fn finish(worker: &LibraryWorker, id: u64) -> ImportProgress {
    let deadline = Instant::now();
    loop {
        let progress = worker.import_progress();
        if progress.request_id == id && progress.finished() {
            return progress;
        }
        assert!(
            deadline.elapsed() < Duration::from_secs(30),
            "Import timed out: {progress:?}"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
fn count(worker: &LibraryWorker) -> u64 {
    let query = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    worker.try_count(&query).unwrap();
    let deadline = Instant::now();
    loop {
        if let Some(result) = worker.try_result() {
            match result {
                LibraryResult::Count { count, .. } => return count,
                other => panic!("Unexpected: {other:?}"),
            }
        }
        assert!(deadline.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
}
pub(crate) fn add(worker: &LibraryWorker, path: &Path) -> ImportProgress {
    let id = worker.try_import(path).unwrap();
    finish(worker, id)
}
pub(crate) fn music(sandbox: &Sandbox) -> PathBuf {
    let root = sandbox.paths.root().join("music-日本語");
    fs::create_dir(&root).unwrap();
    root
}

fn persisted_root_keys(sandbox: &Sandbox) -> Vec<Vec<u8>> {
    // Read only after the original scanner/database owners join.
    let installation = crate::ownership::InstallationGuard::acquire(&sandbox.paths).unwrap();
    let vfs = crate::sqlite_vfs::LocalVfs::register(sandbox.paths.clone()).unwrap();
    let connection = rusqlite::Connection::open_with_flags_and_vfs(
        sandbox.paths.database_path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        vfs.name(),
    )
    .unwrap();
    let keys = connection
        .prepare("SELECT path_key FROM sources ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get::<_, Vec<u8>>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    connection.close().unwrap();
    drop(vfs);
    drop(installation);
    keys
}

#[test]
fn scanner_root_replacement_before_pin_cannot_assign_old_database_ownership() {
    let sandbox = Sandbox::new("scanner-root-replacement");
    let root = music(&sandbox);
    wav(&root.join("original.wav"));
    let original_key = import_source::identify_directory(&root).unwrap().path_key;
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let hold = ReconciliationHold::new(&root, ReconciliationBoundary::BeforeEnumeration);
    let id = worker.try_import(&root).unwrap();
    assert_eq!(hold.reached().status, ImportStatus::Scanning);
    fs::rename(&root, sandbox.paths.root().join("retained-original-root")).unwrap();
    fs::create_dir(&root).unwrap();
    wav(&root.join("replacement.wav"));
    let replacement_key = import_source::identify_directory(&root).unwrap().path_key;
    assert_ne!(original_key, replacement_key);
    drop(hold);
    let rejected = finish(&worker, id);
    assert_eq!(rejected.status, ImportStatus::Incomplete);
    assert_eq!(rejected.last_issue, ImportIssue::SourceChanged);
    assert_eq!(
        (
            rejected.discovered,
            rejected.committed,
            rejected.marked_missing
        ),
        (0, 0, 0)
    );
    assert!(!rejected.completion_fence && !rejected.reconciliation_complete);
    assert_eq!(count(&worker), 0);
    worker.shutdown().unwrap();
    assert_eq!(persisted_root_keys(&sandbox), vec![original_key]);

    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).committed, 1);
    worker.shutdown().unwrap();
    assert_eq!(persisted_root_keys(&sandbox), vec![replacement_key]);
}

#[cfg(windows)]
#[test]
fn scanner_unsupported_identity_failure_allows_missing_but_supported_failure_does_not() {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Foundation::FILETIME,
        Storage::FileSystem::{
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES,
            SetFileTime,
        },
    };
    fn outside_identity_timestamp_range(path: &Path) {
        let handle = fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(path)
            .unwrap();
        // A valid NTFS timestamp just past the signed nanosecond admission
        // ceiling: attribute lookup succeeds, but full identity must reject it.
        let ticks = 116_444_736_000_000_000u64 + i64::MAX as u64 / 100 + 10_000_000;
        let modified = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        assert_ne!(
            unsafe {
                SetFileTime(
                    handle.as_raw_handle().cast(),
                    std::ptr::null(),
                    std::ptr::null(),
                    &modified,
                )
            },
            0
        );
        drop(handle);
        assert!(fs::symlink_metadata(path).unwrap().is_file());
        assert_eq!(
            import_source::identify(path).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
    let sandbox = Sandbox::new("scanner-identity-failure");
    let root = music(&sandbox);
    let removed = root.join("removed.wav");
    let kept = root.join("kept.wav");
    wav(&removed);
    wav(&kept);
    let unsupported = root.join("unrelated.txt");
    fs::write(&unsupported, b"generated nonmusic").unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).committed, 2);
    fs::remove_file(&removed).unwrap();
    outside_identity_timestamp_range(&unsupported);
    let filtered = add(&worker, &root);
    assert_eq!(filtered.status, ImportStatus::Completed);
    assert_eq!((filtered.errors, filtered.marked_missing), (0, 1));
    assert!(filtered.completion_fence && filtered.reconciliation_complete);

    wav(&removed);
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    fs::remove_file(&removed).unwrap();
    outside_identity_timestamp_range(&kept);
    let blocked = add(&worker, &root);
    assert_eq!(blocked.status, ImportStatus::Incomplete);
    assert_eq!(blocked.last_issue, ImportIssue::SourceIo);
    assert_eq!(blocked.marked_missing, 0);
    assert!(!blocked.completion_fence);
    assert_eq!(count(&worker), 2);
    worker.shutdown().unwrap();
}

#[test]
fn scanner_filter_keeps_rename_hardlink_and_independent_source_membership() {
    let sandbox = Sandbox::new("scanner-filter-ownership");
    let root = music(&sandbox);
    let outside = sandbox.paths.root().join("other-generated-root");
    fs::create_dir(&outside).unwrap();
    let path = root.join("original.WaV");
    wav(&path);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).committed, 1);
    let original_ids = visible_ids(&worker);
    let ignored_alias = root.join("alias.txt");
    fs::hard_link(&path, &ignored_alias).unwrap();
    assert_eq!(add(&worker, &root).unchanged, 1);
    assert_eq!(visible_ids(&worker), original_ids);
    fs::rename(&path, root.join("renamed.txt")).unwrap();
    assert_eq!(add(&worker, &root).marked_missing, 1);
    assert_eq!(count(&worker), 0);
    fs::rename(root.join("renamed.txt"), &path).unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    let readded_ids = visible_ids(&worker);
    assert_ne!(readded_ids, original_ids);

    let supported_alias = outside.join("selected.wav");
    fs::hard_link(&path, &supported_alias).unwrap();
    assert_eq!(add(&worker, &outside).status, ImportStatus::Completed);
    assert_eq!(visible_ids(&worker), readded_ids);
    fs::remove_file(&path).unwrap();
    // Each registration reconciles its own stored path. The other source's
    // hardlink keeps the track available after this source loses membership.
    assert_eq!(add(&worker, &root).marked_missing, 1);
    assert_eq!(count(&worker), 1);
    fs::remove_file(&supported_alias).unwrap();
    assert_eq!(add(&worker, &outside).marked_missing, 1);
    assert_eq!(count(&worker), 0);
    assert_eq!(add(&worker, &root).marked_missing, 0);
    assert_eq!(count(&worker), 0);
    worker.shutdown().unwrap();
}

// This companion exercises real imported identities and memberships. An
// unattached ordinary worker deliberately cannot admit its generated media.
struct ScannerCompanionRealProbe;
impl crate::metadata::technical::Probe for ScannerCompanionRealProbe {
    fn probe(
        &self,
        source: &crate::import_source::IdentifiedSource,
        cancelled: &AtomicBool,
    ) -> Result<crate::metadata::technical::Facts, crate::metadata::technical::ProbeError> {
        use crate::metadata::technical::{Facts, ProbeError};
        if cancelled.load(Ordering::Acquire) {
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

#[test]
fn pcm8_valid24_and_rf64_import_persist_exact_frames_and_survive_reopen() {
    fn fixture(bits: u16, extensible: bool, rf64: bool, frames: u32) -> Vec<u8> {
        let align = bits / 8 * 2;
        let data_size = frames * u32::from(align);
        let mut bytes = if rf64 {
            let mut header = b"RF64\xff\xff\xff\xffWAVEds64\x1c\0\0\0".to_vec();
            header.extend_from_slice(&0u64.to_le_bytes());
            header.extend_from_slice(&u64::from(data_size).to_le_bytes());
            header.extend_from_slice(&u64::from(frames).to_le_bytes());
            header.extend_from_slice(&0u32.to_le_bytes());
            header
        } else {
            b"RIFF\0\0\0\0WAVE".to_vec()
        };
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&(if extensible { 40u32 } else { 16u32 }).to_le_bytes());
        bytes.extend_from_slice(&(if extensible { 65534u16 } else { 1u16 }).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&44_100u32.to_le_bytes());
        bytes.extend_from_slice(&(44_100u32 * u32::from(align)).to_le_bytes());
        bytes.extend_from_slice(&align.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        if extensible {
            bytes.extend_from_slice(&22u16.to_le_bytes());
            bytes.extend_from_slice(&24u16.to_le_bytes());
            bytes.extend_from_slice(&3u32.to_le_bytes());
            bytes.extend_from_slice(b"\x01\0\0\0\0\0\x10\0\x80\0\0\xaa\0\x38\x9b\x71");
        }
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(if rf64 { u32::MAX } else { data_size }).to_le_bytes());
        bytes.resize(
            bytes.len() + data_size as usize,
            if bits == 8 { 128 } else { 0 },
        );
        let len = bytes.len() as u64 - 8;
        if rf64 {
            bytes[20..28].copy_from_slice(&len.to_le_bytes());
        } else {
            bytes[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        }
        bytes
    }
    let sandbox = Sandbox::new("import-format-consistency");
    let root = music(&sandbox);
    let formats = [
        (8, false, false, 7),
        (32, true, false, 11),
        (16, false, true, 13),
    ];
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    for (index, (bits, extensible, rf64, frames)) in formats.into_iter().enumerate() {
        let path = root.join(format!("format-{index}.wav"));
        let bytes = fixture(bits, extensible, rf64, frames);
        fs::write(&path, &bytes).unwrap();
        let metadata = metadata::probe(&path, &AtomicBool::new(false)).unwrap();
        assert_eq!(metadata.duration_frames, u64::from(frames));
        assert_eq!(metadata.bits_per_sample, if extensible { 24 } else { bits });
        let progress = add(&worker, &path);
        assert_eq!(progress.status, ImportStatus::Completed);
        assert_eq!((progress.parsed, progress.committed), (1, 1));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    assert_eq!(count(&worker), 3);
    worker.shutdown().unwrap();
    {
        // The production worker is joined before this test-only read owner.
        // Select the same confined VFS before opening even a read connection.
        let installation = crate::ownership::InstallationGuard::acquire(&sandbox.paths).unwrap();
        let vfs = crate::sqlite_vfs::LocalVfs::register(sandbox.paths.clone()).unwrap();
        let connection = rusqlite::Connection::open_with_flags_and_vfs(
            sandbox.paths.database_path(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            vfs.name(),
        )
        .unwrap();
        let mut statement = connection
            .prepare(
                "SELECT duration_frames,sample_rate,channels FROM tracks ORDER BY duration_frames",
            )
            .unwrap();
        let values = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(values, [(7, 44_100, 2), (11, 44_100, 2), (13, 44_100, 2)]);
        drop(statement);
        connection.close().unwrap();
        drop(vfs);
        drop(installation);
    }
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    for index in 0..3 {
        assert_eq!(
            add(&worker, &root.join(format!("format-{index}.wav"))).unchanged,
            1
        );
    }
    assert_eq!(count(&worker), 3);
    worker.shutdown().unwrap();
}

#[test]
fn direct_selection_duplicate_alias_incremental_and_read_only() {
    let sandbox = Sandbox::new("import-direct");
    let root = music(&sandbox);
    let path = root.join("曲.WAV");
    wav(&path);
    let original = fs::read(&path).unwrap();
    let original_permissions = fs::metadata(&path).unwrap().permissions();
    let mut permissions = original_permissions.clone();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let first = add(&worker, &path);
    assert_eq!(first.status, ImportStatus::Completed);
    assert_eq!(first.parsed, 1);
    assert_eq!(count(&worker), 1);
    let second = add(&worker, &path);
    assert_eq!(second.unchanged, 1);
    assert_eq!(count(&worker), 1);
    assert_eq!(fs::read(&path).unwrap(), original);
    worker.shutdown().unwrap();
    fs::set_permissions(path, original_permissions).unwrap();
}

#[test]
fn folder_completion_missing_restore_and_bad_file_preservation() {
    let sandbox = Sandbox::new("import-missing");
    let root = music(&sandbox);
    let a = root.join("a.wav");
    let b = root.join("b.wav");
    wav(&a);
    wav(&b);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).committed, 2);
    assert_eq!(count(&worker), 2);
    fs::remove_file(&a).unwrap();
    fs::write(&b, b"bad WAV").unwrap();
    let bad = add(&worker, &root);
    assert_eq!(bad.status, ImportStatus::Incomplete);
    assert!(!bad.completion_fence);
    assert_eq!(bad.marked_missing, 0);
    assert_eq!(count(&worker), 2);
    wav(&b);
    let complete = add(&worker, &root);
    assert_eq!(complete.status, ImportStatus::Completed);
    assert_eq!(complete.marked_missing, 1);
    assert_eq!(count(&worker), 1);
    wav(&a);
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    assert_eq!(count(&worker), 2);
    worker.shutdown().unwrap();
}

#[test]
fn overlap_and_direct_selection_reconcile_only_scanned_memberships() {
    let sandbox = Sandbox::new("import-overlap");
    let root = music(&sandbox);
    let nested = root.join("nested");
    fs::create_dir(&nested).unwrap();
    let direct = root.join("direct.wav");
    let inner = nested.join("inner.wav");
    wav(&direct);
    wav(&inner);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &direct).status, ImportStatus::Completed);
    assert_eq!(add(&worker, &nested).status, ImportStatus::Completed);
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    assert_eq!(count(&worker), 2);
    fs::remove_file(direct).unwrap();
    fs::remove_file(inner).unwrap();
    assert_eq!(add(&worker, &root).marked_missing, 2);
    assert_eq!(count(&worker), 2);
    assert_eq!(add(&worker, &nested).marked_missing, 1);
    assert_eq!(count(&worker), 1);
    worker.shutdown().unwrap();
}

#[test]
fn cancellation_and_unavailable_root_never_reconcile_missing() {
    let sandbox = Sandbox::new("import-cancel");
    let root = music(&sandbox);
    let path = root.join("a.wav");
    wav(&path);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    assert_eq!(add(&worker, &root).status, ImportStatus::Completed);
    fs::remove_file(&path).unwrap();
    let hold = ReconciliationHold::new(&root, ReconciliationBoundary::BeforeCompletion);
    let id = worker.try_import(&root).unwrap();
    let held = hold.reached();
    assert_eq!(held.request_id, id);
    assert_eq!(held.status, ImportStatus::Scanning);
    assert!(!held.completion_fence);
    assert!(!held.reconciliation_complete);
    assert_eq!(held.marked_missing, 0);
    worker.cancel_import();
    let cancelled = finish(&worker, id);
    assert_eq!(cancelled.status, ImportStatus::Cancelled);
    assert!(!cancelled.completion_fence);
    assert!(!cancelled.reconciliation_complete);
    assert_eq!(cancelled.marked_missing, 0);
    drop(hold);
    assert_eq!(count(&worker), 1);
    fs::remove_dir(&root).unwrap();
    let missing = add(&worker, &root);
    assert_eq!(missing.status, ImportStatus::Incomplete);
    assert_eq!(missing.marked_missing, 0);
    assert_eq!(count(&worker), 1);
    worker.shutdown().unwrap();
}

#[test]
fn full_ui_result_queue_does_not_block_import_or_shutdown() {
    let sandbox = Sandbox::new("import-backpressure");
    let root = music(&sandbox);
    let path = root.join("a.wav");
    wav(&path);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let query = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    for _ in 0..5 {
        let deadline = Instant::now();
        loop {
            match worker.try_count(&query) {
                Ok(()) => break,
                Err(Admission::QueueFull) => {
                    assert!(deadline.elapsed() < Duration::from_secs(5));
                    thread::sleep(Duration::from_millis(1));
                }
                other => panic!("Unexpected enqueue: {other:?}"),
            }
        }
    }
    let deadline = Instant::now();
    while !worker.metrics().waiting_for_result {
        assert!(deadline.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(add(&worker, &path).status, ImportStatus::Completed);
    assert_eq!(count(&worker), 1);
    worker.shutdown().unwrap();
}

fn visible_ids(worker: &LibraryWorker) -> Vec<i64> {
    let query = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    worker.try_page(&query, 0).unwrap();
    let LibraryResult::Page(page) = receive(worker) else {
        panic!("expected page");
    };
    let mut ids: Vec<_> = page.rows().iter().map(|row| row.id().get()).collect();
    ids.sort_unstable();
    ids
}

fn missing_fixture(sandbox: &Sandbox) -> (LibraryWorker, PathBuf, Vec<i64>) {
    let root = music(sandbox);
    // Three groups prove a committed staging transaction and a live remainder;
    // cancellation must preserve every previously available membership.
    for index in 0..12 {
        wav(&root.join(format!("{index}.wav")));
    }
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let initial = add(&worker, &root);
    assert_eq!(initial.status, ImportStatus::Completed);
    assert_eq!(initial.committed, 12);
    assert!(initial.completion_fence && initial.reconciliation_complete);
    assert_eq!(count(&worker), 12);
    let ids = visible_ids(&worker);
    assert_eq!(ids.len(), 12);
    for index in 0..12 {
        fs::remove_file(root.join(format!("{index}.wav"))).unwrap();
    }
    (worker, root, ids)
}

fn assert_persisted_missing(sandbox: &Sandbox, ids: &[i64], missing: usize) {
    // The scanner and SQL worker must be joined before this confined read owner.
    let installation = crate::ownership::InstallationGuard::acquire(&sandbox.paths).unwrap();
    let vfs = crate::sqlite_vfs::LocalVfs::register(sandbox.paths.clone()).unwrap();
    let connection = rusqlite::Connection::open_with_flags_and_vfs(
        sandbox.paths.database_path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        vfs.name(),
    )
    .unwrap();
    let mut statement = connection
        .prepare("SELECT id,missing FROM tracks ORDER BY id")
        .unwrap();
    let actual = statement
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let expected: Vec<_> = ids
        .iter()
        .enumerate()
        .skip(missing)
        .map(|(_, id)| (*id, 0))
        .collect();
    assert_eq!(actual, expected);
    drop(statement);
    connection.close().unwrap();
    drop(vfs);
    drop(installation);
}

#[test]
fn reconciliation_cancel_after_first_staged_group_preserves_all_membership() {
    let sandbox = Sandbox::new("reconciliation-cancel");
    let (worker, root, ids) = missing_fixture(&sandbox);
    let hold = ReconciliationHold::new(&root, ReconciliationBoundary::AfterFirstGroup);
    let id = worker.try_import(&root).unwrap();
    let held = hold.reached();
    assert_eq!(held.request_id, id);
    assert_eq!(held.status, ImportStatus::Reconciling);
    assert!(held.completion_fence);
    assert!(!held.reconciliation_complete);
    assert_eq!(held.marked_missing, 0);
    // Actual SQL while held confirms that the committed absence staging has
    // not removed any visible row before whole-source finalization.
    assert_eq!(count(&worker), 12);
    assert_eq!(visible_ids(&worker), ids);
    worker.cancel_import();
    // Keep the hold alive: only the real cancel wakeup can let this finish.
    let progress = finish(&worker, id);
    assert_eq!(progress.status, ImportStatus::ReconciliationCancelled);
    assert!(progress.completion_fence);
    assert!(!progress.reconciliation_complete);
    assert_eq!(progress.marked_missing, 0);
    drop(hold);
    worker.shutdown().unwrap();
    assert_persisted_missing(&sandbox, &ids, 0);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    assert_eq!(count(&worker), 12);
    assert_eq!(visible_ids(&worker), ids);
    worker.shutdown().unwrap();
}

#[test]
fn scanner_reconciliation_cancel_after_probe_stops_remaining_identity_work() {
    let sandbox = Sandbox::new("scanner-probe-cancel");
    let (worker, root, ids) = missing_fixture(&sandbox);
    let hold = ReconciliationHold::new(&root, ReconciliationBoundary::AfterCandidateProbe);
    let id = worker.try_import(&root).unwrap();
    let held = hold.reached();
    assert_eq!(held.status, ImportStatus::Reconciling);
    assert!(held.completion_fence);
    assert_eq!(held.marked_missing, 0);
    worker.cancel_import();
    let cancelled = finish(&worker, id);
    assert_eq!(cancelled.status, ImportStatus::ReconciliationCancelled);
    assert_eq!(cancelled.marked_missing, 0);
    assert_eq!(cancelled.errors, 0);
    assert!(!cancelled.reconciliation_complete);
    assert_eq!(hold.gate.candidate_probes.load(Ordering::Acquire), 1);
    drop(hold);
    worker.shutdown().unwrap();
    assert_persisted_missing(&sandbox, &ids, 0);
}

#[test]
fn reconciliation_completed_before_late_cancel_stays_completed() {
    let sandbox = Sandbox::new("reconciliation-late-cancel");
    let (worker, root, ids) = missing_fixture(&sandbox);
    let id = worker.try_import(&root).unwrap();
    // Deliberately suspend the cancellation observer until the actual scanner
    // finishes, reproducing the old test's losing observation order.
    let completed = finish(&worker, id);
    assert_eq!(completed.status, ImportStatus::Completed);
    assert!(completed.completion_fence && completed.reconciliation_complete);
    assert_eq!(completed.marked_missing, 12);
    worker.cancel_import();
    let progress = worker.import_progress();
    assert_eq!(progress.request_id, id);
    assert_eq!(progress.status, ImportStatus::Completed);
    assert!(progress.completion_fence && progress.reconciliation_complete);
    assert_eq!(progress.marked_missing, 12);
    assert_eq!(count(&worker), 0);
    worker.shutdown().unwrap();
    assert_persisted_missing(&sandbox, &ids, 12);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    assert_eq!(count(&worker), 0);
    worker.shutdown().unwrap();
}

#[test]
fn reconciliation_hold_releases_on_observer_unwind() {
    let sandbox = Sandbox::new("reconciliation-observer-unwind");
    let (worker, root, ids) = missing_fixture(&sandbox);
    let mut id = 0;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let hold = ReconciliationHold::new(&root, ReconciliationBoundary::AfterFirstGroup);
        id = worker.try_import(&root).unwrap();
        assert_eq!(hold.reached().marked_missing, 0);
        panic!("deliberate observer failure while scanner held");
    }));
    assert!(result.is_err());
    let progress = finish(&worker, id);
    assert_eq!(progress.status, ImportStatus::Completed);
    assert_eq!(progress.marked_missing, 12);
    worker.shutdown().unwrap();
    assert_persisted_missing(&sandbox, &ids, 12);
}

#[test]
fn reconciliation_hold_wakes_on_worker_shutdown() {
    let sandbox = Sandbox::new("reconciliation-held-shutdown");
    let (worker, root, ids) = missing_fixture(&sandbox);
    let hold = ReconciliationHold::new(&root, ReconciliationBoundary::AfterFirstGroup);
    worker.try_import(&root).unwrap();
    assert_eq!(hold.reached().marked_missing, 0);
    // Join with the hold still registered: shutdown must wake it itself.
    worker.shutdown().unwrap();
    drop(hold);
    assert_persisted_missing(&sandbox, &ids, 0);
}

#[test]
fn source_path_conversion_and_job_admission_have_a_finite_input_bound() {
    let path = PathBuf::from(format!("D:\\{}", "x".repeat(20_000)));
    assert_eq!(check_selection(&path), Err(Admission::PathTooLarge));
    assert_eq!(
        import_source::identify(&path).unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );
}

#[test]
fn import_reply_publishes_database_generation_before_completion() {
    let sandbox = Sandbox::new("import-publication");
    let root = music(&sandbox);
    let path = root.join("a.wav");
    wav(&path);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let source = import_source::identify(&path).unwrap();
    let metadata = metadata::probe_source(&source, &AtomicBool::new(false)).unwrap();
    let row = row(source, metadata).unwrap();
    let control = ImportControl::new();
    let (sender, receiver) = mpsc::sync_channel(1);
    let published = AtomicU64::new(0);
    let reply = execute(
        &db,
        ImportCommand {
            action: Action::Batch {
                rows: vec![row],
                scan: None,
            },
            reply: sender,
        },
        &control,
    );
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    assert_eq!(published.load(Ordering::Acquire), 0);
    reply.deliver(&published, db.revision().unwrap());
    assert!(matches!(
        receiver.try_recv().unwrap().unwrap(),
        Reply::Done(1)
    ));
    assert_eq!(published.load(Ordering::Acquire), 1);
}

#[test]
fn old_database_completions_are_retired_after_import_revision() {
    let sandbox = Sandbox::new("import-stamp");
    let root = music(&sandbox);
    let path = root.join("a.wav");
    wav(&path);
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    worker
        .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
        .unwrap();
    let token = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    worker.try_count(&token).unwrap();
    let deadline = Instant::now();
    while worker.metrics().completed_requests == 0 {
        assert!(deadline.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(add(&worker, &path).status, ImportStatus::Completed);
    assert!(worker.try_result().is_none());
    assert_eq!(count(&worker), 1);
    worker.shutdown().unwrap();
}

#[test]
fn single_job_admission_is_bounded() {
    let control = ImportControl::new();
    assert_eq!(control.begin().unwrap(), 1);
    assert_eq!(control.begin(), Err(Admission::ImportBusy));
    control.abandon();
    assert_eq!(control.begin().unwrap(), 2);
    control.publish(ImportProgress {
        completion_fence: true,
        status: ImportStatus::Reconciling,
        ..Default::default()
    });
    control.cancel();
    assert!(control.cancelled_for_sql());
}

#[test]
fn failed_progress_retains_database_error_through_late_publication_and_resets_on_retry() {
    let control = ImportControl::new();
    let id = control.begin().unwrap();
    let mut progress = ImportProgress {
        request_id: id,
        status: ImportStatus::Scanning,
        committed: 32,
        errors: 2,
        last_issue: ImportIssue::Metadata,
        ..Default::default()
    };
    control.publish(progress);
    control.worker_failed();
    let failed = control.progress();
    assert_eq!(failed.status, ImportStatus::Failed);
    assert_eq!(failed.errors, 3);
    assert_eq!(failed.last_issue, ImportIssue::Database);

    // A final acknowledged batch may advance counters after fatal publication.
    progress.committed = 34;
    control.publish(progress);
    progress.status = ImportStatus::Cancelled;
    control.publish(progress);
    control.worker_failed();
    let final_progress = control.progress();
    assert_eq!(final_progress.status, ImportStatus::Failed);
    assert_eq!(final_progress.errors, 3);
    assert_eq!(final_progress.last_issue, ImportIssue::Database);
    assert_eq!(final_progress.committed, 34);

    // The request-scoped publication rule does not make an ordinary failed
    // import sticky across retries. Worker admission separately rejects a
    // genuinely failed library worker.
    let retry = control.begin().unwrap();
    assert!(retry > id);
    assert_eq!(control.progress().status, ImportStatus::Queued);
    assert_eq!(control.progress().errors, 0);
    assert_eq!(control.progress().last_issue, ImportIssue::None);
}

#[test]
fn old_request_publication_cannot_replace_a_retry_or_its_fatal_failure() {
    for status in [ImportStatus::Cancelled, ImportStatus::Failed] {
        let control = ImportControl::new();
        let old_id = control.begin().unwrap();
        let old = ImportProgress {
            request_id: old_id,
            status,
            committed: 32,
            errors: 2,
            last_issue: ImportIssue::Database,
            ..Default::default()
        };
        control.publish(old);
        control.abandon();
        let new_id = control.begin().unwrap();
        control.publish(old);
        let queued = control.progress();
        assert_eq!(queued.request_id, new_id);
        assert_eq!(queued.status, ImportStatus::Queued);
        assert_eq!(queued.committed, 0);
        assert_eq!(queued.errors, 0);
        assert_eq!(queued.last_issue, ImportIssue::None);

        control.worker_failed();
        control.publish(ImportProgress {
            status: ImportStatus::Cancelled,
            errors: 0,
            last_issue: ImportIssue::None,
            ..old
        });
        let failed = control.progress();
        assert_eq!(failed.request_id, new_id);
        assert_eq!(failed.status, ImportStatus::Failed);
        assert_eq!(failed.committed, 0);
        assert_eq!(failed.errors, 1);
        assert_eq!(failed.last_issue, ImportIssue::Database);
    }
}

#[test]
#[ignore = "Release-only finite real-file parser/enumeration diagnostic"]
fn real_wav_import_scale_diagnostic() {
    if std::env::var_os("KOUPHONIC_WAV_DIAGNOSTIC_ROWS").is_none() {
        for tracks in [1000, 10000] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "import::tests::real_wav_import_scale_diagnostic",
                    "--ignored",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("KOUPHONIC_WAV_DIAGNOSTIC_ROWS", tracks.to_string())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "Diagnostic child failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let stdout = String::from_utf8(output.stdout).unwrap();
            let json = stdout
                .lines()
                .find_map(|line| line.split_once("M1B_REAL_WAV ").map(|(_, json)| json))
                .expect("real WAV diagnostic receipt");
            println!("M1B_REAL_WAV {json}");
        }
        return;
    }
    let tracks: usize = std::env::var("KOUPHONIC_WAV_DIAGNOSTIC_ROWS")
        .unwrap()
        .parse()
        .unwrap();
    assert!([1000, 10000].contains(&tracks));
    {
        let sandbox = Sandbox::new("real-wav-scale");
        let root = music(&sandbox);
        for index in 0..tracks {
            wav(&root.join(format!("{index:06}.wav")));
        }
        let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        worker
            .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
            .unwrap();
        let (before, cpu_before) = process_observation();
        let start = Instant::now();
        let progress = add(&worker, &root);
        let first_ms = start.elapsed().as_secs_f64() * 1000.;
        let (after_first, cpu_after_first) = process_observation();
        assert_eq!(progress.status, ImportStatus::Completed, "{progress:?}");
        assert_eq!(progress.committed, tracks as u64);
        assert_eq!(count(&worker), tracks as u64);
        let start = Instant::now();
        let (_, cpu_before_repeat) = process_observation();
        let repeat = add(&worker, &root);
        let repeat_ms = start.elapsed().as_secs_f64() * 1000.;
        let (after_repeat, cpu_after_repeat) = process_observation();
        assert_eq!(repeat.unchanged, tracks as u64);
        assert_eq!(repeat.parsed, 0);
        let id = worker.try_import(&root).unwrap();
        let deadline = Instant::now();
        while {
            let progress = worker.import_progress();
            progress.request_id != id || progress.discovered == 0
        } {
            assert!(deadline.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        let cancel_at = Instant::now();
        worker.cancel_import();
        let cancelled = finish(&worker, id);
        let cancel_ms = cancel_at.elapsed().as_secs_f64() * 1000.;
        assert_eq!(cancelled.status, ImportStatus::Cancelled);
        assert!(!cancelled.completion_fence);
        assert_eq!(count(&worker), tracks as u64);
        let db_bytes = fs::metadata(sandbox.paths.database_path()).unwrap().len();
        worker.shutdown().unwrap();
        let (after_shutdown, _) = process_observation();
        println!(
            "M1B_REAL_WAV {}",
            serde_json::json!({"tracks":tracks,"fixture_bytes_each":48,"first_ms":first_ms,"repeat_ms":repeat_ms,"first_process_cpu_ms":(cpu_after_first-cpu_before) as f64/10000.,"repeat_process_cpu_ms":(cpu_after_repeat-cpu_before_repeat) as f64/10000.,"before":before,"after_first":after_first,"after_repeat":after_repeat,"after_shutdown":after_shutdown,"cancel_request_to_finished_ms":cancel_ms,"cancel_observed_discovered":cancelled.discovered,"db_bytes":db_bytes,"max_batch_rows":progress.peak_batch_rows,"max_batch_owned_bytes":progress.peak_batch_bytes,"scope":"Fresh Release child per scale; generated48-bytePCM WAV real enumeration+native metadata+DB; endpointtry_import to terminal coalesced snapshot; warm filesystem; CPU process-total100ns clock,100%denominatoronecore; lifetime peaks include harness/fixturegeneration; excludes fixturegeneration from wall+CPU; no audiooutput/driverstall/low-spec/sustainedclaim"})
        );
    }
}

#[cfg(windows)]
#[test]
#[ignore = "Explicit finite generated mixed-tree enumeration/import measurement"]
fn scanner_mixed_tree_measurement() {
    // Fixed modest scenarios; no private inputs, output endpoint or adaptive
    // repetitions. ABBA compares general/filtered enumeration in this binary.
    // First/repeat import observations are candidate-only, not an A/B UI claim.
    const SUPPORTED: usize = 64;
    for depth in [0, 8] {
        for unsupported in [0, 512] {
            let sandbox = Sandbox::new("scanner-mixed-measurement");
            let root = music(&sandbox);
            let mut leaf = root.clone();
            for index in 0..depth {
                leaf.push(format!("nested-{index}.txt"));
                fs::create_dir(&leaf).unwrap();
            }
            for index in 0..SUPPORTED {
                wav(&leaf.join(format!("{index:04}.WaV")));
            }
            for index in 0..unsupported {
                fs::write(leaf.join(format!("{index:04}.txt")), b"generated nonmusic").unwrap();
            }
            let cancel = AtomicBool::new(false);
            // Equal enumeration warmup precedes the fixed measured sequence.
            for filtered in [false, true] {
                let mut enumeration = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
                while let Some(source) = if filtered {
                    enumeration.next_supported_with_cancel(&cancel)
                } else {
                    enumeration.next_with_cancel(&cancel)
                } {
                    source.unwrap();
                }
                assert!(enumeration.is_complete());
            }
            for (leg, filtered) in [false, true, true, false].into_iter().enumerate() {
                let (_, cpu_before) = process_observation();
                let started = Instant::now();
                let mut enumeration = Enumerator::new(&root, EnumerationLimits::default()).unwrap();
                let mut supported = 0;
                let mut yielded = 0;
                while let Some(source) = if filtered {
                    enumeration.next_supported_with_cancel(&cancel)
                } else {
                    enumeration.next_with_cancel(&cancel)
                } {
                    let source = source.unwrap();
                    yielded += 1;
                    supported += usize::from(import_source::supported_extension(&source.path));
                }
                let elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
                let (memory, cpu_after) = process_observation();
                let expected_files = if filtered {
                    SUPPORTED
                } else {
                    SUPPORTED + unsupported
                };
                assert!(enumeration.is_complete());
                assert_eq!(supported, SUPPORTED);
                assert_eq!(yielded, expected_files);
                assert_eq!(
                    enumeration.file_identity_calls_for_test(),
                    expected_files as u64
                );
                assert_eq!(
                    enumeration.examined_entries(),
                    (SUPPORTED + unsupported + depth) as u64
                );
                println!(
                    "SCANNER_MIXED_ENUM {}",
                    serde_json::json!({
                        "debug_assertions":cfg!(debug_assertions), "depth":depth,
                        "supported":SUPPORTED, "unsupported":unsupported, "leg":leg,
                        "filtered":filtered, "elapsed_ms":elapsed_ms,
                        "raw_process_cpu_100ns":cpu_after-cpu_before, "memory":memory,
                        "examined":enumeration.examined_entries(),
                        "regular_file_identity_calls":enumeration.file_identity_calls_for_test(),
                        "scope":"Same-binary fixed ABBA enumeration; root/directory identity excluded from call count; warm filesystem; raw CPU has no calibrated precision or admitted percentage"
                    })
                );
            }
            let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
            worker
                .install_technical_probe(Arc::new(ScannerCompanionRealProbe))
                .unwrap();
            for repeat in [false, true] {
                let (_, cpu_before) = process_observation();
                let started = Instant::now();
                let progress = add(&worker, &root);
                let elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
                let (_, cpu_after) = process_observation();
                assert_eq!(progress.status, ImportStatus::Completed, "{progress:?}");
                assert!(progress.completion_fence && progress.reconciliation_complete);
                assert_eq!(progress.errors, 0);
                assert_eq!(progress.discovered, SUPPORTED as u64);
                if repeat {
                    assert_eq!(progress.unchanged, SUPPORTED as u64);
                    assert_eq!((progress.parsed, progress.committed), (0, 0));
                } else {
                    assert_eq!(
                        (progress.parsed, progress.committed),
                        (SUPPORTED as u64, SUPPORTED as u64)
                    );
                }
                assert_eq!(count(&worker), SUPPORTED as u64);
                println!(
                    "SCANNER_MIXED_IMPORT {}",
                    serde_json::json!({
                        "debug_assertions":cfg!(debug_assertions), "depth":depth,
                        "supported":SUPPORTED, "unsupported":unsupported, "repeat":repeat,
                        "elapsed_ms":elapsed_ms, "raw_process_cpu_100ns":cpu_after-cpu_before,
                        "scope":"Candidate-only real metadata/DB import to terminal coalesced snapshot; fixture creation excluded; no comparative application/CPU/UI claim"
                    })
                );
            }
            worker.shutdown().unwrap();
        }
    }
}

#[cfg(windows)]
fn process_observation() -> (serde_json::Value, u64) {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            Threading::{GetCurrentProcess, GetProcessTimes},
        },
    };
    let mut memory: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    memory.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        assert_ne!(
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                memory.cb
            ),
            0
        );
        assert_ne!(
            GetProcessTimes(
                GetCurrentProcess(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user
            ),
            0
        );
    }
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    (
        serde_json::json!({"private_bytes":memory.PrivateUsage,"working_set_bytes":memory.WorkingSetSize,"lifetime_peak_commit_bytes":memory.PeakPagefileUsage,"lifetime_peak_working_set_bytes":memory.PeakWorkingSetSize}),
        ticks(kernel) + ticks(user),
    )
}
#[cfg(not(windows))]
fn process_observation() -> (serde_json::Value, u64) {
    (serde_json::Value::Null, 0)
}

#[test]
#[ignore = "Requires the approved native decoder and FLAC from dev/scripts/recipient-fixture.py"]
fn one_synthetic_flac_direct_import() {
    use crate::application::{Application, ApplicationState, Command, CommandAdmission};

    // Run alone with the approved DLLs beside this test executable.
    unsafe { crate::playback::runtime::initialize() };
    let runtime = crate::playback::runtime::get();
    assert!(runtime.available(), "{}", runtime.unavailable_reason());
    let input = PathBuf::from(
        std::env::var_os("KOUPHONIC_TEST_SYNTHETIC_FLAC")
            .expect("Set the absolute path of the generated recipient.flac"),
    );
    assert!(input.is_absolute());
    assert_eq!(fs::metadata(&input).unwrap().len(), 32_830);
    let bytes = fs::read(input).unwrap();
    assert!(
        kouphonic_ffmpeg_host::hash(&bytes).unwrap().eq_ignore_ascii_case(
            "6E6D91399A36FD37BF83C7A4851E12C1B76C2B9D51C6B944094935CA66D68ECE"
        )
    );
    let sandbox = Sandbox::new("synthetic-flac-direct-import");
    let path = music(&sandbox).join("recipient.flac");
    fs::write(&path, &bytes).unwrap();
    let metadata = metadata::probe(&path, &AtomicBool::new(false)).unwrap();
    assert_eq!((metadata.sample_rate, metadata.channels), (48_000, 2));

    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    let wait = |condition: &dyn Fn(&crate::application::ApplicationSnapshot) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(view) = app.snapshot() {
                assert_ne!(view.state, ApplicationState::Error, "{:?}", view.error);
                if condition(&view) {
                    break view;
                }
                assert!(Instant::now() < deadline, "{:?}", view.import);
            }
            assert!(Instant::now() < deadline, "No application snapshot");
            thread::sleep(Duration::from_millis(5));
        }
    };
    let mut request_id = wait(&|view| view.state == ApplicationState::Ready).import.request_id;
    for (committed, unchanged) in [(1, 0), (0, 1)] {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match app.try_command(Command::Import(path.clone())) {
                Ok(()) => break,
                Err(CommandAdmission::Busy | CommandAdmission::Full) => {
                    assert!(Instant::now() < deadline, "Import command admission");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("Import command failed: {error:?}"),
            }
        }
        let view = wait(&|view| {
            view.import.request_id > request_id && view.import.finished() && view.import.retired
        });
        let progress = view.import;
        request_id = progress.request_id;
        assert_eq!(progress.status, ImportStatus::Completed, "{progress:?}");
        assert!(progress.completion_fence && progress.reconciliation_complete);
        assert_eq!((progress.committed, progress.unchanged, progress.errors), (committed, unchanged, 0));
        wait(&|view| view.count == 1);
    }
    app.join().unwrap();
    assert_eq!(fs::read(path).unwrap(), bytes);
}
// This support route invokes the real row admission/key construction without
// reading a file; the deterministic performance probe supplies the descriptors.
#[cfg(windows)]
pub(crate) fn performance_row(
    source: crate::import_source::IdentifiedSource,
    metadata: crate::metadata::Metadata,
) -> crate::database::import::ImportRow {
    super::row(source, metadata).unwrap()
}

#[test]
fn row_keys_keep_original_text_literal_separators_and_utf8_byte_prefix() {
    for boundary in [1021, 1022, 1023, 1024, 1025] {
        let title = format!("{}😀ÄÉ\n%_", "A".repeat(boundary));
        let metadata = crate::metadata::Metadata {
            title: title.clone(),
            artist: "ARtist Ä%_\n".into(),
            album: "ALBUM 音".into(),
            date: "2026".into(),
            duration_ms: 0,
            duration_frames: 0,
            sample_rate: 44100,
            channels: 2,
            bits_per_sample: 16,
        };
        let source = crate::import_source::IdentifiedSource {
            path: std::path::PathBuf::from("D:/Synthetic/not-opened.wav"),
            path_bytes: "D:\\Synthetic\\音.wav"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
            path_key: b"synthetic".to_vec(),
            size: 44,
            mtime_ns: 7,
        };
        let row = super::row(source, metadata.clone()).unwrap();
        let mut bytes = 0;
        let oracle = title
            .chars()
            .take_while(|ch| {
                bytes += ch.len_utf8();
                bytes <= 1024
            })
            .collect::<String>()
            .to_ascii_lowercase();
        assert_eq!(row.sort_key, oracle);
        assert_eq!(
            row.search_key,
            format!(
                "{}\n{}\n{}",
                metadata.title, metadata.artist, metadata.album
            )
            .to_ascii_lowercase()
        );
        assert_eq!(
            (row.title, row.artist, row.album, row.date),
            (
                metadata.title,
                metadata.artist,
                metadata.album,
                metadata.date
            )
        );
    }
}

#[cfg(windows)]
#[path = "../../dev/tests/adjacent_page_import.rs"]
mod adjacent_pages;

#[path = "../../dev/tests/library_sources_import.rs"]
mod library_sources_import;

// Reuse the already maintained deterministic output/clock. Provider inspection,
// importer, SQLite authority, session engine and original joins remain real.
use crate::{pcm, playback, settings};
#[path = "../../dev/tests/support/application_live_output.rs"]
pub(crate) mod recovery_output;

pub(crate) fn recovery_until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(
            Instant::now() < deadline,
            "Recovery original owner did not finish"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
pub(crate) fn recovery_long_wave(path: &Path) {
    let frames = 100_000u32;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + frames * 4).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(48000u32.to_le_bytes());
    bytes.extend(192000u32.to_le_bytes());
    bytes.extend(4u16.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend((frames * 4).to_le_bytes());
    bytes.resize(44 + frames as usize * 4, 0);
    fs::write(path, bytes).unwrap();
}
pub(crate) fn recovery_engine(
    worker: &LibraryWorker,
) -> playback::session::engine::Engine<recovery_output::Factory> {
    let engine = playback::app_engine::start_with_output::<recovery_output::Factory>(
        worker.playback_authority(),
        crate::decoder_provider::OptionalRuntime::unavailable("Generated recovery control"),
    )
    .unwrap();
    worker
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    engine
}
pub(crate) fn recovery_input(
    worker: &LibraryWorker,
    generation: u64,
) -> playback::session::engine::Input {
    worker
        .try_source(crate::query::TrackId::new(1).unwrap(), 900 + generation)
        .unwrap();
    let mut source = None;
    recovery_until(|| {
        if let Some(LibraryResult::Source { source: value, .. }) = worker.try_result() {
            source = value;
        }
        source.is_some()
    });
    let source = source.unwrap();
    playback::session::engine::Input {
        track: 1,
        observation: import_source::identify(&source.path).unwrap(),
        facts: source.technical.as_ref().clone(),
        request: playback::session::Request {
            stamp: crate::decoder_provider::Stamp {
                source_generation: generation,
                session: generation,
                output_epoch: generation,
                device_generation: generation,
                settings_revision: 1,
                track_segment: generation,
                handoff_ticket: 0,
                decode_generation: generation,
                membership_revision: worker.database_generation(),
                query_revision: 1,
            },
            settings: settings::audio::AudioSettings::default(),
            target: None,
            gain: 0.0,
            muted: true,
        },
    }
}
pub(crate) fn recovery_play(
    worker: &LibraryWorker,
    engine: &playback::session::engine::Engine<recovery_output::Factory>,
    trace: Arc<recovery_output::Trace>,
) -> playback::session::serial::Port {
    engine
        .handle()
        .start_continuous(
            recovery_input(worker, 1),
            recovery_output::Factory {
                trace,
                generation: 1,
            },
            recovery_output::signals(),
        )
        .unwrap()
        .port
}
fn recovery_final(worker: &LibraryWorker, id: u64) -> ImportProgress {
    recovery_until(|| {
        let p = worker.import_progress();
        p.request_id == id && p.retired
    });
    worker.import_progress()
}

#[test]
fn ir_recovery_import_real_short_retirement_wait_commits_same_request_once() {
    let sb = Sandbox::new("recovery-real-short");
    let root = music(&sb);
    let a = root.join("a.wav");
    let b = root.join("b.wav");
    recovery_long_wave(&a);
    tagged_wav(&b, "Generated B");
    let original = fs::read(&b).unwrap();
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut engine = recovery_engine(&worker);
    assert_eq!(add(&worker, &a).committed, 1);
    let trace = Arc::new(recovery_output::Trace::default());
    trace.hold.store(true, Ordering::Release);
    let release = recovery_output::Release(trace.clone());
    let mut port = recovery_play(&worker, &engine, trace.clone());
    recovery_until(|| port.applied());
    port.request_stop().unwrap();
    recovery_until(|| trace.entered.load(Ordering::Acquire));
    assert_eq!(add(&worker, &a).unchanged, 1);
    let probe = engine.handle().probe();
    let before_calls = probe.provider_calls_for_test();
    let id = worker.try_import(&b).unwrap();
    recovery_until(|| worker.import_progress().status == ImportStatus::WaitingForPlayback);
    let waiting = worker.import_progress();
    assert_eq!(
        (waiting.request_id, waiting.committed, waiting.errors),
        (id, 0, 0)
    );
    assert!(!waiting.retired && !waiting.completion_fence);
    assert_eq!(trace.active.load(Ordering::Acquire), 1);
    assert_eq!(probe.provider_calls_for_test(), before_calls);
    drop(release);
    let p = recovery_final(&worker, id);
    assert_eq!(
        (p.status, p.discovered, p.parsed, p.committed, p.errors),
        (ImportStatus::Completed, 1, 1, 1, 0)
    );
    assert!(p.completion_fence && p.reconciliation_complete);
    recovery_until(|| port.take_retirement().is_some());
    assert!(port.output_owner_joined());
    assert!(
        trace
            .sessions
            .lock()
            .unwrap()
            .iter()
            .all(|s| s.lock().unwrap().closed)
    );
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    assert_eq!(probe.provider_calls_for_test(), before_calls + 1);
    assert_eq!(fs::read(&b).unwrap(), original);
    assert_eq!(add(&worker, &b).unchanged, 1);
    worker.request_shutdown();
    engine.request_close();
    worker.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
fn ir_recovery_import_continuous_playback_defers_without_false_error_or_missing_fence() {
    let sb = Sandbox::new("recovery-real-continuous");
    let root = music(&sb);
    let a = root.join("a.wav");
    recovery_long_wave(&a);
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut engine = recovery_engine(&worker);
    assert_eq!(add(&worker, &a).committed, 1);
    let trace = Arc::new(recovery_output::Trace::default());
    trace.hold.store(true, Ordering::Release);
    let release = recovery_output::Release(trace.clone());
    let mut port = recovery_play(&worker, &engine, trace.clone());
    recovery_until(|| port.applied());
    tagged_wav(&root.join("b.wav"), "Generated B");
    let id = worker.try_import(&root).unwrap();
    recovery_until(|| worker.import_progress().status == ImportStatus::WaitingForPlayback);
    assert!(port.applied() && !port.ended());
    let p = recovery_final(&worker, id);
    assert_eq!(p.status, ImportStatus::Deferred);
    assert_eq!(
        p.probe_stop_reason,
        metadata::technical::ProbeStopReason::AvailabilityExpired
    );
    assert_eq!((p.errors, p.committed, p.marked_missing), (0, 0, 0));
    assert!(!p.completion_fence && !p.reconciliation_complete);
    assert!(port.applied() && !port.ended());
    assert_eq!(trace.active.load(Ordering::Acquire), 1);
    assert!(
        trace
            .sessions
            .lock()
            .unwrap()
            .iter()
            .all(|s| !s.lock().unwrap().closed)
    );
    port.request_stop().unwrap();
    drop(release);
    recovery_until(|| port.take_retirement().is_some());
    assert!(port.output_owner_joined());
    assert_eq!(add(&worker, &root).committed, 1);
    worker.request_shutdown();
    engine.request_close();
    worker.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
fn ir_recovery_import_healthy_large_idle_virtual_dispatch_over_two_seconds_never_defers() {
    let sb = Sandbox::new("recovery-real-idle-many");
    let root = music(&sb);
    for index in 0..128 {
        tagged_wav(&root.join(format!("{index:03}.wav")), "Generated");
    }
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut engine = recovery_engine(&worker);
    let probe = engine.handle().probe();
    probe.virtual_idle_dispatch_for_test(20);
    let p = recovery_final(&worker, worker.try_import(&root).unwrap());
    assert_eq!(
        (p.status, p.committed, p.errors),
        (ImportStatus::Completed, 128, 0)
    );
    assert!(probe.observed_dispatch_for_test() > 2000);
    assert!(p.completion_fence && p.reconciliation_complete);
    worker.request_shutdown();
    engine.request_close();
    worker.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
fn ir_recovery_engine_direct_close_cancels_registered_running_probe_without_external_cancel() {
    let sb = Sandbox::new("recovery-direct-close");
    let root = music(&sb);
    tagged_wav(&root.join("a.wav"), "Generated");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut engine = recovery_engine(&worker);
    let probe = engine.handle().probe();
    let gate = probe.running_gate_for_test();
    let hold = gate.arm();
    let id = worker.try_import(&root).unwrap();
    recovery_until(|| gate.reached.load(Ordering::Acquire));
    let (_, imports) = worker.import_test_owners();
    assert!(!imports.cancelled_for_sql());
    engine.request_close();
    assert!(!worker.import_progress().retired);
    assert!(!imports.cancelled_for_sql());
    drop(hold);
    let p = recovery_final(&worker, id);
    assert_eq!(
        (p.status, p.errors, p.committed),
        (ImportStatus::Cancelled, 0, 0)
    );
    assert_eq!(
        p.probe_stop_reason,
        metadata::technical::ProbeStopReason::EngineClosing
    );
    assert!(!p.completion_fence);
    worker.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
fn ir_recovery_import_queued_playback_wins_original_safe_retirement_boundary() {
    let sb = Sandbox::new("recovery-playback-priority");
    let root = music(&sb);
    let a = root.join("a.wav");
    let b = root.join("b.wav");
    recovery_long_wave(&a);
    tagged_wav(&b, "Generated B");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut engine = recovery_engine(&worker);
    assert_eq!(add(&worker, &a).committed, 1);
    let first = Arc::new(recovery_output::Trace::default());
    first.hold.store(true, Ordering::Release);
    let first_release = recovery_output::Release(first.clone());
    let mut port = recovery_play(&worker, &engine, first.clone());
    recovery_until(|| port.applied());
    port.request_stop().unwrap();
    recovery_until(|| first.entered.load(Ordering::Acquire));
    let id = worker.try_import(&b).unwrap();
    recovery_until(|| worker.import_progress().status == ImportStatus::WaitingForPlayback);
    let second = Arc::new(recovery_output::Trace::default());
    second.hold_setup.store(true, Ordering::Release);
    let second_release = recovery_output::Release(second.clone());
    let mut next = engine
        .handle()
        .start(
            recovery_input(&worker, 2),
            recovery_output::Factory {
                trace: second.clone(),
                generation: 2,
            },
            recovery_output::signals(),
        )
        .unwrap()
        .port;
    drop(first_release);
    recovery_until(|| second.setup_entered.load(Ordering::Acquire));
    assert_eq!(worker.import_progress().committed, 0);
    assert!(
        !worker.import_progress().retired,
        "Queued playback must precede probe admission"
    );
    next.request_stop().unwrap();
    drop(second_release);
    recovery_until(|| next.take_retirement().is_some());
    assert!(next.output_owner_joined());
    let p = recovery_final(&worker, id);
    assert_eq!(
        (p.status, p.committed, p.errors),
        (ImportStatus::Completed, 1, 0)
    );
    recovery_until(|| port.take_retirement().is_some());
    worker.request_shutdown();
    engine.request_close();
    worker.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
fn ir_recovery_import_delivery_guard_is_distinct_errors_zero_and_no_false_fence() {
    let sb = Sandbox::new("recovery-delivery-guard");
    let root = music(&sb);
    tagged_wav(&root.join("a.wav"), "Generated");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut engine = recovery_engine(&worker);
    let probe = engine.handle().probe();
    probe.virtual_idle_dispatch_for_test(5001);
    let p = recovery_final(&worker, worker.try_import(&root).unwrap());
    assert_eq!(
        (p.status, p.errors, p.committed),
        (ImportStatus::Deferred, 0, 0)
    );
    assert_eq!(
        p.probe_stop_reason,
        metadata::technical::ProbeStopReason::DeliveryUnavailable
    );
    assert!(!p.completion_fence && !p.reconciliation_complete);
    assert_eq!(probe.provider_calls_for_test(), 0);
    probe.virtual_idle_dispatch_for_test(0);
    assert_eq!(add(&worker, &root).committed, 1);
    worker.request_shutdown();
    engine.request_close();
    worker.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
fn ir_recovery_real_retirement_intervals_share_one_budget_across_successful_probe() {
    use metadata::technical::{Availability, Probe, ProbePhase, ProbeStopReason};
    let sb = Sandbox::new("recovery-cumulative-real-owner");
    let root = music(&sb);
    let a = root.join("a.wav");
    let b = root.join("b.wav");
    recovery_long_wave(&a);
    tagged_wav(&b, "Generated B");
    let worker = LibraryWorker::start(sb.paths.clone()).unwrap();
    let mut engine = recovery_engine(&worker);
    assert_eq!(add(&worker, &a).committed, 1);
    let probe = engine.handle().probe();
    let mut remaining = metadata::technical::PLAYBACK_CONTENTION_GRACE;
    for generation in 1..=2 {
        let trace = Arc::new(recovery_output::Trace::default());
        trace.hold.store(true, Ordering::Release);
        let release = recovery_output::Release(trace.clone());
        let mut port = engine
            .handle()
            .start_continuous(
                recovery_input(&worker, generation),
                recovery_output::Factory {
                    trace: trace.clone(),
                    generation,
                },
                recovery_output::signals(),
            )
            .unwrap()
            .port;
        recovery_until(|| port.applied());
        port.request_stop().unwrap();
        recovery_until(|| trace.entered.load(Ordering::Acquire));
        let c = probe.clone();
        let observation = import_source::identify(&b).unwrap();
        let (tx, rx) = mpsc::sync_channel(8);
        let caller = thread::spawn(move || {
            let mut budget = remaining;
            let result = c.probe_when_available(
                &observation,
                &AtomicBool::new(false),
                &mut budget,
                &mut |phase| {
                    let _ = tx.try_send(phase);
                },
            );
            (result, budget)
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            ProbePhase::Waiting
        );
        let elapsed = if generation == 1 {
            Duration::from_millis(700)
        } else {
            remaining + Duration::from_millis(1)
        };
        probe.elapse_occupied_for_test(elapsed);
        if generation == 2 {
            // Pending probe retirement needs no native work and may be
            // acknowledged by the responsive active hook while the original
            // output still owns its held halt. That is not playback retirement.
            recovery_until(|| caller.is_finished());
            assert_eq!(trace.active.load(Ordering::Acquire), 1);
            assert!(
                trace
                    .sessions
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|s| !s.lock().unwrap().closed)
            );
        }
        drop(release);
        let (result, budget) = caller.join().unwrap();
        remaining = budget;
        if generation == 1 {
            assert!(matches!(result, Ok(Availability::Ready(_))));
            assert!(remaining > Duration::ZERO && remaining <= Duration::from_millis(1300));
        } else {
            assert!(matches!(
                result,
                Ok(Availability::Deferred(ProbeStopReason::AvailabilityExpired))
            ));
            assert_eq!(remaining, Duration::ZERO);
        }
        recovery_until(|| port.take_retirement().is_some());
        assert!(port.output_owner_joined());
    }
    assert_eq!(
        probe.provider_calls_for_test(),
        2,
        "Initial A plus exactly one admitted B"
    );
    worker.request_shutdown();
    engine.request_close();
    worker.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
fn ir_recovery_fatal_snapshot_retires_wait_reason_and_resists_late_deferred_publication() {
    use metadata::technical::ProbeStopReason;
    for sql_failure in [false, true] {
        let control = ImportControl::new();
        let id = control.begin().unwrap();
        let mut p = control.progress();
        p.status = ImportStatus::RetiringProbe;
        p.probe_stop_reason = ProbeStopReason::DeliveryUnavailable;
        control.publish(p);
        if sql_failure {
            control.record_sql_failure(id);
        } else {
            control.worker_failed();
        }
        assert_eq!(control.progress().probe_stop_reason, ProbeStopReason::None);
        p.status = ImportStatus::Deferred;
        p.probe_stop_reason = ProbeStopReason::AvailabilityExpired;
        control.publish(p);
        let actual = control.progress();
        assert_eq!(
            (actual.status, actual.last_issue, actual.errors),
            (ImportStatus::Failed, ImportIssue::Database, 1)
        );
        assert_eq!(actual.probe_stop_reason, ProbeStopReason::None);
    }
}

#[test]
fn artwork_invalidation_tracks_original_request_admission_and_retirement_once() {
    let control = ImportControl::new();
    assert_eq!(control.artwork_epoch(),0);
    for refresh in [true,false] {
        let id=control.begin_metadata(1,refresh).unwrap();
        let admitted=control.artwork_epoch();
        let mut progress=control.progress();
        for _ in 0..3 { control.publish(progress); }
        assert_eq!(control.artwork_epoch(),admitted);
        // Cancellation/failure remains the original request, not a new epoch
        // on every observation. Both maintenance and legacy requests use this.
        progress.status=ImportStatus::Cancelled;progress.retired=true;
        control.publish(progress);control.abandon();control.publish(progress);
        assert_eq!(control.artwork_epoch(),admitted+1);
        control.artwork_transition(id.saturating_sub(1),true);
        assert_eq!(control.artwork_epoch(),admitted+1);
    }
    let _=control.begin_metadata(1,true).unwrap();let admitted=control.artwork_epoch();
    control.worker_failed();control.worker_failed();
    assert_eq!(control.artwork_epoch(),admitted+1);
}

#[test]
fn thumbnail_cancel_before_new_import_publication_preserves_its_reservation() {
    let control = ImportControl::new();
    let fill = &control.thumbnail_fill;
    fill.reserve(1);
    fill.retired_add(1, crate::metadata::artwork::background::Scope::default());
    let (token, _) = fill.next(0, 0).unwrap();
    let operation = fill.progress().unwrap().operation;
    fill.finished(token);

    std::thread::scope(|threads| {
        let snapshot = control.snapshot.lock().unwrap();
        let begin = threads.spawn(|| control.begin_metadata(1, false));
        let start = std::time::Instant::now();
        while control.active_request.load(Ordering::Acquire) == 0 {
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::yield_now();
        }
        fill.cancel_fill(operation);
        drop(snapshot);
        let request = begin.join().unwrap().unwrap();
        assert!(fill.reservation(request).is_some());
    });
    control.abandon();
}
