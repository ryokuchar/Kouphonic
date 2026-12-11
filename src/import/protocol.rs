//! One serial job reply channel and the SQL-owner command boundary.
use super::*;

pub(crate) struct ImportCommand {
    pub(super) action: Action,
    pub(super) reply: SyncSender<Result<Reply, LibraryError>>,
}
impl ImportCommand {
    /// Sole SQL worker entry; legacy direct fixtures retain execute() below.
    pub(crate) fn execute_with_boundary(
        self,
        db: &Database,
        control: &ImportControl,
        boundaries: &crate::worker::playback_authority::BoundaryRegistry,
    ) -> ImportReply {
        execute_inner(db, self, control, Some(boundaries))
    }
    pub(crate) fn cancellation_sensitive(&self) -> bool {
        !matches!(
            self.action,
            Action::Finish { .. } | Action::RefreshFinish(_) | Action::MaintenanceFinish { .. }
        )
    }
}
pub(crate) struct ImportReply {
    pub(super) reply: SyncSender<Result<Reply, LibraryError>>,
    pub(super) result: Result<Reply, LibraryError>,
    pub(super) revision_required: bool,
}
impl ImportReply {
    pub(crate) fn checked_cleanup(self) -> Result<Self, LibraryError> {
        match self.result {
            Err(error @ LibraryError::RuntimeCleanup { .. }) => Err(error),
            result => Ok(Self {
                reply: self.reply,
                result,
                revision_required: self.revision_required,
            }),
        }
    }
    pub(crate) fn revision_required(&self) -> bool {
        self.revision_required
    }
    pub(crate) fn deliver(self, published: &AtomicU64, revision: u64) {
        // Publish the database stamp before the scanner can expose completion.
        published.store(revision, Ordering::Release);
        let _ = self.reply.try_send(self.result);
    }
}
// One allocation per object commit keeps the queued command bounded without
// allocating a wrapper for every alias lookup. The payload owns the source pin
// until the SQL owner completes the existing commit operation.
pub(super) struct RefreshCommit {
    pub(super) target: crate::database::metadata::RefreshTarget,
    pub(super) job: u64,
    pub(super) row: Option<Box<ImportRow>>,
    pub(super) attempt: crate::database::metadata::TextAttempt,
}

