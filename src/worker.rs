//! One SQLite owner; bounded commands/results and shared page reservations.
//! Enqueue/poll performs no channel wait or SQL/file I/O; brief accounting/wake
//! mutexes can contend. Shutdown cancels SQL,
//! wakes channel waits and joins; it does not promise to preempt a stalled driver.
use crate::{
    database::Database,
    import::{self, ImportCommand, ImportControl, ImportJob, ImportProgress, ImportSelection},
    ownership::InstallationGuard,
    page::{BudgetMetrics, Page, PageBudget, PageBuilder, PageError, PageStamp},
    query::{Anchor, MAX_QUERY_BYTES, Navigation, Query, QueryError, TrackId},
    storage::AppPaths,
};
use std::{
    cell::Cell,
    error::Error,
    fmt, io,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
    thread::{self, JoinHandle},
};

pub mod artwork_authority;
pub mod collections;
pub mod fields;
pub mod lyrics_authority;
pub mod metadata;
pub mod playback_authority;
pub use metadata::{
    AttemptStatus, DetailsResponse, MetadataDetailValue, MetadataDetails, MetadataDetailsResult,
    RefreshSummary,
};
mod sources;
pub use sources::{
    MAX_SOURCE_PATH_SCALARS, MAX_SOURCE_ROWS, RegisteredSource, SourceId, SourceKind, SourcePage,
    SourceMembership, SourceRemoval, SourceResponse, SourceResult, SourceStatus, SourceWindow,
};

pub const COMMAND_CAPACITY: usize = 4;
pub const RESULT_CAPACITY: usize = 4;
static NEXT_WORKER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub struct StartupCleanupError {
    pub(crate) primary: Option<Box<LibraryError>>,
    pub(crate) cleanup: rusqlite::Error,
}

