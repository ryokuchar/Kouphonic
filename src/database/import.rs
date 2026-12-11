//! Bounded mutations on the existing schema. The owning worker serializes one
//! immutable scan token per job; tokens are not an external import API.
use super::{Database, LibraryError};
use crate::worker::SourceKind;
use rusqlite::{OptionalExtension, Transaction, params};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) const MAX_IMPORT_ROWS: usize = 32;
pub(crate) const MAX_IMPORT_BATCH_BYTES: usize = 512 * 1024;
pub(crate) const MAX_IMPORT_ROW_BYTES: usize = 192 * 1024;
pub(crate) const MAX_IMPORT_TAG_BYTES: usize = 48 * 1024;
const MAX_PATH_BYTES: usize = 32_768;
pub(crate) const MAX_MISSING_CANDIDATES: usize = 4;
pub(crate) const MAX_MISSING_CANDIDATE_BYTES: usize = 264 * 1024;
const MISSING_CANDIDATES_SQL: &str = "SELECT t.id,t.path_key,m.original_path FROM source_memberships m INDEXED BY sqlite_autoindex_source_memberships_1 JOIN tracks t ON t.id=m.track_id WHERE m.source_id=?1 AND m.track_id>?4 AND m.scan_generation<>?2 AND m.pending_missing_generation<>?2 ORDER BY m.track_id LIMIT ?3";
const DATE_UPSERT_SQL: &str = "INSERT INTO track_dates(track_id,date) SELECT id,?2 FROM tracks WHERE path_key=?1 ON CONFLICT(track_id) DO UPDATE SET date=excluded.date WHERE track_dates.date IS NOT excluded.date";
#[cfg(test)]
#[path = "reconciliation_tests.rs"]
mod reconciliation_tests;

#[cfg(test)]
#[path = "../../dev/tests/seen_revision_database.rs"]
mod seen_revision_tests;

#[derive(Debug)]
pub(crate) struct ImportRow {
    pub path_key: Vec<u8>,
    /// Original Windows code units in little-endian order, including unpaired
    /// surrogates. This is reversible path storage, never lossy UTF-8 text.
    pub original_path: Vec<u8>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub date: String,
    pub sort_key: String,
    pub search_key: String,
    pub duration_frames: Option<i64>,
    pub sample_rate: Option<i64>,
    pub channels: Option<i64>,
    pub file_bytes: Option<i64>,
    pub modified_ns: Option<i64>,
}

impl ImportRow {
    /// Account for live allocation extents, including spare producer capacity.
    pub(crate) fn owned_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.path_key.capacity()
            + self.original_path.capacity()
            + self.title.capacity()
            + self.artist.capacity()
            + self.album.capacity()
            + self.date.capacity()
            + self.sort_key.capacity()
            + self.search_key.capacity()
    }

    pub(crate) fn validate(&self) -> Result<(), LibraryError> {
        validate_path(&self.path_key, &self.original_path)?;
        let tags = self.title.len() + self.artist.len() + self.album.len() + self.date.len();
        let aggregate = self.path_key.len()
            + self.original_path.len()
            + tags
            + self.sort_key.len()
            + self.search_key.len()
            + std::mem::size_of::<Self>();
        if tags > MAX_IMPORT_TAG_BYTES
            || self.title.len() > 65_536
            || self.artist.len() > 16_384
            || self.album.len() > 16_384
            || self.date.len() > 4096
            || self.sort_key.len() > 1024
            || self.search_key.len() > 98_304
            || aggregate > MAX_IMPORT_ROW_BYTES
            || self.owned_bytes() > MAX_IMPORT_ROW_BYTES
            || [
                &self.title,
                &self.artist,
                &self.album,
                &self.date,
                &self.sort_key,
                &self.search_key,
            ]
            .iter()
            .any(|text| text.contains('\0'))
            || self.duration_frames.is_some_and(|value| value < 0)
            || self.file_bytes.is_some_and(|value| value < 0)
            || self
                .sample_rate
                .is_some_and(|value| !(1..=768_000).contains(&value))
            || self
                .channels
                .is_some_and(|value| !(1..=32).contains(&value))
        {
            return Err(LibraryError::InvalidImport);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RootScan {
    pub id: i64,
    pub generation: i64,
}

#[derive(Debug)]
pub(crate) struct MissingCandidate {
    pub id: i64,
    pub key: Vec<u8>,
    pub path: Vec<u8>,
}

pub(super) fn validate_path(key: &[u8], path: &[u8]) -> Result<(), LibraryError> {
    if key.is_empty()
        || key.len() > MAX_PATH_BYTES
        || path.is_empty()
        || path.len() > MAX_PATH_BYTES
        || !path.len().is_multiple_of(2)
        || path.as_chunks::<2>().0.iter().any(|unit| unit == &[0, 0])
    {
        return Err(LibraryError::InvalidImport);
    }
    Ok(())
}

fn cancelled(cancel: &AtomicBool) -> Result<(), LibraryError> {
    if cancel.load(Ordering::Acquire) {
        Err(LibraryError::ImportCancelled)
    } else {
        Ok(())
    }
}

pub(super) fn bump_revision(tx: &Transaction<'_>) -> Result<i64, LibraryError> {
    let revision = tx.prepare_cached(
        "UPDATE library_state SET revision=revision+1 WHERE singleton=1 AND revision<9223372036854775807 RETURNING revision",
    )?.query_row(
        [],
        |row| row.get(0),
    ).optional()?;
    revision.ok_or(LibraryError::InvalidImport)
}

pub(super) fn check_scan(
    tx: &Transaction<'_>,
    scan: RootScan,
    completed: bool,
) -> Result<(), LibraryError> {
    if scan.id <= 0 || scan.generation <= 0 {
        return Err(LibraryError::InvalidImport);
    }
    let valid: bool = tx.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM sources,library_state WHERE sources.id=?1 AND library_state.singleton=1 AND ?2<=library_state.revision AND sources.active_generation=?2 AND ((?3=1 AND sources.completed_generation=?2) OR (?3=0 AND sources.completed_generation<?2)))",
    )?.query_row(
        params![scan.id, scan.generation, completed],
        |row| row.get(0),
    )?;
    if !valid {
        return Err(LibraryError::InvalidImport);
    }
    Ok(())
}

fn check_touch_scan(tx: &Transaction<'_>, scan: RootScan) -> Result<(), LibraryError> {
    if scan.id <= 0 || scan.generation <= 0 {
        return Err(LibraryError::InvalidImport);
    }
    let valid: bool = tx.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM sources,library_state WHERE sources.id=?1 AND library_state.singleton=1 AND ?2<=library_state.revision AND sources.active_generation=?2 AND sources.completed_generation<=?2)",
    )?.query_row(
        params![scan.id, scan.generation],
        |row| row.get(0),
    )?;
    if !valid {
        return Err(LibraryError::InvalidImport);
    }
    Ok(())
}

pub(super) fn attach(
    tx: &Transaction<'_>,
    scan: RootScan,
    key: &[u8],
    path: &[u8],
) -> Result<usize, LibraryError> {
    Ok(tx.execute("INSERT INTO source_memberships(source_id,track_id,original_path,scan_generation) SELECT ?1,id,?3,?4 FROM tracks WHERE path_key=?2 ON CONFLICT(source_id,track_id) DO UPDATE SET original_path=excluded.original_path,scan_generation=excluded.scan_generation,pending_missing_generation=0 WHERE source_memberships.original_path IS NOT excluded.original_path OR source_memberships.scan_generation<>excluded.scan_generation OR source_memberships.pending_missing_generation<>0",params![scan.id,key,path,scan.generation])?)
}

impl Database {
    pub(crate) fn thumbnail_fill_scope(&self, scan: RootScan)
        -> Result<crate::metadata::artwork::background::Scope, LibraryError> {
        // The original add still owns admission and its acknowledged scan.
        let valid: bool = self.c().query_row("SELECT EXISTS(SELECT 1 FROM sources WHERE id=?1 AND active_generation=?2)",
            params![scan.id, scan.generation], |r| r.get(0))?;
        if !valid { return Err(LibraryError::InvalidSource); }
        let ceiling = self.c().query_row("SELECT coalesce(max(track_id),0) FROM source_memberships WHERE source_id=?1",
            [scan.id], |r| r.get(0))?;
        Ok(crate::metadata::artwork::background::Scope { source: scan.id, ceiling, after: 0 })
    }
    #[cfg(test)]
    pub(crate) fn hide_track_for_test(&self, id: crate::query::TrackId) {
        self.c()
            .execute("UPDATE tracks SET missing=1 WHERE id=?1", [id.get()])
            .unwrap();
    }

