//! Immutable menu captures. Checkbox first-write preservation freezes state at
//! opening without a proportional SQL UPDATE or blocking later toggles.
use super::{
    Database, LibraryError,
    collection_selection::{Scope, insert_selection_set},
};
use crate::{
    collections::{CollectionError, selection::SelectionProgress},
    query::TrackId,
};
use rusqlite::params;

impl Database {
    pub(crate) fn begin_selection_capture(
        &self,
        scope: &Scope,
        row: Option<TrackId>,
    ) -> Result<i64, LibraryError> {
        self.check_selection_scope(scope)?;
        if let Some(track) = row {
            self.validate_selection_point(scope, track)?;
        }
        self.runtime_transaction(|tx| {
            let id=insert_selection_set(tx,1)?;
            if let Some(row) = row {
                // One fixed row, regardless of the number of checked tracks.
                // Ordinal zero is local to this single-row capture, not a claim
                // about its rank among other displayed rows.
                tx.execute("INSERT INTO selection_rows(set_id,track_id,ordinal,ranked,checked) VALUES(?1,?2,0,1,1)",params![id,row.get()])?;
                tx.execute("UPDATE selection_sets SET row_count=1,rank_count=1,checked_count=1,state=2 WHERE id=?1",[id])?;
            }
            Ok(id)
        })
    }
    pub(crate) fn step_selection_capture(
        &self,
        scope: &Scope,
        id: i64,
    ) -> Result<SelectionProgress, LibraryError> {
        self.check_selection_scope(scope)?;
        let progress = self.selection_progress(id, 0)?;
        if progress.complete {
            return Ok(progress);
        }
        if !self.selection_progress(scope.id, 0)?.complete {
            let preparation = self.step_selection_scope(scope)?;
            return self.selection_progress(id, preparation.inspected);
        }
        let after: i64 = self.c().query_row(
            "SELECT scan_after FROM selection_sets WHERE id=?1 AND kind=1 AND state=0",
            [id],
            |r| r.get(0),
        )?;
        let mut s=self.c().prepare_cached("SELECT track_id,ordinal,CASE WHEN frozen_epoch=?2 THEN frozen_checked ELSE checked END FROM selection_rows WHERE set_id=?1 AND track_id>?3 ORDER BY track_id LIMIT 128")?;
        let rows: Vec<(i64, i64, bool)> = s
            .query_map(params![scope.id, id, after], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_, _>>()?;
        drop(s);
        self.runtime_transaction(|tx| {
            let mut inserted=0;
            // Compile once for the bounded chunk rather than once per selected
            // row. Keep the statement local and release it before updating the
            // capture receipt; all rows and scan progress still commit together.
            if rows.iter().any(|r| r.2) {
                let mut insert = tx.prepare("INSERT INTO selection_rows(set_id,track_id,ordinal,ranked,checked) VALUES(?1,?2,?3,1,1)")?;
                for (track,ordinal,checked) in &rows {
                    if *checked {inserted+=insert.execute(params![id,track,ordinal])?;}
                }
            }
            tx.execute("UPDATE selection_sets SET row_count=row_count+?2,rank_count=rank_count+?2,checked_count=checked_count+?2,scan_after=?3,state=?4 WHERE id=?1",params![id,inserted,rows.last().map_or(after,|r|r.0),if rows.len()<128 {2} else {0}])?;
            Ok(())
        })?;
        self.selection_progress(id, rows.len())
    }
    pub(crate) fn check_capture_ready(&self, scope: &Scope, id: i64) -> Result<(), LibraryError> {
        self.check_selection_scope(scope)?;
        if !self.selection_progress(id, 0)?.complete {
            return Err(CollectionError::Busy.into());
        }
        Ok(())
    }
}
