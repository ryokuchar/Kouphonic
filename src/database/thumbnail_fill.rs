//! Session-only FILE TEMP obligations on the original SQL connection. Persistent
//! DB14 bytes/schema and the music sources are never changed by this ledger.
use super::*;
use crate::metadata::artwork::background::{Advance, Control, Pass, Scope, Token};

const DDL: &str = "CREATE TEMP TABLE IF NOT EXISTS thumbnail_fill_scopes(
 source INTEGER PRIMARY KEY CHECK(source>0), ceiling INTEGER NOT NULL CHECK(ceiling>=0),
 cohort INTEGER NOT NULL CHECK(cohort>0), request INTEGER NOT NULL CHECK(request>0),
 replay INTEGER NOT NULL DEFAULT 0 CHECK(replay>=0), after_track INTEGER NOT NULL DEFAULT 0 CHECK(after_track>=0),
 done INTEGER NOT NULL DEFAULT 0 CHECK(done IN(0,1)), turn INTEGER NOT NULL) STRICT;
 CREATE TEMP TABLE IF NOT EXISTS thumbnail_visible_checks(
 track INTEGER PRIMARY KEY, cohort INTEGER NOT NULL, replay INTEGER NOT NULL) STRICT;
 CREATE INDEX IF NOT EXISTS temp.thumbnail_visible_checks_cohort
 ON thumbnail_visible_checks(cohort,track);
 CREATE INDEX IF NOT EXISTS temp.thumbnail_fill_schedule
 ON thumbnail_fill_scopes(cohort,replay,done,turn,source);";