    #[cfg(test)]
    pub(crate) fn limit_import_pages_for_test(&self) {
        let pages: u32 = self
            .c()
            .pragma_query_value(None, "page_count", |r| r.get(0))
            .unwrap();
        self.c()
            .pragma_update(None, "max_page_count", pages + 2)
            .unwrap();
    }

    /// Statements retire inside the closure before COMMIT/ROLLBACK. Ignore the
    /// destructor fallback so a refused rollback is reported once, not hidden
    /// behind an implicit retry. The worker terminally contains RuntimeCleanup.
    pub(super) fn runtime_transaction<T>(
        &self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T, LibraryError>,
    ) -> Result<T, LibraryError> {
        if !self.c().is_autocommit() {
            return Err(LibraryError::RuntimeCleanup {
                primary: None,
                cleanup: None,
            });
        }
        let mut tx = self.c().unchecked_transaction()?;
        tx.set_drop_behavior(rusqlite::DropBehavior::Ignore);
        let result = operation(&tx).and_then(|value| {
            // Reuse this fixed control statement in the bounded connection
            // cache. The temporary returns before rollback/error inspection;
            // neither preparation nor execution failure changes cleanup order.
            tx.prepare_cached("COMMIT")?.execute([])?;
            Ok(value)
        });
        match result {
            Ok(value) if tx.is_autocommit() => Ok(value),
            result => {
                let cleanup = if tx.is_autocommit() {
                    None // SQLite already rolled back the transaction.
                } else {
                    tx.execute_batch("ROLLBACK").err()
                };
                let autocommit = tx.is_autocommit();
                match result {
                    Err(primary) if cleanup.is_none() && autocommit => Err(primary),
                    result => Err(LibraryError::RuntimeCleanup {
                        primary: result.err().map(Box::new),
                        cleanup,
                    }),
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn refuse_runtime_cleanup(&self, commit: bool) {
        // rusqlite 0.37 maps SQLite COMMIT to Unknown, not Release.
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
        self.c()
            .authorizer(Some(move |context: AuthContext<'_>| match context.action {
                AuthAction::Insert {
                    table_name: "sources",
                } if !commit => Authorization::Deny,
                AuthAction::Transaction {
                    operation: TransactionOperation::Unknown,
                } if commit => Authorization::Deny,
                AuthAction::Transaction {
                    operation: TransactionOperation::Rollback,
                } => Authorization::Deny,
                _ => Authorization::Allow,
            }));
    }
    #[cfg(test)]
    pub(crate) fn begin_root(&self, key: &[u8], path: &[u8]) -> Result<RootScan, LibraryError> {
        self.begin_source(SourceKind::Folder, key, path)
    }

    pub(crate) fn begin_source(
        &self,
        kind: SourceKind,
        key: &[u8],
        path: &[u8],
    ) -> Result<RootScan, LibraryError> {
        // Empty identity means the explicit selection was offline. It never
        // invents a filesystem object key or overwrites the last observed one.
        if key.is_empty() {
            validate_path(path, path)?;
        } else {
            validate_path(key, path)?;
        }
        let identity = (!key.is_empty()).then_some(key);
        self.runtime_transaction(|tx| {
            let generation = bump_revision(tx)?;
            let id = tx.query_row(
                "INSERT INTO sources(path_key,original_path,kind,active_generation) VALUES(?1,?2,?3,?4) ON CONFLICT(kind,original_path) DO UPDATE SET path_key=coalesce(excluded.path_key,sources.path_key),status=0,active_generation=excluded.active_generation RETURNING id",
                params![identity,path,kind as i64,generation], |row| row.get(0))?;
            super::library_maintenance::root_outcome(tx,id,generation,false)?;
            Ok(RootScan { id,generation })
        })
    }

    pub(crate) fn finish_source_status(
        &self,
        scan: RootScan,
        status: i64,
    ) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            check_touch_scan(tx, scan)?;
            let changed = tx.execute(
                "UPDATE sources SET status=?2 WHERE id=?1 AND status<>?2",
                params![scan.id, status],
            )?;
            if changed > 0 {
                bump_revision(tx)?;
            }
            Ok(())
        })
    }

    pub(crate) fn unchanged(
        &self,
        key: &[u8],
        size: i64,
        mtime: i64,
        path: &[u8],
    ) -> Result<bool, LibraryError> {
        validate_path(key, path)?;
        if size < 0 {
            return Err(LibraryError::InvalidImport);
        }
        // A membership's path is independent of shared object identity. A
        // matching observation still needs canonical, projection-consistent
        // cached technical facts; incomplete legacy/test rows are not hits.
        let id: Option<i64> = self
            .c()
            .prepare_cached(
                "SELECT id FROM tracks WHERE path_key=?1 AND file_bytes=?2 AND modified_ns=?3",
            )?
            .query_row(params![key, size, mtime], |row| row.get(0))
            .optional()?;
        let Some(id) = id else {
            return Ok(false);
        };
        Ok(self
            .observed_technical_facts(
                crate::query::TrackId::new(id)?,
                key,
                Some(size),
                Some(mtime),
            )?
            .is_some())
    }

    pub(crate) fn apply_batch(
        &self,
        rows: &[ImportRow],
        scan: Option<RootScan>,
        cancel: &AtomicBool,
    ) -> Result<usize, LibraryError> {
        cancelled(cancel)?;
        let mut bytes = std::mem::size_of::<Vec<ImportRow>>();
        if rows.len() > MAX_IMPORT_ROWS {
            return Err(LibraryError::InvalidImport);
        }
        for row in rows {
            row.validate()?;
            bytes = bytes
                .checked_add(row.owned_bytes())
                .ok_or(LibraryError::InvalidImport)?;
        }
        if bytes > MAX_IMPORT_BATCH_BYTES {
            return Err(LibraryError::InvalidImport);
        }
        self.runtime_transaction(|tx| {
        if let Some(scan) = scan {
            check_scan(tx, scan, false)?;
        }
        if !rows.is_empty() {

            {
                let mut statement = tx.prepare_cached(
                    "INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key,duration_frames,sample_rate,channels,file_bytes,modified_ns) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12) ON CONFLICT(path_key) DO UPDATE SET original_path=excluded.original_path,title=excluded.title,artist=excluded.artist,album=excluded.album,sort_key=excluded.sort_key,search_key=excluded.search_key,duration_frames=excluded.duration_frames,sample_rate=excluded.sample_rate,channels=excluded.channels,file_bytes=excluded.file_bytes,modified_ns=excluded.modified_ns,missing=0"
                )?;
                let mut dates = tx.prepare_cached(DATE_UPSERT_SQL)?;
                for row in rows {
                    cancelled(cancel)?;
                    statement.execute(params![
                        row.path_key,
                        row.original_path,
                        row.title,
                        row.artist,
                        row.album,
                        row.sort_key,
                        row.search_key,
                        row.duration_frames,
                        row.sample_rate,
                        row.channels,
                        row.file_bytes,
                        row.modified_ns
                    ])?;
                    dates.execute(params![row.path_key, row.date])?;
                    if let Some(scan) = scan {
                        attach(tx, scan, &row.path_key, &row.original_path)?;
                    }
                }
            }
            bump_revision(tx)?;
        }
        cancelled(cancel)?;
        Ok(rows.len())
        })
    }

    /// Size/mtime hits still acknowledge presence, without copying old tags.
    #[cfg(test)]
    pub(crate) fn touch_seen(
        &self,
        key: &[u8],
        scan: Option<RootScan>,
        cancel: &AtomicBool,
    ) -> Result<bool, LibraryError> {
        cancelled(cancel)?;
        if key.is_empty() || key.len() > MAX_PATH_BYTES {
            return Err(LibraryError::InvalidImport);
        }
        Ok(self.touch_keys(&[key], scan, cancel)? != 0)
    }

