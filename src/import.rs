//! One metadata owner, one selection and one bounded database mailbox. Progress
//! is a fixed snapshot; paths and private tags are never put in notifications.
use crate::{
    database::{
        Database,
        import::{ImportRow, MAX_IMPORT_BATCH_BYTES, MAX_IMPORT_ROWS, RootScan},
    },
    import_source::{self, EnumerationLimits, Enumerator, IdentifiedSource},
    metadata,
    worker::{Admission, Control, LibraryError},
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImportStatus {
    #[default]
    Idle,
    Queued,
    Scanning,
    WaitingForPlayback,
    RetiringProbe,
    Reconciling,
    ReconciliationCancelled,
    Completed,
    Incomplete,
    Deferred,
    Cancelled,
    Failed,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImportIssue {
    #[default]
    None,
    SourceIo,
    SourceChanged,
    Metadata,
    TechnicalUnsupported,
    TechnicalRuntimeUnavailable,
    TechnicalBusy,
    TechnicalBackend,
    SelectedTextUnavailable,
    DataLimit,
    Database,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct ImportProgress {
    pub request_id: u64,
    pub status: ImportStatus,
    pub probe_stop_reason: metadata::technical::ProbeStopReason,
    pub discovered: u64,
    pub parsed: u64,
    pub unchanged: u64,
    pub committed: u64,
    pub errors: u64,
    pub marked_missing: u64,
    pub last_issue: ImportIssue,
    pub completion_fence: bool,
    pub reconciliation_complete: bool,
    pub peak_batch_rows: usize,
    pub peak_batch_bytes: usize,
    pub mapping_revision: u64,
    pub metadata_refresh: bool,
    pub target: u64,
    pub processed: u64,
    pub offline: u64,
    pub stale: u64,
    pub retired: bool,
    pub text_unavailable: u64,
    /// Successful SQL replacement of the single track captured by the caller.
    /// Media or configuration-only commit ACK precedes publication; qualified
    /// at job retirement.
    pub refreshed_track: Option<crate::query::TrackId>,
    /// Selected Lyrics role field actually covered by that successful commit.
    pub refreshed_lyrics_field: Option<crate::library_fields::FieldId>,
}
impl ImportProgress {
    pub fn finished(&self) -> bool {
        matches!(
            self.status,
            ImportStatus::Completed
                | ImportStatus::Incomplete
                | ImportStatus::Deferred
                | ImportStatus::Cancelled
                | ImportStatus::ReconciliationCancelled
                | ImportStatus::Failed
        )
    }
}

pub(crate) struct ImportControl {
    pub(crate) thumbnail_fill: Arc<crate::metadata::artwork::background::Control>,
    artwork_epoch: crate::metadata::artwork::Generation,
    artwork_request: Mutex<(u64, bool)>,
    probe: Mutex<Arc<dyn metadata::technical::Probe>>,
    cancelled: AtomicBool,
    busy: AtomicBool,
    /// Shared admission may belong to removal while the old terminal view retires.
    active_request: AtomicU64,
    next: AtomicU64,
    snapshot: Mutex<ImportProgress>,
    refresh_snapshot: Mutex<ImportProgress>,
    admission: Mutex<()>,
    pub(crate) maintenance: Mutex<crate::application::library_maintenance::LibraryReadView>,
    pub(crate) maintenance_request: AtomicU64,
    pub(crate) maintenance_failure: Mutex<Option<(u64, Arc<str>)>>,
    #[cfg(test)]
    refresh_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    maintenance_cancel_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    maintenance_view_queries: AtomicU64,
    #[cfg(test)]
    refresh_target_queries: AtomicU64,
    #[cfg(test)]
    source_finalize_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    refresh_commit_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    refresh_alias_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    refresh_alias_probes: AtomicU64,
    #[cfg(test)]
    refresh_hold_at: AtomicU64,
    #[cfg(test)]
    refresh_fail_track: Mutex<Option<crate::query::TrackId>>,
    #[cfg(test)]
    panic_next_scan: AtomicBool,
    #[cfg(test)]
    idle_receives: AtomicU64,
    #[cfg(test)]
    received_jobs: AtomicU64,
    #[cfg(test)]
    reply_channels: AtomicU64,
    #[cfg(test)]
    rpc_calls: AtomicU64,
    #[cfg(test)]
    reply_waits: AtomicU64,
    #[cfg(test)]
    idle_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    result_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    terminal_before_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    terminal_after_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    batch_page_limit: AtomicBool,
    #[cfg(test)]
    scan_sql_error: Mutex<Option<rusqlite::ErrorCode>>,
}
impl ImportControl {
    pub(crate) fn new() -> Self {
        Self {
            thumbnail_fill: Arc::default(),
            artwork_epoch: crate::metadata::artwork::Generation::default(),
            artwork_request: Mutex::new((0,false)),
            probe: Mutex::new(Arc::new(metadata::technical::Unattached)),
            cancelled: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            active_request: AtomicU64::new(0),
            next: AtomicU64::new(0),
            snapshot: Mutex::new(ImportProgress::default()),
            refresh_snapshot: Mutex::new(ImportProgress::default()),
            admission: Mutex::new(()),
            maintenance: Mutex::default(),
            maintenance_request: AtomicU64::new(0),
            maintenance_failure: Mutex::default(),
            #[cfg(test)]
            refresh_gate: Arc::default(),
            #[cfg(test)]
            maintenance_cancel_gate: Arc::default(),
            #[cfg(test)]
            maintenance_view_queries: AtomicU64::new(0),
            #[cfg(test)]
            refresh_target_queries: AtomicU64::new(0),
            #[cfg(test)]
            source_finalize_gate: Arc::default(),
            #[cfg(test)]
            refresh_commit_gate: Arc::default(),
            #[cfg(test)]
            refresh_alias_gate: Arc::default(),
            #[cfg(test)]
            refresh_alias_probes: AtomicU64::new(0),
            #[cfg(test)]
            refresh_hold_at: AtomicU64::new(u64::MAX),
            #[cfg(test)]
            refresh_fail_track: Mutex::new(None),
            #[cfg(test)]
            panic_next_scan: AtomicBool::new(false),
            #[cfg(test)]
            idle_receives: AtomicU64::new(0),
            #[cfg(test)]
            received_jobs: AtomicU64::new(0),
            #[cfg(test)]
            reply_channels: AtomicU64::new(0),
            #[cfg(test)]
            rpc_calls: AtomicU64::new(0),
            #[cfg(test)]
            reply_waits: AtomicU64::new(0),
            #[cfg(test)]
            idle_gate: Arc::default(),
            #[cfg(test)]
            result_gate: Arc::default(),
            #[cfg(test)]
            terminal_before_gate: Arc::default(),
            #[cfg(test)]
            terminal_after_gate: Arc::default(),
            #[cfg(test)]
            batch_page_limit: AtomicBool::new(false),
            #[cfg(test)]
            scan_sql_error: Mutex::new(None),
        }
    }
    pub(crate) fn artwork_epoch(&self) -> u64 { self.artwork_epoch.current() }
    pub(crate) fn artwork_clock(&self) -> crate::metadata::artwork::Generation { self.artwork_epoch.clone() }
    fn artwork_transition(&self, request: u64, retired: bool) {
        let mut previous = self.artwork_request.lock().unwrap_or_else(|e| e.into_inner());
        if request == 0 || request < previous.0 || (request == previous.0 && (!retired || previous.1)) { return; }
        *previous = (request, retired);
        self.artwork_epoch.advance();
        self.thumbnail_fill.invalidated();
    }
    pub(crate) fn publish_maintenance(
        &self,
        mut view: crate::application::library_maintenance::LibraryReadView,
    ) {
        let progress = self.progress();
        let mut previous = self.maintenance.lock().unwrap_or_else(|e| e.into_inner());
        let binding = self.maintenance_request.load(Ordering::Acquire);
        if binding == progress.request_id && !progress.retired && self.busy.load(Ordering::Acquire)
        {
            // The UI action identity is always the import request. Durable SQL
            // operation/epoch counters remain private read/receipt authority.
            if view.active_id.is_some() {
                view.active_id = Some(binding);
            }
        }
        if view.active_id.is_none()
            && binding == progress.request_id
            && previous.active_id == Some(binding)
            && !progress.retired
            && self.busy.load(Ordering::Acquire)
        {
            view.active_id = previous.active_id;
            view.retired = false;
            view.phase =
                crate::application::library_maintenance::LibraryReadPhase::WaitingForRetirement;
        } else if view.active_id.is_some() && self.cancelled.load(Ordering::Acquire) {
            view.phase =
                crate::application::library_maintenance::LibraryReadPhase::WaitingForRetirement;
        }
        if view.error.is_none() {
            view.error = previous.error.clone();
        }
        *previous = view;
    }
    pub(crate) fn maintenance_begin(&self) -> Result<(), Admission> {
        self.busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Admission::ImportBusy)?;
        self.thumbnail_fill.occupancy(true);
        Ok(())
    }
    pub(crate) fn install_probe(
        &self,
        probe: Arc<dyn metadata::technical::Probe>,
    ) -> Result<(), Admission> {
        let _admission = self.admission.lock().unwrap_or_else(|e| e.into_inner());
        self.maintenance_begin()?;
        *self.probe.lock().unwrap_or_else(|e| e.into_inner()) = probe;
        self.abandon();
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn begin(&self) -> Result<u64, Admission> {
        self.begin_metadata(1, false)
    }
    pub(crate) fn begin_metadata(
        &self,
        mapping_revision: u64,
        metadata_refresh: bool,
    ) -> Result<u64, Admission> {
        let _admission = self.admission.lock().unwrap_or_else(|e| e.into_inner());
        self.maintenance_begin()?;
        let id = match self
            .next
            .try_update(Ordering::AcqRel, Ordering::Acquire, |id| id.checked_add(1))
        {
            Ok(id) => id + 1,
            Err(_) => {
                self.abandon();
                return Err(Admission::Closed);
            }
        };
        self.active_request.store(id, Ordering::Release);
        self.cancelled.store(false, Ordering::Release);
        self.publish(ImportProgress {
            request_id: id,
            status: ImportStatus::Queued,
            mapping_revision,
            metadata_refresh,
            ..Default::default()
        });
        // The queued publication invalidates the prior thumbnail operation.
        // Capture this import's reservation after its old Cancel is fenced.
        if !metadata_refresh {
            self.thumbnail_fill.reserve(id);
        }
        Ok(id)
    }
    pub(crate) fn cancel_refresh(&self, id: u64) -> bool {
        let _admission = self.admission.lock().unwrap_or_else(|e| e.into_inner());
        let p = self.progress();
        if self.active_request.load(Ordering::Acquire) != id
            || p.request_id != id
            || !p.metadata_refresh
            || p.retired
            || !self.busy.load(Ordering::Acquire)
        {
            return false;
        }
        self.cancel();
        true
    }
    /// Cancellation and its visible phase share successor admission's lock.
    /// The captured request is never translated through a newer progress ID.
    pub(crate) fn cancel_maintenance(&self, operation: u64) -> bool {
        #[cfg(test)]
        self.maintenance_cancel_gate.pass();
        let _admission = self.admission.lock().unwrap_or_else(|e| e.into_inner());
        let mut view = self.maintenance.lock().unwrap_or_else(|e| e.into_inner());
        if self.maintenance_request.load(Ordering::Acquire) != operation
            || view.active_id != Some(operation)
        {
            return false;
        }
        let progress = self.progress();
        if self.active_request.load(Ordering::Acquire) != operation
            || progress.request_id != operation
            || !progress.metadata_refresh
            || progress.retired
            || !self.busy.load(Ordering::Acquire)
        {
            return false;
        }
        self.cancel();
        view.phase = crate::application::library_maintenance::LibraryReadPhase::WaitingForRetirement;
        true
    }
    pub(crate) fn refresh_progress(&self) -> ImportProgress {
        *self
            .refresh_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
    pub(crate) fn abandon(&self) {
        self.thumbnail_fill.release(self.active_request.load(Ordering::Acquire));
        let request = self.artwork_request.lock().unwrap_or_else(|e| e.into_inner()).0;
        self.artwork_transition(request, true);
        self.active_request.store(0, Ordering::Release);
        self.thumbnail_fill.occupancy(false);
        self.busy.store(false, Ordering::Release);
    }
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.thumbnail_fill.preempt();
        #[cfg(test)]
        tests::wake_reconciliation_hold();
    }
    pub(crate) fn cancelled_for_sql(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    pub(crate) fn worker_failed(&self) {
        self.cancel();
        let mut progress = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        if progress.request_id != 0 && !progress.finished() {
            progress.status = ImportStatus::Failed;
            progress.probe_stop_reason = metadata::technical::ProbeStopReason::None;
            progress.last_issue = ImportIssue::Database;
            progress.errors = progress.errors.saturating_add(1);
        }
        if progress.metadata_refresh {
            *self
                .refresh_snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = *progress;
        }
        self.abandon();
    }
    /// The SQL owner records a completed real error independently of reply
    /// delivery. A stopping scanner may abandon that reply, but cannot turn
    /// its failure into cancellation or success. This acknowledges no rows
    /// and releases no admission. Late completions cannot affect a newer job.
    fn record_sql_failure(&self, request_id: u64) {
        let mut progress = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        if request_id == 0 || progress.request_id != request_id {
            return;
        }
        progress.status = ImportStatus::Failed;
        progress.probe_stop_reason = metadata::technical::ProbeStopReason::None;
        progress.last_issue = ImportIssue::Database;
        progress.errors = progress.errors.saturating_add(1);
        if progress.metadata_refresh {
            *self
                .refresh_snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = *progress;
        }
    }
    pub(crate) fn progress(&self) -> ImportProgress {
        *self.snapshot.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Caller arms the returned per-instance gate before admission, retains its
    /// RAII Hold, observes reached, then drops Hold before joining the worker.
    #[cfg(test)]
    pub(crate) fn hold_refresh_for_test(
        &self,
        processed: u64,
    ) -> Arc<crate::playback::device::DeviceTestGate> {
        self.refresh_hold_at.store(processed, Ordering::Release);
        self.refresh_gate.clone()
    }
    /// Deterministic definite reader-failure injection before the real SQL commit.
    #[cfg(test)]
    pub(crate) fn fail_refresh_track_for_test(&self, track: Option<crate::query::TrackId>) {
        *self.refresh_fail_track.lock().unwrap() = track;
    }
    #[cfg(test)]
    pub(crate) fn panic_next_scan(&self) {
        self.panic_next_scan.store(true, Ordering::Release);
    }
    #[cfg(test)]
    pub(crate) fn busy_for_test(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(crate) fn idle_counts(&self) -> (u64, u64) {
        (
            self.idle_receives.load(Ordering::Acquire),
            self.received_jobs.load(Ordering::Acquire),
        )
    }
    #[cfg(test)]
    pub(crate) fn idle_gate(&self) -> Arc<crate::playback::device::DeviceTestGate> {
        self.idle_gate.clone()
    }
    #[cfg(test)]
    pub(crate) fn rpc_counts(&self) -> (u64, u64, u64) {
        (
            self.reply_channels.load(Ordering::Acquire),
            self.rpc_calls.load(Ordering::Acquire),
            self.reply_waits.load(Ordering::Acquire),
        )
    }
    fn publish(&self, mut progress: ImportProgress) {
        let mut snapshot = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        // A retired scanner must not replace a newer request, including its
        // fatal state. begin allocates strictly increasing request identities.
        if progress.request_id < snapshot.request_id {
            if progress.metadata_refresh {
                let mut refresh = self
                    .refresh_snapshot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if progress.request_id >= refresh.request_id {
                    *refresh = progress;
                }
            }
            return;
        }
        // Order scanner publication against worker_failed under the same lock.
        // Keep this request's failure while accepting its latest scan counters.
        if snapshot.request_id == progress.request_id && snapshot.status == ImportStatus::Failed {
            progress.status = ImportStatus::Failed;
            progress.probe_stop_reason = metadata::technical::ProbeStopReason::None;
            progress.last_issue = snapshot.last_issue;
            progress.errors = progress.errors.max(snapshot.errors);
        }
        // Counter/phase publications belong to the same artwork generation.
        // The snapshot lock already serializes these boundaries; avoid taking
        // the separate artwork lock for every file/probe/batch in a large job.
        // abandon() can retire artwork first, so transition remains idempotent.
        if snapshot.request_id != progress.request_id || (!snapshot.retired && progress.retired) {
            self.artwork_transition(progress.request_id, progress.retired);
        }
        if progress.metadata_refresh {
            let mut refresh = self
                .refresh_snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if progress.request_id >= refresh.request_id {
                *refresh = progress;
            }
        }
        *snapshot = progress;
    }
}

/// Immutable mapping captured at admission. Legacy callers remain explicit;
/// production field jobs carry the complete five-family extraction registry.
#[derive(Clone)]
pub(crate) enum ReadMapping {
    Legacy(metadata::text::Mapping),
    Fields(Arc<crate::library_fields::FieldRegistry>),
}
impl ReadMapping {
    pub(crate) fn adapter(&self) -> &'static str {
        match self {
            Self::Legacy(_) => metadata::text::ADAPTER_ID,
            Self::Fields(_) => crate::library_fields::FIELD_ADAPTER_ID,
        }
    }
    pub(crate) fn revision(&self) -> u64 {
        match self {
            Self::Legacy(m) => m.revision(),
            Self::Fields(m) => m.extraction_revision,
        }
    }
}
impl From<metadata::text::Mapping> for ReadMapping {
    fn from(m: metadata::text::Mapping) -> Self {
        Self::Legacy(m)
    }
}
pub(crate) struct ImportSelection {
    pub path: PathBuf,
    pub id: u64,
    pub kind: Option<crate::worker::SourceKind>,
    pub mapping: ReadMapping,
}
pub(crate) enum ImportJob {
    Scan(ImportSelection),
    Refresh {
        id: u64,
        mapping: ReadMapping,
        watch: Option<crate::query::TrackId>,
    },
    Maintenance {
        id: u64,
        intent: crate::application::library_maintenance::LibraryReadIntent,
        // SQL owns the complete token-validated capture; retain only this scalar
        // for queued progress instead of a second full registry for the job.
        mapping_revision: u64,
        watch: Option<crate::query::TrackId>,
    },
    Shutdown,
}
pub(crate) fn check_selection(path: &Path) -> Result<(), Admission> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        if path.as_os_str().encode_wide().take(16_385).count() > 16_384 {
            return Err(Admission::PathTooLarge);
        }
    }
    #[cfg(not(windows))]
    if path.as_os_str().len() > 32_768 {
        return Err(Admission::PathTooLarge);
    }
    Ok(())
}

fn supported(path: &Path) -> bool {
    import_source::supported_extension(path)
}
fn issue(progress: &mut ImportProgress, issue: ImportIssue, client: &Client) {
    progress.errors += 1;
    progress.last_issue = issue;
    client.control.publish(*progress);
}

fn scan(
    path: &Path,
    kind: Option<crate::worker::SourceKind>,
    mapping: &ReadMapping,
    client: &Client,
    progress: &mut ImportProgress,
) -> Result<(), LibraryError> {
    client.check()?;
    use crate::worker::SourceKind;
    let root = if kind == Some(SourceKind::File) {
        None
    } else {
        import_source::identify_directory(path).ok()
    };
    let file = if root.is_none() && kind != Some(SourceKind::Folder) {
        import_source::identify(path).ok()
    } else {
        None
    };
    let kind = kind.unwrap_or(if root.is_some() || file.is_none() {
        SourceKind::Folder
    } else {
        SourceKind::File
    });
    let absolute = std::path::absolute(path)?;
    #[cfg(windows)]
    let fallback: Vec<u8> = {
        use std::os::windows::ffi::OsStrExt;
        {
            let mut units: Vec<u16> = absolute.as_os_str().encode_wide().collect();
            if units.len() >= 6 && units[..4] == [92, 92, 63, 92] && units[5] == 58 {
                units.drain(..4);
            }
            if units.len() >= 2 && units[1] == 58 && (97..=122).contains(&units[0]) {
                units[0] -= 32;
            }
            units.into_iter().flat_map(u16::to_le_bytes).collect()
        }
    };
    #[cfg(not(windows))]
    let fallback: Vec<u8> = absolute
        .to_string_lossy()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let identified = root.as_ref().or(file.as_ref());
    client.offline.set(identified.is_none());
    let key = identified.map_or(&[][..], |s| s.path_key.as_slice());
    let stored_path = fallback.as_slice();
    let scan = client.begin(kind, key.to_vec(), stored_path.to_vec())?;
    client.active_scan.set(Some(scan));
    let mut rows = ImportBatch::new()?;
    let mut seen = SeenBatch::new();
    if let Some(root) = &root {
        #[cfg(test)]
        tests::hold_reconciliation_boundary(
            &root.path,
            tests::ReconciliationBoundary::BeforeEnumeration,
            client,
            *progress,
        );
        client.check()?;
        let mut enumeration = match Enumerator::new_with_cancel(
            &root.path,
            EnumerationLimits::default(),
            &client.control.cancelled,
        ) {
            Ok(enumeration) => enumeration,
            Err(_) => {
                client.check()?;
                issue(progress, ImportIssue::SourceIo, client);
                progress.status = ImportStatus::Incomplete;
                return Ok(());
            }
        };
        client.check()?;
        // Bind database ownership to the same root now pinned by enumeration.
        // A replacement during initial identification must not receive the old
        // root's immutable first-import ownership, even on an incomplete scan.
        if enumeration.root().path_key != root.path_key
            || enumeration.root().mtime_ns != root.mtime_ns
        {
            issue(progress, ImportIssue::SourceChanged, client);
            progress.status = ImportStatus::Incomplete;
            return Ok(());
        }
        while let Some(source) = enumeration.next_supported_with_cancel(&client.control.cancelled) {
            client.check()?;
            match source {
                Ok(source) if supported(&source.path) => process(
                    source,
                    Some(scan),
                    mapping,
                    &mut rows,
                    &mut seen,
                    client,
                    progress,
                )?,
                Ok(_) => (),
                Err(_) => issue(progress, ImportIssue::SourceIo, client),
            }
            if client.deferred.get().is_some() {
                return Ok(());
            }
        }
        client.check()?;
        flush_final(rows, seen, Some(scan), client, progress)?;
        let stable = import_source::identify_directory(&root.path)
            .is_ok_and(|now| now.path_key == root.path_key && now.mtime_ns == root.mtime_ns);
        client.check()?;
        if !enumeration.is_complete() || !stable || progress.errors != 0 {
            if !stable {
                issue(progress, ImportIssue::SourceChanged, client);
            }
            progress.status = ImportStatus::Incomplete;
            return Ok(());
        }
        #[cfg(test)]
        tests::hold_reconciliation_boundary(
            &root.path,
            tests::ReconciliationBoundary::BeforeCompletion,
            client,
            *progress,
        );
        client.check()?;
        client.complete(scan)?;
        progress.completion_fence = true;
        progress.status = ImportStatus::Reconciling;
        client.control.publish(*progress);
        let mut after_id = 0;
        loop {
            client.check()?;
            // A completed enumeration does not authorize an unavailable drive.
            // Recheck the selected root between bounded missing transactions.
            let stable = import_source::identify_directory(&root.path)
                .is_ok_and(|now| now.path_key == root.path_key && now.mtime_ns == root.mtime_ns);
            client.check()?;
            if !stable {
                issue(progress, ImportIssue::SourceChanged, client);
                progress.status = ImportStatus::Incomplete;
                return Ok(());
            }
            let candidates = client.candidates(scan, after_id)?;
            if candidates.is_empty() {
                let removed = client.finalize(scan)?;
                progress.marked_missing = removed as u64;
                progress.reconciliation_complete = true;
                break;
            }
            let next_id = candidates.last().unwrap().id;
            let mut missing = Vec::with_capacity(4);
            let mut present = Vec::with_capacity(4);
            for candidate in candidates {
                client.check()?;
                let path = match import_source::decode_path(&candidate.path) {
                    Ok(path) => path,
                    Err(_) => {
                        issue(progress, ImportIssue::SourceIo, client);
                        progress.status = ImportStatus::Incomplete;
                        return Ok(());
                    }
                };
                let identified = import_source::identify(&path);
                #[cfg(test)]
                tests::hold_reconciliation_boundary(
                    &root.path,
                    tests::ReconciliationBoundary::AfterCandidateProbe,
                    client,
                    *progress,
                );
                client.check()?;
                match identified {
                    Ok(source) if source.path_key == candidate.key => {
                        present.push((candidate.key, candidate.path))
                    }
                    Ok(_) => missing.push(candidate.id),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        missing.push(candidate.id)
                    }
                    Err(_) => {
                        issue(progress, ImportIssue::SourceIo, client);
                        progress.status = ImportStatus::Incomplete;
                        return Ok(());
                    }
                }
            }
            // Confirm root availability after candidate I/O and before marking.
            client.check()?;
            let stable = import_source::identify_directory(&root.path)
                .is_ok_and(|now| now.path_key == root.path_key && now.mtime_ns == root.mtime_ns);
            client.check()?;
            if !stable {
                issue(progress, ImportIssue::SourceChanged, client);
                progress.status = ImportStatus::Incomplete;
                return Ok(());
            }
            if !present.is_empty() {
                client.seen_paths(present, Some(scan))?;
            }
            let marked = client.mark(scan, missing)?;
            let _ = marked; // Absence stays staged until Finalize commits.
            // Advance only after present touches and absence marks both commit.
            after_id = next_id;
            client.control.publish(*progress);
            #[cfg(test)]
            tests::hold_reconciliation_boundary(
                &root.path,
                tests::ReconciliationBoundary::AfterFirstGroup,
                client,
                *progress,
            );
        }
    } else {
        match file.ok_or(()) {
            Ok(source) => process(
                source,
                Some(scan),
                mapping,
                &mut rows,
                &mut seen,
                client,
                progress,
            )?,
            Err(_) => issue(progress, ImportIssue::SourceIo, client),
        }
        if client.deferred.get().is_some() {
            return Ok(());
        }
        flush_final(rows, seen, Some(scan), client, progress)?;
        if progress.errors == 0 {
            client.complete(scan)?;
            // File and folder scans expose the same acknowledged enumeration
            // fence even if cancellation wins before membership finalization.
            progress.completion_fence = true;
            progress.status = ImportStatus::Reconciling;
            client.control.publish(*progress);
            client.finalize(scan)?;
            progress.reconciliation_complete = true;
        }
    }
    progress.status = if progress.errors == 0 {
        ImportStatus::Completed
    } else {
        ImportStatus::Incomplete
    };
    Ok(())
}

fn process(
    source: IdentifiedSource,
    scan: Option<RootScan>,
    mapping: &ReadMapping,
    rows: &mut ImportBatch,
    seen: &mut SeenBatch,
    client: &Client,
    progress: &mut ImportProgress,
) -> Result<(), LibraryError> {
    progress.discovered += 1;
    let Ok(size) = i64::try_from(source.size) else {
        issue(progress, ImportIssue::DataLimit, client);
        return Ok(());
    };
    client.check()?;
    // Pin and verify this incoming spelling before trusting an object-cache
    // hit. Keep the pin through its membership SQL acknowledgment as well.
    let source_guard = match import_source::open_verified(&source) {
        Ok(file) => file,
        Err(_) => {
            issue(progress, ImportIssue::SourceChanged, client);
            return Ok(());
        }
    };
    // A second alias can arrive before this batch's first new object commits.
    // Publish that already-verified object before consulting the SQL cache.
    if rows.contains(&source.path_key) {
        flush(rows, scan, client, progress)?;
    }
    // The synchronous Check owns these buffers until its reply. Keep only the
    // canonical PathBuf and scalar hints here; no source operation runs in flight.
    let IdentifiedSource {
        path: source_path,
        path_bytes,
        path_key,
        size: source_size,
        mtime_ns,
    } = source;
    let protocol::CheckedSource {
        unchanged,
        key: path_key,
        path: path_bytes,
    } = client.unchanged(path_key, path_bytes, size, mtime_ns)?;
    let source = IdentifiedSource {
        path: source_path,
        path_bytes,
        path_key,
        size: source_size,
        mtime_ns,
    };
    if unchanged {
        if seen.needs_flush(source.path_key.capacity() + source.path_bytes.capacity())? {
            flush_seen(seen, scan, client)?;
        }
        seen.push_path(source.path_key, source.path_bytes, Some(source_guard))?;
        progress.unchanged += 1;
        client.control.publish(*progress);
        return Ok(());
    }
    client.check()?;
    // Presence is independent of decoder/runtime availability. The SELECT in
    // attach only touches an existing object; a new failed file creates no row.
    if seen.needs_flush(source.path_key.capacity() + source.path_bytes.capacity())? {
        flush_seen(seen, scan, client)?;
    }
    seen.push_path(source.path_key.clone(), source.path_bytes.clone(), None)?;
    flush_seen(seen, scan, client)?;
    let facts = match probe_facts(&source, client, progress) {
        Ok(metadata::technical::Availability::Ready(facts)) => facts,
        Ok(metadata::technical::Availability::Deferred(reason)) => {
            defer(client, progress, reason);
            return Ok(());
        }
        Ok(metadata::technical::Availability::UserCancelled) => {
            progress.probe_stop_reason = metadata::technical::ProbeStopReason::UserCancel;
            return Err(LibraryError::ImportCancelled);
        }
        Ok(metadata::technical::Availability::EngineClosing) => {
            progress.probe_stop_reason = metadata::technical::ProbeStopReason::EngineClosing;
            return Err(LibraryError::ImportCancelled);
        }
        Err(metadata::technical::ProbeError::Canceled) => {
            return Err(LibraryError::ImportCancelled);
        }
        Err(error) => {
            issue(progress, technical_issue(error), client);
            client.check()?;
            return Ok(());
        }
    };
    client.check()?;
    let unavailable = matches!(mapping, ReadMapping::Legacy(_))
        && facts.stream.text_coverage() == metadata::technical::TextCoverage::Unavailable;
    let mut attempt = if client.defer_fields.get() {
        crate::database::metadata::TextAttempt::unavailable(
            mapping.revision(),
            crate::database::metadata::TextFailure::Failed,
        )
    } else {
        read_domains(&source, &facts, mapping, &client.control.cancelled)
    };
    attempt.source_guard = Some(source_guard);
    client.check()?;
    let stable = import_source::identify(&source.path).is_ok_and(|now| {
        now.path_key == source.path_key
            && now.size == source.size
            && now.mtime_ns == source.mtime_ns
    });
    if !stable {
        issue(progress, ImportIssue::SourceChanged, client);
        return Ok(());
    }
    let row = match technical_row(source, &facts) {
        Ok(row) => row,
        Err(_) => {
            issue(progress, ImportIssue::DataLimit, client);
            return Ok(());
        }
    };
    attempt.technical = Some(facts);
    attempt.bound_for_commit(Some(&row));
    if unavailable {
        progress.text_unavailable += 1;
        progress.last_issue = ImportIssue::SelectedTextUnavailable;
    } else if !client.defer_fields.get()
        && attempt.snapshot().is_none()
        && attempt.fields_snapshot().is_none()
    {
        issue(progress, ImportIssue::Metadata, client);
    }
    let entry = batch::ImportEntry::new(row, attempt);
    if rows.needs_flush_text(&entry)? {
        flush(rows, scan, client, progress)?;
    }
    rows.push_text(entry)?;
    progress.parsed += 1;
    progress.peak_batch_rows = progress.peak_batch_rows.max(rows.len());
    progress.peak_batch_bytes = progress.peak_batch_bytes.max(rows.bytes());
    client.control.publish(*progress);
    Ok(())
}

fn technical_issue(error: metadata::technical::ProbeError) -> ImportIssue {
    use metadata::technical::ProbeError as E;
    match error {
        E::Unsupported => ImportIssue::TechnicalUnsupported,
        E::RuntimeUnavailable | E::Unqualified => ImportIssue::TechnicalRuntimeUnavailable,
        E::Busy => ImportIssue::TechnicalBusy,
        E::SourceChanged => ImportIssue::SourceChanged,
        E::Limit | E::InvalidFacts => ImportIssue::DataLimit,
        E::Io => ImportIssue::SourceIo,
        E::Backend | E::Canceled => ImportIssue::TechnicalBackend,
    }
}
fn probe_facts(
    source: &IdentifiedSource,
    client: &Client,
    progress: &mut ImportProgress,
) -> Result<metadata::technical::Availability, metadata::technical::ProbeError> {
    use metadata::technical::{Availability, ProbePhase, ProbeStopReason};
    let mut remaining = client.probe_budget.get();
    let outcome = client.probe.probe_when_available(
        source,
        &client.control.cancelled,
        &mut remaining,
        &mut |phase| {
            let (status, reason) = match phase {
                ProbePhase::Waiting => (ImportStatus::WaitingForPlayback, ProbeStopReason::None),
                ProbePhase::Running => (ImportStatus::Scanning, ProbeStopReason::None),
                ProbePhase::Retiring(reason) => (ImportStatus::RetiringProbe, reason),
            };
            progress.status = status;
            progress.probe_stop_reason = reason;
            client.control.publish(*progress);
            client.worker.notify();
        },
    );
    client.probe_budget.set(remaining);
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            // A genuine provider failure must not carry an earlier wait/cancel
            // label just because cancellation raced its original result.
            progress.status = ImportStatus::Scanning;
            progress.probe_stop_reason = ProbeStopReason::None;
            return Err(error);
        }
    };
    let Availability::Ready(facts) = outcome else {
        return Ok(outcome);
    };
    facts.validate()?;
    if !facts.matches(source) {
        return Err(metadata::technical::ProbeError::SourceChanged);
    }
    if client.control.cancelled_for_sql() || client.worker.stopping() {
        return Err(metadata::technical::ProbeError::Canceled);
    }
    progress.status = ImportStatus::Scanning;
    progress.probe_stop_reason = ProbeStopReason::None;
    Ok(Availability::Ready(facts))
}