#[derive(Debug)]
pub enum LibraryError {
    Io(io::Error),
    Sql(rusqlite::Error),
    Page(PageError),
    Query(QueryError),
    InvalidSchema,
    RecoveryRequired,
    ReadOnlyStorage,
    ValidationLimit,
    InvalidOffset,
    Closed,
    WorkerPanicked,
    ImportCancelled,
    CollectionCancelled,
    InvalidImport,
    InvalidSource,
    StartupCleanup(StartupCleanupError),
    RuntimeCleanup {
        primary: Option<Box<LibraryError>>,
        cleanup: Option<rusqlite::Error>,
    },
}
impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) if e.get_ref().is_some_and(|e| e.is::<crate::collections::CollectionError>()) => e.fmt(f),
            Self::Io(e)=>write!(f,"App-local storage failed: {e}"),
            Self::Sql(e)=>write!(f,"Library database failed: {e}"),
            Self::Page(e)=>e.fmt(f),
            Self::Query(e)=>e.fmt(f),
            Self::InvalidSchema=>f.write_str("Library schema is foreign, unsupported or incomplete; no automatic reset was attempted."),
            Self::RecoveryRequired=>f.write_str("SQLite recovery input is active, damaged or unsupported; recovery admission was refused."),
            Self::ReadOnlyStorage=>f.write_str("The library database opened read-only; writable app-local storage is required."),
            Self::ValidationLimit=>f.write_str("Library startup validation exceeded its M1a byte, page or SQL-work admission limit; admission was refused."),
            Self::InvalidOffset=>f.write_str("Page offset exceeds SQLite's signed range."),
            Self::Closed=>f.write_str("Library worker is closed."),
            Self::WorkerPanicked=>f.write_str("Library worker panicked."),
            Self::ImportCancelled=>f.write_str("Import was cancelled; its pending transaction was rolled back."),
            Self::CollectionCancelled=>f.write_str("Collection request was cancelled before execution; read back and retire any prepared operation."),
            Self::InvalidImport=>f.write_str("Import exceeds the bounded data contract or its scan token is invalid."),
            Self::InvalidSource=>f.write_str("The selected library source is missing, changed, or unsupported; import it again."),
            Self::StartupCleanup(StartupCleanupError { primary, cleanup }) => {
                write!(f,"Library startup transaction cleanup failed: {cleanup}; restart must re-admit storage.")?;
                if let Some(error) = primary { write!(f, " Admission failed: {error}.")?; }
                Ok(())
            },
            Self::RuntimeCleanup { primary, cleanup } => {
                f.write_str("Library transaction cleanup failed; committed state could not be established. Close and restart Kouphonic.")?;
                if let Some(error) = primary {
                    if matches!(error.as_ref(), Self::ImportCancelled) {
                        f.write_str(" Operation cancelled before commit.")?;
                    } else {
                        write!(f, " Operation failed: {error}.")?;
                    }
                }
                if let Some(error) = cleanup { write!(f, " Rollback failed: {error}.")?; }
                Ok(())
            }
        }
    }
}
impl Error for LibraryError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::RuntimeCleanup {
                primary: Some(error),
                ..
            } => Some(error.as_ref()),
            Self::RuntimeCleanup {
                primary: None,
                cleanup: Some(error),
            } => Some(error),
            Self::Io(error) => Some(error),
            Self::StartupCleanup(StartupCleanupError {
                primary: Some(error),
                ..
            }) => Some(error.as_ref()),
            Self::StartupCleanup(StartupCleanupError {
                primary: None,
                cleanup,
            }) => Some(cleanup),
            Self::Sql(error) => Some(error),
            _ => None,
        }
    }
}
impl LibraryError {
    pub(crate) fn startup_cleanup(primary: Option<Self>, cleanup: rusqlite::Error) -> Self {
        Self::StartupCleanup(StartupCleanupError {
            primary: primary.map(Box::new),
            cleanup,
        })
    }
    pub(crate) fn normalize_startup_cancellation(self, cancelled: bool) -> Self {
        if cancelled && !matches!(self, Self::StartupCleanup(_)) {
            Self::Closed
        } else {
            self
        }
    }
}
impl From<io::Error> for LibraryError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<rusqlite::Error> for LibraryError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sql(e)
    }
}
impl From<PageError> for LibraryError {
    fn from(e: PageError) -> Self {
        Self::Page(e)
    }
}
impl From<QueryError> for LibraryError {
    fn from(e: QueryError) -> Self {
        Self::Query(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    QueueFull,
    PageBudgetExhausted,
    StaleQuery,
    Closed,
    InvalidOffset,
    AllocationFailed,
    QueryTooLarge,
    ImportBusy,
    PathTooLarge,
}

/// Owned immutable UI query definition. A new UI query retires all earlier page
/// and count requests. Playback navigation independently carries its frozen query.
#[derive(Clone, Debug)]
pub struct QueryToken {
    query: Query,
    generation: u64,
    owner: u64,
}
impl QueryToken {
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn query(&self) -> &Query {
        &self.query
    }
}

#[derive(Debug)]
pub enum LibraryResult {
    /// One terminal owner event, independent of the ordinary four-result mailbox.
    Terminated(Arc<str>),
    Page(Arc<Page>),
    /// One admitted page completed after its viewport scope was superseded.
    /// This releases the caller's in-flight owner without publishing rows/errors.
    PageRetired {
        stamp: PageStamp,
        offset: u64,
        scope: u64,
    },
    /// Page failures cannot be confused with count/navigation failures.
    PageFailure {
        stamp: PageStamp,
        offset: u64,
        error: LibraryError,
    },
    Count {
        query_generation: u64,
        db_generation: u64,
        count: u64,
    },
    Neighbor {
        request_id: u64,
        db_generation: u64,
        anchor: Option<Anchor>,
    },
    Source {
        request_id: u64,
        db_generation: u64,
        source: Option<LibrarySource>,
    },
    Failure {
        query_generation: u64,
        db_generation: u64,
        request_id: Option<u64>,
        error: LibraryError,
    },
    /// The request completed against older membership/sort data. Retry its
    /// frozen navigation query/anchor under the same or a new caller request ID.
    /// This notification contains no obsolete playable neighbor or old error.
    NavigationRetired {
        request_id: u64,
        db_generation: u64,
        current_db_generation: u64,
    },
}
impl LibraryResult {
    fn current_database(&self, revision: u64) -> bool {
        match self {
            Self::Terminated(_) => true,
            Self::Page(page) => page.stamp().db_generation == revision,
            Self::PageFailure { stamp, .. } | Self::PageRetired { stamp, .. } => {
                stamp.db_generation == revision
            }
            Self::Count { db_generation, .. }
            | Self::Neighbor { db_generation, .. }
            | Self::Source { db_generation, .. }
            | Self::Failure { db_generation, .. } => *db_generation == revision,
            Self::NavigationRetired { .. } => true,
        }
    }
    fn current_or_retired(self, revision: u64) -> Option<Self> {
        if self.current_database(revision) {
            return Some(match self {
                Self::NavigationRetired {
                    request_id,
                    db_generation,
                    ..
                } => Self::NavigationRetired {
                    request_id,
                    db_generation,
                    current_db_generation: revision,
                },
                result => result,
            });
        }
        match self {
            Self::Neighbor {
                request_id,
                db_generation,
                ..
            }
            | Self::Source {
                request_id,
                db_generation,
                ..
            }
            | Self::Failure {
                request_id: Some(request_id),
                db_generation,
                ..
            } => Some(Self::NavigationRetired {
                request_id,
                db_generation,
                current_db_generation: revision,
            }),
            _ => None,
        }
    }
    fn generation(&self) -> u64 {
        match self {
            Self::Terminated(_) => 0,
            Self::Page(p) => p.stamp().query_generation,
            Self::PageFailure { stamp, .. } | Self::PageRetired { stamp, .. } => {
                stamp.query_generation
            }
            Self::Count {
                query_generation, ..
            }
            | Self::Failure {
                query_generation, ..
            } => *query_generation,
            Self::Neighbor { .. } | Self::Source { .. } | Self::NavigationRetired { .. } => 0,
        }
    }
}

/// One bounded selected-row projection; never contains rich display metadata.
/// Paths retain exact Windows code units and object identity for preparation.
#[derive(Debug)]
pub struct LibrarySource {
    pub anchor: Anchor,
    pub path: std::path::PathBuf,
    pub path_key: Vec<u8>,
    pub file_bytes: u64,
    pub modified_ns: i64,
    pub sample_rate: u32,
    pub channels: u16,
    pub duration_frames: Option<u64>,
    /// Bounded source observation and selected-stream fingerprint authority.
    /// Playback re-admits and compares it; it is not an extension credential.
    pub technical: Arc<crate::metadata::technical::Facts>,
    pub title: Arc<str>,
    pub artist: Arc<str>,
}

enum Command {
    Source {
        column: crate::query::SortColumn,
        track: TrackId,
        request_id: u64,
        scope: u64,
    },
    Page {
        token: QueryToken,
        offset: u64,
        builder: PageBuilder,
        scope: u64,
    },
    Count {
        token: QueryToken,
        settled: Option<SettledCount>,
    },
    Neighbor {
        query: Query,
        anchor: Anchor,
        navigation: Navigation,
        request_id: u64,
        scope: u64,
    },
}
impl Command {
    fn scope(&self) -> u64 {
        match self {
            Self::Page { scope, .. }
            | Self::Source { scope, .. }
            | Self::Neighbor { scope, .. } => *scope,
            Self::Count { .. } => 0,
        }
    }
    fn navigation_scope(&self) -> u64 {
        match self {
            Self::Source { scope, .. } | Self::Neighbor { scope, .. } => *scope,
            _ => 0,
        }
    }
    fn generation(&self) -> u64 {
        match self {
            Self::Page { token, .. } | Self::Count { token, .. } => token.generation,
            Self::Neighbor { .. } | Self::Source { .. } => 0,
        }
    }
}

pub(crate) struct Control {
    artwork_paths: Option<AppPaths>,
    artwork_installation: Option<Arc<InstallationGuard>>,
    stop: AtomicBool,
    failed: AtomicBool,
    terminal: Mutex<Option<Arc<str>>>,
    latest_query: AtomicU64,
    active_query: AtomicU64,
    latest_page: AtomicU64,
    active_page: AtomicU64,
    latest_navigation: AtomicU64,
    active_navigation: AtomicU64,
    gate: Mutex<()>,
    wake: Condvar,
    identity: u64,
    waiting_for_result: AtomicBool,
    completed: AtomicU64,
    discarded: AtomicU64,
    cancelled_sql: AtomicU64,
    imports: Arc<ImportControl>,
    sources: sources::SourceMailbox,
    details: metadata::DetailsMailbox,
    proof: playback_authority::Mailbox,
    pub(crate) boundaries: Arc<playback_authority::BoundaryRegistry>,
    artwork: artwork_authority::Mailbox,
    fields: fields::Mailbox,
    fields_admitted: Mutex<Option<Arc<crate::library_fields::FieldRegistry>>>,
    lyrics: lyrics_authority::Mailbox,
    collections: collections::Mailbox,
    import_wake: SyncSender<ImportJob>,
    active_import: AtomicBool,
    db_generation: AtomicU64,
    #[cfg(test)]
    fault: std::sync::atomic::AtomicU8,
    #[cfg(test)]
    library_exit_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    importer_exit_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    fail_library_exit: AtomicBool,
    #[cfg(test)]
    hold_progress: std::sync::atomic::AtomicU8,
    #[cfg(test)]
    active_source_removal: AtomicBool,
    #[cfg(test)]
    holding_progress: AtomicBool,
    #[cfg(test)]
    count_sql_executions: AtomicU64,
    #[cfg(test)]
    count_active: AtomicBool,
    #[cfg(test)]
    fail_count_sql: AtomicBool,
    #[cfg(test)]
    revision_queries: Arc<AtomicU64>,
}
#[cfg(test)]
#[repr(u8)]
#[derive(Clone, Copy)]
enum SqlProgressHold {
    None,
    Display,
    Import,
    SourceRemoval,
}

impl Control {
    #[cfg(test)]
    fn hold_sql_progress(&self) -> bool {
        match self.hold_progress.load(Ordering::Acquire) {
            target if target == SqlProgressHold::Display as u8 => self.active_query.load(Ordering::Acquire) != 0
                || self.active_page.load(Ordering::Acquire) != 0
                || self.active_navigation.load(Ordering::Acquire) != 0,
            target if target == SqlProgressHold::Import as u8 => self.active_import.load(Ordering::Acquire),
            target if target == SqlProgressHold::SourceRemoval as u8 => self.active_source_removal.load(Ordering::Acquire),
            _ => false,
        }
    }
    #[cfg(test)]
    pub(crate) fn importer_exit_barrier(&self) {
        self.importer_exit_gate.pass();
    }
    pub(crate) fn terminate(&self, error: &LibraryError) {
        self.boundaries.close();
        let mut slot = self.terminal.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return;
        }
        // Format directly into a capped buffer, including database error detail.
        struct Text(String);
        impl fmt::Write for Text {
            fn write_str(&mut self, text: &str) -> fmt::Result {
                let mut end = text.len().min(2048 - self.0.len());
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                self.0.push_str(&text[..end]);
                Ok(())
            }
        }
        let mut text = Text(String::with_capacity(2048));
        let _ = fmt::write(
            &mut text,
            format_args!(
                "Library unavailable. Playback is stopping. Close and restart Kouphonic. No automatic library reset or recovery was attempted. {error}"
            ),
        );
        *slot = Some(text.0.into());
        self.failed.store(true, Ordering::Release);
        self.stop.store(true, Ordering::Release);
        self.waiting_for_result.store(false, Ordering::Release);
        self.imports.worker_failed();
        drop(slot);
        self.notify();
    }
    fn changed(&self, generation: u64) -> bool {
        self.stop.load(Ordering::Acquire)
            || (generation != 0 && generation != self.latest_query.load(Ordering::Acquire))
    }
    fn page_changed(&self, scope: u64) -> bool {
        scope != 0 && scope != self.latest_page.load(Ordering::Acquire)
    }
    fn navigation_changed(&self, scope: u64) -> bool {
        scope != 0 && scope != self.latest_navigation.load(Ordering::Acquire)
    }
    fn obsolete_navigation(&self, scope: u64, result: &LibraryResult) -> bool {
        self.navigation_changed(scope)
            && matches!(
                result,
                LibraryResult::Source { .. }
                    | LibraryResult::Neighbor { .. }
                    | LibraryResult::NavigationRetired { .. }
                    | LibraryResult::Failure {
                        request_id: Some(_),
                        ..
                    }
            )
    }
    fn sql_changed(&self) -> bool {
        self.changed(self.active_query.load(Ordering::Acquire))
            || self.page_changed(self.active_page.load(Ordering::Acquire))
            || self.navigation_changed(self.active_navigation.load(Ordering::Acquire))
    }
    fn retire_page(&self, scope: u64, result: LibraryResult) -> LibraryResult {
        if !self.page_changed(scope) {
            return result;
        }
        match result {
            LibraryResult::Page(page) => LibraryResult::PageRetired {
                stamp: page.stamp(),
                offset: page.offset(),
                scope,
            },
            LibraryResult::PageFailure { stamp, offset, .. } => LibraryResult::PageRetired {
                stamp,
                offset,
                scope,
            },
            result => result,
        }
    }
    pub(crate) fn notify(&self) {
        if self.stopping() {
            self.artwork.close();
            self.fields.close();
            self.lyrics.close();
            // Stop is published first. Full means a queued Scan already wakes
            // recv; the scanner checks stop immediately after receiving it.
            // Disconnected means the scanner has already retired/unwound.
            let _ = self.import_wake.try_send(ImportJob::Shutdown);
        }
        let _guard = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        self.wake.notify_all();
    }
    pub(crate) fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerStatus {
    Running,
    Stopping,
    Failed,
}

pub struct LibraryWorker {
    commands: SyncSender<Command>,
    results: Receiver<(u64, LibraryResult)>,
    terminal_delivered: Cell<bool>,
    control: Arc<Control>,
    budget: PageBudget,
    owner: Option<JoinHandle<Result<(), LibraryError>>>,
    vfs_metrics: Arc<crate::sqlite_vfs::VfsMetrics>,
    import_jobs: SyncSender<ImportJob>,
    importer: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone, Copy)]
pub struct WorkerMetrics {
    pub completed_requests: u64,
    pub discarded_requests: u64,
    pub waiting_for_result: bool,
    pub open_files: usize,
    pub factory_filenames: usize,
    pub temp_open_attempts: usize,
    pub denied_paths: usize,
    pub cancelled_sql_queries: u64,
}
impl LibraryWorker {
    /// Startup waits only for storage/schema initialization; do this before UI
    /// callbacks are installed. It creates exactly one owning worker thread.
    pub fn start(paths: AppPaths) -> Result<Self, LibraryError> {
        let installation = Arc::new(InstallationGuard::acquire(&paths)?);
        Self::start_owned(paths, installation)
    }
    /// Uses ownership already acquired before settings or other app-local work.
    pub fn start_owned(
        paths: AppPaths,
        installation: Arc<InstallationGuard>,
    ) -> Result<Self, LibraryError> {
        Self::start_owned_cancellable(paths, installation, Arc::new(AtomicBool::new(false)))
    }
    pub(crate) fn start_owned_cancellable(
        paths: AppPaths,
        installation: Arc<InstallationGuard>,
        closing: Arc<AtomicBool>,
    ) -> Result<Self, LibraryError> {
        #[cfg(test)]
        {
            Self::start_owned_cancellable_inner(paths, installation, closing, || Ok(()))
        }
        #[cfg(not(test))]
        {
            Self::start_owned_cancellable_inner(paths, installation, closing)
        }
    }
    fn start_owned_cancellable_inner(
        paths: AppPaths,
        installation: Arc<InstallationGuard>,
        closing: Arc<AtomicBool>,
        #[cfg(test)] before_revision: impl FnOnce() -> Result<(), LibraryError> + Send + 'static,
    ) -> Result<Self, LibraryError> {
        let startup_control = crate::database::startup::StartupControl::new(closing.clone());
        let admission = startup_control.clone();
        let (commands, rx) = mpsc::sync_channel(COMMAND_CAPACITY);
        let (tx, results) = mpsc::sync_channel(RESULT_CAPACITY);
        let (startup, startup_rx) = mpsc::sync_channel(1);
        let (import_jobs, jobs) = mpsc::sync_channel(1);
        let (import_commands, imports) = mpsc::sync_channel(1);
        let control = Arc::new(Control {
            artwork_paths: (paths.root().as_os_str().as_encoded_bytes().len()<=512).then(||paths.clone()),
            artwork_installation: Some(installation.clone()),
            stop: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            terminal: Mutex::new(None),
            latest_query: AtomicU64::new(0),
            active_query: AtomicU64::new(0),
            latest_page: AtomicU64::new(1),
            active_page: AtomicU64::new(0),
            latest_navigation: AtomicU64::new(1),
            active_navigation: AtomicU64::new(0),
            gate: Mutex::new(()),
            wake: Condvar::new(),
            identity: NEXT_WORKER.fetch_add(1, Ordering::Relaxed),
            waiting_for_result: AtomicBool::new(false),
            completed: AtomicU64::new(0),
            discarded: AtomicU64::new(0),
            cancelled_sql: AtomicU64::new(0),
            imports: Arc::new(ImportControl::new()),
            sources: sources::SourceMailbox::default(),
            details: metadata::DetailsMailbox::default(),
            proof: playback_authority::Mailbox::default(),
            boundaries: Arc::default(),
            artwork: artwork_authority::Mailbox::default(),
            fields: fields::Mailbox::default(),
            fields_admitted: Mutex::new(None),
            lyrics: lyrics_authority::Mailbox::default(),
            collections: collections::Mailbox::default(),
            import_wake: import_jobs.clone(),
            active_import: AtomicBool::new(false),
            db_generation: AtomicU64::new(0),
            #[cfg(test)]
            fault: std::sync::atomic::AtomicU8::new(0),
            #[cfg(test)]
            library_exit_gate: Arc::default(),
            #[cfg(test)]
            importer_exit_gate: Arc::default(),
            #[cfg(test)]
            fail_library_exit: AtomicBool::new(false),
            #[cfg(test)]
            hold_progress: std::sync::atomic::AtomicU8::new(SqlProgressHold::None as u8),
            #[cfg(test)]
            active_source_removal: AtomicBool::new(false),
            #[cfg(test)]
            holding_progress: AtomicBool::new(false),
            #[cfg(test)]
            count_sql_executions: AtomicU64::new(0),
            #[cfg(test)]
            count_active: AtomicBool::new(false),
            #[cfg(test)]
            fail_count_sql: AtomicBool::new(false),
            #[cfg(test)]
            revision_queries: Arc::default(),
        });
        let worker_control = Arc::clone(&control);
        let owner = thread::Builder::new()
            .name("kouphonic-library".into())
            .spawn(move || {
                // Admit settings before opening/initializing either half. An
                // incompatible settings document cannot create a fresh DB.
                let saved_settings =
                    match crate::settings::load_settings_owned(&paths, &installation) {
                        Ok(settings) => settings,
                        Err(error) => {
                            let _ = startup.send(Err(error.into()));
                            return Ok(());
                        }
                    };
                let mut db = match Database::open_owned_cancellable(
                    paths,
                    installation,
                    admission.clone(),
                ) {
                    Ok(db) => db,
                    Err(error) => {
                        let error = error.normalize_startup_cancellation(
                            admission.cancelled.load(Ordering::Acquire),
                        );
                        let _ = startup.send(Err(error));
                        return Ok(());
                    }
                };
                if let Err(error) = db.install_field_registry(&saved_settings) {
                    let _ = startup.send(Err(error));
                    return db.close();
                }
                worker_control.sources.bind_data(db.source_data_counter());
                *worker_control
                    .imports
                    .maintenance
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = db.maintenance_view()?;
                *worker_control
                    .fields_admitted
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) =
                    Some(Arc::new(saved_settings.metadata.registry()?));
                // The admitted registry owns its data. Retire this startup-only
                // document before Ready, rather than across the runtime loop.
                drop(saved_settings);
                db.finish_startup();
                #[cfg(test)]
                db.count_revision_queries(worker_control.revision_queries.clone());
                let cancel = Arc::clone(&worker_control);
                db.set_cancellation(move || {
                    #[cfg(test)]
                    {
                        // Deterministic test-only fence inside a real SQLite
                        // progress callback. Production performs no callback wait.
                        // Only the explicitly selected operation can be held.
                        if cancel.hold_sql_progress() {
                            let mut guard = cancel.gate.lock().unwrap_or_else(|e| e.into_inner());
                            cancel.holding_progress.store(true, Ordering::Release);
                            while cancel.hold_sql_progress() && !cancel.sql_changed()
                            {
                                guard = cancel.wake.wait(guard).unwrap_or_else(|e| e.into_inner());
                            }
                            cancel.holding_progress.store(false, Ordering::Release);
                        }
                    }
                    #[cfg(test)]
                    if cancel.count_active.load(Ordering::Acquire)
                        && cancel.fail_count_sql.load(Ordering::Acquire)
                    {
                        return true;
                    }
                    cancel.stopping()
                        || if cancel.active_import.load(Ordering::Acquire) {
                            cancel.imports.cancelled_for_sql()
                        } else {
                            cancel.sql_changed()
                        }
                });
                // Tests inject a returned error or panic in the actual owner,
                // after admission and before the startup reply. No production hook.
                #[cfg(test)]
                before_revision()?;
                worker_control
                    .db_generation
                    .store(db.revision()?, Ordering::Release);
                if startup.send(Ok(db.vfs_metrics())).is_err() {
                    return db.close();
                }
                run(db, rx, tx, imports, worker_control)
            })?;
        let admitted = loop {
            if closing.load(Ordering::Acquire) {
                control.stop.store(true, Ordering::Release);
                control.notify();
                startup_control.interrupt();
            }
            match startup_rx.recv_timeout(std::time::Duration::from_millis(10)) {
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break Err(()),
                Ok(result) => break Ok(result),
            }
        };
        if closing.load(Ordering::Acquire) && matches!(admitted, Ok(Ok(_))) {
            control.stop.store(true, Ordering::Release);
            control.notify();
            owner.join().map_err(|_| LibraryError::WorkerPanicked)??;
            return Err(LibraryError::Closed);
        }
        match admitted {
            Ok(Ok(vfs_metrics)) => {
                let importer = match import::start(
                    jobs,
                    import_commands,
                    Arc::clone(&control),
                    Arc::clone(&control.imports),
                ) {
                    Ok(importer) => importer,
                    Err(error) => {
                        control.stop.store(true, Ordering::Release);
                        control.notify();
                        let _ = owner.join();
                        return Err(error.into());
                    }
                };
                Ok(Self {
                    commands,
                    results,
                    terminal_delivered: Cell::new(false),
                    control,
                    budget: PageBudget::new(),
                    owner: Some(owner),
                    vfs_metrics,
                    import_jobs,
                    importer: Some(importer),
                })
            }
            Ok(Err(error)) => {
                let _ = owner.join();
                Err(error)
            }
            Err(_) => match owner.join() {
                Ok(Err(error)) => Err(error),
                Ok(Ok(())) | Err(_) => Err(LibraryError::WorkerPanicked),
            },
        }
    }
    pub fn select_query(&self, query: Query) -> Result<QueryToken, LibraryError> {
        Ok(QueryToken {
            query,
            generation: self.advance_query_generation()?,
            owner: self.control.identity,
        })
    }
    /// Retire pending display work while the SQL owner is still available for
    /// original collection receipts and the final durable queue checkpoint.
    pub(crate) fn retire_display_queries(&self) -> Result<(), LibraryError> {
        self.advance_query_generation().map(|_| ())
    }
    fn advance_query_generation(&self) -> Result<u64, LibraryError> {
        if self.control.stop.load(Ordering::Acquire) {
            return Err(LibraryError::Closed);
        }
        let generation = self
            .control
            .latest_query
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
            .map_err(|_| LibraryError::Closed)?
            + 1;
        self.control.notify();
        Ok(generation)
    }
    /// A single bounded path selection covers direct selection, file drop and
    /// folder addition. Call again after the current scan has finished.
    pub fn try_import(&self, path: &std::path::Path) -> Result<u64, Admission> {
        self.try_import_kind(path, None)
    }
    pub fn try_import_source(
        &self,
        kind: SourceKind,
        path: &std::path::Path,
    ) -> Result<u64, Admission> {
        self.try_import_kind(path, Some(kind))
    }
    fn try_import_kind(
        &self,
        path: &std::path::Path,
        kind: Option<SourceKind>,
    ) -> Result<u64, Admission> {
        self.try_import_kind_mapping(
            path,
            kind,
            crate::metadata::text::Mapping::defaults(1).unwrap().into(),
        )
    }
    fn try_import_kind_mapping(
        &self,
        path: &std::path::Path,
        kind: Option<SourceKind>,
        mapping: import::ReadMapping,
    ) -> Result<u64, Admission> {
        if mapping.revision() > i64::MAX as u64 {
            return Err(Admission::InvalidOffset);
        }
        if self.control.stopping() {
            return Err(Admission::Closed);
        }
        import::check_selection(path)?;
        let path = path.to_path_buf();
        let terminal = self
            .control
            .terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // Fatal publication holds this lock through import failure finalization.
        // Reserve and enqueue only while admission still precedes that failure.
        if terminal.is_some() || self.control.stopping() {
            return Err(Admission::Closed);
        }
        let id = self
            .control
            .imports
            .begin_metadata(mapping.revision(), false)?;
        if let Err(error) = self.import_jobs.try_send(ImportJob::Scan(ImportSelection {
            path,
            id,
            kind,
            mapping,
        })) {
            self.control.imports.abandon();
            return Err(match error {
                TrySendError::Full(_) => Admission::ImportBusy,
                TrySendError::Disconnected(_) => Admission::Closed,
            });
        }
        // notify acquires the worker gate; never retain the terminal lock there.
        drop(terminal);
        self.control.notify();
        Ok(id)
    }
    pub fn cancel_import(&self) {
        self.control.imports.cancel();
        self.control.notify();
    }
    pub fn import_progress(&self) -> ImportProgress {
        self.control.imports.progress()
    }
    /// Supersede only UI page SQL. Count, frozen playback and imports retain
    /// their own scopes. The owner keeps its single admitted page until retirement.
    pub(crate) fn page_scope(&self) -> u64 {
        self.control.latest_page.load(Ordering::Acquire)
    }
    pub fn retire_pages(&self) -> Result<(), LibraryError> {
        if self.control.stopping() {
            return Err(LibraryError::Closed);
        }
        self.control
            .latest_page
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
            .map_err(|_| LibraryError::Closed)?;
        self.control.notify();
        Ok(())
    }
    /// Retire only Source/Neighbor intent. UI query/viewport changes do not
    /// advance this scope or alter an admitted frozen playback query.
    pub(crate) fn retire_navigation(&self) -> Result<(), LibraryError> {
        if self.control.stopping() {
            return Err(LibraryError::Closed);
        }
        if self
            .control
            .latest_navigation
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
            .is_err()
        {
            self.control.terminate(&LibraryError::Closed);
            return Err(LibraryError::Closed);
        }
        self.control.notify();
        Ok(())
    }
    pub fn try_page(&self, token: &QueryToken, offset: u64) -> Result<(), Admission> {
        if offset > i64::MAX as u64 {
            return Err(Admission::InvalidOffset);
        }
        self.validate(token)?;
        let builder = self.budget.reserve().map_err(|error| match error {
            PageError::BudgetExhausted => Admission::PageBudgetExhausted,
            _ => Admission::AllocationFailed,
        })?;
        self.enqueue(Command::Page {
            token: token.clone(),
            offset,
            builder,
            scope: self.control.latest_page.load(Ordering::Acquire),
        })
    }
    pub fn try_count(&self, token: &QueryToken) -> Result<(), Admission> {
        self.try_count_reusing(token, None)
    }
    pub(crate) fn try_count_reusing(
        &self,
        token: &QueryToken,
        settled: Option<SettledCount>,
    ) -> Result<(), Admission> {
        self.validate(token)?;
        self.enqueue(Command::Count {
            token: token.clone(),
            settled,
        })
    }
    /// The caller owns the captured playback query and anchor. UI query changes
    /// never replace them; missing/live membership is evaluated at execution.
    pub fn try_neighbor(
        &self,
        query: &Query,
        anchor: &Anchor,
        navigation: Navigation,
        request_id: u64,
    ) -> Result<(), Admission> {
        if query.field().is_some() || query.group().is_some() {
            return Err(Admission::StaleQuery);
        }
        if query.search().len() + anchor.sort_key().len() > MAX_QUERY_BYTES {
            return Err(Admission::QueryTooLarge);
        }
        self.enqueue(Command::Neighbor {
            query: query.clone(),
            anchor: anchor.clone(),
            navigation,
            request_id,
            scope: self.control.latest_navigation.load(Ordering::Acquire),
        })
    }
    pub fn try_source(&self, track: TrackId, request_id: u64) -> Result<(), Admission> {
        self.try_source_ordered(track, crate::query::SortColumn::Title, request_id)
    }
    pub fn try_source_ordered(
        &self,
        track: TrackId,
        column: crate::query::SortColumn,
        request_id: u64,
    ) -> Result<(), Admission> {
        self.enqueue(Command::Source {
            column,
            track,
            request_id,
            scope: self.control.latest_navigation.load(Ordering::Acquire),
        })
    }
    #[cfg(test)]
    pub(crate) fn fault_trigger(&self) -> impl Fn(u8) + Send + 'static {
        let control = self.control.clone();
        move |fault| {
            control.fault.store(fault, Ordering::Release);
            control.notify();
        }
    }
    #[cfg(test)]
    pub(crate) fn inject_fault(&self, fault: u8) {
        self.control.fault.store(fault, Ordering::Release);
        self.control.notify();
    }
    /// Sticky failure remains distinguishable after the single terminal event.
    pub fn status(&self) -> WorkerStatus {
        if self.control.failed.load(Ordering::Acquire) {
            WorkerStatus::Failed
        } else if self.control.stopping() {
            WorkerStatus::Stopping
        } else {
            WorkerStatus::Running
        }
    }
    /// Order a short playback-control admission against terminal publication.
    /// The caller must perform setup, I/O and owner joins before this closure.
    pub(crate) fn admit_playback<T>(&self, admit: impl FnOnce() -> T) -> Result<T, WorkerStatus> {
        let terminal = self
            .control
            .terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let status = self.status();
        if terminal.is_some() || status != WorkerStatus::Running {
            return Err(status);
        }
        // terminate holds this same slot lock through failed/stop publication.
        // A completed closure is therefore admitted before that publication.
        let admitted = admit();
        drop(terminal);
        Ok(admitted)
    }
    #[cfg(test)]
    pub(crate) fn failure_reader(&self) -> impl Fn() -> bool + Send + Sync + 'static {
        let control = self.control.clone();
        move || control.failed.load(Ordering::Acquire)
    }
    pub fn database_generation(&self) -> u64 {
        self.control.db_generation.load(Ordering::Acquire)
    }
    /// Request cancellation without joining on the caller's UI thread.
    pub fn request_shutdown(&self) {
        self.control.boundaries.close();
        self.control.stop.store(true, Ordering::Release);
        self.control.imports.cancel();
        self.control.notify();
    }
    fn validate(&self, token: &QueryToken) -> Result<(), Admission> {
        if self.control.stop.load(Ordering::Acquire) {
            return Err(Admission::Closed);
        }
        if token.query.field().is_some() || token.query.group().is_some() {
            return Err(Admission::StaleQuery);
        }
        if token.owner != self.control.identity || self.control.changed(token.generation) {
            return Err(Admission::StaleQuery);
        }
        Ok(())
    }
    fn enqueue(&self, command: Command) -> Result<(), Admission> {
        if self.control.stop.load(Ordering::Acquire) {
            return Err(Admission::Closed);
        }
        self.commands.try_send(command).map_err(|e| match e {
            TrySendError::Full(_) => Admission::QueueFull,
            TrySendError::Disconnected(_) => Admission::Closed,
        })?;
        self.control.notify();
        Ok(())
    }
    /// Drops stale query completions; stale navigation emits NavigationRetired
    /// with its request ID so the caller can retry the frozen query/anchor.
    /// Taking a
    /// current page moves its reservation; Arc clones keep that same slot charged.
    pub(crate) fn try_terminal(&self) -> Option<Arc<str>> {
        if !self.control.failed.load(Ordering::Acquire) {
            return None;
        }
        if self.terminal_delivered.replace(true) {
            return None;
        }
        // The four ordinary results cannot delay the dedicated terminal slot.
        while self.results.try_recv().is_ok() {}
        self.control
            .terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn try_result(&self) -> Option<LibraryResult> {
        if let Some(error) = self.try_terminal() {
            return Some(LibraryResult::Terminated(error));
        }
        if self.control.failed.load(Ordering::Acquire) {
            return None;
        }
        loop {
            let result = match self.results.try_recv() {
                Ok((scope, result)) => {
                    self.control.notify();
                    if self.control.obsolete_navigation(scope, &result) {
                        self.control.discarded.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    self.control.retire_page(scope, result)
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    if !self.control.stopping() {
                        self.control.terminate(&LibraryError::Closed);
                    }
                    // A normal requested shutdown has no operational failure.
                    if self.control.failed.load(Ordering::Acquire) {
                        return self.try_result();
                    }
                    return None;
                }
            };
            if !self.control.changed(result.generation()) {
                let revision = self.control.db_generation.load(Ordering::Acquire);
                if !result.current_database(revision) {
                    self.control.discarded.fetch_add(1, Ordering::Relaxed);
                }
                if let Some(result) = result.current_or_retired(revision) {
                    return Some(result);
                }
            } else {
                self.control.discarded.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    pub fn page_metrics(&self) -> BudgetMetrics {
        self.budget.metrics()
    }
    pub fn metrics(&self) -> WorkerMetrics {
        WorkerMetrics {
            completed_requests: self.control.completed.load(Ordering::Relaxed),
            discarded_requests: self.control.discarded.load(Ordering::Relaxed),
            waiting_for_result: self.control.waiting_for_result.load(Ordering::Acquire),
            open_files: self.vfs_metrics.open_files.load(Ordering::Relaxed),
            factory_filenames: self.vfs_metrics.factory_names.load(Ordering::Relaxed),
            temp_open_attempts: self.vfs_metrics.temp_attempts.load(Ordering::Relaxed),
            denied_paths: self.vfs_metrics.denied_paths.load(Ordering::Relaxed),
            cancelled_sql_queries: self.control.cancelled_sql.load(Ordering::Relaxed),
        }
    }
    pub fn shutdown(mut self) -> Result<(), LibraryError> {
        self.join()
    }
    #[cfg(test)]
    pub(crate) fn exit_gate(&self, importer: bool) -> Arc<crate::playback::device::DeviceTestGate> {
        if importer {
            self.control.importer_exit_gate.clone()
        } else {
            self.control.library_exit_gate.clone()
        }
    }
    #[cfg(test)]
    pub(crate) fn fail_after_exit_barrier(&self) {
        self.control
            .fail_library_exit
            .store(true, Ordering::Release);
    }
    /// Read-only readiness; counters/terminal publication do not substitute for thread exit.
    pub(crate) fn shutdown_ready(&self) -> bool {
        self.owner.as_ref().is_none_or(JoinHandle::is_finished)
            && self.importer.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub(crate) fn finish_shutdown(&mut self) -> Result<(), LibraryError> {
        self.join()
    }
    fn join(&mut self) -> Result<(), LibraryError> {
        self.control.boundaries.close();
        self.control.stop.store(true, Ordering::Release);
        self.control.imports.cancel();
        self.control.notify();
        let importer_result = self.importer.take().map(|importer| importer.join());
        if let Some(owner) = self.owner.take() {
            owner.join().map_err(|_| LibraryError::WorkerPanicked)??;
            if self.control.failed.load(Ordering::Acquire) {
                return Err(LibraryError::Closed);
            }
        }
        if importer_result.is_some_and(|result| result.is_err()) {
            return Err(LibraryError::WorkerPanicked);
        }
        Ok(())
    }
}
impl Drop for LibraryWorker {
    fn drop(&mut self) {
        if let Err(error) = self.join() {
            eprintln!("Library shutdown failed: {error}");
        }
    }
}

fn run(
    db: Database,
    rx: Receiver<Command>,
    tx: SyncSender<(u64, LibraryResult)>,
    imports: Receiver<ImportCommand>,
    control: Arc<Control>,
) -> Result<(), LibraryError> {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_loop(&db, rx, tx.clone(), imports, Arc::clone(&control))
    }))
    .unwrap_or(Err(LibraryError::WorkerPanicked));
    let outcome = match outcome {
        Ok(()) if !control.stopping() => Err(LibraryError::Closed),
        result => result,
    };
    if let Err(error) = &outcome {
        control.terminate(error);
    }
    control.proof.close();
    control.artwork.close();
    control.fields.close();
    control.lyrics.close();
    control.collections.close();
    let closed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| db.close()))
        .unwrap_or(Err(LibraryError::WorkerPanicked));
    if let Err(error) = &closed {
        control.terminate(error);
    }
    #[cfg(test)]
    {
        control.library_exit_gate.pass();
        if control.fail_library_exit.swap(false, Ordering::AcqRel) {
            control.terminate(&LibraryError::WorkerPanicked);
            return Err(LibraryError::WorkerPanicked);
        }
    }
    // Join retains the original failure for final shutdown acknowledgment.
    outcome.and(closed)
}