    /// Coalesce unchanged paths into the same row/byte-limited transaction
    /// policy as parsed rows. Borrow fixed stack views; never copy stored tags.
    pub(crate) fn touch_seen_batch(
        &self,
        keys: &[Vec<u8>],
        scan: Option<RootScan>,
        cancel: &AtomicBool,
    ) -> Result<usize, LibraryError> {
        cancelled(cancel)?;
        if keys.len() > MAX_IMPORT_ROWS {
            return Err(LibraryError::InvalidImport);
        }
        let mut bytes = std::mem::size_of::<Vec<Vec<u8>>>();
        let mut views: [&[u8]; MAX_IMPORT_ROWS] = [&[]; MAX_IMPORT_ROWS];
        for (index, key) in keys.iter().enumerate() {
            if key.is_empty() || key.len() > MAX_PATH_BYTES {
                return Err(LibraryError::InvalidImport);
            }
            bytes = bytes
                .checked_add(std::mem::size_of::<Vec<u8>>() + key.capacity())
                .ok_or(LibraryError::InvalidImport)?;
            views[index] = key;
        }
        if bytes > MAX_IMPORT_BATCH_BYTES {
            return Err(LibraryError::InvalidImport);
        }
        self.touch_keys(&views[..keys.len()], scan, cancel)
    }

