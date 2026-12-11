use crate::{
    ownership::InstallationGuard,
    page::{Page, PageBuilder, PageStamp},
    query::{Anchor, Direction, Navigation, Query, TrackId},
    sqlite_vfs::LocalVfs,
    storage::AppPaths,
    worker::LibraryError,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, limits::Limit, params, types::ValueRef};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    marker::PhantomData,
    rc::Rc,
    sync::Arc,
};
#[cfg(all(test, windows))]
#[path = "../dev/tests/performance_round3.rs"]
mod performance_round3;
#[cfg(all(test, windows))]
mod source_tests;

const APPLICATION_ID: i64 = 0x4b504831;
const SCHEMA_VERSION: i64 = 15;
mod collection_actions;
mod collection_capture;
mod collection_order;
pub(crate) mod collection_selection;
pub(crate) mod field_groups;
mod information;
pub(crate) mod fields;
mod group_population;
pub(crate) mod group_selection;
pub(crate) mod library_maintenance;
mod playlist_order;
mod playlist_selection;
mod table_projection;
mod thumbnail_fill;
// Stage 1 exposes the store seam before the later worker integration uses it.
#[allow(dead_code)]
pub(crate) mod collections;
pub(crate) mod metadata;
pub(crate) mod technical;

// Explicit M1a startup admission limits, not product RAM/scale promises.
pub(crate) const MAX_STARTUP_DATABASE_BYTES: u64 = 768 * 1024 * 1024;
const MAX_STARTUP_DATABASE_PAGES: u32 = 196_608;
// Physical WAL capacity includes two maximum database images and frame headers.
pub(crate) const MAX_WAL_BYTES: u64 =
    2 * (MAX_STARTUP_DATABASE_BYTES + 24 * MAX_STARTUP_DATABASE_PAGES as u64) + 32;
const MAX_STARTUP_PROGRESS_CALLBACKS: usize = 500_000;
pub(crate) mod startup;
use startup::StartupControl;
const FILTERED_COUNT_SQL: &str = "SELECT count(*) FROM tracks INDEXED BY tracks_visible_sort WHERE missing=0 AND instr(search_key,?1)>0";

// Fields are private and the Rc marker prevents moving a connection/VFS out of
// its owning worker. Database closes the connection before unregistering its VFS.
pub(crate) struct Database {
    connection: Option<Connection>,
    vfs: Option<LocalVfs>,
    paths: AppPaths,
    installation: Option<Arc<InstallationGuard>>,
    startup: Option<Arc<StartupControl>>,
    collection_pins: std::cell::RefCell<collections::Pins>,
    source_membership: Arc<std::sync::atomic::AtomicU64>,
    source_data: Arc<std::sync::atomic::AtomicU64>,
    source_incarnation: u64,
    #[cfg(test)]
    revision_queries: Arc<std::sync::atomic::AtomicU64>,
    _owner: PhantomData<Rc<()>>,
}

// Two worker-local descriptors retain no Page Arc, strings or sort keys.
// The conservative threshold is selected from bounded VM evidence, not a
// universal cost guarantee. Arbitrary offsets/jumps continue to use OFFSET.
pub(crate) const PAGE_CONTINUATION_MIN_OFFSET: u64 = 512;
#[derive(Clone, Copy, Debug)]
pub(crate) struct PageEdges {
    stamp: PageStamp,
    offset: u64,
    rows: usize,
    first: TrackId,
    last: TrackId,
}
impl PageEdges {
    pub(crate) fn from_page(page: &Page) -> Option<Self> {
        if !page
            .offset()
            .is_multiple_of(crate::page::MAX_PAGE_ROWS as u64)
        {
            return None;
        }
        Some(Self {
            stamp: page.stamp(),
            offset: page.offset(),
            rows: page.rows().len(),
            first: page.rows().first()?.id(),
            last: page.rows().last()?.id(),
        })
    }
    pub(crate) fn stamp(self) -> PageStamp {
        self.stamp
    }
    pub(crate) fn offset(self) -> u64 {
        self.offset
    }
    pub(crate) fn adjacent(self, stamp: PageStamp, target: u64) -> Option<Navigation> {
        let size = crate::page::MAX_PAGE_ROWS as u64;
        if self.stamp != stamp
            || target < PAGE_CONTINUATION_MIN_OFFSET
            || !target.is_multiple_of(size)
        {
            return None;
        }
        if self.rows == crate::page::MAX_PAGE_ROWS && self.offset.checked_add(size) == Some(target)
        {
            Some(Navigation::Next)
        } else if self.rows > 0 && target.checked_add(size) == Some(self.offset) {
            Some(Navigation::Previous)
        } else {
            None
        }
    }
    fn endpoint(self, navigation: Navigation) -> TrackId {
        if navigation == Navigation::Next {
            self.last
        } else {
            self.first
        }
    }
}