pub(super) enum Action {
    ThumbnailScope(RootScan),
    MaintenanceBegin(crate::application::library_maintenance::LibraryReadIntent),
    MaintenanceRoot {
        operation: u64,
        after: i64,
    },
    MaintenanceScope(u64),
    MaintenanceFields {
        operation: u64,
        track: crate::query::TrackId,
        scope: Arc<[crate::library_fields::FieldId]>,
    },
    MaintenanceSkip {
        operation: u64,
        track: crate::query::TrackId,
        job: u64,
        mapping: u64,
    },
    MaintenanceConfigure {
        operation: u64,
        track: crate::query::TrackId,
        scope: Vec<crate::library_fields::FieldId>,
        job: u64,
        mapping: u64,
    },
    MaintenanceFinish {
        operation: u64,
        cancelled: bool,
    },
    TextBatch {
        batch: ImportBatch,
        scan: Option<RootScan>,
    },
    RefreshBegin {
        job: u64,
        mapping: u64,
        adapter: &'static str,
    },
    RefreshTarget {
        after: i64,
        ceiling: i64,
    },
    RefreshAlias {
        track: crate::query::TrackId,
        after_source: i64,
    },
    RefreshCommit(Box<RefreshCommit>),
    RefreshFinish(ImportProgress),
    Begin {
        kind: crate::worker::SourceKind,
        key: Vec<u8>,
        path: Vec<u8>,
    },
    Check {
        key: Vec<u8>,
        path: Vec<u8>,
        size: i64,
        mtime: i64,
    },
    // Retained for compatibility with direct legacy admission controls.
    #[allow(dead_code)]
    Seen {
        keys: Vec<Vec<u8>>,
        scan: Option<RootScan>,
    },
    #[allow(dead_code)]
    Batch {
        rows: Vec<ImportRow>,
        scan: Option<RootScan>,
    },
    SeenPaths {
        paths: Vec<(Vec<u8>, Vec<u8>)>,
        scan: Option<RootScan>,
    },
    Finish {
        scan: RootScan,
        status: i64,
    },
    Finalize(RootScan),
    Complete(RootScan),
    Candidates {
        scan: RootScan,
        after_id: i64,
    },
    Mark {
        scan: RootScan,
        ids: Vec<i64>,
    },
}
pub(super) enum Reply {
    ThumbnailScope(Option<crate::metadata::artwork::background::Scope>),
    Maintenance(crate::application::library_maintenance::CapturedRead),
    MaintenanceRoot(Option<(i64, crate::worker::SourceKind, Vec<u8>)>),
    MaintenanceFields(Vec<crate::library_fields::FieldId>),
    RefreshAlias(Option<(i64, Vec<u8>)>),
    RefreshScope(i64, u64),
    RefreshCommitted(Option<crate::worker::metadata::AttemptStatus>),
    RefreshTarget(
        Option<(
            crate::database::metadata::RefreshTarget,
            Option<Box<metadata::technical::Facts>>,
        )>,
    ),
    Root(RootScan),
    Unchanged {
        unchanged: bool,
        key: Vec<u8>,
        path: Vec<u8>,
    },
    Done(usize),
    Candidates(Vec<crate::database::import::MissingCandidate>),
}
#[cfg(test)]
pub(crate) fn execute(
    db: &Database,
    message: ImportCommand,
    control: &ImportControl,
) -> ImportReply {
    execute_inner(db, message, control, None)
}
fn execute_inner(
    db: &Database,
    message: ImportCommand,
    control: &ImportControl,
    boundaries: Option<&crate::worker::playback_authority::BoundaryRegistry>,
) -> ImportReply {
    let request_id = control.progress().request_id;
    #[cfg(test)]
    if matches!(
        &message.action,
        Action::Batch { .. } | Action::TextBatch { .. }
    ) && control.batch_page_limit.swap(false, Ordering::AcqRel)
    {
        db.limit_import_pages_for_test();
    }
    let publish_maintenance = matches!(
        &message.action,
        Action::MaintenanceBegin(_)
            | Action::MaintenanceScope(_)
            | Action::MaintenanceFinish { .. }
            | Action::Finish { .. }
    ) || matches!(&message.action, Action::RefreshFinish(progress)
        if control.maintenance_request.load(Ordering::Acquire) != progress.request_id);
    // Composite RefreshFinish persists only its metadata summary. Its original
    // MaintenanceFinish follows before admission release and publishes coverage
    // once, after the durable maintenance transition. Independent refreshes keep
    // their own publication, including pending work from later saved edits.
    let readonly_check = matches!(&message.action, Action::Check { .. } | Action::ThumbnailScope(_));
    let result = if control.cancelled_for_sql() && message.cancellation_sensitive() {
        Err(LibraryError::ImportCancelled)
    } else {
        match message.action {
            Action::ThumbnailScope(scan) => db.thumbnail_fill_record(scan, request_id, &control.thumbnail_fill).map(Reply::ThumbnailScope),
            Action::MaintenanceBegin(intent) => {
                db.maintenance_capture(intent).map(Reply::Maintenance)
            }
            Action::MaintenanceRoot { operation, after } => db
                .maintenance_root(operation, after)
                .map(Reply::MaintenanceRoot),
            Action::MaintenanceScope(operation) => {
                db.maintenance_scope(operation).map(Reply::Maintenance)
            }
            Action::MaintenanceFields { operation, track, scope } => db
                .maintenance_fields_scoped(operation, track, &scope)
                .map(Reply::MaintenanceFields),
            Action::MaintenanceConfigure { operation, track, scope, job, mapping } => db
                .maintenance_configure(operation, track, &scope, job, mapping)
                .map(|()| Reply::Done(0)),
            Action::MaintenanceSkip { operation, track, job, mapping } => db
                .maintenance_skip(operation, track, job, mapping)
                .map(|()| Reply::Done(0)),
            Action::MaintenanceFinish {
                operation,
                cancelled,
            } => db
                .maintenance_finish(operation, cancelled)
                .map(|()| Reply::Done(0)),
            Action::TextBatch { batch, scan } => {
                let (rows, text) = batch.parts();
                let fence = rows
                    .iter()
                    .try_for_each(|row| boundaries.map_or(Ok(()), |b| b.object(db, &row.path_key)));
                fence
                    .and_then(|()| db.apply_text_batch(rows, text, scan, &control.cancelled))
                    .map(Reply::Done)
            }
            Action::RefreshBegin {
                job,
                mapping,
                adapter,
            } => db
                .begin_metadata_refresh_adapter(job, mapping, adapter)
                .map(|(end, count)| Reply::RefreshScope(end, count)),
            Action::RefreshTarget { after, ceiling } => {
                #[cfg(test)]
                control.refresh_target_queries.fetch_add(1, Ordering::Relaxed);
                let target = db.metadata_target(after, ceiling).and_then(|target| {
                    target
                        .map(|target| {
                            // Same SQL owner/cursor observation, one bounded
                            // descriptor. Text rereads need no decoder for an
                            // unchanged, already admitted current-schema object.
                            db.refresh_technical_facts(&target)
                                .map(|facts| (target, facts.map(Box::new)))
                        })
                        .transpose()
                });
                target.map(Reply::RefreshTarget)
            }
            Action::RefreshAlias {
                track,
                after_source,
            } => db
                .metadata_alias(track, after_source)
                .map(Reply::RefreshAlias),
            Action::RefreshCommit(commit) => {
                let RefreshCommit {
                    target,
                    job,
                    row,
                    attempt,
                } = *commit;
                boundaries
                    .map_or(Ok(()), |b| b.track(db, target.id))
                    .and_then(|()| {
                        db.commit_metadata_refresh_outcome(
                            &target,
                            job,
                            row.as_deref(),
                            &attempt,
                            &control.cancelled,
                        )
                    })
                    .map(Reply::RefreshCommitted)
            }
            Action::RefreshFinish(progress) => db
                .finish_metadata_refresh(&progress)
                .map(|()| Reply::Done(0)),
            Action::Begin { kind, key, path } => {
                db.begin_source(kind, &key, &path).map(Reply::Root)
            }
            Action::SeenPaths { paths, scan } => {
                let fence = paths
                    .iter()
                    .try_for_each(|(key, _)| boundaries.map_or(Ok(()), |b| b.seen_object(db, key)));
                fence
                    .and_then(|()| db.touch_seen_paths(&paths, scan, &control.cancelled))
                    .map(Reply::Done)
            }
            Action::Finish { scan, status } => db
                .finish_source_status(scan, status)
                .map(|()| Reply::Done(0)),
            Action::Finalize(scan) => boundaries
                .map_or(Ok(()), |b| b.finalize(db, scan))
                .and_then(|()| db.finalize_source(scan, &control.cancelled))
                .map(Reply::Done),
            Action::Check {
                key,
                path,
                size,
                mtime,
            } => db
                .unchanged(&key, size, mtime, &path)
                .map(|unchanged| Reply::Unchanged {
                    unchanged,
                    key,
                    path,
                }),
            Action::Seen { keys, scan } => {
                let fence = keys
                    .iter()
                    .try_for_each(|key| boundaries.map_or(Ok(()), |b| b.seen_object(db, key)));
                fence
                    .and_then(|()| db.touch_seen_batch(&keys, scan, &control.cancelled))
                    .map(Reply::Done)
            }
            Action::Batch { rows, scan } => {
                let fence = rows
                    .iter()
                    .try_for_each(|row| boundaries.map_or(Ok(()), |b| b.object(db, &row.path_key)));
                fence
                    .and_then(|()| db.apply_batch(&rows, scan, &control.cancelled))
                    .map(Reply::Done)
            }
            Action::Complete(scan) => db
                .complete_root_cancellable(scan, &control.cancelled)
                .map(|()| Reply::Done(0)),
            Action::Candidates { scan, after_id } => db
                .missing_candidates_after(scan, after_id)
                .map(Reply::Candidates),
            Action::Mark { scan, ids } => {
                let fence = ids.iter().try_for_each(|id| {
                    let track = crate::query::TrackId::new(*id)?;
                    boundaries.map_or(Ok(()), |b| b.track(db, track))
                });
                fence
                    .and_then(|()| db.mark_missing_ids(scan, &ids, &control.cancelled))
                    .map(Reply::Done)
            }
        }
    };
    if publish_maintenance {
        #[cfg(test)]
        control.maintenance_view_queries.fetch_add(1, Ordering::Relaxed);
        if let Ok(view) = db.maintenance_view()
            && control.progress().request_id == request_id
        {
            control.publish_maintenance(view);
        }
    }
    if let Err(LibraryError::Sql(error)) = &result
        && !(error.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted)
            && control.cancelled_for_sql())
    {
        control.record_sql_failure(request_id);
    }
    ImportReply {
        reply: message.reply,
        // Only a successful read-only Check can reuse the owner's already
        // established committed revision. Mutations, root safety reads and
        // every error retain their authoritative completion read.
        revision_required: !readonly_check || result.is_err(),
        result,
    }
}