fn run_loop(
    db: &Database,
    rx: Receiver<Command>,
    tx: SyncSender<(u64, LibraryResult)>,
    imports: Receiver<ImportCommand>,
    control: Arc<Control>,
) -> Result<(), LibraryError> {
    let mut pending: Option<(u64, LibraryResult)> = None;
    let mut page_edges = PageContinuationCache::default();
    // One metadata-only abandonment marker; no synchronous membership sweep.
    db.abandon_membership_draft()?;
    db.abandon_selection_scratch()?;
    db.abandon_playlist_scratch()?;
    let mut collection_state = collections::State::default();
    collection_state.boundaries = Some(control.boundaries.clone());
    let mut collection_yield = false;
    let mut artwork_turn = true;
    let mut lyric_turn = true;
    let mut field_turn = true;
    let mut group_turn = true;
    let mut details_turn = true;
    let mut source_turn = true;
    let mut import_turn = true;
    let mut groups_pending = db.group_population_pending()?;
    loop {
        let command = {
            let mut guard = control.gate.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                #[cfg(test)]
                match control.fault.load(Ordering::Acquire) {
                    2 => {
                        drop(guard);
                        panic!("isolated library worker panic");
                    }
                    3 => {
                        drop(guard);
                        return Ok(());
                    }
                    4 => {
                        drop(guard);
                        return Err(LibraryError::InvalidSchema);
                    }
                    _ => (),
                }
                if control.stop.load(Ordering::Acquire) {
                    drop(guard);
                    return Ok(());
                }
                if let Some((scope, result)) = pending.take() {
                    let result = control.retire_page(scope, result);
                    if control.changed(result.generation())
                        || control.obsolete_navigation(scope, &result)
                    {
                        control.waiting_for_result.store(false, Ordering::Release);
                        control.discarded.fetch_add(1, Ordering::Relaxed);
                    } else {
                        let revision = control.db_generation.load(Ordering::Acquire);
                        if !result.current_database(revision) {
                            control.discarded.fetch_add(1, Ordering::Relaxed);
                        }
                        match result.current_or_retired(revision) {
                            None => control.waiting_for_result.store(false, Ordering::Release),
                            Some(result) => match tx.try_send((scope, result)) {
                                Ok(()) => {
                                    control.waiting_for_result.store(false, Ordering::Release)
                                }
                                Err(TrySendError::Disconnected(_)) => {
                                    drop(guard);
                                    return Ok(());
                                }
                                Err(TrySendError::Full(result)) => {
                                    pending = Some(result);
                                    control.waiting_for_result.store(true, Ordering::Release);
                                }
                            },
                        }
                    }
                }
                if let Some(work) = control.proof.take() {
                    drop(guard);
                    control.proof.queries.fetch_add(1, Ordering::Relaxed);
                    control.active_query.store(0, Ordering::Release);
                    control.active_page.store(0, Ordering::Release);
                    control.active_navigation.store(0, Ordering::Release);
                    let result = db
                        .playback_source_current(work.track, &work.facts)
                        .and_then(|current| {
                            if current {
                                db.revision()
                            } else {
                                Err(LibraryError::InvalidSource)
                            }
                        });
                    match work.reply {
                        playback_authority::ProofReply::Check(reply) => {
                            let _ = reply.send(result);
                        }
                        playback_authority::ProofReply::Capture(reply) => {
                            // Same SQL-owner request: no queued mutation can
                            // interleave proof/revision and the bounded capture.
                            // Ordinary lease checks never materialize metadata.
                            let captured = result.and_then(|database_revision| {
                                db.capture_loudness(work.track, &work.facts)
                                    .map(|loudness| playback_authority::SetupCapture {
                                        database_revision,
                                        loudness,
                                    })
                            });
                            let _ = reply.send(captured);
                        }
                        playback_authority::ProofReply::Register(proof,reply) => {
                            let registered=result.and_then(|_|control.boundaries.register(db,work.track,work.facts,proof));
                            let _=reply.send(registered);
                        }
                    }
                    guard = control.gate.lock().unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                if lyric_turn && let Some(work) = control.lyrics.take() {
                    drop(guard);
                    control.active_query.store(0, Ordering::Release);
                    control.active_page.store(0, Ordering::Release);
                    control.active_navigation.store(0, Ordering::Release);
                    work.execute(db);
                    lyric_turn = false;
                    collection_yield = true;
                    guard = control.gate.lock().unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                if field_turn && let Some(work) = control.fields.take() {
                    drop(guard);
                    control.active_query.store(0, Ordering::Release);
                    control.active_page.store(0, Ordering::Release);
                    control.active_navigation.store(0, Ordering::Release);
                    work.execute(db, &control)?;
                    groups_pending = db.group_population_pending()?;
                    field_turn = false;
                    collection_yield = true;
                    guard = control.gate.lock().unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                // A client polling/requeuing collection steps cannot outrun
                // an already queued Source/Neighbor command. Reserved proofs
                // above still precede this one ordinary-command opportunity.
                if collection_yield && pending.is_none() {
                    collection_yield = false;
                    if let Ok(command) = rx.try_recv() {
                        break command;
                    }
                }
                if group_turn && groups_pending {
                    drop(guard);
                    control.active_query.store(0, Ordering::Release);
                    control.active_page.store(0, Ordering::Release);
                    control.active_navigation.store(0, Ordering::Release);
                    groups_pending = match db.group_population_step(&control.stop) {
                        Ok(complete) => !complete,
                        Err(LibraryError::ImportCancelled)
                            if control.stop.load(Ordering::Acquire) =>
                        {
                            return Ok(());
                        }
                        Err(LibraryError::Sql(rusqlite::Error::SqliteFailure(code, _)))
                            if control.stop.load(Ordering::Acquire)
                                && code.code == rusqlite::ErrorCode::OperationInterrupted =>
                        {
                            return Ok(());
                        }
                        Err(error) => return Err(error),
                    };
                    control
                        .db_generation
                        .store(db.revision()?, Ordering::Release);
                    if !groups_pending {
                        control.imports.publish_maintenance(db.maintenance_view()?);
                    }
                    group_turn = false;
                    collection_yield = true;
                    guard = control.gate.lock().unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                // Alternate artwork and collection service opportunities. One
                // artwork point can neither monopolize SQL nor starve behind a
                // requeued collection continuation. Playback proofs stay first.
                if artwork_turn && let Some(work) = control.artwork.take() {
                    drop(guard);
                    control.active_query.store(0, Ordering::Release);
                    control.active_page.store(0, Ordering::Release);
                    control.active_navigation.store(0, Ordering::Release);
                    #[cfg(test)]
                    control.artwork.step_gate.pass();
                    work.execute(db, &control, &collection_state.selection)?;
                    artwork_turn = false;
                    collection_yield = true;
                    guard = control.gate.lock().unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                // A promptly polled/requeued Details result gets one turn,
                // just like the other reserved presentation lanes above.
                if details_turn && let Some((request_id, request)) = control.details.take() {
                    drop(guard);
                    let (track, result) = match request {
                        metadata::DetailsRequest::Canonical { track, admission } => (
                            Some(track),
                            db.canonical_metadata(track).and_then(|page| {
                                page.map(|mut page| {match db.information(track,admission) {Ok(info)=>page.information=Some(Arc::new(info)),Err(error)=>page.information_error=Some(crate::library_fields::projection::cell_text(&error.to_string(),512))} Ok(page)}).transpose()
                            })
                                .map(metadata::DetailsResponse::Canonical),
                        ),
                        metadata::DetailsRequest::Track {
                            admission,
                            track,
                            after,
                            expected,
                            source,
                        } => (
                            Some(track),
                            db.information_source_current(track,source.as_deref()).and_then(|current| {
                                if current { db.metadata_details_admitted(track, after, expected, admission) } else {Ok(None)}
                            })
                                .map(|page| match page {
                                    Some(page) if page.retired => {
                                        metadata::DetailsResponse::Retired
                                    }
                                    Some(page) => metadata::DetailsResponse::Page(page),
                                    None => metadata::DetailsResponse::Unavailable,
                                }),
                        ),
                        metadata::DetailsRequest::Summary => (
                            None,
                            db.metadata_summary()
                                .map(metadata::DetailsResponse::Summary),
                        ),
                    };
                    control.details.finish(metadata::MetadataDetailsResult {
                        request_id,
                        track,
                        db_generation: db.revision()?,
                        result,
                    });
                    details_turn = false;
                    collection_yield = true;
                    #[cfg(test)]
                    scheduling_tests::after_service(control.identity, scheduling_tests::Lane::Details);
                    guard = control.gate.lock().unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                // Source maintenance has one reserved request/result and is
                // serviced even while ordinary UI results are backpressured.
                if source_turn && let Some((request_id, request)) = control.sources.take() {
                    drop(guard);
                    let maintenance = matches!(request, sources::SourceRequest::Remove { .. });
                    #[cfg(test)]
                    control.active_source_removal.store(maintenance, Ordering::Release);
                    let result = match request {
                        sources::SourceRequest::Membership(track) => {
                            db.source_membership(track).map(SourceResponse::Membership)
                        }
                        sources::SourceRequest::Catalog(anchor) => {
                            db.source_catalog().and_then(|c| {
                                Ok(SourceResponse::Catalog(
                                    c,
                                    anchor.map(|id| db.source_anchor(id)).transpose()?.flatten(),
                                    db.source_data_counter().load(Ordering::Acquire),
                                ))
                            })
                        }
                        sources::SourceRequest::Window(request) => {
                            db.source_window(request).map(SourceResponse::Window)
                        }
                        sources::SourceRequest::List { after_id } => {
                            db.list_sources(after_id).map(SourceResponse::Page)
                        }
                        sources::SourceRequest::Remove {
                            id,
                            watched,
                            catalog,
                        } => {
                            if catalog.is_some_and(|c| db.source_catalog().ok() != Some(c)) {
                                Err(LibraryError::InvalidSource)
                            } else {
                                control.boundaries.source_removal(db,id)
                                    .and_then(|()|db.remove_source(id, watched)).map(SourceResponse::Removed)
                            }
                        }
                    };
                    #[cfg(test)]
                    control.active_source_removal.store(false, Ordering::Release);
                    if matches!(&result, Err(LibraryError::RuntimeCleanup { .. })) {
                        let error = result.unwrap_err();
                        control.terminate(&error);
                        return Err(error);
                    }
                    // Revision publication precedes release of maintenance and
                    // result visibility. Old Source/Neighbor results then retire.
                    control
                        .db_generation
                        .store(db.revision()?, Ordering::Release);
                    if maintenance {
                        control.imports.abandon();
                    }
                    control.sources.finish(SourceResult { request_id, result });
                    source_turn = false;
                    collection_yield = true;
                    #[cfg(test)]
                    scheduling_tests::after_service(control.identity, scheduling_tests::Lane::Sources);
                    guard = control.gate.lock().unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                // Import replies have their own one-owner mailbox. A full UI
                // result queue never blocks the scanner's database round-trip.
                // One original scanner round-trip per service round. A promptly
                // queued successor must reach collection service and the shared
                // turn reset before it can bypass later Details/source reads.
                if import_turn && let Ok(message) = imports.try_recv() {
                    drop(guard);
                    control
                        .active_import
                        .store(message.cancellation_sensitive(), Ordering::Release);
                    control.active_query.store(0, Ordering::Release);
                    control.active_page.store(0, Ordering::Release);
                    control.active_navigation.store(0, Ordering::Release);
                    #[cfg(test)]
                    match control.fault.load(Ordering::Acquire) {
                        6 => db.refuse_runtime_cleanup(false),
                        7 => db.refuse_runtime_cleanup(true),
                        _ => (),
                    }
                    let reply = message.execute_with_boundary(db, &control.imports, &control.boundaries);
                    control.active_import.store(false, Ordering::Release);
                    // Uncertain cleanup is terminal before any revision read,
                    // reply publication or subsequent database command.
                    let reply = match reply.checked_cleanup() {
                        Ok(reply) => reply,
                        Err(error) => {
                            control.terminate(&error);
                            return Err(error);
                        }
                    };
                    #[cfg(test)]
                    if control.fault.load(Ordering::Acquire) == 5 && reply.revision_required() {
                        crate::database::tests::r6_remove_revision_table(db);
                    }
                    let revision = if reply.revision_required() {
                        db.revision()?
                    } else {
                        // The sole owner has performed no mutation since this
                        // committed revision was established. Cleanup errors
                        // were checked above, before using this scalar.
                        control.db_generation.load(Ordering::Acquire)
                    };
                    groups_pending = db.group_population_pending()?;
                    reply.deliver(&control.db_generation, revision);
                    import_turn = false;
                    #[cfg(test)]
                    scheduling_tests::after_service(control.identity, scheduling_tests::Lane::Import);
                    guard = control.gate.lock().unwrap_or_else(|e| e.into_inner());
                    if pending.is_none()
                        && let Ok(command) = rx.try_recv()
                    {
                        break command;
                    }
                    // A new import message may have arrived while executing
                    // the previous one. Recheck under the gate before waiting.
                    continue;
                }
                if let Some(work) = control.collections.take() {
                    drop(guard);
                    #[cfg(test)]
                    control
                        .collections
                        .ordinary_at_step
                        .store(control.completed.load(Ordering::Acquire), Ordering::Release);
                    let reply = collection_state
                        .execute(db, control.identity, work)
                        .checked_cleanup()?;
                    #[cfg(test)]
                    control.collections.step_gate.pass();
                    control.collections.finish(reply);
                    #[cfg(test)]
                    scheduling_tests::after_service(control.identity, scheduling_tests::Lane::Collection);
                    artwork_turn = true;
                    lyric_turn = true;
                    field_turn = true;
                    group_turn = true;
                    details_turn = true;
                    source_turn = true;
                    import_turn = true;
                    collection_yield = true;
                    guard = control.gate.lock().unwrap_or_else(|e| e.into_inner());
                    // Always return through the reserved playback mailbox after
                    // one prepare/publish/reclaim step, even with a full UI queue.
                    continue;
                }
                // No collection step was ready. Rearm every spent lane in one
                // round: rearming an upper hot lane alone could otherwise keep
                // a lower spent lane from ever reaching its reset. Continue
                // without parking so existing queued work needs no extra wake.
                if !group_turn || !field_turn || !lyric_turn || !artwork_turn
                    || !details_turn || !source_turn || !import_turn
                {
                    group_turn = true;
                    field_turn = true;
                    lyric_turn = true;
                    artwork_turn = true;
                    details_turn = true;
                    source_turn = true;
                    import_turn = true;
                    continue;
                }
                if pending.is_some() {
                    guard = control.wake.wait(guard).unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                match rx.try_recv() {
                    Ok(command) => break command,
                    Err(TryRecvError::Disconnected) => {
                        drop(guard);
                        return Ok(());
                    }
                    Err(TryRecvError::Empty) => {
                        guard = control.wake.wait(guard).unwrap_or_else(|e| e.into_inner())
                    }
                }
            }
        };
        let generation = command.generation();
        let scope = command.scope();
        let navigation_scope = command.navigation_scope();
        if control.changed(generation) || control.navigation_changed(navigation_scope) {
            control.discarded.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let page_scope = if navigation_scope == 0 { scope } else { 0 };
        control.active_query.store(generation, Ordering::Release);
        control.active_page.store(page_scope, Ordering::Release);
        control
            .active_navigation
            .store(navigation_scope, Ordering::Release);
        let (request_id, page_offset, result) = match command {
            Command::Source {
                column,
                track,
                request_id,
                ..
            } => (
                Some(request_id),
                None,
                db.source_ordered(track, column).map(QueryOutput::Source),
            ),
            Command::Page {
                token,
                offset,
                builder,
                scope,
            } => (
                None,
                Some(offset),
                if control.page_changed(scope) {
                    Ok(QueryOutput::PageRetired)
                } else {
                    let stamp = PageStamp {
                        query_generation: token.generation,
                        db_generation: control.db_generation.load(Ordering::Acquire),
                    };
                    let seed = page_edges.adjacent(stamp, offset);
                    db.materialize_page_continuing(&token.query, offset, builder, stamp, seed)
                        .map(QueryOutput::Page)
                },
            ),
            Command::Count { token, settled } => (
                None,
                None,
                if let Some(settled) = settled {
                    Ok(QueryOutput::CountReuse {
                        query: token.query,
                        settled,
                    })
                } else {
                    fresh_count(db, &token.query, &control).map(QueryOutput::Count)
                },
            ),
            Command::Neighbor {
                query,
                anchor,
                navigation,
                request_id,
                ..
            } => (
                Some(request_id),
                None,
                db.neighbor(&query, &anchor, navigation)
                    .map(QueryOutput::Neighbor),
            ),
        };
        // Every operation has retired its statements. Cancellation scopes must
        // not interrupt the authoritative revision read or retirement stamping.
        control.active_query.store(0, Ordering::Release);
        control.active_page.store(0, Ordering::Release);
        control.active_navigation.store(0, Ordering::Release);
        if matches!(&result,Err(LibraryError::Sql(rusqlite::Error::SqliteFailure(code,_))) if code.code==rusqlite::ErrorCode::OperationInterrupted)
        {
            control.cancelled_sql.fetch_add(1, Ordering::Relaxed);
        }
        if control.changed(generation) || control.navigation_changed(navigation_scope) {
            control.discarded.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        control.completed.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        if control.fault.swap(0, Ordering::AcqRel) == 1 {
            crate::database::tests::r6_remove_revision_table(db);
        }
        let mut db_generation = db.revision()?;
        let result = match result {
            Ok(QueryOutput::CountReuse { query, settled })
                if settled.db_generation != db_generation =>
            {
                // A stale offer is not proof. Recount, retire its statement and
                // establish the resulting authoritative revision separately.
                control.active_query.store(generation, Ordering::Release);
                let result = fresh_count(db, &query, &control).map(QueryOutput::Count);
                control.active_query.store(0, Ordering::Release);
                if matches!(&result,Err(LibraryError::Sql(rusqlite::Error::SqliteFailure(code,_))) if code.code==rusqlite::ErrorCode::OperationInterrupted)
                {
                    control.cancelled_sql.fetch_add(1, Ordering::Relaxed);
                }
                if control.changed(generation) {
                    control.discarded.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                db_generation = db.revision()?;
                result
            }
            result => result,
        };
        let stamp = PageStamp {
            query_generation: generation,
            db_generation,
        };
        let result = match result {
            Ok(QueryOutput::Page(builder)) => {
                let page = builder.finish_at(stamp, page_offset.unwrap());
                if !control.changed(generation)
                    && !control.page_changed(scope)
                    && db_generation == control.db_generation.load(Ordering::Acquire)
                {
                    page_edges.remember(&page);
                }
                LibraryResult::Page(page)
            }
            Ok(QueryOutput::PageRetired) => LibraryResult::PageRetired {
                stamp,
                offset: page_offset.unwrap(),
                scope,
            },
            Ok(QueryOutput::Count(count)) => LibraryResult::Count {
                query_generation: generation,
                db_generation,
                count,
            },
            Ok(QueryOutput::CountReuse { settled, .. }) => LibraryResult::Count {
                query_generation: generation,
                db_generation,
                count: settled.count,
            },
            Ok(QueryOutput::Source(source)) => LibraryResult::Source {
                request_id: request_id.unwrap(),
                db_generation,
                source,
            },
            Ok(QueryOutput::Neighbor(anchor)) => LibraryResult::Neighbor {
                request_id: request_id.unwrap(),
                db_generation,
                anchor,
            },
            Err(error) => match page_offset {
                Some(offset) => LibraryResult::PageFailure {
                    stamp,
                    offset,
                    error,
                },
                None => LibraryResult::Failure {
                    query_generation: generation,
                    db_generation,
                    request_id,
                    error,
                },
            },
        };
        pending = Some((scope, control.retire_page(scope, result)));
        #[cfg(test)]
        scheduling_tests::after_service(control.identity, scheduling_tests::Lane::Ordinary);
    }
}

#[cfg(test)]
mod navigation_revision_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../dev/tests/worker_scheduling.rs"]
mod scheduling_tests;

#[cfg(test)]
#[path = "../dev/tests/worker_import_fairness.rs"]
mod import_fairness_tests;

/// One previously published scalar. The application verifies filter identity;
/// the database owner verifies the actual revision again before using it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SettledCount {
    pub(crate) db_generation: u64,
    pub(crate) count: u64,
}
// Bounded local rank proofs, not a second rich-page cache or shared UI state.
// Query/sort/filter/revision changes invalidate before reuse. Viewport scopes
// still fence jobs/results, while an unchanged query may reuse old page edges.
#[derive(Default)]
struct PageContinuationCache {
    entries: [Option<crate::database::PageEdges>; 2],
}
impl PageContinuationCache {
    fn adjacent(&mut self, stamp: PageStamp, offset: u64) -> Option<crate::database::PageEdges> {
        for slot in &mut self.entries {
            if slot.is_some_and(|edge| edge.stamp() != stamp) {
                *slot = None;
            }
        }
        self.entries
            .iter()
            .flatten()
            .copied()
            .find(|edge| edge.adjacent(stamp, offset).is_some())
    }
    fn remember(&mut self, page: &Page) {
        let Some(edge) = crate::database::PageEdges::from_page(page) else {
            return;
        };
        // Prefer the latest descriptor, retaining one different adjacent page.
        let previous = self
            .entries
            .iter()
            .flatten()
            .copied()
            .find(|old| old.stamp() == edge.stamp() && old.offset() != edge.offset());
        self.entries = [Some(edge), previous];
    }
}

// These bounded values have no publication stamp until their statements retire.
enum QueryOutput {
    Page(PageBuilder),
    PageRetired,
    Count(u64),
    CountReuse { query: Query, settled: SettledCount },
    Source(Option<LibrarySource>),
    Neighbor(Option<Anchor>),
}
fn fresh_count(db: &Database, query: &Query, _control: &Control) -> Result<u64, LibraryError> {
    #[cfg(test)]
    {
        _control
            .count_sql_executions
            .fetch_add(1, Ordering::Relaxed);
        _control.count_active.store(true, Ordering::Release);
    }
    let result = db.count(query);
    #[cfg(test)]
    _control.count_active.store(false, Ordering::Release);
    result
}

#[cfg(test)]
#[derive(Clone)]
pub(crate) struct CountTestControl(Arc<Control>);
#[cfg(test)]
impl CountTestControl {
    pub(crate) fn revision_executions(&self) -> u64 {
        self.0.revision_queries.load(Ordering::Acquire)
    }
    pub(crate) fn navigation_scope(&self) -> u64 {
        self.0.latest_navigation.load(Ordering::Acquire)
    }
    pub(crate) fn executions(&self) -> u64 {
        self.0.count_sql_executions.load(Ordering::Acquire)
    }
    pub(crate) fn hold_sql(&self, hold: bool) {
        self.hold_operation(SqlProgressHold::Display, hold);
    }
    pub(crate) fn hold_import_sql(&self, hold: bool) {
        self.hold_operation(SqlProgressHold::Import, hold);
    }
    pub(crate) fn hold_source_removal_sql(&self, hold: bool) {
        self.hold_operation(SqlProgressHold::SourceRemoval, hold);
    }
    fn hold_operation(&self, target: SqlProgressHold, hold: bool) {
        let target = if hold { target } else { SqlProgressHold::None };
        self.0.hold_progress.store(target as u8, Ordering::Release);
        let _guard = self.0.gate.lock().unwrap();
        self.0.wake.notify_all();
    }
    pub(crate) fn sql_held(&self) -> bool {
        self.0.holding_progress.load(Ordering::Acquire)
    }
    pub(crate) fn fail_count(&self, fail: bool) {
        self.0.fail_count_sql.store(fail, Ordering::Release);
        let _guard = self.0.gate.lock().unwrap();
        self.0.wake.notify_all();
    }
}
#[cfg(test)]
impl LibraryWorker {
    pub(crate) fn count_test_control(&self) -> CountTestControl {
        CountTestControl(self.control.clone())
    }
    pub(crate) fn import_test_owners(&self) -> (Arc<Control>, Arc<ImportControl>) {
        (self.control.clone(), self.control.imports.clone())
    }
}

#[cfg(test)]
#[path = "../dev/tests/adjacent_page_worker.rs"]
mod adjacent_page_tests;

#[cfg(test)]
#[path = "../dev/tests/startup_handshake_errors.rs"]
mod startup_handshake_error_tests;

#[cfg(test)]
#[path = "../dev/tests/playback_loudness_capture.rs"]
mod loudness_capture_tests;