impl Database {
    #[cfg(test)]
    pub fn open(paths: AppPaths) -> Result<Self, LibraryError> {
        let installation = Arc::new(InstallationGuard::acquire(&paths)?);
        Self::open_owned(paths, installation)
    }
    #[cfg(test)]
    pub(crate) fn open_owned(
        paths: AppPaths,
        installation: Arc<InstallationGuard>,
    ) -> Result<Self, LibraryError> {
        Self::open_owned_cancellable(
            paths,
            installation,
            StartupControl::new(Arc::new(std::sync::atomic::AtomicBool::new(false))),
        )
    }
    pub(crate) fn open_owned_cancellable(
        paths: AppPaths,
        installation: Arc<InstallationGuard>,
        startup: Arc<StartupControl>,
    ) -> Result<Self, LibraryError> {
        startup.phase("before-paths")?;
        if !installation.covers(&paths) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Installation ownership does not cover these paths",
            )
            .into());
        }
        paths.ensure_directories()?;
        paths.validate_data_path(paths.database_path())?;
        // Refuse incompatible/malformed settings before even compatible SQLite
        // recovery may touch a DB or its companions. Absence alone is permitted.
        crate::settings::read_settings_owned(&paths, &installation)?;
        recovery::recover_if_needed_cancellable(&paths, &installation, &startup)?;
        startup.phase("before-admission")?;
        let existing = preflight(&paths)?;
        // A clean WAL header still needs native side-file setup in writable
        // SQLite. Preserve the former immutable full validation followed by
        // full validation on the retained writable owner for this rare path.
        let clean_wal = if existing {
            let mut file = File::open(paths.database_path())?;
            file.seek(SeekFrom::Start(18))?;
            let mut modes = [0; 2];
            file.read_exact(&mut modes)?;
            modes == [2, 2]
        } else {
            false
        };
        if clean_wal {
            let readonly =
                Self::connect_startup(&paths, OpenFlags::SQLITE_OPEN_READ_ONLY, startup.clone())?;
            readonly.configure_runtime()?;
            readonly.validate_schema()?;
            readonly.close()?;
            startup.check()?;
        }
        let mut db = Self::connect_startup(
            &paths,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
            startup.clone(),
        )?;
        db.installation = Some(installation);
        if clean_wal {
            db.vfs.as_ref().unwrap().admit();
        }
        db.configure_runtime()?;
        if db.c().is_readonly("main")? {
            return Err(LibraryError::ReadOnlyStorage);
        }
        // The VFS forbids persistent writes/truncation/side-file creation/deletion.
        // In DELETE mode one EXCLUSIVE native transaction pins the image across
        // admission reads and into initialization: there is no reopen gap.
        if existing {
            db.c().execute_batch("BEGIN EXCLUSIVE")?;
        }
        let validation = (|| {
            startup.phase("admission")?;
            if existing {
                db.validate_schema()?;
            } else {
                let version: i64 = db
                    .c()
                    .pragma_query_value(None, "user_version", |r| r.get(0))?;
                let id: i64 = db
                    .c()
                    .pragma_query_value(None, "application_id", |r| r.get(0))?;
                let objects: i64 =
                    db.c()
                        .query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
                if version != 0
                    || id != 0
                    || objects != 0
                    || std::fs::metadata(paths.database_path())?.len() != 0
                {
                    return Err(LibraryError::InvalidSchema);
                }
            }
            Ok(())
        })();
        if let Err(error) = validation {
            return Err(db.reject_startup_validation(error, &startup));
        }
        startup.check()?;
        if existing {
            db.c().execute_batch("COMMIT")?;
        }
        db.vfs.as_ref().unwrap().admit();
        db.initialize()?;
        startup.phase("ready")?;
        Ok(db)
    }
    fn reject_startup_validation(
        &self,
        error: LibraryError,
        startup: &StartupControl,
    ) -> LibraryError {
        startup.begin_cleanup();
        if !self.c().is_autocommit()
            && let Err(cleanup) = self.c().execute_batch("ROLLBACK")
        {
            return LibraryError::startup_cleanup(Some(error), cleanup);
        }
        error.normalize_startup_cancellation(
            startup.cancelled.load(std::sync::atomic::Ordering::Acquire),
        )
    }
    fn connect_startup(
        paths: &AppPaths,
        flags: OpenFlags,
        startup: Arc<StartupControl>,
    ) -> Result<Self, LibraryError> {
        let mut db = Self::connect_inner(paths, flags, Some(startup.clone()))?;
        startup.install(db.c());
        db.startup = Some(startup);
        Ok(db)
    }
    #[cfg(test)]
    fn connect(paths: &AppPaths, flags: OpenFlags) -> Result<Self, LibraryError> {
        Self::connect_inner(paths, flags, None)
    }
    fn connect_inner(
        paths: &AppPaths,
        flags: OpenFlags,
        startup: Option<Arc<StartupControl>>,
    ) -> Result<Self, LibraryError> {
        paths.validate_sqlite_artifacts()?;
        let vfs = match startup {
            Some(control) => LocalVfs::register_startup(paths.clone(), control)?,
            None => LocalVfs::register(paths.clone())?,
        };
        // READONLY alone can create WAL/SHM on a clean WAL-mode database. This
        // immutable session follows coordinated recovery and companion checks;
        // it never performs recovery or creates side files.
        let read_uri;
        let (path, flags) = if flags.contains(OpenFlags::SQLITE_OPEN_READ_ONLY) {
            read_uri = immutable_uri(paths.database_path())?;
            (
                std::path::Path::new(&read_uri),
                flags | OpenFlags::SQLITE_OPEN_URI,
            )
        } else {
            (paths.database_path(), flags)
        };
        let c = Connection::open_with_flags_and_vfs(
            path,
            flags | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            vfs.name(),
        )?;
        if !flags.contains(OpenFlags::SQLITE_OPEN_READ_ONLY) {
            // Recovery never trusts the on-disk SHM cache. Exclusive SQLite
            // locking uses a private WAL index and reconstructs it from WAL.
            c.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
        }
        static NEXT_SOURCE_INCARCATION: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(1);
        let source_membership = Arc::new(std::sync::atomic::AtomicU64::new(1));
        let membership = source_membership.clone();
        let source_data = Arc::new(std::sync::atomic::AtomicU64::new(1));
        let data = source_data.clone();
        c.update_hook(Some(
            move |action: rusqlite::hooks::Action, _db: &str, table: &str, _id: i64| {
                let membership_changed = matches!(
                    action,
                    rusqlite::hooks::Action::SQLITE_INSERT
                        | rusqlite::hooks::Action::SQLITE_DELETE
                );
                // Source rows display membership counts, not the private path,
                // scan or pending-absence bookkeeping changed by UPDATEs.
                // INSERT/DELETE still invalidate conservatively on rollback.
                if table == "sources" || (table == "source_memberships" && membership_changed) {
                    data.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                }
                if table == "sources" && membership_changed {
                    membership.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                }
            },
        ));
        Ok(Self {
            source_membership,
            source_data,
            source_incarnation: NEXT_SOURCE_INCARCATION
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel),
            connection: Some(c),
            vfs: Some(vfs),
            paths: paths.clone(),
            installation: None,
            startup: None,
            collection_pins: std::cell::RefCell::default(),
            #[cfg(test)]
            revision_queries: Arc::default(),
            _owner: PhantomData,
        })
    }
    fn c(&self) -> &Connection {
        self.connection.as_ref().unwrap()
    }
    pub fn vfs_metrics(&self) -> Arc<crate::sqlite_vfs::VfsMetrics> {
        self.vfs.as_ref().unwrap().metrics()
    }
    fn configure_runtime(&self) -> Result<(), LibraryError> {
        let c = self.c();
        // Runtime-only controls precede schema reads and any write pragma.
        c.busy_timeout(std::time::Duration::ZERO)?;
        c.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
        c.set_limit(Limit::SQLITE_LIMIT_WORKER_THREADS, 0)?;
        c.set_limit(Limit::SQLITE_LIMIT_LENGTH, 256 * 1024)?;
        c.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, 16 * 1024)?;
        c.execute_batch("PRAGMA cache_size=-2048; PRAGMA mmap_size=0; PRAGMA temp_store=FILE; PRAGMA temp.cache_size=-64; PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON;")?;
        sort_keys::register(c)?;
        Ok(())
    }
    fn initialize(&mut self) -> Result<(), LibraryError> {
        let c = self.c();
        let version: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let id: i64 = c.pragma_query_value(None, "application_id", |r| r.get(0))?;
        if version == 0 && id == 0 {
            let objects: i64 =
                c.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
            if objects != 0 {
                return Err(LibraryError::InvalidSchema);
            }
            create_schema_cancellable(c, self.startup.as_ref())?;
        } else if version != SCHEMA_VERSION || id != APPLICATION_ID {
            // Do not run write pragmas against foreign/future data.
            return Err(LibraryError::InvalidSchema);
        }
        // This same exclusively retained connection passed protected admission.
        if let Some(startup) = &self.startup {
            startup.phase("initialize")?;
        }
        let page_size: u64 = c.pragma_query_value(None, "page_size", |r| r.get(0))?;
        let page_limit =
            u64::from(MAX_STARTUP_DATABASE_PAGES).min(MAX_STARTUP_DATABASE_BYTES / page_size);
        let actual: u64 =
            c.pragma_update_and_check(None, "max_page_count", page_limit, |r| r.get(0))?;
        if actual != page_limit {
            return Err(LibraryError::ValidationLimit);
        }
        // One owning connection has no concurrent-reader need for WAL. DELETE
        // avoids WAL reset/stale-tail ambiguity and bounds crash residue by the
        // database image. Existing admitted WALs are checkpointed by recovery.
        c.execute_batch(
            "PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; PRAGMA journal_size_limit=0;",
        )?;
        self.runtime_transaction(|tx| {
            tx.execute("UPDATE metadata_job SET status=4 WHERE status=0", [])?;
            tx.execute("UPDATE field_group_population SET after_track=0,complete=0 WHERE EXISTS(SELECT 1 FROM library_maintenance WHERE status=0)",[])?;
            tx.execute("UPDATE library_maintenance SET status=4 WHERE status=0", [])?;
            Ok(())
        })?;
        Ok(())
    }
    fn validate_schema_layout(&self) -> Result<i64, LibraryError> {
        let c = self.c();
        let version: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let id: i64 = c.pragma_query_value(None, "application_id", |r| r.get(0))?;
        if version != SCHEMA_VERSION || id != APPLICATION_ID {
            return Err(LibraryError::InvalidSchema);
        }
        // This pre-release format accepts exactly its original canonical DDL,
        // including all CHECK/STRICT/keys/collations and implicit objects. SQL
        // values are borrowed, so altered large names/DDL are not Rust copies.
        // Equivalent hand-edited layouts and additional objects are rejected;
        // no repair or released-format migration is inferred from matching IDs.
        let objects = &SCHEMA_OBJECTS;
        let mut seen = [false; SCHEMA_OBJECTS.len()];
        let mut roots = [0u32; SCHEMA_OBJECTS.len()];
        let (mut file, layout) = DatabaseLayout::read(&self.paths)?;
        let mut statement =
            c.prepare("SELECT type,name,tbl_name,sql,rootpage FROM sqlite_schema")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let values = [
                row.get_ref(0)?,
                row.get_ref(1)?,
                row.get_ref(2)?,
                row.get_ref(3)?,
            ];
            let Some(index) = objects.iter().position(|object| {
                values[0] == ValueRef::Text(object.kind.as_bytes())
                    && values[1] == ValueRef::Text(object.name.as_bytes())
                    && values[2] == ValueRef::Text(object.table.as_bytes())
                    && values[3]
                        == object
                            .sql
                            .map(|sql| {
                                if object.name == "tracks" && version >= 3 {
                                    INDEXED_TRACKS_SQL
                                } else {
                                    sql
                                }
                            })
                            .map_or(ValueRef::Null, |s| ValueRef::Text(s.as_bytes()))
            }) else {
                return Err(LibraryError::InvalidSchema);
            };
            if std::mem::replace(&mut seen[index], true) {
                return Err(LibraryError::InvalidSchema);
            }
            let root: i64 = row.get(4)?;
            let root = u32::try_from(root).map_err(|_| LibraryError::InvalidSchema)?;
            if objects[index].kind == "trigger" {
                if root != 0 {
                    return Err(LibraryError::InvalidSchema);
                }
                continue;
            }
            if root < 2 || root > layout.page_count || roots.contains(&root) {
                return Err(LibraryError::InvalidSchema);
            }
            file.seek(SeekFrom::Start(u64::from(root - 1) * layout.page_size))?;
            let mut kind = [0u8; 1];
            file.read_exact(&mut kind)?;
            let expected = match objects[index].kind {
                "table" => matches!(kind[0], 0x05 | 0x0d),
                "index" => matches!(kind[0], 0x02 | 0x0a),
                _ => false,
            };
            if !expected {
                return Err(LibraryError::InvalidSchema);
            }
            roots[index] = root;
        }
        if seen[..objects.len()].iter().any(|seen| !seen) {
            return Err(LibraryError::InvalidSchema);
        }
        drop(rows);
        drop(statement);
        // At most two rows establish the exact singleton without materializing
        // a whole table or trusting query_row's first-row-only behavior.
        let mut statement = c.prepare("SELECT singleton,revision FROM library_state LIMIT 2")?;
        let mut rows = statement.query([])?;
        let Some(row) = rows.next()? else {
            return Err(LibraryError::InvalidSchema);
        };
        if row.get_ref(0)? != ValueRef::Integer(1)
            || !matches!(row.get_ref(1)?, ValueRef::Integer(revision) if revision >= 0)
            || rows.next()?.is_some()
        {
            return Err(LibraryError::InvalidSchema);
        }
        Ok(version)
    }
    fn validate_schema(&self) -> Result<(), LibraryError> {
        let version = self.validate_schema_layout()?;
        let c = self.c();
        // Root identity alone does not prove child/free-list/record/index
        // structure. Full integrity_check includes index/table correspondence,
        // unlike quick_check. It is admission, never repair or crash recovery.
        self.check_integrity_with_budget(MAX_STARTUP_PROGRESS_CALLBACKS)?;
        // Native integrity_check does not establish foreign-key consistency.
        let mut foreign_keys = c.prepare("PRAGMA main.foreign_key_check")?;
        if foreign_keys.query([])?.next()?.is_some() {
            return Err(LibraryError::InvalidSchema);
        }
        // SQLite's integrity checker does not replace application invariants:
        // INTEGER PRIMARY KEY aliases can conceal physically swapped records.
        if version >= 3 && c.query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE date_sort_key<>kouphonic_key(coalesce((SELECT date FROM track_dates WHERE track_id=tracks.id),'')))", [], |r| r.get::<_, bool>(0))? {
            return Err(LibraryError::InvalidSchema);
        }
        self.validate_field_registry()?;
        self.validate_field_snapshots()?;
        self.validate_metadata_diagnostics()?;
        self.validate_library_maintenance()?;
        self.validate_group_population()?;
        self.validate_technical_facts()?;
        self.validate_loudness_snapshots()?;
        self.validate_collections()?;
        self.validate_selection_scratch()?;
        self.validate_playlist_scratch()?;
        Ok(())
    }
    fn check_integrity_with_budget(&self, callback_limit: usize) -> Result<(), LibraryError> {
        let c = self.c();
        let mut callbacks = 0usize;
        let startup = self.startup.clone();
        if let Some(startup) = &startup {
            startup.phase("integrity")?;
        }
        c.progress_handler(
            1000,
            Some(move || {
                callbacks += 1;
                // Charge the shared startup owner even when this callback
                // also reaches the integrity-specific limit.
                let startup_stopped = startup
                    .as_ref()
                    .is_some_and(|s| s.progress("integrity-progress").is_err());
                callbacks >= callback_limit || startup_stopped
            }),
        );
        let _progress = StartupProgress(c, self.startup.clone());
        let result = (|| -> Result<(), LibraryError> {
            let mut statement = c.prepare("PRAGMA main.integrity_check(1)")?;
            let mut rows = statement.query([])?;
            let Some(row) = rows.next()? else {
                return Err(LibraryError::InvalidSchema);
            };
            if row.get_ref(0)? != ValueRef::Text(b"ok") {
                return Err(LibraryError::InvalidSchema);
            }
            if rows.next()?.is_some() {
                return Err(LibraryError::InvalidSchema);
            }
            Ok(())
        })();
        match result {
            Err(LibraryError::Sql(rusqlite::Error::SqliteFailure(code, _)))
                if code.code == rusqlite::ErrorCode::OperationInterrupted =>
            {
                if let Some(startup) = &self.startup {
                    // Preserve budget exhaustion as ValidationLimit; only an
                    // actual cancellation may become Closed.
                    startup.check()?;
                }
                Err(LibraryError::ValidationLimit)
            }
            other => other,
        }
    }
    pub fn set_cancellation<F: FnMut() -> bool + Send + 'static>(&self, f: F) {
        self.c().progress_handler(1000, Some(f));
    }
    pub(crate) fn finish_startup(&mut self) {
        if let Some(startup) = self.startup.take() {
            startup.clear();
            // Ready retires admission's callback and compiled SQL on this same
            // connection. Keep the pager/VFS and transaction owner intact. A
            // repeated handoff must not evict runtime SQL or cancellation.
            self.c().progress_handler(0, None::<fn() -> bool>);
            self.c().flush_prepared_statement_cache();
            // Full admission can fill the pager with validation-only pages.
            // Release clean, unpinned pages once before runtime queries warm
            // their cache. Keep the same connection, VFS and installation lock;
            // never chill that cache on a later Ready or a tray/idle wake.
            if self.c().is_autocommit() {
                // Best-effort allocation retirement, without SQL or transaction
                // changes. The bundled SQLite returns OK for this live owner.
                let _ = self.c().release_memory();
            }
        }
        self.vfs.as_mut().unwrap().finish_startup();
    }
    pub fn revision(&self) -> Result<u64, LibraryError> {
        #[cfg(test)]
        self.revision_queries
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(self
            .c()
            .prepare_cached("SELECT revision FROM library_state WHERE singleton=1")?
            .query_row([], |r| r.get(0))?)
    }
    /// Rare cache-storage failure checkpoint, executed only by this SQL owner.
    /// Reuses the existing durable revision without changing DB15 or media.
    pub(crate) fn checkpoint_artwork_cache_invalidation(&self)->Result<u64,LibraryError> {
        self.runtime_transaction(|tx|Ok(import::bump_revision(tx)? as u64))
    }
    pub fn count(&self, query: &Query) -> Result<u64, LibraryError> {
        reject_dynamic_legacy(query)?;
        // Preserve the established sparse-membership partial-index path rather
        // than let the new wider tag indexes change the count scan's I/O cost.
        // Mixed membership/key-length diagnostics record its table-lookup tradeoff.
        let sql = if query.search().is_empty() {
            "SELECT count(*) FROM tracks INDEXED BY tracks_visible_sort WHERE missing=0"
        } else {
            FILTERED_COUNT_SQL
        };
        let mut statement = self.c().prepare_cached(sql)?;
        if query.search().is_empty() {
            Ok(statement.query_row([], |r| r.get(0))?)
        } else {
            Ok(statement.query_row([query.search()], |r| r.get(0))?)
        }
    }
    #[allow(
        dead_code,
        reason = "Retain the standalone stamped page API alongside worker materialization."
    )]
    pub fn page(
        &self,
        query: &Query,
        offset: u64,
        builder: PageBuilder,
        query_generation: u64,
    ) -> Result<Arc<Page>, LibraryError> {
        let builder = self.materialize_page(query, offset, builder)?;
        Ok(builder.finish_at(
            PageStamp {
                query_generation,
                db_generation: self.revision()?,
            },
            offset,
        ))
    }

    /// Return the reserved projection after its SQLite statements retire. The
    /// worker performs its one authoritative revision read before publication.
    pub(crate) fn materialize_page(
        &self,
        query: &Query,
        offset: u64,
        mut builder: PageBuilder,
    ) -> Result<PageBuilder, LibraryError> {
        reject_dynamic_legacy(query)?;
        let offset = i64::try_from(offset).map_err(|_| LibraryError::InvalidOffset)?;
        self.append_page_rows(
            page_sql(query),
            params![query.search(), offset],
            &mut builder,
        )?;
        Ok(builder)
    }

    pub(crate) fn materialize_page_continuing(
        &self,
        query: &Query,
        offset: u64,
        mut builder: PageBuilder,
        stamp: PageStamp,
        seed: Option<PageEdges>,
    ) -> Result<PageBuilder, LibraryError> {
        reject_dynamic_legacy(query)?;
        i64::try_from(offset).map_err(|_| LibraryError::InvalidOffset)?;
        let Some((seed, navigation)) = seed.and_then(|seed| {
            seed.adjacent(stamp, offset)
                .map(|navigation| (seed, navigation))
        }) else {
            return self.materialize_page(query, offset, builder);
        };
        let id = seed.endpoint(navigation);
        // The lookup is bounded and verifies membership plus the persisted
        // revision. Missing/stale anchors fall back; SQL errors do not.
        let Some(key) = self.page_endpoint_key(query, id, stamp.db_generation)? else {
            return self.materialize_page(query, offset, builder);
        };
        let next = navigation == Navigation::Next;
        let ascending = (query.direction() == Direction::Ascending) == next;
        let forms = page_seek_sql(query.column(), ascending, next);
        let blank = matches!(&key, rusqlite::types::Value::Blob(bytes) if bytes.is_empty());
        if query.column() == crate::query::SortColumn::Title {
            self.append_page_rows(
                forms[0],
                params![
                    query.search(),
                    key,
                    id.get(),
                    0,
                    crate::page::MAX_PAGE_ROWS as i64
                ],
                &mut builder,
            )?;
        } else {
            for (stage, sql) in forms.into_iter().enumerate() {
                if builder.len() == crate::page::MAX_PAGE_ROWS {
                    break;
                }
                if stage == 1 && blank {
                    continue;
                }
                if stage == 2 && next == blank {
                    break;
                }
                let partition = if stage == 2 { !blank } else { blank };
                let remaining = (crate::page::MAX_PAGE_ROWS - builder.len()) as i64;
                self.append_page_rows(
                    sql,
                    params![
                        query.search(),
                        key,
                        id.get(),
                        i64::from(partition),
                        remaining
                    ],
                    &mut builder,
                )?;
            }
        }
        if !next {
            builder.reverse_rows();
        }
        Ok(builder)
    }

    fn page_endpoint_key(
        &self,
        query: &Query,
        id: TrackId,
        revision: u64,
    ) -> Result<Option<rusqlite::types::Value>, LibraryError> {
        let mut statement = self.c().prepare_cached(page_endpoint_sql(query.column()))?;
        let mut rows = statement.query(params![id.get(), query.search(), revision])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let key = match row.get_ref(0)? {
            ValueRef::Text(bytes)
                if query.column() == crate::query::SortColumn::Title
                    && bytes.len() <= crate::query::MAX_ANCHOR_BYTES =>
            {
                let text = std::str::from_utf8(bytes).map_err(|_| LibraryError::InvalidSource)?;
                if text.contains('\0') {
                    return Err(LibraryError::InvalidSource);
                }
                rusqlite::types::Value::Text(text.to_owned())
            }
            // Canonical SQL functions produce these ordered keys; no display
            // truncation, playable path lookup, decode/re-encode or retained key.
            ValueRef::Blob(bytes)
                if query.column() != crate::query::SortColumn::Title && bytes.len() <= 768 =>
            {
                rusqlite::types::Value::Blob(bytes.to_vec())
            }
            _ => return Err(LibraryError::InvalidSource),
        };
        Ok(Some(key))
    }

    fn append_page_rows(
        &self,
        sql: &str,
        values: impl rusqlite::Params,
        builder: &mut PageBuilder,
    ) -> Result<(), LibraryError> {
        let mut statement = self.c().prepare_cached(sql)?;
        let mut rows = statement.query(values)?;
        while let Some(row) = rows.next()? {
            let id = TrackId::new(row.get(0)?)?;
            let fallback = match (row.get_ref(1)?, row.get_ref(4)?) {
                (ValueRef::Text(b""), ValueRef::Blob(path)) => filename_projection(path),
                _ => String::new(),
            };
            // Borrow SQLite's already truncated result; no full-tag Rust copy.
            builder.push_projection_with_date(
                id,
                if fallback.is_empty() {
                    projection(row.get_ref(1)?, true)
                } else {
                    &fallback
                },
                projection(row.get_ref(2)?, false),
                projection(row.get_ref(3)?, false),
                projection(row.get_ref(5)?, false),
            )?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn count_revision_queries(&mut self, counter: Arc<std::sync::atomic::AtomicU64>) {
        self.revision_queries = counter;
    }
    #[cfg(test)]
    pub(crate) fn set_neighbor_cancellation_fixture(&self, stage: u64) -> rusqlite::Result<()> {
        assert!(stage < 3);
        let value = match stage {
            0 => "a",
            1 => "b",
            _ => "",
        };
        self.c()
            .execute(
                "UPDATE tracks SET artist=CASE WHEN id=1 THEN 'a' ELSE ?1 END",
                [value],
            )
            .map(|_| ())
    }
    pub fn neighbor(
        &self,
        query: &Query,
        anchor: &Anchor,
        navigation: Navigation,
    ) -> Result<Option<Anchor>, LibraryError> {
        reject_dynamic_legacy(query)?;
        let ascending = matches!(query.direction(), Direction::Ascending)
            == matches!(navigation, Navigation::Next);
        if query.column() != crate::query::SortColumn::Title {
            let next = navigation == Navigation::Next;
            let key = sort_keys::ordered(anchor.sort_key());
            let blank = key.is_empty();
            let statements = neighbor_seek_sql(query.column(), ascending, next);
            let seek = |sql: &str, partition: bool| {
                self.read_neighbor(
                    sql,
                    params![
                        query.search(),
                        key.as_slice(),
                        anchor.id().get(),
                        i64::from(partition)
                    ],
                )
            };
            // Equal values retain ID source order even for descending columns.
            // A strict ID bound excludes the current identity without a filter.
            if let Some(found) = seek(statements[0], blank)? {
                return Ok(Some(found));
            }
            // Empty keys form a single equality group, so no different-key
            // range exists inside the blank partition.
            if !blank && let Some(found) = seek(statements[1], false)? {
                return Ok(Some(found));
            }
            // Blanks are last in both displayed directions. Previous reverses
            // that partition order, as well as key and ID order.
            return if next != blank {
                seek(statements[2], !blank)
            } else {
                Ok(None)
            };
        }
        // Retain Title's existing tuple comparison and directed ID ties.
        let (comparison, order) = if ascending {
            (">", "ASC")
        } else {
            ("<", "DESC")
        };
        let key = query.column().expression();
        let sql = format!(
            "SELECT {key},id FROM tracks WHERE missing=0 AND id<>?3 AND (?1='' OR instr(search_key,?1)>0) AND ({key},id){comparison}(?2,?3) ORDER BY {key} {order},id {order} LIMIT 1"
        );
        self.read_neighbor(
            &sql,
            params![query.search(), anchor.sort_key(), anchor.id().get()],
        )
    }

    // Statements and rows remain confined to this serialized SQL owner. Each
    // stage retires before the next; interruption/error never becomes absence.
    fn read_neighbor(
        &self,
        sql: &str,
        parameters: impl rusqlite::Params,
    ) -> Result<Option<Anchor>, LibraryError> {
        let mut statement = self.c().prepare_cached(sql)?;
        let pair: Option<(String, i64)> = statement
            .query_row(parameters, |r| {
                let value = r.get_ref(0)?;
                let key = match value {
                    ValueRef::Text(bytes) => std::str::from_utf8(bytes)
                        .map_err(|e| {
                            rusqlite::Error::FromSqlConversionFailure(
                                0,
                                rusqlite::types::Type::Text,
                                Box::new(e),
                            )
                        })?
                        .to_owned(),
                    ValueRef::Blob(bytes) => sort_keys::decode_ordered(bytes).map_err(|e| {
                        rusqlite::Error::FromSqlConversionFailure(
                            0,
                            rusqlite::types::Type::Blob,
                            Box::new(e),
                        )
                    })?,
                    _ => {
                        return Err(rusqlite::Error::InvalidColumnType(
                            0,
                            "sort key".into(),
                            value.data_type(),
                        ));
                    }
                };
                Ok((key, r.get(1)?))
            })
            .optional()?;
        pair.map(|(key, id)| Ok(Anchor::new(&key, TrackId::new(id)?)?))
            .transpose()
    }
    /// Read only required fields for a single stable identity on the SQL owner.
    #[cfg(test)]
    pub fn source(
        &self,
        track: TrackId,
    ) -> Result<Option<crate::worker::LibrarySource>, LibraryError> {
        self.source_ordered(track, crate::query::SortColumn::Title)
    }
    pub fn source_ordered(
        &self,
        track: TrackId,
        column: crate::query::SortColumn,
    ) -> Result<Option<crate::worker::LibrarySource>, LibraryError> {
        macro_rules! source_sql {
            ($key:literal) => {
                concat!("SELECT ", $key, ",original_path,path_key,file_bytes,modified_ns,sample_rate,channels,duration_frames,substr(title,1,96),substr(artist,1,48) FROM tracks WHERE id=?1 AND missing=0 LIMIT 1")
            };
        }
        let sql = match column {
            crate::query::SortColumn::Title => source_sql!("sort_key"),
            crate::query::SortColumn::Artist => source_sql!("kouphonic_order_key(artist)"),
            crate::query::SortColumn::Album => source_sql!("kouphonic_order_key(album)"),
            crate::query::SortColumn::Date => source_sql!("kouphonic_order_blob(date_sort_key)"),
        };
        let mut statement = self.c().prepare_cached(sql)?;
        let mut rows = statement.query([track.get()])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let decoded;
        let key = match row.get_ref(0)? {
            ValueRef::Text(bytes) => {
                std::str::from_utf8(bytes).map_err(|_| LibraryError::InvalidSource)?
            }
            ValueRef::Blob(bytes) => {
                decoded = sort_keys::decode_ordered(bytes)?;
                &decoded
            }
            _ => return Err(LibraryError::InvalidSource),
        };
        let path_bytes = row
            .get_ref(1)?
            .as_blob()
            .map_err(|_| LibraryError::InvalidSource)?;
        let identity = row
            .get_ref(2)?
            .as_blob()
            .map_err(|_| LibraryError::InvalidSource)?;
        if path_bytes.len() > crate::import_source::MAX_PATH_BYTES
            || identity.len() > crate::import_source::MAX_PATH_BYTES
        {
            return Err(LibraryError::InvalidSource);
        }
        let path = crate::import_source::decode_path(path_bytes)
            .map_err(|_| LibraryError::InvalidSource)?;
        if !path.is_absolute() {
            return Err(LibraryError::InvalidSource);
        }
        let required = |index| -> Result<i64, LibraryError> {
            row.get::<_, Option<i64>>(index)?
                .ok_or(LibraryError::InvalidSource)
        };
        let file_bytes = u64::try_from(required(3)?).map_err(|_| LibraryError::InvalidSource)?;
        let modified_ns = required(4)?;
        let sample_rate = u32::try_from(required(5)?).map_err(|_| LibraryError::InvalidSource)?;
        let channels = u16::try_from(required(6)?).map_err(|_| LibraryError::InvalidSource)?;
        let duration_frames = row
            .get::<_, Option<i64>>(7)?
            .map(u64::try_from)
            .transpose()
            .map_err(|_| LibraryError::InvalidSource)?;
        let technical = self
            .technical_facts(track)?
            .ok_or(LibraryError::InvalidSource)?;
        if technical.object_key != identity
            || technical.file_bytes != file_bytes
            || technical.modified_ns != modified_ns
            || technical.stream.sample_rate != sample_rate
            || technical.stream.channels() != channels
            || technical.stream.total_frames != duration_frames
        {
            return Err(LibraryError::InvalidSource);
        }
        let configured = if self.c().query_row("SELECT EXISTS(SELECT 1 FROM field_registry)",[],|r|r.get::<_,bool>(0))? {
            self.canonical_metadata(track)?
        } else { None };
        Ok(Some(crate::worker::LibrarySource {
            anchor: Anchor::new(key, track)?,
            path,
            path_key: identity.to_vec(),
            file_bytes,
            modified_ns,
            sample_rate,
            channels,
            duration_frames,
            technical: Arc::new(technical),
            title: configured.as_ref().map_or_else(||row.get::<_,String>(8),|p|Ok(p.title.clone()))?.into(),
            artist: configured.as_ref().map_or_else(||row.get::<_,String>(9),|p|Ok(p.artist.clone()))?.into(),
        }))
    }
    pub(crate) fn playback_source_current(
        &self,
        track: TrackId,
        expected: &crate::metadata::technical::Facts,
    ) -> Result<bool, LibraryError> {
        if self.technical_facts(track)?.as_ref() != Some(expected) {
            return Ok(false);
        }
        Ok(self.c().query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1 AND missing=0 AND path_key=?2 AND file_bytes=?3 AND modified_ns=?4 AND sample_rate=?5 AND channels=?6 AND duration_frames IS ?7 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id))", params![track.get(), expected.object_key, expected.file_bytes as i64, expected.modified_ns, expected.stream.sample_rate, expected.stream.channels(), expected.stream.total_frames.map(|v|v as i64)], |row|row.get(0))?)
    }
    pub fn close(mut self) -> Result<(), LibraryError> {
        self.close_connection()
    }
    fn close_connection(&mut self) -> Result<(), LibraryError> {
        if let Some(startup) = &self.startup {
            if startup.cancelled.load(std::sync::atomic::Ordering::Acquire) {
                startup.begin_cleanup();
            }
            startup.clear();
        }
        if let Some(c) = self.connection.take()
            && let Err((c, error)) = c.close()
        {
            // No statement can escape this module. If future code violates the
            // contract, do not free a VFS still referenced by native SQLite.
            std::mem::forget(c);
            if let Some(vfs) = self.vfs.take() {
                std::mem::forget(vfs);
            }
            if let Some(installation) = self.installation.take() {
                std::mem::forget(installation);
            }
            return Err(error.into());
        }
        Ok(())
    }
}