pub(super) struct Client {
    pub(super) probe: Arc<dyn metadata::technical::Probe>,
    commands: SyncSender<ImportCommand>,
    pub(super) worker: Arc<Control>,
    pub(super) control: Arc<ImportControl>,
    reply: SyncSender<Result<Reply, LibraryError>>,
    replies: Receiver<Result<Reply, LibraryError>>,
    pub(super) maintenance_operation: std::cell::Cell<Option<u64>>,
    pub(super) maintenance_force: std::cell::Cell<bool>,
    pub(super) maintenance_fields: std::cell::OnceCell<Arc<[crate::library_fields::FieldId]>>,
    pub(super) defer_fields: std::cell::Cell<bool>,
    pub(super) active_scan: std::cell::Cell<Option<RootScan>>,
    pub(super) refresh_started: std::cell::Cell<bool>,
    pub(super) offline: std::cell::Cell<bool>,
    pub(super) probe_budget: std::cell::Cell<Duration>,
    pub(super) deferred: std::cell::Cell<Option<metadata::technical::ProbeStopReason>>,
}
impl Client {
    pub(super) fn begin(
        &self,
        kind: crate::worker::SourceKind,
        key: Vec<u8>,
        path: Vec<u8>,
    ) -> Result<RootScan, LibraryError> {
        match self.call(Action::Begin { kind, key, path })? {
            Reply::Root(scan) => Ok(scan),
            _ => Err(LibraryError::InvalidImport),
        }
    }