fn number(value: u64) -> Result<i64, LibraryError> {
    i64::try_from(value).map_err(|_| LibraryError::InvalidImport)
}
impl Database {
    pub(crate) fn thumbnail_fill_ledger_init(&self) -> Result<(), LibraryError> {
        let exists: bool = self.c().query_row("SELECT EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE name='thumbnail_fill_schedule')", [], |r| r.get(0))?;
        if exists { return Ok(()); }
        let forced: bool = self.c().query_row("SELECT sqlite_compileoption_used('TEMP_STORE=3')", [], |r| r.get(0))?;
        let mode: i64 = self.c().query_row("PRAGMA temp_store", [], |r| r.get(0))?;
        let cache: i64 = self.c().query_row("PRAGMA temp.cache_size", [], |r| r.get(0))?;
        if forced || mode != 1 || cache != -64 { return Err(LibraryError::ReadOnlyStorage); }
        let page: u64 = self.c().query_row("PRAGMA temp.page_size", [], |r| r.get(0))?;
        if page == 0 { return Err(LibraryError::InvalidSchema); }
        let maximum = MAX_STARTUP_DATABASE_BYTES / page;
        let current: u64 = self.c().query_row("PRAGMA temp.max_page_count", [], |r| r.get(0))?;
        if current > maximum {
            let actual: u64 = self.c().query_row(&format!("PRAGMA temp.max_page_count={maximum}"), [], |r| r.get(0))?;
            if actual > maximum { return Err(LibraryError::ReadOnlyStorage); }
        }
        self.c().execute_batch(DDL)?;
        Ok(())
    }
    pub(crate) fn thumbnail_fill_enqueue(&self, scope: Scope, request: u64, cohort: u64) -> Result<(), LibraryError> {
        self.thumbnail_fill_ledger_init()?;
        let request = number(request)?;
        self.c().execute("INSERT INTO temp.thumbnail_fill_scopes(source,ceiling,cohort,request,turn) VALUES(?1,?2,?3,?4,-?4)
          ON CONFLICT(source) DO UPDATE SET
          ceiling=CASE WHEN thumbnail_fill_scopes.cohort=excluded.cohort THEN max(thumbnail_fill_scopes.ceiling,excluded.ceiling) ELSE excluded.ceiling END,
          cohort=excluded.cohort,request=excluded.request,replay=0,after_track=0,done=0,turn=excluded.turn
          WHERE excluded.cohort>=thumbnail_fill_scopes.cohort",
          params![scope.source, scope.ceiling, number(cohort)?, request])?;
        Ok(())
    }
    pub(crate) fn thumbnail_fill_record(&self, scan: import::RootScan, request: u64, control: &Control)
        -> Result<Option<Scope>, LibraryError> {
        let Some(cohort) = control.reservation(request) else { return Ok(None); };
        #[cfg(test)]
        control.record_checkpoint_for_test();
        let result = self.thumbnail_fill_scope(scan).and_then(|scope| {
            self.thumbnail_fill_enqueue(scope, request, cohort)?;
            control.recorded(cohort);
            Ok(scope)
        });
        match result {
            Ok(scope) => Ok(Some(scope)),
            Err(error @ LibraryError::RuntimeCleanup { .. }) => Err(error),
            Err(error) => {
                // This optional operation follows completed library commits.
                // Its failure is explicit; it cannot fail/roll back the import.
                control.record_failure(request, cohort, scan.id, &error.to_string()); Ok(None)
            }
        }
    }
    pub(crate) fn thumbnail_fill_cleanup(&self, cohort: u64) -> Result<bool, LibraryError> {
        // Empty cleanup is read-only: no TEMP ledger is created just to clean
        // it. This path never seeks membership, opens media or decodes pixels.
        let (scopes, visible_checks): (bool, bool) = self.c().query_row("SELECT
          EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE name='thumbnail_fill_scopes'),
          EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE name='thumbnail_visible_checks')",
            [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        // Future cohorts are never cleanup authority, even if Clear races.
        let cohort = number(cohort)?;
        let removed = if scopes {
            self.c().execute("DELETE FROM temp.thumbnail_fill_scopes WHERE source IN
              (SELECT source FROM temp.thumbnail_fill_scopes WHERE cohort<?1 ORDER BY cohort LIMIT 32)", [cohort])?
        } else { 0 };
        let checked = if visible_checks {
            self.c().execute("DELETE FROM temp.thumbnail_visible_checks WHERE track IN
              (SELECT track FROM temp.thumbnail_visible_checks WHERE cohort<?1 ORDER BY cohort,track LIMIT 32)", [cohort])?
        } else { 0 };
        Ok(removed == 32 || checked == 32)
    }
    pub(crate) fn thumbnail_visible_checked(&self, pass: Pass, track: TrackId) -> Result<bool, LibraryError> {
        let (counted, pending) = self.thumbnail_check_state(pass, track, 0)?;
        if pending {
            self.thumbnail_remember_check(pass, track)?;
        }
        Ok(pending && !counted)
    }
    fn thumbnail_check_state(&self, pass: Pass, track: TrackId, exclude_source: i64)
        -> Result<(bool, bool), LibraryError> {
        let mut statement = self.c().prepare_cached("
          SELECT EXISTS(
            SELECT 1 FROM temp.thumbnail_visible_checks WHERE track=?1 AND cohort=?2 AND replay=?3)
          OR EXISTS(
            SELECT 1 FROM source_memberships m JOIN temp.thumbnail_fill_scopes s ON s.source=m.source_id
            WHERE m.track_id=?1 AND s.cohort=?2 AND s.replay=?3 AND s.after_track>=?1 AND s.ceiling>=?1),
          EXISTS(
            SELECT 1 FROM source_memberships m JOIN temp.thumbnail_fill_scopes s ON s.source=m.source_id
            WHERE m.track_id=?1 AND s.cohort=?2 AND s.ceiling>=?1 AND s.source<>?4
              AND (s.replay<?3 OR (s.replay=?3 AND s.done=0 AND s.after_track<?1)))")?;
        Ok(statement.query_row(
            params![track.get(), number(pass.cohort)?, number(pass.replay)?, exclude_source],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }
    fn thumbnail_remember_check(&self, pass: Pass, track: TrackId) -> Result<(), LibraryError> {
        self.c().prepare_cached("
          INSERT INTO temp.thumbnail_visible_checks(track,cohort,replay) VALUES(?1,?2,?3)
          ON CONFLICT(track) DO UPDATE SET cohort=excluded.cohort,replay=excluded.replay
          WHERE thumbnail_visible_checks.replay<excluded.replay")?
            .execute(params![track.get(), number(pass.cohort)?, number(pass.replay)?])?;
        Ok(())
    }
    /// Single-source checks need only their cursor. Remember successful work
    /// shared by overlapping registrations atomically with the cursor advance.
    pub(crate) fn thumbnail_fill_advance(&self, token: Token, advance: Advance)
        -> Result<(bool, bool), LibraryError> {
        let track = match advance {
            Advance::Checked(track) | Advance::Unavailable(track) => track,
            Advance::End { removed } => {
                return Ok((self.thumbnail_fill_ack(token, token.scope.ceiling, removed)?, false));
            }
        };
        let pass = Pass::from(token);
        let (counted, pending_alias) = self.thumbnail_check_state(pass, track, token.scope.source)?;
        let ack = if pending_alias && matches!(advance, Advance::Checked(_)) {
            self.runtime_transaction(|_| {
                let ack = self.thumbnail_fill_ack(token, track.get(), false)?;
                if ack {
                    self.thumbnail_remember_check(pass, track)?;
                }
                Ok(ack)
            })?
        } else {
            self.thumbnail_fill_ack(token, track.get(), false)?
        };
        Ok((ack, ack && !counted))
    }
    pub(crate) fn thumbnail_fill_next(&self, token: Token)
        -> Result<(Option<TrackId>, i64), LibraryError> {
        let mut statement = self.c().prepare_cached("
          SELECT m.track_id, EXISTS(SELECT 1 FROM temp.thumbnail_visible_checks c
                                   WHERE c.track=m.track_id AND c.cohort=?4 AND c.replay=?5)
          FROM source_memberships m
          WHERE m.source_id=?1 AND m.track_id>?2 AND m.track_id<=?3
          ORDER BY m.track_id LIMIT 32")?;
        let mut rows = statement.query(
            params![token.scope.source, token.scope.after, token.scope.ceiling,
                number(token.cohort)?, number(token.replay)?],
        )?;
        let mut after = token.scope.after;
        while let Some(row) = rows.next()? {
            let track = row.get(0)?;
            if !row.get::<_, bool>(1)? {
                return Ok((Some(TrackId::new(track)?), after));
            }
            after = track;
        }
        Ok((None, after))
    }
    pub(crate) fn thumbnail_fill_registered(&self, source: i64) -> Result<bool, LibraryError> {
        self.c().query_row("SELECT EXISTS(SELECT 1 FROM sources WHERE id=?1)",
            [source], |r| r.get(0)).map_err(Into::into)
    }
    pub(crate) fn thumbnail_fill_pending(&self, token: Token) -> Result<(Option<(Scope, i64)>, bool), LibraryError> {
        let cohort = number(token.cohort)?; let replay = number(token.replay)?;
        let row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(Scope, i64)> {
            let saved: i64 = r.get(3)?;
            Ok((Scope { source: r.get(0)?, ceiling: r.get(1)?, after: if saved == replay { r.get(4)? } else { 0 } }, r.get(2)?))
        };
        // Split the predicates so completed rows are never linearly scanned to
        // find one pending grant. Both seeks use the fixed scheduling index.
        let old = self.c().prepare_cached("SELECT source,ceiling,request,replay,after_track FROM temp.thumbnail_fill_scopes
          WHERE cohort=?1 AND replay<?2 ORDER BY replay,done,turn,source LIMIT 1")?
            .query_row(params![cohort, replay], row).optional()?;
        let next = if old.is_some() { old } else {
            self.c().prepare_cached("SELECT source,ceiling,request,replay,after_track FROM temp.thumbnail_fill_scopes
              WHERE cohort=?1 AND replay=?2 AND done=0 ORDER BY turn,source LIMIT 1")?
                .query_row(params![cohort, replay], row).optional()?
        };
        Ok((next, false))
    }
    pub(crate) fn thumbnail_fill_current(&self, token: Token) -> Result<bool, LibraryError> {
        self.c().prepare_cached("SELECT EXISTS(SELECT 1 FROM temp.thumbnail_fill_scopes
          WHERE source=?1 AND cohort=?2 AND request=?3 AND ceiling=?4)")?.query_row(
          params![token.scope.source, number(token.cohort)?, token.scope_request, token.scope.ceiling], |r| r.get(0)).map_err(Into::into)
    }
    pub(crate) fn thumbnail_fill_ack(&self, token: Token, after: i64, removed: bool) -> Result<bool, LibraryError> {
        if after < token.scope.after || after > token.scope.ceiling { return Err(LibraryError::InvalidImport); }
        let n = if removed {
            self.c().execute("DELETE FROM temp.thumbnail_fill_scopes WHERE source=?1 AND cohort=?2 AND request=?3 AND ceiling=?4",
                params![token.scope.source, number(token.cohort)?, token.scope_request, token.scope.ceiling])?
        } else {
            self.c().prepare_cached("UPDATE temp.thumbnail_fill_scopes SET replay=?5,after_track=?6,done=?7,turn=?8
              WHERE source=?1 AND cohort=?2 AND request=?3 AND ceiling=?4")?.execute(
              params![token.scope.source, number(token.cohort)?, token.scope_request, token.scope.ceiling,
                number(token.replay)?, after, after == token.scope.ceiling, token.turn])?
        };
        Ok(n == 1)
    }
}

#[cfg(test)]
#[path = "../../dev/tests/thumbnail_scope_ledger.rs"]
mod tests;