struct StartupProgress<'a>(&'a Connection, Option<Arc<StartupControl>>);
impl Drop for StartupProgress<'_> {
    fn drop(&mut self) {
        if let Some(startup) = &self.1 {
            startup.install(self.0);
        } else {
            self.0.progress_handler(0, None::<fn() -> bool>);
        }
    }
}

struct DatabaseLayout {
    page_size: u64,
    page_count: u32,
}

impl DatabaseLayout {
    fn read(paths: &AppPaths) -> Result<(File, Self), LibraryError> {
        paths.validate_data_path(paths.database_path())?;
        let mut file = File::open(paths.database_path())?;
        let layout = Self::from_file(&mut file)?;
        Ok((file, layout))
    }
    fn from_file(file: &mut File) -> Result<Self, LibraryError> {
        crate::platform::validate_database_file(file)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(LibraryError::InvalidSchema);
        }
        if metadata.len() > MAX_STARTUP_DATABASE_BYTES {
            return Err(LibraryError::ValidationLimit);
        }
        let mut header = [0u8; 100];
        file.read_exact(&mut header).map_err(|e| {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                LibraryError::InvalidSchema
            } else {
                e.into()
            }
        })?;
        let word = |offset| u32::from_be_bytes(header[offset..offset + 4].try_into().unwrap());
        // Clean supported modern SQLite header. Empty/new databases are handled
        // separately; auto-vacuum/reserved-byte variants have no M1a contract.
        let encoded = u16::from_be_bytes([header[16], header[17]]);
        let page_size = if encoded == 1 {
            65_536
        } else {
            u64::from(encoded)
        };
        if &header[..16] != b"SQLite format 3\0"
            || word(60) != SCHEMA_VERSION as u32
            || word(68) != APPLICATION_ID as u32
            || !(512..=65_536).contains(&page_size)
            || !page_size.is_power_of_two()
            || header[20] != 0
            || word(52) != 0
            || word(64) != 0
            || metadata.len() % page_size != 0
            || word(24) != word(92)
        {
            return Err(LibraryError::InvalidSchema);
        }
        let pages = metadata.len() / page_size;
        if pages > u64::from(MAX_STARTUP_DATABASE_PAGES) {
            return Err(LibraryError::ValidationLimit);
        }
        if pages == 0 || pages != u64::from(word(28)) {
            return Err(LibraryError::InvalidSchema);
        }
        Ok(Self {
            page_size,
            page_count: pages as u32,
        })
    }
}