    pub(super) fn unchanged(
        &self,
        key: Vec<u8>,
        path: Vec<u8>,
        size: i64,
        mtime: i64,
    ) -> Result<CheckedSource, LibraryError> {
        match self.call(Action::Check {
            key,
            path,
            size,
            mtime,
        })? {
            Reply::Unchanged {
                unchanged,
                key,
                path,
            } => Ok(CheckedSource {
                unchanged,
                key,
                path,
            }),
            _ => Err(LibraryError::InvalidImport),
        }
    }

    fn done(&self, action: Action) -> Result<usize, LibraryError> {
        match self.call(action)? {
            Reply::Done(count) => Ok(count),
            _ => Err(LibraryError::InvalidImport),
        }
    }

    pub(super) fn text_batch(
        &self,
        batch: ImportBatch,
        scan: Option<RootScan>,
    ) -> Result<usize, LibraryError> {
        self.done(Action::TextBatch { batch, scan })
    }
    #[cfg(test)]
    pub(super) fn batch(
        &self,
        rows: Vec<ImportRow>,
        scan: Option<RootScan>,
    ) -> Result<usize, LibraryError> {
        self.done(Action::Batch { rows, scan })
    }
    #[cfg(test)]
    pub(super) fn seen(
        &self,
        keys: Vec<Vec<u8>>,
        scan: Option<RootScan>,
    ) -> Result<usize, LibraryError> {
        self.done(Action::Seen { keys, scan })
    }
    pub(super) fn seen_paths(
        &self,
        paths: Vec<(Vec<u8>, Vec<u8>)>,
        scan: Option<RootScan>,
    ) -> Result<usize, LibraryError> {
        self.done(Action::SeenPaths { paths, scan })
    }
    pub(super) fn complete(&self, scan: RootScan) -> Result<(), LibraryError> {
        if self.deferred.get().is_some() {
            return Err(LibraryError::InvalidImport);
        }
        self.done(Action::Complete(scan)).map(|_| ())
    }
    pub(super) fn finalize(&self, scan: RootScan) -> Result<usize, LibraryError> {
        if self.deferred.get().is_some() {
            return Err(LibraryError::InvalidImport);
        }
        #[cfg(test)]
        self.control.source_finalize_gate.pass();
        self.done(Action::Finalize(scan))
    }
    pub(super) fn candidates(
        &self,
        scan: RootScan,
        after_id: i64,
    ) -> Result<Vec<crate::database::import::MissingCandidate>, LibraryError> {
        match self.call(Action::Candidates { scan, after_id })? {
            Reply::Candidates(candidates) => Ok(candidates),
            _ => Err(LibraryError::InvalidImport),
        }
    }
    pub(super) fn mark(&self, scan: RootScan, ids: Vec<i64>) -> Result<usize, LibraryError> {
        self.done(Action::Mark { scan, ids })
    }
    pub(super) fn finish_source(&self, scan: RootScan, status: i64) -> Result<(), LibraryError> {
        self.done(Action::Finish { scan, status }).map(|_| ())
    }
    pub(super) fn refresh_begin(
        &self,
        job: u64,
        mapping: u64,
        adapter: &'static str,
    ) -> Result<(i64, u64), LibraryError> {
        match self.call(Action::RefreshBegin {
            job,
            mapping,
            adapter,
        })? {
            Reply::RefreshScope(ceiling, count) => {
                self.refresh_started.set(true);
                Ok((ceiling, count))
            }
            _ => Err(LibraryError::InvalidImport),
        }
    }
    pub(super) fn refresh_target(
        &self,
        after: i64,
        ceiling: i64,
    ) -> Result<Option<RefreshCandidate>, LibraryError> {
        match self.call(Action::RefreshTarget { after, ceiling })? {
            Reply::RefreshTarget(target) => Ok(target),
            _ => Err(LibraryError::InvalidImport),
        }
    }
    pub(super) fn refresh_alias(
        &self,
        track: crate::query::TrackId,
        after_source: i64,
    ) -> Result<Option<(i64, Vec<u8>)>, LibraryError> {
        match self.call(Action::RefreshAlias {
            track,
            after_source,
        })? {
            Reply::RefreshAlias(alias) => Ok(alias),
            _ => Err(LibraryError::InvalidImport),
        }
    }
    pub(super) fn refresh_commit(
        &self,
        commit: RefreshCommit,
    ) -> Result<Option<crate::worker::metadata::AttemptStatus>, LibraryError> {
        match self.call(Action::RefreshCommit(Box::new(commit)))? {
            Reply::RefreshCommitted(outcome) => Ok(outcome),
            _ => Err(LibraryError::InvalidImport),
        }
    }
    pub(super) fn finish_refresh(&self, progress: ImportProgress) -> Result<(), LibraryError> {
        self.done(Action::RefreshFinish(progress)).map(|_| ())
    }