    fn touch_keys(
        &self,
        keys: &[&[u8]],
        scan: Option<RootScan>,
        cancel: &AtomicBool,
    ) -> Result<usize, LibraryError> {
        self.runtime_transaction(|tx| {
            if let Some(scan) = scan {
                // Reconciliation after completion may discover a present identity
                // omitted by enumeration. Its exact generation remains protected.
                check_touch_scan(tx, scan)?;
            }
            cancelled(cancel)?;
            let mut changed = 0;
            let mut visible = false;
            for key in keys {
                cancelled(cancel)?;
                let path: Option<(Vec<u8>, bool)> = tx
                    .query_row(
                        "SELECT original_path,missing<>0 FROM tracks WHERE path_key=?1",
                        [key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some((path, missing)) = path {
                    let attached = if let Some(scan) = scan {
                        attach(tx, scan, key, &path)?
                    } else {
                        0
                    };
                    visible |= missing;
                    let restored = tx.execute(
                        "UPDATE tracks SET missing=0 WHERE path_key=?1 AND missing<>0",
                        [key],
                    )?;
                    changed += usize::from(attached > 0 || restored > 0);
                }
            }
            if visible {
                bump_revision(tx)?;
            }
            cancelled(cancel)?;
            Ok(changed)
        })
    }

    /// Caller invokes this only after successful enumeration and parsing. No
    /// cancellation/error path invokes it. Missing sweep is a separate fence.
    #[cfg(test)]
    pub(crate) fn complete_root(&self, scan: RootScan) -> Result<(), LibraryError> {
        self.complete_root_cancellable(scan, &AtomicBool::new(false))
    }

    pub(crate) fn complete_root_cancellable(
        &self,
        scan: RootScan,
        cancel: &AtomicBool,
    ) -> Result<(), LibraryError> {
        cancelled(cancel)?;
        self.runtime_transaction(|tx| {
            check_scan(tx, scan, false)?;
            tx.execute(
                "UPDATE sources SET completed_generation=?2 WHERE id=?1",
                params![scan.id, scan.generation],
            )?;
            bump_revision(tx)?;
            cancelled(cancel)?;
            Ok(())
        })
    }

    /// Fixed four-row projection. Caller reserves the candidate allowance before
    /// calling, verifies every path, and rejects access/device errors before any
    /// mark operation for this group. This query alone proves no absence.
    #[cfg(test)]
    pub(crate) fn missing_candidates(
        &self,
        scan: RootScan,
    ) -> Result<Vec<MissingCandidate>, LibraryError> {
        self.missing_candidates_after(scan, 0)
    }

    /// One forward primary-key traversal per job, including other roots/current
    /// generations. The sole scanner advances only after both group mutations
    /// commit; reads cannot create newly eligible lower IDs during this scan.
    pub(crate) fn missing_candidates_after(
        &self,
        scan: RootScan,
        after_id: i64,
    ) -> Result<Vec<MissingCandidate>, LibraryError> {
        if after_id < 0 {
            return Err(LibraryError::InvalidImport);
        }
        self.runtime_transaction(|tx| {
            check_scan(tx, scan, true)?;
            let mut candidates = Vec::with_capacity(MAX_MISSING_CANDIDATES);
            let mut bytes = std::mem::size_of::<Vec<MissingCandidate>>()
                + candidates.capacity() * std::mem::size_of::<MissingCandidate>();
            {
                let mut statement = tx.prepare_cached(MISSING_CANDIDATES_SQL)?;
                let mut rows = statement.query(params![
                    scan.id,
                    scan.generation,
                    MAX_MISSING_CANDIDATES as i64,
                    after_id
                ])?;
                while let Some(row) = rows.next()? {
                    let id: i64 = row.get(0)?;
                    let key = row
                        .get_ref(1)?
                        .as_blob()
                        .map_err(|_| LibraryError::InvalidImport)?;
                    let path = row
                        .get_ref(2)?
                        .as_blob()
                        .map_err(|_| LibraryError::InvalidImport)?;
                    validate_path(key, path)?;
                    if id <= 0 {
                        return Err(LibraryError::InvalidImport);
                    }
                    bytes = bytes
                        .checked_add(key.len() + path.len())
                        .ok_or(LibraryError::InvalidImport)?;
                    if bytes > MAX_MISSING_CANDIDATE_BYTES {
                        return Err(LibraryError::InvalidImport);
                    }
                    candidates.push(MissingCandidate {
                        id,
                        key: key.to_vec(),
                        path: path.to_vec(),
                    });
                }
            }
            Ok(candidates)
        })
    }

    /// Mark only the explicitly verified group, retaining the completed-root,
    /// owner, live generation and visibility predicates for every ID.
    pub(crate) fn mark_missing_ids(
        &self,
        scan: RootScan,
        ids: &[i64],
        cancel: &AtomicBool,
    ) -> Result<usize, LibraryError> {
        cancelled(cancel)?;
        if ids.len() > MAX_MISSING_CANDIDATES || ids.iter().any(|id| *id <= 0) {
            return Err(LibraryError::InvalidImport);
        }
        self.runtime_transaction(|tx| {
        check_scan(tx, scan, true)?;
        let mut changed = 0;
        {
            let mut statement = tx.prepare_cached("UPDATE source_memberships SET pending_missing_generation=?3 WHERE track_id=?1 AND source_id=?2 AND scan_generation<>?3 AND pending_missing_generation<>?3")?;
            for id in ids {
                cancelled(cancel)?;
                changed += statement.execute(params![id, scan.id, scan.generation])?;
            }
        }
        if changed != 0 {
            bump_revision(tx)?;
        }
        cancelled(cancel)?;
        Ok(changed)
        })
    }

    pub(crate) fn finalize_source(
        &self,
        scan: RootScan,
        cancel: &AtomicBool,
    ) -> Result<usize, LibraryError> {
        cancelled(cancel)?;
        self.runtime_transaction(|tx| {
            check_scan(tx, scan, true)?;
            let single_file:bool=tx.query_row("SELECT kind=1 FROM sources WHERE id=?1",[scan.id],|r|r.get(0))?;
            let removed = tx.execute(if single_file {
                "DELETE FROM source_memberships WHERE source_id=?1 AND scan_generation<>?2"
            } else {
                "DELETE FROM source_memberships WHERE source_id=?1 AND pending_missing_generation=?2 AND scan_generation<>?2"
            },params![scan.id,scan.generation])?;
            super::sources::prune_unreferenced(tx)?;
            tx.execute("UPDATE sources SET status=1 WHERE id=?1",[scan.id])?;
            super::library_maintenance::root_outcome(tx,scan.id,scan.generation,true)?;
            bump_revision(tx)?;
            cancelled(cancel)?;
            Ok(removed)
        })
    }

    /// A Seen hit retains the exact path that was checked, even if a parsed
    /// hardlink alias in the same batch changes the track's display fallback.
    pub(crate) fn touch_seen_paths(
        &self,
        paths: &[(Vec<u8>, Vec<u8>)],
        scan: Option<RootScan>,
        cancel: &AtomicBool,
    ) -> Result<usize, LibraryError> {
        if paths.len() > MAX_IMPORT_ROWS
            || paths
                .iter()
                .map(|(k, p)| {
                    k.capacity() + p.capacity() + std::mem::size_of::<(Vec<u8>, Vec<u8>)>()
                })
                .sum::<usize>()
                > MAX_IMPORT_BATCH_BYTES
        {
            return Err(LibraryError::InvalidImport);
        }
        for (key, path) in paths {
            validate_path(key, path)?;
        }
        self.runtime_transaction(|tx| {
            if let Some(scan) = scan {
                check_touch_scan(tx, scan)?;
            }
            let mut changed = 0;
            for (key, path) in paths {
                cancelled(cancel)?;
                if let Some(scan) = scan {
                    changed += attach(tx, scan, key, path)?;
                }
                let restored = tx.execute(
                    "UPDATE tracks SET missing=0 WHERE path_key=?1 AND missing<>0",
                    [key],
                )?;
                if restored > 0 {
                    bump_revision(tx)?;
                }
            }
            cancelled(cancel)?;
            Ok(changed)
        })
    }

    #[cfg(test)]
    pub(crate) fn sweep_missing(
        &self,
        scan: RootScan,
        cancel: &AtomicBool,
    ) -> Result<usize, LibraryError> {
        let candidates = self.missing_candidates(scan)?;
        let ids: Vec<_> = candidates.iter().map(|r| r.id).collect();
        self.mark_missing_ids(scan, &ids, cancel)?;
        self.finalize_source(scan, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Sandbox;
    use std::sync::Arc;

    #[test]
    fn runtime_cleanup_operation_rollback_refusal_is_not_silent() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
        let sandbox = Sandbox::new("runtime-cleanup-refusal");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        db.c()
            .authorizer(Some(|context: AuthContext<'_>| match context.action {
                AuthAction::Insert {
                    table_name: "sources",
                }
                | AuthAction::Transaction {
                    operation: TransactionOperation::Rollback,
                } => Authorization::Deny,
                _ => Authorization::Allow,
            }));
        let error = db.begin_root(b"root", &path("D:\\Fixture")).unwrap_err();
        let autocommit = db.c().is_autocommit();
        let revision = db.revision().unwrap();
        // Release the synthetic refusal before normal owner teardown, even on red.
        db.c()
            .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        if !autocommit {
            db.c().execute_batch("ROLLBACK").unwrap();
        }
        db.close().unwrap();
        println!(
            "ROLLBACK_REFUSAL error={error:?} autocommit={autocommit} pending_revision={revision}"
        );
        assert!(!autocommit);
        assert_eq!(revision, 1);
        assert!(matches!(
            &error,
            LibraryError::RuntimeCleanup {
                primary: Some(_),
                cleanup: Some(_)
            }
        ));
        assert!(
            format!("{error}").contains("cleanup"),
            "cleanup failure was lost: {error}"
        );
    }

    #[test]
    fn runtime_cleanup_commit_refusal_preserves_primary_and_cleanup() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
        use std::sync::atomic::AtomicUsize;
        for refuse_rollback in [false, true] {
            let sandbox = Sandbox::new("runtime-commit-refusal");
            let db = Database::open(sandbox.paths.clone()).unwrap();
            let rollbacks = Arc::new(AtomicUsize::new(0));
            let observed = rollbacks.clone();
            db.c()
                .authorizer(Some(move |context: AuthContext<'_>| match context.action {
                    AuthAction::Transaction {
                        operation: TransactionOperation::Unknown,
                    } => Authorization::Deny,
                    AuthAction::Transaction {
                        operation: TransactionOperation::Rollback,
                    } => {
                        observed.fetch_add(1, Ordering::Relaxed);
                        if refuse_rollback {
                            Authorization::Deny
                        } else {
                            Authorization::Allow
                        }
                    }
                    _ => Authorization::Allow,
                }));
            let error = db.begin_root(b"root", &path("D:\\Fixture")).unwrap_err();
            assert_eq!(rollbacks.load(Ordering::Relaxed), 1, "no destructor retry");
            assert_eq!(db.c().is_autocommit(), !refuse_rollback);
            if refuse_rollback {
                let LibraryError::RuntimeCleanup {
                    primary: Some(primary),
                    cleanup: Some(cleanup),
                } = &error
                else {
                    panic!("{error:?}");
                };
                assert!(matches!(primary.as_ref(), LibraryError::Sql(_)));
                assert_eq!(
                    cleanup.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::AuthorizationForStatementDenied)
                );
                assert!(std::error::Error::source(&error).is_some());
            } else {
                assert!(matches!(error, LibraryError::Sql(_)));
                assert_eq!(db.revision().unwrap(), 0);
            }
            db.c()
                .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
            if !db.c().is_autocommit() {
                db.c().execute_batch("ROLLBACK").unwrap();
            }
            db.close().unwrap();
            let reopened = Database::open(sandbox.paths.clone()).unwrap();
            assert_eq!(reopened.revision().unwrap(), 0);
            reopened.close().unwrap();
        }
    }

    #[test]
    fn runtime_cleanup_cancellation_and_storage_causes_survive() {
        for refuse_rollback in [false, true] {
            for cancelled_operation in [false, true] {
                let sandbox = Sandbox::new("runtime-primary-cause");
                let db = Database::open(sandbox.paths.clone()).unwrap();
                if refuse_rollback {
                    db.refuse_runtime_cleanup(true);
                }
                let error = db
                    .runtime_transaction::<()>(|tx| {
                        bump_revision(tx)?;
                        Err(if cancelled_operation {
                            LibraryError::ImportCancelled
                        } else {
                            LibraryError::Sql(rusqlite::Error::SqliteFailure(
                                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
                                Some("synthetic full storage".into()),
                            ))
                        })
                    })
                    .unwrap_err();
                let primary = if refuse_rollback {
                    let LibraryError::RuntimeCleanup {
                        primary: Some(primary),
                        cleanup: Some(_),
                    } = &error
                    else {
                        panic!("{error:?}");
                    };
                    primary.as_ref()
                } else {
                    &error
                };
                if cancelled_operation {
                    assert!(matches!(primary, LibraryError::ImportCancelled));
                    if refuse_rollback {
                        assert!(!error.to_string().contains("was rolled back"));
                        assert!(error.to_string().contains("cancelled before commit"));
                    }
                } else {
                    assert!(
                        matches!(primary, LibraryError::Sql(error) if error.sqlite_error_code()==Some(rusqlite::ErrorCode::DiskFull))
                    );
                }
                assert_eq!(db.c().is_autocommit(), !refuse_rollback);
                use rusqlite::hooks::{AuthContext, Authorization};
                db.c()
                    .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
                if !db.c().is_autocommit() {
                    db.c().execute_batch("ROLLBACK").unwrap();
                }
                assert_eq!(db.revision().unwrap(), 0);
                db.close().unwrap();
            }
        }
    }

    #[test]
    fn runtime_cleanup_sqlite_commit_hook_abort_is_already_rolled_back() {
        let sandbox = Sandbox::new("runtime-commit-hook");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        db.c().commit_hook(Some(|| true));
        let error = db.begin_root(b"root", &path("D:\\Fixture")).unwrap_err();
        assert!(matches!(error, LibraryError::Sql(_)), "{error:?}");
        assert!(db.c().is_autocommit());
        assert_eq!(db.revision().unwrap(), 0);
        db.c().commit_hook(None::<fn() -> bool>);
        db.close().unwrap();
    }

    #[test]
    fn runtime_cleanup_preexisting_transaction_rejects_operation() {
        let sandbox = Sandbox::new("runtime-active-transaction");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        db.c().execute_batch("BEGIN").unwrap();
        let error = db
            .runtime_transaction::<()>(|_| panic!("must not enter uncertain transaction"))
            .unwrap_err();
        assert!(matches!(
            error,
            LibraryError::RuntimeCleanup {
                primary: None,
                cleanup: None
            }
        ));
        db.c().execute_batch("ROLLBACK").unwrap();
        db.close().unwrap();
    }

    #[test]
    fn date_upsert_exact_values_missing_rows_and_source_changes() {
        let sandbox = Sandbox::new("date-exact-upsert");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        for (index, date) in ["", "2026-10-14", "音楽😀", "DATE", "date", " date "]
            .into_iter()
            .enumerate()
        {
            let mut imported = row(index);
            imported.date = date.into();
            db.apply_batch(&[imported], None, &cancel).unwrap();
            let id = state(&db, index).0;
            let before = db.revision().unwrap();
            let mut changed = row(index);
            changed.date = date.into();
            changed.title = "Changed source title".into();
            changed.modified_ns = Some(8);
            db.apply_batch(&[changed], None, &cancel).unwrap();
            assert_eq!(db.revision().unwrap(), before + 1);
            assert_eq!(state(&db, index).0, id);
            assert_eq!(state(&db, index).4, "Changed source title");
            assert_eq!(
                db.c()
                    .query_row(
                        "SELECT date FROM track_dates WHERE track_id=?1",
                        [id],
                        |r| r.get::<_, String>(0)
                    )
                    .unwrap(),
                date
            );
            db.c()
                .execute("DELETE FROM track_dates WHERE track_id=?1", [id])
                .unwrap();
            let mut repaired = row(index);
            repaired.date = date.into();
            db.apply_batch(&[repaired], None, &cancel).unwrap();
            assert_eq!(
                db.c()
                    .query_row(
                        "SELECT date FROM track_dates WHERE track_id=?1",
                        [id],
                        |r| r.get::<_, String>(0)
                    )
                    .unwrap(),
                date
            );
            let mut replaced = row(index);
            replaced.date = format!("{date}x");
            db.apply_batch(&[replaced], None, &cancel).unwrap();
            let key: Vec<u8> = db
                .c()
                .query_row("SELECT date_sort_key FROM tracks WHERE id=?1", [id], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(
                super::super::sort_keys::decode(&key).unwrap(),
                format!("{date}x").to_ascii_lowercase()
            );
        }
        db.close().unwrap();
    }

    #[test]
    fn date_upsert_bounded_mechanism_measurement() {
        use rusqlite::functions::FunctionFlags;
        use std::sync::atomic::AtomicUsize;
        let sandbox = Sandbox::new("date-mechanism");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        for index in 0..MAX_IMPORT_ROWS {
            let mut imported = row(index);
            imported.date = match index % 3 {
                0 => "",
                1 => "2026-10-14",
                _ => "音楽😀",
            }
            .into();
            db.apply_batch(&[imported], None, &cancel).unwrap();
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        db.c()
            .create_scalar_function(
                "kouphonic_key",
                1,
                FunctionFlags::SQLITE_UTF8
                    | FunctionFlags::SQLITE_DETERMINISTIC
                    | FunctionFlags::SQLITE_INNOCUOUS,
                move |context| {
                    observed.fetch_add(1, Ordering::Relaxed);
                    Ok(super::super::sort_keys::encode(
                        context.get_raw(0).as_str()?,
                    ))
                },
            )
            .unwrap();
        let legacy = DATE_UPSERT_SQL
            .strip_suffix(" WHERE track_dates.date IS NOT excluded.date")
            .unwrap();
        for (label, sql, expected) in [
            ("unconditional", legacy, MAX_IMPORT_ROWS),
            ("conditional", DATE_UPSERT_SQL, 0),
        ] {
            calls.store(0, Ordering::Relaxed);
            let before = db.c().total_changes();
            db.runtime_transaction(|tx| {
                let mut dates = tx.prepare_cached(sql)?;
                for index in 0..MAX_IMPORT_ROWS {
                    let date = match index % 3 {
                        0 => "",
                        1 => "2026-10-14",
                        _ => "音楽😀",
                    };
                    dates.execute(params![format!("identity-{index}").as_bytes(), date])?;
                }
                Ok(())
            })
            .unwrap();
            let changes = db.c().total_changes() - before;
            let key_calls = calls.load(Ordering::Relaxed);
            println!(
                "DATE_MECHANISM variant={label} rows={MAX_IMPORT_ROWS} total_changes={changes} key_calls={key_calls}"
            );
            assert_eq!(key_calls, expected);
            assert_eq!(changes, (expected * 2) as u64);
        }
        // Exercise real parsed-row reimports too: changed source facts bypass
        // the scanner's unchanged-source shortcut, while Date stays identical.
        calls.store(0, Ordering::Relaxed);
        let before = db.c().total_changes();
        let changed: Vec<_> = (0..MAX_IMPORT_ROWS)
            .map(|index| {
                let mut imported = row(index);
                imported.date = match index % 3 {
                    0 => "",
                    1 => "2026-10-14",
                    _ => "音楽😀",
                }
                .into();
                imported.title = format!("Reimported {index}");
                imported.modified_ns = Some(8);
                imported.file_bytes = Some(88_246);
                imported
            })
            .collect();
        assert_eq!(
            db.apply_batch(&changed, None, &cancel).unwrap(),
            MAX_IMPORT_ROWS
        );
        let key_calls = calls.load(Ordering::Relaxed);
        let changes = db.c().total_changes() - before;
        println!(
            "DATE_MECHANISM variant=actual-source-change-reimport rows={MAX_IMPORT_ROWS} total_changes={changes} key_calls={key_calls}"
        );
        assert_eq!(key_calls, 0);
        assert_eq!(changes, (MAX_IMPORT_ROWS + 1) as u64);
        db.close().unwrap();
    }

    pub(super) fn path(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }
    pub(super) fn row(index: usize) -> ImportRow {
        ImportRow {
            path_key: format!("identity-{index}").into_bytes(),
            original_path: path(&format!("D:\\Fixtures\\曲{index}.wav")),
            title: format!("Title {index}"),
            artist: "Artist".into(),
            album: "Album".into(),
            date: String::new(),
            sort_key: format!("title {index:08}"),
            search_key: format!("title {index} artist album"),
            duration_frames: Some(44_100),
            sample_rate: Some(44_100),
            channels: Some(2),
            file_bytes: Some(88_244),
            modified_ns: Some(7),
        }
    }
    fn count(db: &Database) -> i64 {
        db.c()
            .query_row("SELECT count(*) FROM tracks", [], |r| r.get(0))
            .unwrap()
    }
    pub(super) fn state(db: &Database, index: usize) -> (i64, Option<i64>, i64, i64, String) {
        db.c()
            .query_row(
                "SELECT id,(SELECT source_id FROM source_memberships WHERE track_id=tracks.id ORDER BY source_id LIMIT 1),coalesce((SELECT scan_generation FROM source_memberships WHERE track_id=tracks.id ORDER BY source_id LIMIT 1),0),missing,title FROM tracks WHERE path_key=?1",
                [format!("identity-{index}").as_bytes()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap()
    }

    #[test]
    fn validates_all_text_paths_numbers_and_owned_capacity_before_writes() {
        let sandbox = Sandbox::new("import-validation");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        for field in 0..5 {
            let mut invalid = row(1);
            match field {
                0 => invalid.title.push('\0'),
                1 => invalid.artist.push('\0'),
                2 => invalid.album.push('\0'),
                3 => invalid.sort_key.push('\0'),
                _ => invalid.search_key.push('\0'),
            }
            assert!(matches!(
                db.apply_batch(&[row(0), invalid], None, &cancel),
                Err(LibraryError::InvalidImport)
            ));
        }
        for bytes in [vec![1], vec![0, 0], vec![1; MAX_PATH_BYTES + 2]] {
            let mut invalid = row(0);
            invalid.original_path = bytes;
            assert!(invalid.validate().is_err());
        }
        let mut surrogate = row(0);
        surrogate.original_path = vec![0, 0xd8];
        surrogate.validate().unwrap();
        db.apply_batch(&[surrogate], None, &cancel).unwrap();
        assert_eq!(
            db.c()
                .query_row("SELECT original_path FROM tracks", [], |r| r
                    .get::<_, Vec<u8>>(0))
                .unwrap(),
            [0, 0xd8]
        );
        let mut invalid = row(1);
        invalid.title = "x".repeat(MAX_IMPORT_TAG_BYTES + 1);
        assert!(invalid.validate().is_err());
        let mut invalid = row(1);
        invalid.title = "x".repeat(MAX_IMPORT_TAG_BYTES);
        invalid.artist.clear();
        invalid.album.clear();
        invalid.path_key = vec![1; MAX_PATH_BYTES];
        invalid.original_path = vec![1; MAX_PATH_BYTES];
        invalid.search_key = "s".repeat(98_304);
        assert!(invalid.validate().is_err());
        let mut invalid = row(1);
        invalid.title = String::with_capacity(MAX_IMPORT_ROW_BYTES);
        invalid.title.push('x');
        assert!(invalid.validate().is_err());
        for (rate, channels, bytes, duration) in [
            (0, 2, 1, 1),
            (768001, 2, 1, 1),
            (1, 0, 1, 1),
            (1, 33, 1, 1),
            (1, 1, -1, 1),
            (1, 1, 1, -1),
        ] {
            let mut invalid = row(1);
            invalid.sample_rate = Some(rate);
            invalid.channels = Some(channels);
            invalid.file_bytes = Some(bytes);
            invalid.duration_frames = Some(duration);
            assert!(invalid.validate().is_err());
        }
        assert_eq!(count(&db), 1);
        assert_eq!(db.revision().unwrap(), 1);
    }

    #[test]
    fn row_and_byte_batch_limits_are_independent() {
        let sandbox = Sandbox::new("import-batch-bounds");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        let rows: Vec<_> = (0..MAX_IMPORT_ROWS + 1).map(row).collect();
        assert!(db.apply_batch(&rows, None, &cancel).is_err());
        let rows: Vec<_> = (0..6)
            .map(|index| {
                let mut r = row(index);
                r.title = "x".repeat(45_000);
                r.search_key = "s".repeat(45_000);
                r.validate().unwrap();
                r
            })
            .collect();
        assert!(db.apply_batch(&rows, None, &cancel).is_err());
        assert_eq!(count(&db), 0);
        assert_eq!(db.revision().unwrap(), 0);
        db.apply_batch(&[], None, &cancel).unwrap();
        assert_eq!(db.revision().unwrap(), 0);
        let rows: Vec<_> = (0..MAX_IMPORT_ROWS).map(row).collect();
        assert_eq!(
            db.apply_batch(&rows, None, &cancel).unwrap(),
            MAX_IMPORT_ROWS
        );
        assert_eq!(db.revision().unwrap(), 1);
    }

    #[test]
    fn unchanged_key_batches_validate_capacity_without_generation_only_revision() {
        let sandbox = Sandbox::new("import-touch-batch");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        let first = db.begin_root(b"root", &path("D:\\Fixtures")).unwrap();
        let rows: Vec<_> = (0..32).map(row).collect();
        db.apply_batch(&rows, Some(first), &cancel).unwrap();
        db.complete_root(first).unwrap();
        let next = db.begin_root(b"root", &path("D:\\Fixtures")).unwrap();
        let keys: Vec<_> = rows.iter().map(|row| row.path_key.clone()).collect();
        let before = db.revision().unwrap();
        assert_eq!(db.touch_seen_batch(&keys, Some(next), &cancel).unwrap(), 32);
        assert_eq!(db.revision().unwrap(), before);
        assert_eq!(db.touch_seen_batch(&keys, Some(next), &cancel).unwrap(), 0);
        assert_eq!(db.revision().unwrap(), before);
        let mut oversized = Vec::with_capacity(MAX_IMPORT_BATCH_BYTES);
        oversized.push(1);
        assert!(
            db.touch_seen_batch(&[oversized], Some(next), &cancel)
                .is_err()
        );
        assert!(
            db.touch_seen_batch(&vec![vec![1]; 33], Some(next), &cancel)
                .is_err()
        );
        assert_eq!(db.revision().unwrap(), before);
        let another = db.begin_root(b"root", &path("D:\\Fixtures")).unwrap();
        let before = db.revision().unwrap();
        assert!(matches!(
            db.touch_seen_batch(&keys, Some(another), &AtomicBool::new(true)),
            Err(LibraryError::ImportCancelled)
        ));
        assert_eq!(db.revision().unwrap(), before);
        assert_eq!(state(&db, 0).2, next.generation);
        assert_eq!(state(&db, 0).4, "Title 0");
    }

    #[test]
    fn missing_candidates_and_explicit_marks_are_four_bounded_completed_owner_rows() {
        let sandbox = Sandbox::new("import-missing-candidates");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        let first = db.begin_root(b"root", &path("D:\\Fixtures")).unwrap();
        let mut rows: Vec<_> = (0..5).map(row).collect();
        for (index, row) in rows.iter_mut().enumerate() {
            row.path_key = vec![1; MAX_PATH_BYTES];
            row.path_key[0] = (index + 1) as u8;
            row.original_path = vec![1; MAX_PATH_BYTES];
        }
        db.apply_batch(&rows, Some(first), &cancel).unwrap();
        db.complete_root(first).unwrap();
        db.apply_batch(&[row(99)], None, &cancel).unwrap();
        let direct_id = state(&db, 99).0;
        let second = db.begin_root(b"root", &path("D:\\Fixtures")).unwrap();
        assert!(db.missing_candidates(second).is_err());
        assert!(db.mark_missing_ids(second, &[1], &cancel).is_err());
        db.complete_root(second).unwrap();
        let candidates = db.missing_candidates(second).unwrap();
        assert_eq!(candidates.len(), MAX_MISSING_CANDIDATES);
        let bytes = std::mem::size_of::<Vec<MissingCandidate>>()
            + candidates.capacity() * std::mem::size_of::<MissingCandidate>()
            + candidates
                .iter()
                .map(|row| row.key.capacity() + row.path.capacity())
                .sum::<usize>();
        assert!(bytes <= MAX_MISSING_CANDIDATE_BYTES);
        assert!(
            candidates
                .iter()
                .all(|row| row.key.len() == MAX_PATH_BYTES && row.path.len() == MAX_PATH_BYTES)
        );
        // The filesystem owner found the first candidate still present, so its
        // post-completion acknowledgement protects it from any stale mark ID.
        db.touch_seen_batch(&[candidates[0].key.clone()], Some(second), &cancel)
            .unwrap();
        let before = db.revision().unwrap();
        let ids = [
            candidates[0].id,
            candidates[1].id,
            candidates[2].id,
            direct_id,
        ];
        assert_eq!(db.mark_missing_ids(second, &ids, &cancel).unwrap(), 2);
        assert_eq!(db.revision().unwrap(), before + 1);
        assert_eq!(state(&db, 99).3, 0);
        let remaining = db.missing_candidates(second).unwrap();
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().all(|row| row.id > candidates[2].id));
        assert!(
            db.mark_missing_ids(second, &[1; MAX_MISSING_CANDIDATES + 1], &cancel)
                .is_err()
        );
        assert!(db.mark_missing_ids(second, &[0], &cancel).is_err());
        let before = db.revision().unwrap();
        assert!(matches!(
            db.mark_missing_ids(second, &[remaining[0].id], &AtomicBool::new(true)),
            Err(LibraryError::ImportCancelled)
        ));
        assert_eq!(db.revision().unwrap(), before);
        assert!(db.missing_candidates(first).is_err());
        assert!(
            db.mark_missing_ids(first, &[remaining[0].id], &cancel)
                .is_err()
        );
        assert!(
            db.touch_seen_batch(&[remaining[0].key.clone()], Some(first), &cancel)
                .is_err()
        );
    }

    #[test]
    fn repeated_upsert_preserves_id_and_missing_facts_are_not_cache_hits() {
        let sandbox = Sandbox::new("import-upsert");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        let mut r = row(0);
        db.apply_batch(&[row(0)], None, &cancel).unwrap();
        let original = state(&db, 0).0;
        assert!(
            !db.unchanged(&r.path_key, r.file_bytes.unwrap(), 7, &r.original_path)
                .unwrap()
        );
        assert!(
            !db.unchanged(&r.path_key, r.file_bytes.unwrap() + 1, 7, &r.original_path)
                .unwrap()
        );
        r.original_path = path("D:\\Fixtures\\renamed.wav");
        assert!(
            !db.unchanged(&r.path_key, r.file_bytes.unwrap(), 7, &r.original_path)
                .unwrap()
        );
        r.title = "Renamed".into();
        db.apply_batch(&[r], None, &cancel).unwrap();
        assert_eq!(state(&db, 0).0, original);
        assert_eq!(state(&db, 0).4, "Renamed");
    }

    #[test]
    fn direct_and_overlapping_sources_attach_independent_memberships() {
        let sandbox = Sandbox::new("import-membership");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        let file = db
            .begin_source(SourceKind::File, b"file", &row(0).original_path)
            .unwrap();
        db.apply_batch(&[row(0)], Some(file), &cancel).unwrap();
        db.complete_root(file).unwrap();
        let first = db.begin_root(b"one", &path(r"D:\Fixtures")).unwrap();
        db.apply_batch(&[row(0), row(1)], Some(first), &cancel)
            .unwrap();
        db.complete_root(first).unwrap();
        let second = db.begin_root(b"two", &path(r"D:\Fixtures\nested")).unwrap();
        db.apply_batch(&[row(0), row(1), row(2)], Some(second), &cancel)
            .unwrap();
        db.complete_root(second).unwrap();
        let memberships: i64 = db
            .c()
            .query_row("SELECT count(*) FROM source_memberships", [], |r| r.get(0))
            .unwrap();
        assert_eq!(memberships, 6);
        assert_eq!(count(&db), 3);
        db.remove_source(crate::worker::SourceId::new(first.id).unwrap(), None)
            .unwrap();
        assert_eq!(count(&db), 3);
    }

    #[test]
    fn generations_are_persisted_unique_even_after_aborted_scan_and_reopen() {
        let sandbox = Sandbox::new("import-generation");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let aborted = db.begin_root(b"root", &path("D:\\Fixtures")).unwrap();
        assert!(db.sweep_missing(aborted, &AtomicBool::new(false)).is_err());
        db.close().unwrap();
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let next = db.begin_root(b"root", &path("D:\\Fixtures")).unwrap();
        assert_eq!(next.id, aborted.id);
        assert!(next.generation > aborted.generation);
        assert_eq!(
            db.c()
                .query_row("SELECT completed_generation FROM sources", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        db.complete_root(next).unwrap();
        assert!(db.complete_root(aborted).is_err());
        assert!(db.sweep_missing(aborted, &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn completed_source_stages_four_at_a_time_then_deletes_final_membership() {
        let sandbox = Sandbox::new("import-staged-sweep");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        let first = db.begin_root(b"root", &path(r"D:\Fixtures")).unwrap();
        for start in (0..258).step_by(32) {
            let rows: Vec<_> = (start..(start + 32).min(258)).map(row).collect();
            db.apply_batch(&rows, Some(first), &cancel).unwrap();
        }
        db.complete_root(first).unwrap();
        let second = db.begin_root(b"root", &path(r"D:\Fixtures")).unwrap();
        db.touch_seen(&row(0).path_key, Some(second), &cancel)
            .unwrap();
        assert!(db.missing_candidates(second).is_err());
        db.complete_root(second).unwrap();
        let mut cursor = 0;
        let mut staged = 0;
        loop {
            let batch = db.missing_candidates_after(second, cursor).unwrap();
            if batch.is_empty() {
                break;
            }
            assert!(batch.len() <= 4);
            cursor = batch.last().unwrap().id;
            let ids: Vec<_> = batch.iter().map(|r| r.id).collect();
            staged += db.mark_missing_ids(second, &ids, &cancel).unwrap();
            assert_eq!(count(&db), 258);
        }
        assert_eq!(staged, 257);
        assert_eq!(db.finalize_source(second, &cancel).unwrap(), 257);
        assert_eq!(count(&db), 1);
        assert_eq!(state(&db, 0).4, "Title 0");
    }

    #[test]
    fn cancellation_before_and_during_transaction_preserves_rows_and_revision() {
        let sandbox = Sandbox::new("import-cancel");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let flag = Arc::new(AtomicBool::new(true));
        assert!(matches!(
            db.apply_batch(&[row(0)], None, &flag),
            Err(LibraryError::ImportCancelled)
        ));
        flag.store(false, Ordering::Release);
        let callback_flag = Arc::clone(&flag);
        let mut calls = 0;
        db.c().progress_handler(
            1,
            Some(move || {
                calls += 1;
                if calls >= 200 {
                    callback_flag.store(true, Ordering::Release);
                }
                false
            }),
        );
        let rows: Vec<_> = (0..32).map(row).collect();
        let result = db.apply_batch(&rows, None, &flag);
        db.c().progress_handler(0, None::<fn() -> bool>);
        assert!(matches!(result, Err(LibraryError::ImportCancelled)));
        assert_eq!(count(&db), 0);
        assert_eq!(db.revision().unwrap(), 0);
        db.close().unwrap();
        let db = Database::open(sandbox.paths.clone()).unwrap();
        assert_eq!(count(&db), 0);
        assert_eq!(db.revision().unwrap(), 0);
    }

    #[test]
    fn cancellation_inside_completion_and_missing_mark_preserves_pending_changes() {
        let sandbox = Sandbox::new("import-completion-cancel");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let scan = db.begin_root(b"root", &path("D:\\Fixture")).unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let callback = Arc::clone(&flag);
        db.c().progress_handler(
            1,
            Some(move || {
                callback.store(true, Ordering::Release);
                false
            }),
        );
        let revision = db.revision().unwrap();
        flag.store(false, Ordering::Release);
        assert!(matches!(
            db.complete_root_cancellable(scan, &flag),
            Err(LibraryError::ImportCancelled)
        ));
        db.c().progress_handler(0, None::<fn() -> bool>);
        let completed: i64 = db
            .c()
            .query_row(
                "SELECT completed_generation FROM sources WHERE id=?1",
                [scan.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(completed, 0);
        assert_eq!(db.revision().unwrap(), revision);
        flag.store(false, Ordering::Release);
        db.apply_batch(&[row(0)], Some(scan), &flag).unwrap();
        db.complete_root(scan).unwrap();
        let next = db.begin_root(b"root", &path("D:\\Fixture")).unwrap();
        db.complete_root(next).unwrap();
        let candidates = db.missing_candidates(next).unwrap();
        assert_eq!(candidates.len(), 1);
        let revision = db.revision().unwrap();
        let callback = Arc::clone(&flag);
        db.c().progress_handler(
            1,
            Some(move || {
                callback.store(true, Ordering::Release);
                false
            }),
        );
        assert!(matches!(
            db.mark_missing_ids(next, &[candidates[0].id], &flag),
            Err(LibraryError::ImportCancelled)
        ));
        db.c().progress_handler(0, None::<fn() -> bool>);
        assert_eq!(count(&db), 1);
        assert_eq!(db.revision().unwrap(), revision);
    }

    #[test]
    fn sqlite_full_rolls_back_earlier_batch_rows_and_revision_then_reopens() {
        let sandbox = Sandbox::new("import-full");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        db.apply_batch(&[row(0)], None, &cancel).unwrap();
        let pages: u32 = db
            .c()
            .pragma_query_value(None, "page_count", |r| r.get(0))
            .unwrap();
        db.c()
            .pragma_update(None, "max_page_count", pages + 2)
            .unwrap();
        let mut large = row(2);
        large.title = "x".repeat(45_000);
        large.search_key = "s".repeat(45_000);
        let error = db.apply_batch(&[row(1), large], None, &cancel).unwrap_err();
        assert!(
            matches!(error, LibraryError::Sql(rusqlite::Error::SqliteFailure(code, _)) if code.code == rusqlite::ErrorCode::DiskFull)
        );
        assert_eq!(count(&db), 1);
        assert_eq!(db.revision().unwrap(), 1);
        db.close().unwrap();
        let db = Database::open(sandbox.paths.clone()).unwrap();
        assert_eq!(count(&db), 1);
        assert_eq!(state(&db, 0).4, "Title 0");
        assert_eq!(db.revision().unwrap(), 1);
    }

    #[cfg(windows)]
    pub(super) fn process_observation() -> (serde_json::Value, u64) {
        use windows_sys::Win32::{
            Foundation::FILETIME,
            System::{
                ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
                Threading::{GetCurrentProcess, GetProcessTimes},
            },
        };
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        counters.cb = std::mem::size_of_val(&counters) as u32;
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // Read-only metrics for this explicitly launched fixture process.
        unsafe {
            assert_ne!(
                K32GetProcessMemoryInfo(
                    GetCurrentProcess(),
                    (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                    counters.cb
                ),
                0
            );
            assert_ne!(
                GetProcessTimes(
                    GetCurrentProcess(),
                    &mut created,
                    &mut exited,
                    &mut kernel,
                    &mut user
                ),
                0
            );
        }
        let ticks = |value: FILETIME| {
            (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
        };
        (
            serde_json::json!({
                "private_bytes":counters.PrivateUsage,
                "working_set_bytes":counters.WorkingSetSize,
                "lifetime_peak_commit_bytes":counters.PeakPagefileUsage,
                "lifetime_peak_working_set_bytes":counters.PeakWorkingSetSize,
            }),
            ticks(kernel) + ticks(user),
        )
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Release-only bounded fake-row mutation diagnostic at 1k/10k/100k; no audio files or parser"]
    fn synthetic_mutation_diagnostic() {
        if cfg!(debug_assertions) {
            panic!("Run with --release");
        }
        const MARKER: &str = "M1B_MUTATION_DIAGNOSTIC ";
        let Some(requested) = std::env::var_os("KOUPHONIC_MUTATION_DIAGNOSTIC_ROWS") else {
            // Fresh process per scale keeps the lifetime peaks attributable to
            // that scale, including its harness/startup rather than prior scales.
            for tracks in [1_000, 10_000, 100_000] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "database::import::tests::synthetic_mutation_diagnostic",
                        "--ignored",
                        "--nocapture",
                        "--test-threads=1",
                    ])
                    .env("KOUPHONIC_MUTATION_DIAGNOSTIC_ROWS", tracks.to_string())
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "Child failed: {} {}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                let stdout = String::from_utf8(output.stdout).unwrap();
                let result = stdout
                    .lines()
                    .find_map(|line| line.split_once(MARKER).map(|(_, json)| json))
                    .expect("child mutation receipt");
                println!("{MARKER}{result}");
            }
            return;
        };
        let tracks: usize = requested.to_str().unwrap().parse().unwrap();
        assert!([1_000, 10_000, 100_000].contains(&tracks));
        let sandbox = Sandbox::new("fake-row-mutation-diagnostic");
        let (before, _) = process_observation();
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let scan = db
            .begin_root(b"fake-fixture-root", &path("D:\\FakeMutationFixture"))
            .unwrap();
        let cancel = AtomicBool::new(false);
        let batches = tracks.div_ceil(MAX_IMPORT_ROWS);
        let sample_stride = batches.div_ceil(1000);
        let mut samples = Vec::with_capacity(batches.div_ceil(sample_stride));
        let mut max_batch_owned_bytes = 0;
        let (_, cpu_before) = process_observation();
        let started = std::time::Instant::now();
        for (batch_index, start) in (0..tracks).step_by(MAX_IMPORT_ROWS).enumerate() {
            let mut rows = Vec::with_capacity(MAX_IMPORT_ROWS);
            for index in start..(start + MAX_IMPORT_ROWS).min(tracks) {
                rows.push(row(index));
            }
            let bytes = std::mem::size_of::<Vec<ImportRow>>()
                + (rows.capacity() - rows.len()) * std::mem::size_of::<ImportRow>()
                + rows.iter().map(ImportRow::owned_bytes).sum::<usize>();
            max_batch_owned_bytes = max_batch_owned_bytes.max(bytes);
            assert!(bytes <= MAX_IMPORT_BATCH_BYTES);
            let batch_started = std::time::Instant::now();
            db.apply_batch(&rows, Some(scan), &cancel).unwrap();
            if batch_index.is_multiple_of(sample_stride) {
                samples.push(batch_started.elapsed().as_secs_f64() * 1000.0);
            }
        }
        db.complete_root(scan).unwrap();
        assert!(db.missing_candidates(scan).unwrap().is_empty());
        let mutation_wall_ms = started.elapsed().as_secs_f64() * 1000.0;
        let (after_mutation, cpu_after) = process_observation();
        assert_eq!(count(&db), tracks as i64);
        let (_, repeat_cpu_before) = process_observation();
        let repeat_started = std::time::Instant::now();
        let repeat_scan = db
            .begin_root(b"fake-fixture-root", &path("D:\\FakeMutationFixture"))
            .unwrap();
        let mut max_owned_key_batch_bytes = 0;
        for start in (0..tracks).step_by(MAX_IMPORT_ROWS) {
            let mut keys = Vec::with_capacity(MAX_IMPORT_ROWS);
            for index in start..(start + MAX_IMPORT_ROWS).min(tracks) {
                let key = format!("identity-{index}").into_bytes();
                let original = path(&format!("D:\\Fixtures\\曲{index}.wav"));
                // This synthetic SQL-only cohort has no admitted technical
                // facts. Seen batching remains independent of cache admission.
                assert!(!db.unchanged(&key, 88_244, 7, &original).unwrap());
                keys.push(key);
            }
            let bytes = std::mem::size_of::<Vec<Vec<u8>>>()
                + keys.capacity() * std::mem::size_of::<Vec<u8>>()
                + keys.iter().map(Vec::capacity).sum::<usize>();
            max_owned_key_batch_bytes = max_owned_key_batch_bytes.max(bytes);
            assert!(bytes <= MAX_IMPORT_BATCH_BYTES);
            assert_eq!(
                db.touch_seen_batch(&keys, Some(repeat_scan), &cancel)
                    .unwrap(),
                keys.len()
            );
        }
        db.complete_root(repeat_scan).unwrap();
        assert!(db.missing_candidates(repeat_scan).unwrap().is_empty());
        let repeat_wall_ms = repeat_started.elapsed().as_secs_f64() * 1000.0;
        let (after_repeat, repeat_cpu_after) = process_observation();
        let revision = db.revision().unwrap();
        db.close().unwrap();
        let db_bytes = std::fs::metadata(sandbox.paths.database_path())
            .unwrap()
            .len();
        let reopen_started = std::time::Instant::now();
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let reopen_ms = reopen_started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(count(&db), tracks as i64);
        assert_eq!(db.revision().unwrap(), revision);
        let (after_reopen, _) = process_observation();
        db.close().unwrap();
        let (after_close, _) = process_observation();
        samples.sort_by(f64::total_cmp);
        assert!(samples.len() <= 1000);
        println!(
            "{MARKER}{}",
            serde_json::json!({
                "tracks":tracks,"batches":batches,"max_owned_batch_bytes":max_batch_owned_bytes,
                "batch_rows_limit":MAX_IMPORT_ROWS,"batch_bytes_limit":MAX_IMPORT_BATCH_BYTES,
                "mutation_wall_ms":mutation_wall_ms,"process_cpu_ms":(cpu_after-cpu_before) as f64 / 10_000.0,
            "unchanged_repeat_wall_ms":repeat_wall_ms,"unchanged_repeat_process_cpu_ms":(repeat_cpu_after-repeat_cpu_before) as f64 / 10_000.0,"max_owned_key_batch_bytes":max_owned_key_batch_bytes,
                "batch_latency":{"samples":samples.len(),"stride":sample_stride,"median_ms":samples[samples.len()/2],"p95_ms":samples[(samples.len()*95).div_ceil(100)-1],"sample_max_ms":samples[samples.len()-1]},
                "db_bytes":db_bytes,"reopen_ms":reopen_ms,"revision":revision,
            "memory_before":before,"memory_after_mutation":after_mutation,"memory_after_unchanged_repeat":after_repeat,"memory_after_reopen":after_reopen,"memory_after_close":after_close,
                "input_provenance":"Original deterministic fake identities/UTF16LE paths and short Unicode tags; no files enumerated or metadata decoded",
            "scope":"Fresh Release child per scale, real bounded apply_batch DELETE/FULL transactions; warm uncontrolled storage/background; mutation wall/CPU includes row construction and final completion; repeat includes per-key minimal lookup, constructed identity/path, batched32-key touch and root begin/completion; batch samples cover only apply_batch; lifetime peaks include harness/setup/repeat/reopen; no scanner/parser/audio/low-spec/public-scale or process-cap claim",
            })
        );
    }
}