fn immutable_uri(path: &std::path::Path) -> Result<String, LibraryError> {
    let text = path.to_str().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "SQLite installation path is not UTF-8",
        )
    })?;
    // Percent-encode all punctuation, including ?/#/% and Windows prefixes.
    // SQLite decodes the original absolute path before calling the local VFS;
    // no filesystem text can inject URI parameters or change the selected root.
    let mut uri = String::from("file:");
    use std::fmt::Write;
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() {
            uri.push(char::from(byte));
        } else {
            write!(&mut uri, "%{byte:02X}").unwrap();
        }
    }
    uri.push_str("?immutable=1");
    Ok(uri)
}

fn preflight(paths: &AppPaths) -> Result<bool, LibraryError> {
    paths.validate_sqlite_artifacts()?;
    // Recovery already ran under ownership. Only a clean admitted image reaches
    // immutable inspection; residual companions indicate an unsupported state.
    for suffix in ["-journal", "-wal", "-shm"] {
        let mut name = paths.database_path().as_os_str().to_os_string();
        name.push(suffix);
        let path = std::path::PathBuf::from(name);
        paths.validate_data_path(&path)?;
        match std::fs::symlink_metadata(path) {
            Ok(_) => return Err(LibraryError::RecoveryRequired),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    let mut file = match File::open(paths.database_path()) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(LibraryError::InvalidSchema);
    }
    if metadata.len() == 0 {
        return Ok(false);
    }
    DatabaseLayout::from_file(&mut file)?;
    Ok(true)
}

fn projection(value: ValueRef<'_>, title: bool) -> &str {
    match value {
        ValueRef::Text(bytes) => match std::str::from_utf8(bytes) {
            Ok("") if title => "[Untitled]",
            Ok(text) => text,
            Err(_) => "[Invalid text]",
        },
        ValueRef::Null if !title => "",
        _ => "[Invalid text]",
    }
}

/// Display-only filename fallback from SQLite's borrowed UTF-16LE path.
/// Scan the admitted path without copying it; allocate at most 256 Unicode
/// scalars. Original tags, search keys and sorting remain untouched.
fn filename_projection(path: &[u8]) -> String {
    if path.len() > crate::import_source::MAX_PATH_BYTES || !path.len().is_multiple_of(2) {
        return String::new();
    }
    let units = path.as_chunks::<2>().0;
    let unit = |pair: &[u8; 2]| u16::from_le_bytes(*pair);
    let start = units
        .iter()
        .rposition(|p| matches!(unit(p), 47 | 92))
        .map_or(0, |i| i + 1);
    let filename = &units[start..];
    let end = filename
        .iter()
        .rposition(|p| unit(p) == 46)
        .filter(|i| *i > 0)
        .unwrap_or(filename.len());
    let mut text = String::with_capacity(crate::page::MAX_TITLE_SCALARS * 4);
    let mut decoded = char::decode_utf16(filename[..end].iter().map(unit));
    for value in decoded.by_ref().take(crate::page::MAX_TITLE_SCALARS) {
        text.push(value.unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    if decoded.next().is_some() {
        text.pop();
        text.push('…');
    }
    text
}

impl Drop for Database {
    fn drop(&mut self) {
        if let Err(error) = self.close_connection() {
            eprintln!("Library close failed; retaining SQLite ownership: {error}");
        }
    }
}

// Fixed SQL forms remove caller-side formatting in non-title seeks.
// prepare_cached still creates rusqlite's Arc<str> lookup key; this does not
// claim that cache-key allocation or net allocations are eliminated.
// Expressions exactly match the schema-4 partial indexes. In the equality
// stage, ORDER BY key,id would introduce a sorter on the admitted SQLite tuple.
fn neighbor_seek_sql(
    column: crate::query::SortColumn,
    ascending: bool,
    next: bool,
) -> [&'static str; 3] {
    macro_rules! seeks {
        ($key:literal, $cmp:literal, $key_order:literal, $id_cmp:literal, $id_order:literal) => {
            [
                concat!("SELECT ", $key, ",id FROM tracks WHERE missing=0 AND (?1='' OR instr(search_key,?1)>0) AND (", $key, "=x'')=?4 AND ", $key, "=?2 AND id", $id_cmp, "?3 ORDER BY id ", $id_order, " LIMIT 1"),
                concat!("SELECT ", $key, ",id FROM tracks WHERE missing=0 AND id<>?3 AND (?1='' OR instr(search_key,?1)>0) AND (", $key, "=x'')=?4 AND ", $key, $cmp, "?2 ORDER BY ", $key, " ", $key_order, ",id ", $id_order, " LIMIT 1"),
                concat!("SELECT ", $key, ",id FROM tracks WHERE missing=0 AND id<>?3 AND (?1='' OR instr(search_key,?1)>0) AND (", $key, "=x'')=?4 ORDER BY ", $key, " ", $key_order, ",id ", $id_order, " LIMIT 1"),
            ]
        };
    }
    macro_rules! directed {
        ($key:literal) => {
            match (ascending, next) {
                (true, true) => seeks!($key, ">", "ASC", ">", "ASC"),
                (false, true) => seeks!($key, "<", "DESC", ">", "ASC"),
                (true, false) => seeks!($key, ">", "ASC", "<", "DESC"),
                (false, false) => seeks!($key, "<", "DESC", "<", "DESC"),
            }
        };
    }
    match column {
        crate::query::SortColumn::Artist => directed!("kouphonic_order_key(artist)"),
        crate::query::SortColumn::Album => directed!("kouphonic_order_key(album)"),
        crate::query::SortColumn::Date => directed!("kouphonic_order_blob(date_sort_key)"),
        crate::query::SortColumn::Title => unreachable!("Title retains its tuple seek"),
    }
}

macro_rules! page_projection {
    ($($tail:expr),+ $(,)?) => {
        concat!("SELECT id,CASE WHEN length(title)>256 THEN substr(title,1,255)||'…' ELSE substr(title,1,256) END,CASE WHEN length(artist)>128 THEN substr(artist,1,127)||'…' ELSE substr(artist,1,128) END,CASE WHEN length(album)>128 THEN substr(album,1,127)||'…' ELSE substr(album,1,128) END,CASE WHEN title='' THEN original_path ELSE NULL END,substr(coalesce((SELECT date FROM track_dates WHERE track_id=tracks.id),''),1,32)", $($tail),+)
    };
}

fn page_endpoint_sql(column: crate::query::SortColumn) -> &'static str {
    macro_rules! lookup {
        ($key:literal) => {
            concat!("SELECT ", $key, " FROM tracks WHERE id=?1 AND missing=0 AND (?2='' OR instr(search_key,?2)>0) AND ?3=(SELECT revision FROM library_state WHERE singleton=1) LIMIT 1")
        };
    }
    match column {
        crate::query::SortColumn::Title => lookup!("sort_key"),
        crate::query::SortColumn::Artist => lookup!("kouphonic_order_key(artist)"),
        crate::query::SortColumn::Album => lookup!("kouphonic_order_key(album)"),
        crate::query::SortColumn::Date => lookup!("kouphonic_order_blob(date_sort_key)"),
    }
}

fn page_seek_sql(
    column: crate::query::SortColumn,
    ascending: bool,
    next: bool,
) -> [&'static str; 3] {
    // Fixed forms remove caller-side SQL formatting only; prepare_cached still
    // allocates its lookup key. Each stage fills only the remaining reservation.
    macro_rules! seeks {
        ($key:literal, $cmp:literal, $key_order:literal, $id_cmp:literal, $id_order:literal) => {
            [
                page_projection!(" FROM tracks WHERE missing=0 AND (?1='' OR instr(search_key,?1)>0) AND (", $key, "=x'')=?4 AND ", $key, "=?2 AND id", $id_cmp, "?3 ORDER BY id ", $id_order, " LIMIT ?5"),
                page_projection!(" FROM tracks WHERE missing=0 AND id<>?3 AND (?1='' OR instr(search_key,?1)>0) AND (", $key, "=x'')=?4 AND ", $key, $cmp, "?2 ORDER BY ", $key, " ", $key_order, ",id ", $id_order, " LIMIT ?5"),
                page_projection!(" FROM tracks WHERE missing=0 AND id<>?3 AND (?1='' OR instr(search_key,?1)>0) AND (", $key, "=x'')=?4 ORDER BY ", $key, " ", $key_order, ",id ", $id_order, " LIMIT ?5"),
            ]
        };
    }
    macro_rules! directed {
        ($key:literal) => {
            match (ascending, next) {
                (true, true) => seeks!($key, ">", "ASC", ">", "ASC"),
                (false, true) => seeks!($key, "<", "DESC", ">", "ASC"),
                (true, false) => seeks!($key, ">", "ASC", "<", "DESC"),
                (false, false) => seeks!($key, "<", "DESC", "<", "DESC"),
            }
        };
    }
    match column {
        crate::query::SortColumn::Title => {
            let sql = if ascending {
                page_projection!(
                    " FROM tracks WHERE missing=0 AND id<>?3 AND (?1='' OR instr(search_key,?1)>0) AND (sort_key,id)>(?2,?3) ORDER BY sort_key ASC,id ASC LIMIT ?5"
                )
            } else {
                page_projection!(
                    " FROM tracks WHERE missing=0 AND id<>?3 AND (?1='' OR instr(search_key,?1)>0) AND (sort_key,id)<(?2,?3) ORDER BY sort_key DESC,id DESC LIMIT ?5"
                )
            };
            [sql; 3]
        }
        crate::query::SortColumn::Artist => directed!("kouphonic_order_key(artist)"),
        crate::query::SortColumn::Album => directed!("kouphonic_order_key(album)"),
        crate::query::SortColumn::Date => directed!("kouphonic_order_blob(date_sort_key)"),
    }
}

fn page_sql(query: &Query) -> &'static str {
    macro_rules! page_sql {
        ($ordering:literal) => {
            page_projection!(
                " FROM tracks WHERE missing=0 AND (?1='' OR instr(search_key,?1)>0) ORDER BY ",
                $ordering,
                " LIMIT 128 OFFSET ?2"
            )
        };
    }
    // Fixed text avoids per-request formatting without a second heap SQL cache.
    // Blanks stay last and equal values in source order, including DESC.
    match (query.column(), query.direction()) {
        (crate::query::SortColumn::Title, Direction::Ascending) => page_sql!("sort_key ASC,id ASC"),
        (crate::query::SortColumn::Title, Direction::Descending) => {
            page_sql!("sort_key DESC,id DESC")
        }
        (crate::query::SortColumn::Artist, Direction::Ascending) => page_sql!(
            "(kouphonic_order_key(artist)=x'') ASC,kouphonic_order_key(artist) ASC,id ASC"
        ),
        (crate::query::SortColumn::Artist, Direction::Descending) => page_sql!(
            "(kouphonic_order_key(artist)=x'') ASC,kouphonic_order_key(artist) DESC,id ASC"
        ),
        (crate::query::SortColumn::Album, Direction::Ascending) => {
            page_sql!("(kouphonic_order_key(album)=x'') ASC,kouphonic_order_key(album) ASC,id ASC")
        }
        (crate::query::SortColumn::Album, Direction::Descending) => {
            page_sql!("(kouphonic_order_key(album)=x'') ASC,kouphonic_order_key(album) DESC,id ASC")
        }
        (crate::query::SortColumn::Date, Direction::Ascending) => page_sql!(
            "(kouphonic_order_blob(date_sort_key)=x'') ASC,kouphonic_order_blob(date_sort_key) ASC,id ASC"
        ),
        (crate::query::SortColumn::Date, Direction::Descending) => page_sql!(
            "(kouphonic_order_blob(date_sort_key)=x'') ASC,kouphonic_order_blob(date_sort_key) DESC,id ASC"
        ),
    }
}

#[derive(Clone, Copy)]
struct SchemaObject {
    kind: &'static str,
    name: &'static str,
    table: &'static str,
    sql: Option<&'static str>,
}

const INDEXED_TRACKS_SQL: &str = "CREATE TABLE tracks(
 id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id>0),
 path_key BLOB NOT NULL UNIQUE CHECK(length(path_key) BETWEEN 1 AND 32768),
 original_path BLOB NOT NULL CHECK(length(original_path) BETWEEN 1 AND 32768),
 title TEXT NOT NULL CHECK(length(CAST(title AS BLOB))<=65536),
 artist TEXT NOT NULL CHECK(length(CAST(artist AS BLOB))<=16384),
 album TEXT NOT NULL CHECK(length(CAST(album AS BLOB))<=16384),
 sort_key TEXT NOT NULL CHECK(length(CAST(sort_key AS BLOB))<=1024 AND instr(sort_key,char(0))=0),
 search_key TEXT NOT NULL CHECK(length(CAST(search_key AS BLOB))<=98304),
 duration_frames INTEGER CHECK(duration_frames>=0),
 sample_rate INTEGER CHECK(sample_rate BETWEEN 1 AND 768000),
 channels INTEGER CHECK(channels BETWEEN 1 AND 32),
 file_bytes INTEGER CHECK(file_bytes>=0),
 modified_ns INTEGER,
 missing INTEGER NOT NULL DEFAULT 0 CHECK(missing IN (0,1)),
 date_sort_key BLOB NOT NULL DEFAULT x'' CHECK(length(date_sort_key)<=768)) STRICT";