fn defer(
    client: &Client,
    progress: &mut ImportProgress,
    reason: metadata::technical::ProbeStopReason,
) {
    client.deferred.set(Some(reason));
    progress.status = ImportStatus::Deferred;
    progress.probe_stop_reason = reason;
}
fn read_domains(
    source: &IdentifiedSource,
    facts: &metadata::technical::Facts,
    mapping: &ReadMapping,
    cancel: &AtomicBool,
) -> crate::database::metadata::TextAttempt {
    let unavailable =
        facts.stream.text_coverage() == metadata::technical::TextCoverage::Unavailable;
    let (mut attempt, prior_bytes) = match mapping {
        ReadMapping::Legacy(mapping) => {
            let outcome = if unavailable {
                metadata::text::ReadOutcome::Partial {
                    reason: "Selected text is unavailable for this carrier under policy 3",
                    stats: Default::default(),
                }
            } else {
                metadata::text::read_source(source, mapping, cancel)
            };
            let bytes = match &outcome {
                metadata::text::ReadOutcome::Complete { stats, .. }
                | metadata::text::ReadOutcome::Partial { stats, .. }
                | metadata::text::ReadOutcome::Failed { stats, .. } => stats.source_bytes_requested,
            };
            (
                crate::database::metadata::TextAttempt::read(outcome, mapping.revision()),
                bytes,
            )
        }
        ReadMapping::Fields(mapping) => {
            // Dynamic text admission is carrier-native; technical coverage is
            // the old conservative text policy and cannot suppress new readers.
            let outcome = metadata::text::read_fields(source, mapping, cancel);
            let bytes = outcome.stats().source_bytes_requested;
            (
                crate::database::metadata::TextAttempt::read_fields(
                    outcome,
                    mapping.extraction_revision,
                ),
                bytes,
            )
        }
    };
    attempt.loudness = Some(metadata::loudness::read_source_after_text(
        source,
        facts,
        cancel,
        prior_bytes,
    ));
    attempt
}