    pub(super) fn new(
        commands: SyncSender<ImportCommand>,
        worker: Arc<Control>,
        control: Arc<ImportControl>,
    ) -> Self {
        let (reply, replies) = mpsc::sync_channel(1);
        #[cfg(test)]
        control.reply_channels.fetch_add(1, Ordering::Release);
        Self {
            probe: Arc::new(metadata::technical::Unattached),
            commands,
            worker,
            control,
            reply,
            replies,
            maintenance_operation: std::cell::Cell::new(None),
            maintenance_force: std::cell::Cell::new(false),
            maintenance_fields: std::cell::OnceCell::new(),
            defer_fields: std::cell::Cell::new(false),
            active_scan: std::cell::Cell::new(None),
            refresh_started: std::cell::Cell::new(false),
            offline: std::cell::Cell::new(false),
            probe_budget: std::cell::Cell::new(metadata::technical::PLAYBACK_CONTENTION_GRACE),
            deferred: std::cell::Cell::new(None),
        }
    }
    pub(super) fn check(&self) -> Result<(), LibraryError> {
        if self.worker.stopping() {
            return Err(LibraryError::Closed);
        }
        if self.control.cancelled_for_sql() {
            return Err(LibraryError::ImportCancelled);
        }
        Ok(())
    }
    pub(super) fn call(&self, action: Action) -> Result<Reply, LibraryError> {
        let final_status = matches!(
            action,
            Action::Finish { .. } | Action::RefreshFinish(_) | Action::MaintenanceFinish { .. }
        );
        if !final_status {
            self.check()?;
        }
        #[cfg(test)]
        let begin_path = match &action {
            Action::Begin { path, .. } => import_source::decode_path(path)
                .ok()
                .map(|p| std::fs::canonicalize(&p).unwrap_or(p)),
            _ => None,
        };
        let mut message = ImportCommand {
            action,
            reply: self.reply.clone(),
        };
        loop {
            if final_status {
                if self.worker.stopping() {
                    return Err(LibraryError::Closed);
                }
            } else {
                self.check()?;
            }
            match self.commands.try_send(message) {
                Ok(()) => {
                    #[cfg(test)]
                    self.control.rpc_calls.fetch_add(1, Ordering::Release);
                    self.worker.notify();
                    #[cfg(test)]
                    if let Some(path) = begin_path.as_deref() {
                        tests::hold_reconciliation_boundary(
                            path,
                            tests::ReconciliationBoundary::AfterBeginQueued,
                            self,
                            self.control.progress(),
                        );
                    }
                    break;
                }
                Err(TrySendError::Full(returned)) => {
                    message = returned;
                    thread::park_timeout(Duration::from_millis(2));
                }
                Err(TrySendError::Disconnected(_)) => return Err(LibraryError::Closed),
            }
        }
        // User cancellation still consumes this transaction's reply. Only
        // terminal worker stop can abandon it; scan then drops this Client.
        // Our retained sender keeps the channel connected, so the worker's
        // stop publication, not per-command sender Drop, detects owner failure.
        loop {
            if self.worker.stopping() {
                return Err(LibraryError::Closed);
            }
            #[cfg(test)]
            self.control.reply_waits.fetch_add(1, Ordering::Release);
            match self.replies.recv_timeout(Duration::from_millis(10)) {
                Ok(reply) => return reply,
                Err(RecvTimeoutError::Disconnected) => return Err(LibraryError::Closed),
                Err(RecvTimeoutError::Timeout) => (),
            }
        }
    }
}

pub(super) struct CheckedSource {
    pub(super) unchanged: bool,
    pub(super) key: Vec<u8>,
    pub(super) path: Vec<u8>,
}

type RefreshCandidate = (
    crate::database::metadata::RefreshTarget,
    Option<Box<metadata::technical::Facts>>,
);