const SCHEMA_OBJECTS: [SchemaObject; 91] = [
    SchemaObject {
        kind: "table",
        name: "playlist_sets",
        table: "playlist_sets",
        sql: Some(playlist_selection::SETS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "playlist_rows",
        table: "playlist_rows",
        sql: Some(playlist_selection::ROWS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "playlist_order",
        table: "playlist_order",
        sql: Some(playlist_selection::ORDER_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "playlist_generation_refs",
        table: "playlist_rows",
        sql: Some(
            "CREATE INDEX playlist_generation_refs ON playlist_rows(generation,set_id) WHERE generation IS NOT NULL",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "playlist_random_order",
        table: "playlist_order",
        sql: Some(
            "CREATE INDEX playlist_random_order ON playlist_order(set_id,random_key,ordinal)",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_playlist_rows_1",
        table: "playlist_rows",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_playlist_rows_2",
        table: "playlist_rows",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_playlist_order_1",
        table: "playlist_order",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_playlist_order_2",
        table: "playlist_order",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "selection_sets",
        table: "selection_sets",
        sql: Some(collection_selection::SETS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "selection_rows",
        table: "selection_rows",
        sql: Some(collection_selection::ROWS_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "selection_order_asc",
        table: "selection_rows",
        sql: Some(
            "CREATE INDEX selection_order_asc ON selection_rows(set_id,ranked,blank,sort_key,tie)",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "selection_order_desc",
        table: "selection_rows",
        sql: Some(
            "CREATE INDEX selection_order_desc ON selection_rows(set_id,ranked,blank,sort_key DESC,tie)",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "selection_ordinal",
        table: "selection_rows",
        sql: Some("CREATE INDEX selection_ordinal ON selection_rows(set_id,ordinal)"),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_selection_rows_1",
        table: "selection_rows",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "track_loudness",
        table: "track_loudness",
        sql: Some(metadata::LOUDNESS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "track_technical",
        table: "track_technical",
        sql: Some(technical::DDL),
    },
    SchemaObject {
        kind: "table",
        name: "track_metadata",
        table: "track_metadata",
        sql: Some(metadata::STATE_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "selected_values",
        table: "selected_values",
        sql: Some(metadata::VALUES_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_selected_values_1",
        table: "selected_values",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_selected_values_2",
        table: "selected_values",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "metadata_job",
        table: "metadata_job",
        sql: Some(metadata::JOB_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "library_state",
        table: "library_state",
        sql: Some(
            "CREATE TABLE library_state(singleton INTEGER PRIMARY KEY CHECK(singleton=1),revision INTEGER NOT NULL CHECK(revision>=0)) STRICT",
        ),
    },
    SchemaObject {
        kind: "table",
        name: "sources",
        table: "sources",
        sql: Some(
            "CREATE TABLE sources(id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id>0),path_key BLOB CHECK(path_key IS NULL OR length(path_key) BETWEEN 1 AND 32768),original_path BLOB NOT NULL CHECK(length(original_path) BETWEEN 1 AND 32768),kind INTEGER NOT NULL CHECK(kind IN (0,1)),status INTEGER NOT NULL DEFAULT 0 CHECK(status BETWEEN 0 AND 5),active_generation INTEGER NOT NULL DEFAULT 0 CHECK(active_generation>=0),completed_generation INTEGER NOT NULL DEFAULT 0 CHECK(completed_generation>=0),UNIQUE(kind,original_path)) STRICT",
        ),
    },
    SchemaObject {
        kind: "table",
        name: "tracks",
        table: "tracks",
        sql: Some(INDEXED_TRACKS_SQL),
    },
    SchemaObject {
        kind: "index",
        name: "tracks_visible_sort",
        table: "tracks",
        sql: Some("CREATE INDEX tracks_visible_sort ON tracks(sort_key,id) WHERE missing=0"),
    },
    SchemaObject {
        kind: "table",
        name: "source_memberships",
        table: "source_memberships",
        sql: Some(
            "CREATE TABLE source_memberships(source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,original_path BLOB NOT NULL CHECK(length(original_path) BETWEEN 1 AND 32768),scan_generation INTEGER NOT NULL CHECK(scan_generation>0),pending_missing_generation INTEGER NOT NULL DEFAULT 0 CHECK(pending_missing_generation>=0),PRIMARY KEY(source_id,track_id)) STRICT",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_source_memberships_1",
        table: "source_memberships",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "memberships_scan",
        table: "source_memberships",
        sql: Some(
            "CREATE INDEX memberships_scan ON source_memberships(source_id,pending_missing_generation,track_id)",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "sources_identity",
        table: "sources",
        sql: Some("CREATE INDEX sources_identity ON sources(kind,path_key)"),
    },
    SchemaObject {
        kind: "index",
        name: "memberships_track",
        table: "source_memberships",
        sql: Some("CREATE INDEX memberships_track ON source_memberships(track_id,source_id)"),
    },
    SchemaObject {
        kind: "table",
        name: "sqlite_sequence",
        table: "sqlite_sequence",
        sql: Some("CREATE TABLE sqlite_sequence(name,seq)"),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_sources_1",
        table: "sources",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_tracks_1",
        table: "tracks",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "track_dates",
        table: "track_dates",
        sql: Some(
            "CREATE TABLE track_dates(track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,date TEXT NOT NULL CHECK(length(CAST(date AS BLOB))<=4096 AND instr(date,char(0))=0)) STRICT",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "tracks_visible_artist_asc",
        table: "tracks",
        sql: Some(
            "CREATE INDEX tracks_visible_artist_asc ON tracks((kouphonic_order_key(artist)=x'') ASC,kouphonic_order_key(artist) ASC,id ASC) WHERE missing=0",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "tracks_visible_artist_desc",
        table: "tracks",
        sql: Some(
            "CREATE INDEX tracks_visible_artist_desc ON tracks((kouphonic_order_key(artist)=x'') ASC,kouphonic_order_key(artist) DESC,id ASC) WHERE missing=0",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "tracks_visible_album_asc",
        table: "tracks",
        sql: Some(
            "CREATE INDEX tracks_visible_album_asc ON tracks((kouphonic_order_key(album)=x'') ASC,kouphonic_order_key(album) ASC,id ASC) WHERE missing=0",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "tracks_visible_album_desc",
        table: "tracks",
        sql: Some(
            "CREATE INDEX tracks_visible_album_desc ON tracks((kouphonic_order_key(album)=x'') ASC,kouphonic_order_key(album) DESC,id ASC) WHERE missing=0",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "tracks_visible_date_asc",
        table: "tracks",
        sql: Some(
            "CREATE INDEX tracks_visible_date_asc ON tracks((kouphonic_order_blob(date_sort_key)=x'') ASC,kouphonic_order_blob(date_sort_key) ASC,id ASC) WHERE missing=0",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "tracks_visible_date_desc",
        table: "tracks",
        sql: Some(
            "CREATE INDEX tracks_visible_date_desc ON tracks((kouphonic_order_blob(date_sort_key)=x'') ASC,kouphonic_order_blob(date_sort_key) DESC,id ASC) WHERE missing=0",
        ),
    },
    SchemaObject {
        kind: "table",
        name: "collection_generations",
        table: "collection_generations",
        sql: Some(collections::GENERATIONS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "collections",
        table: "collections",
        sql: Some(collections::CATALOG_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "collection_state",
        table: "collection_state",
        sql: Some(collections::STATE_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "collection_members",
        table: "collection_members",
        sql: Some(collections::MEMBERS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "queue_cursors",
        table: "queue_cursors",
        sql: Some(collections::CURSORS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "retired_track_ids",
        table: "retired_track_ids",
        sql: Some(collections::TOMBSTONES_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "collection_heads",
        table: "collections",
        sql: Some("CREATE UNIQUE INDEX collection_heads ON collections(head)"),
    },
    SchemaObject {
        kind: "index",
        name: "collection_temporary",
        table: "collections",
        sql: Some("CREATE UNIQUE INDEX collection_temporary ON collections(kind) WHERE kind=0"),
    },
    SchemaObject {
        kind: "index",
        name: "collection_queue_order",
        table: "collections",
        sql: Some("CREATE INDEX collection_queue_order ON collections(kind,last_play DESC,id)"),
    },
    SchemaObject {
        kind: "index",
        name: "collection_playlist_order",
        table: "collections",
        sql: Some("CREATE INDEX collection_playlist_order ON collections(kind,id)"),
    },
    SchemaObject {
        kind: "index",
        name: "collection_members_track",
        table: "collection_members",
        sql: Some(
            "CREATE INDEX collection_members_track ON collection_members(track_id,generation)",
        ),
    },
    SchemaObject {
        kind: "index",
        name: "collection_generation_status",
        table: "collection_generations",
        sql: Some("CREATE INDEX collection_generation_status ON collection_generations(status,id)"),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_collection_members_1",
        table: "collection_members",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_collection_members_2",
        table: "collection_members",
        sql: None,
    },
    SchemaObject {
        kind: "trigger",
        name: "track_dates_key_insert",
        table: "track_dates",
        sql: Some(
            "CREATE TRIGGER track_dates_key_insert AFTER INSERT ON track_dates BEGIN UPDATE tracks SET date_sort_key=kouphonic_key(new.date) WHERE id=new.track_id; END",
        ),
    },
    SchemaObject {
        kind: "trigger",
        name: "track_dates_key_update",
        table: "track_dates",
        sql: Some(
            "CREATE TRIGGER track_dates_key_update AFTER UPDATE ON track_dates BEGIN UPDATE tracks SET date_sort_key=kouphonic_key(coalesce((SELECT date FROM track_dates WHERE track_id=old.track_id),'')) WHERE id=old.track_id AND old.track_id<>new.track_id; UPDATE tracks SET date_sort_key=kouphonic_key(new.date) WHERE id=new.track_id; END",
        ),
    },
    SchemaObject {
        kind: "trigger",
        name: "track_dates_key_delete",
        table: "track_dates",
        sql: Some(
            "CREATE TRIGGER track_dates_key_delete AFTER DELETE ON track_dates BEGIN UPDATE tracks SET date_sort_key=x'' WHERE id=old.track_id; END",
        ),
    },
    SchemaObject {
        kind: "table",
        name: "field_registry",
        table: "field_registry",
        sql: Some(fields::REGISTRY_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "field_definitions",
        table: "field_definitions",
        sql: Some(fields::DEFINITIONS_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_field_definitions_1",
        table: "field_definitions",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_field_definitions_2",
        table: "field_definitions",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "field_snapshots",
        table: "field_snapshots",
        sql: Some(fields::SNAPSHOTS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "field_read_bases",
        table: "field_read_bases",
        sql: Some(fields::BASES_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_field_read_bases_1",
        table: "field_read_bases",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "field_read_receipts",
        table: "field_read_receipts",
        sql: Some(fields::RECEIPTS_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_field_read_receipts_1",
        table: "field_read_receipts",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "field_snapshot_fields",
        table: "field_snapshot_fields",
        sql: Some(fields::STATES_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_field_snapshot_fields_1",
        table: "field_snapshot_fields",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "library_maintenance",
        table: "library_maintenance",
        sql: Some(library_maintenance::STATE_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "maintenance_desired_fields",
        table: "maintenance_desired_fields",
        sql: Some(library_maintenance::DESIRED_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_maintenance_desired_fields_1",
        table: "maintenance_desired_fields",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "maintenance_pending_roots",
        table: "maintenance_pending_roots",
        sql: Some(library_maintenance::PENDING_ROOTS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "maintenance_roots",
        table: "maintenance_roots",
        sql: Some(library_maintenance::ROOTS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "maintenance_cohort_fields",
        table: "maintenance_cohort_fields",
        sql: Some(library_maintenance::COHORT_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_maintenance_cohort_fields_1",
        table: "maintenance_cohort_fields",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "maintenance_objects",
        table: "maintenance_objects",
        sql: Some(library_maintenance::OBJECTS_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "field_value_origins",
        table: "field_value_origins",
        sql: Some(fields::ORIGINS_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_field_value_origins_1",
        table: "field_value_origins",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "field_projections",
        table: "field_projections",
        sql: Some(fields::PROJECTIONS_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_field_projections_1",
        table: "field_projections",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "field_projection_order",
        table: "field_projections",
        sql: Some(fields::ORDER_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "field_groups",
        table: "field_groups",
        sql: Some(fields::GROUPS_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_field_groups_1",
        table: "field_groups",
        sql: None,
    },
    SchemaObject {
        kind: "table",
        name: "field_group_members",
        table: "field_group_members",
        sql: Some(fields::GROUP_MEMBERS_DDL),
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_field_group_members_1",
        table: "field_group_members",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "sqlite_autoindex_field_group_members_2",
        table: "field_group_members",
        sql: None,
    },
    SchemaObject {
        kind: "index",
        name: "field_group_members_order",
        table: "field_group_members",
        sql: Some(fields::GROUP_ORDER_DDL),
    },
    SchemaObject {
        kind: "table",
        name: "field_group_population",
        table: "field_group_population",
        sql: Some(group_population::STATE_DDL),
    },
    SchemaObject {
        kind: "trigger",
        name: "field_group_member_insert",
        table: "field_group_members",
        sql: Some(field_groups::GROUP_INSERT_TRIGGER),
    },
    SchemaObject {
        kind: "trigger",
        name: "field_group_member_delete",
        table: "field_group_members",
        sql: Some(field_groups::GROUP_DELETE_TRIGGER),
    },
];

#[cfg(test)]
fn create_schema(c: &Connection) -> Result<(), LibraryError> {
    create_schema_cancellable(c, None)
}
fn create_schema_cancellable(
    c: &Connection,
    startup: Option<&Arc<StartupControl>>,
) -> Result<(), LibraryError> {
    let mut tx = c.unchecked_transaction()?;
    let result = (|| {
        for object in &SCHEMA_OBJECTS {
            if let Some(startup) = startup {
                startup.phase("create-schema")?;
            }
            if !object.name.starts_with("sqlite_") {
                tx.execute_batch(if object.name == "tracks" {
                    INDEXED_TRACKS_SQL
                } else {
                    object.sql.unwrap()
                })?;
            }
        }
        tx.execute("INSERT INTO library_state VALUES(1,0)", [])?;
        tx.execute("INSERT INTO collection_state VALUES(1,0,0,0,NULL,0)", [])?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        if let Some(startup) = startup {
            startup.phase("create-before-commit")?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        if let Some(startup) = startup {
            startup.begin_cleanup();
        }
        // SQLite may have already rolled back an interrupted write statement.
        // Only an active transaction needs an explicit rollback; cleanup errors
        // remain visible rather than being mistaken for ordinary cancellation.
        // A refused explicit rollback must not be retried invisibly by Drop.
        // The original connection still owns final native teardown on failure.
        tx.set_drop_behavior(rusqlite::DropBehavior::Ignore);
        if c.is_autocommit() {
            drop(tx);
        } else {
            if let Err(cleanup) = tx.rollback() {
                return Err(LibraryError::startup_cleanup(Some(error), cleanup));
            }
        }
        return Err(error);
    }
    if let Some(startup) = startup {
        startup.begin_cleanup();
    }
    tx.commit()
        .map_err(|cleanup| LibraryError::startup_cleanup(None, cleanup))?;
    if let Some(startup) = startup {
        startup.end_cleanup();
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod count_tests;

#[cfg(test)]
mod schema_tests;

#[cfg(test)]
mod structure_tests;

mod companions;
pub(crate) mod import;
mod recovery;
pub(crate) mod sources;

#[cfg(test)]
mod recovery_tests;

#[cfg(test)]
mod startup_memory_tests;

#[cfg(test)]
#[path = "../dev/tests/database_connection_cache.rs"]
mod connection_cache_tests;

#[cfg(test)]
mod parity_tests;
#[cfg(test)]
#[path = "../dev/tests/query_work.rs"]
mod query_work;

mod sort_keys;
#[cfg(test)]
mod startup_tests;

#[cfg(test)]
#[path = "../dev/tests/startup_cleanup.rs"]
mod startup_cleanup_tests;

#[cfg(test)]
#[path = "../dev/tests/adjacent_page_database.rs"]
mod adjacent_page_tests;

#[cfg(all(test, windows))]
#[path = "../dev/tests/database_single_link.rs"]
mod single_link_tests;

// New field/group requests must retain their prepared SQL ScopeToken. The legacy
// page/count/string-anchor route cannot silently ignore their dynamic authority.
fn reject_dynamic_legacy(query: &Query) -> Result<(), LibraryError> {
    if query.field().is_some() || query.group().is_some() {
        Err(crate::collections::CollectionError::Stale.into())
    } else {
        Ok(())
    }
}