fn technical_row(
    source: IdentifiedSource,
    facts: &metadata::technical::Facts,
) -> Result<ImportRow, LibraryError> {
    let mut row = row(
        source,
        metadata::Metadata {
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            date: String::new(),
            duration_ms: 0,
            duration_frames: facts.stream.total_frames.unwrap_or(0),
            sample_rate: facts.stream.sample_rate,
            channels: facts.stream.channels(),
            bits_per_sample: 0,
        },
    )?;
    row.duration_frames = facts.stream.total_frames.map(|v| v as i64);
    crate::database::technical::validate_row(facts, &row)?;
    Ok(row)
}
fn row(source: IdentifiedSource, metadata: metadata::Metadata) -> Result<ImportRow, LibraryError> {
    let tag_bytes =
        metadata.title.len() + metadata.artist.len() + metadata.album.len() + metadata.date.len();
    if tag_bytes > 48 * 1024
        || [
            &metadata.title,
            &metadata.artist,
            &metadata.album,
            &metadata.date,
        ]
        .iter()
        .any(|text| text.contains('\0'))
    {
        return Err(LibraryError::InvalidImport);
    }
    let mut end = metadata.title.len().min(1024);
    while !metadata.title.is_char_boundary(end) {
        end -= 1;
    }
    let mut sort_key = metadata.title[..end].to_owned();
    sort_key.make_ascii_lowercase();
    let mut search_key = String::with_capacity(
        metadata.title.len() + metadata.artist.len() + metadata.album.len() + 2,
    );
    search_key.push_str(&metadata.title);
    search_key.push('\n');
    search_key.push_str(&metadata.artist);
    search_key.push('\n');
    search_key.push_str(&metadata.album);
    search_key.make_ascii_lowercase();
    let frames =
        Some(i64::try_from(metadata.duration_frames).map_err(|_| LibraryError::InvalidImport)?);
    let row = ImportRow {
        path_key: source.path_key,
        original_path: source.path_bytes,
        title: metadata.title,
        artist: metadata.artist,
        album: metadata.album,
        date: metadata.date,
        sort_key,
        search_key,
        duration_frames: frames,
        sample_rate: Some(i64::from(metadata.sample_rate)),
        channels: Some(i64::from(metadata.channels)),
        file_bytes: Some(i64::try_from(source.size).map_err(|_| LibraryError::InvalidImport)?),
        modified_ns: Some(source.mtime_ns),
    };
    row.validate()?;
    Ok(row)
}

mod maintenance;
mod refresh;
use refresh::refresh_metadata;
#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
#[path = "../dev/tests/import_progress_publication.rs"]
mod progress_publication_tests;

mod batch;
mod lifecycle;
mod protocol;
#[cfg(test)]
use batch::MAX_SEEN_KEY_BYTES;
use batch::{ImportBatch, SeenBatch, flush, flush_final, flush_seen};
pub(crate) use lifecycle::{start, start_with_probe};
#[cfg(test)]
pub(crate) use protocol::ImportReply;
#[cfg(test)]
use protocol::{Action, Reply};
use protocol::{Client, RefreshCommit};
pub(crate) use protocol::ImportCommand;
#[cfg(test)]
use protocol::execute;
