//! SQL-owned playlist checkbox captures and generation lifetime references.
use super::{Database, LibraryError};
use crate::{
    collections::playlists::{DeleteOutcome, DeleteReceipt},
    collections::*,
};
use rusqlite::{OptionalExtension, params};

// Four physical owners, including retired owners awaiting explicit reclamation.
// Scope rows are sparse checkbox values; capture rows own indexed generation
// references until bounded reclamation. No generation FK/cascade owns cleanup.
pub(super) const SETS_DDL: &str = "CREATE TABLE playlist_sets(id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id>0),kind INTEGER NOT NULL CHECK(kind IN (0,1)),state INTEGER NOT NULL CHECK(state BETWEEN 0 AND 5),catalog INTEGER NOT NULL CHECK(catalog>=0),library INTEGER NOT NULL CHECK(library>=0),descending INTEGER NOT NULL CHECK(descending IN (0,1)),row_count INTEGER NOT NULL DEFAULT 0 CHECK(row_count>=0),after_id INTEGER NOT NULL CHECK(after_id>=0),capture_id INTEGER NOT NULL DEFAULT 0 CHECK(capture_id>=0),playlist_after INTEGER NOT NULL DEFAULT -1 CHECK(playlist_after>=-1),member_after INTEGER NOT NULL DEFAULT -1 CHECK(member_after>=-1),union_count INTEGER NOT NULL DEFAULT 0 CHECK(union_count>=0),shuffle_after INTEGER NOT NULL DEFAULT -1 CHECK(shuffle_after>=-1),rng BLOB NOT NULL DEFAULT x'0000000000000000' CHECK(length(rng)=8),feed_after INTEGER NOT NULL DEFAULT -1 CHECK(feed_after>=-1),feed_key BLOB NOT NULL DEFAULT x'' CHECK(length(feed_key) IN (0,16)),delete_total INTEGER CHECK(delete_total>=0),deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted>=0),skipped INTEGER NOT NULL DEFAULT 0 CHECK(skipped>=0),cancelled INTEGER NOT NULL DEFAULT 0 CHECK(cancelled IN (0,1)),CHECK(deleted+skipped<=coalesce(delete_total,0))) STRICT";
pub(super) const ROWS_DDL: &str = "CREATE TABLE playlist_rows(set_id INTEGER NOT NULL REFERENCES playlist_sets(id),playlist_id INTEGER NOT NULL CHECK(playlist_id>0),ordinal INTEGER NOT NULL CHECK(ordinal>=0),generation INTEGER CHECK(generation>0),revision INTEGER NOT NULL DEFAULT 0 CHECK(revision>=0),captured_name TEXT CHECK(length(captured_name) BETWEEN 1 AND 128 AND length(CAST(captured_name AS BLOB))<=512 AND instr(captured_name,char(0))=0),checked INTEGER NOT NULL DEFAULT 0 CHECK(checked IN (0,1)),frozen_epoch INTEGER NOT NULL DEFAULT 0 CHECK(frozen_epoch>=0),frozen_checked INTEGER NOT NULL DEFAULT 0 CHECK(frozen_checked IN (0,1)),PRIMARY KEY(set_id,playlist_id),UNIQUE(set_id,ordinal)) STRICT";
pub(super) const ORDER_DDL: &str = "CREATE TABLE playlist_order(set_id INTEGER NOT NULL REFERENCES playlist_sets(id),track_id INTEGER NOT NULL CHECK(track_id>0),ordinal INTEGER NOT NULL CHECK(ordinal>=0),random_key BLOB NOT NULL DEFAULT x'' CHECK(length(random_key) IN (0,16)),PRIMARY KEY(set_id,track_id),UNIQUE(set_id,ordinal)) STRICT";

fn allocate(
    tx: &rusqlite::Transaction<'_>,
    kind: i64,
    catalog: u64,
    library: u64,
    descending: bool,
) -> Result<i64, LibraryError> {
    let count: usize = tx.query_row("SELECT count(*) FROM playlist_sets", [], |r| r.get(0))?;
    if count >= 4 {
        return Err(CollectionError::Busy.into());
    }
    tx.execute("INSERT INTO playlist_sets(kind,state,catalog,library,descending,after_id) VALUES(?1,0,?2,?3,?4,?5)",params![kind,catalog,library,descending,if descending {i64::MAX} else {0}])?;
    Ok(tx.last_insert_rowid())
}
fn check(c: &rusqlite::Connection, id: i64) -> Result<(), LibraryError> {
    let fresh: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM playlist_sets WHERE id=?1 AND state<4 AND catalog=(SELECT catalog_revision FROM collection_state WHERE singleton=1) AND library=(SELECT revision FROM library_state WHERE singleton=1))",[id],|r|r.get(0))?;
    if !fresh {
        return Err(CollectionError::Stale.into());
    }
    Ok(())
}
fn row(c: &rusqlite::Connection, playlist: PlaylistId) -> Result<(i64, u64), LibraryError> {
    c.query_row(
        "SELECT head,revision FROM collections WHERE id=?1 AND kind=2",
        [playlist.get()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?
    .ok_or_else(|| CollectionError::Stale.into())
}
impl Database {
    pub(crate) fn playlist_open_scope(
        &self,
        catalog: u64,
        descending: bool,
    ) -> Result<i64, LibraryError> {
        if self.collection_state()?.catalog_revision != catalog {
            return Err(CollectionError::Stale.into());
        }
        self.runtime_transaction(|tx| {
            let id = allocate(tx, 0, catalog, self.revision()?, descending)?;
            // Scope after_id is otherwise unused (capture IDs own scan cursors).
            // Reuse that scalar as the transactionally maintained checked count.
            tx.execute("UPDATE playlist_sets SET after_id=0 WHERE id=?1", [id])?;
            Ok(id)
        })
    }
    pub(crate) fn playlist_open_detail_scope(
        &self,
        expected: CollectionStamp,
        expected_name: &str,
    ) -> Result<(i64, u64), LibraryError> {
        self.runtime_transaction(|tx| {
            if !matches!(expected.id, CollectionId::Playlist(_)) {
                return Err(CollectionError::Stale.into());
            }
            super::collections::check_stamp(tx, expected)?;
            let name_matches: bool = tx.query_row(
                "SELECT name=?2 FROM collections WHERE id=?1",
                params![expected.id.get(), expected_name],
                |r| r.get(0),
            )?;
            if !name_matches {
                return Err(CollectionError::Stale.into());
            }
            let catalog = tx.query_row(
                "SELECT catalog_revision FROM collection_state WHERE singleton=1",
                [],
                |r| r.get(0),
            )?;
            let id = allocate(tx, 0, catalog, expected.library_revision, false)?;
            Ok((id, catalog))
        })
    }
    pub(crate) fn playlist_point(
        &self,
        scope: i64,
        playlist: PlaylistId,
    ) -> Result<bool, LibraryError> {
        check(self.c(), scope)?;
        row(self.c(), playlist)?;
        Ok(self.c().query_row("SELECT coalesce((SELECT checked FROM playlist_rows WHERE set_id=?1 AND playlist_id=?2),0)",params![scope,playlist.get()],|r|r.get(0))?)
    }
    pub(crate) fn playlist_checked_count(&self, scope: i64) -> Result<u64, LibraryError> {
        check(self.c(), scope)?;
        Ok(self.c().query_row(
            "SELECT after_id FROM playlist_sets WHERE id=?1 AND kind=0 AND state=0",
            [scope],
            |r| r.get(0),
        )?)
    }
    pub(crate) fn playlist_click(
        &self,
        scope: i64,
        playlist: PlaylistId,
        checked: bool,
    ) -> Result<(), LibraryError> {
        check(self.c(), scope)?;
        row(self.c(), playlist)?;
        self.runtime_transaction(|tx| {
            let capture:i64=tx.query_row("SELECT capture_id FROM playlist_sets WHERE id=?1 AND kind=0 AND state=0",[scope],|r|r.get(0))?;
            let old:bool=tx.query_row("SELECT coalesce((SELECT checked FROM playlist_rows WHERE set_id=?1 AND playlist_id=?2),0)",params![scope,playlist.get()],|r|r.get(0))?;
            // Absence already means unchecked. A repeated value must not grow
            // durable scratch or rewrite a capture's frozen observation.
            if old == checked { return Ok(()); }
            let inserted=tx.execute("INSERT OR IGNORE INTO playlist_rows(set_id,playlist_id,ordinal) VALUES(?1,?2,?2)",params![scope,playlist.get()])?;
            tx.execute("UPDATE playlist_rows SET frozen_checked=CASE WHEN ?4>0 AND frozen_epoch<>?4 THEN checked ELSE frozen_checked END,frozen_epoch=CASE WHEN ?4>0 THEN ?4 ELSE frozen_epoch END,checked=?3 WHERE set_id=?1 AND playlist_id=?2",params![scope,playlist.get(),checked,capture])?;
            tx.execute("UPDATE playlist_sets SET row_count=row_count+?2,after_id=after_id+?3 WHERE id=?1",params![scope,inserted,i64::from(checked)-i64::from(old)])?;
            Ok(())
        })
    }
    /// Scan physical catalog IDs, then filter kind. LIMIT bounds candidates,
    /// including queues, so sparse/offscreen playlist values cannot be missed.
    pub(crate) fn playlist_all_step(
        &self,
        scope: i64,
        after: i64,
        checked: bool,
    ) -> Result<(i64, usize, usize, u64), LibraryError> {
        check(self.c(), scope)?;
        self.runtime_transaction(|tx| {
            let capture:i64=tx.query_row("SELECT capture_id FROM playlist_sets WHERE id=?1 AND kind=0 AND state=0",[scope],|r|r.get(0))?;
            let mut stmt=tx.prepare_cached("SELECT id,kind FROM collections WHERE id>?1 ORDER BY id LIMIT 128")?;
            let rows=stmt.query_map([after],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?.collect::<Result<Vec<_>,_>>()?;
            drop(stmt);
            let (mut inserted,mut delta,mut applied)=(0,0,0);
            for &(id,kind) in &rows {
                if kind!=2 {continue;}
                let old:Option<bool>=tx.query_row("SELECT checked FROM playlist_rows WHERE set_id=?1 AND playlist_id=?2",params![scope,id],|r|r.get(0)).optional()?;
                // Progress counts visited playlists, including unchanged ones.
                // Keep an unchecked sparse scope sparse even during Clear all.
                applied+=1;
                if old.unwrap_or(false)==checked {continue;}
                inserted+=usize::from(old.is_none());
                tx.execute("INSERT INTO playlist_rows(set_id,playlist_id,ordinal,checked,frozen_epoch,frozen_checked) VALUES(?1,?2,?2,?3,?4,0) ON CONFLICT(set_id,playlist_id) DO UPDATE SET frozen_checked=CASE WHEN ?4>0 AND frozen_epoch<>?4 THEN checked ELSE frozen_checked END,frozen_epoch=CASE WHEN ?4>0 THEN ?4 ELSE frozen_epoch END,checked=?3",params![scope,id,checked,capture])?;
                let old=old.unwrap_or(false);
                delta+=i64::from(checked)-i64::from(old);
            }
            tx.execute("UPDATE playlist_sets SET row_count=row_count+?2,after_id=after_id+?3 WHERE id=?1",params![scope,inserted,delta])?;
            let count=tx.query_row("SELECT after_id FROM playlist_sets WHERE id=?1",[scope],|r|r.get(0))?;
            Ok((rows.last().map_or(after,|r|r.0),rows.len(),applied,count))
        })
    }
    pub(crate) fn playlist_open_capture(
        &self,
        scope: i64,
        single: Option<PlaylistId>,
    ) -> Result<i64, LibraryError> {
        check(self.c(), scope)?;
        if let Some(id) = single {
            row(self.c(), id)?;
        }
        self.runtime_transaction(|tx| {
            let (catalog,library,descending):(u64,u64,bool)=tx.query_row("SELECT catalog,library,descending FROM playlist_sets WHERE id=?1 AND kind=0 AND state=0",[scope],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            let id=allocate(tx,1,catalog,library,descending)?;
            if let Some(playlist)=single {
                let (generation,revision)=row(tx,playlist)?;
                tx.execute("INSERT INTO playlist_rows(set_id,playlist_id,ordinal,generation,revision,captured_name) VALUES(?1,?2,0,?3,?4,(SELECT name FROM collections WHERE id=?2))",params![id,playlist.get(),generation,revision])?;
                tx.execute("UPDATE playlist_sets SET state=1,row_count=1 WHERE id=?1",[id])?;
            } else {
                tx.execute("UPDATE playlist_sets SET capture_id=?2 WHERE id=?1",params![scope,id])?;
            }
            Ok(id)
        })
    }
    pub(crate) fn playlist_open_single_capture_expected(
        &self,
        scope: i64,
        expected: CollectionStamp,
    ) -> Result<i64, LibraryError> {
        self.runtime_transaction(|tx| {
            check(tx, scope)?;
            let CollectionId::Playlist(playlist) = expected.id else {
                return Err(CollectionError::Stale.into());
            };
            let basis: Option<(u64, u64, bool)> = tx.query_row(
                "SELECT catalog,library,descending FROM playlist_sets WHERE id=?1 AND kind=0 AND state=0",
                [scope], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ).optional()?;
            let (catalog, library, descending) = basis.ok_or(CollectionError::Stale)?;
            super::collections::check_stamp(tx, expected)?;
            let id = allocate(tx, 1, catalog, library, descending)?;
            tx.execute("INSERT INTO playlist_rows(set_id,playlist_id,ordinal,generation,revision,captured_name) VALUES(?1,?2,0,?3,?4,(SELECT name FROM collections WHERE id=?2))",
                params![id, playlist.get(), expected.generation.get(), expected.revision])?;
            tx.execute("UPDATE playlist_sets SET state=1,row_count=1 WHERE id=?1", [id])?;
            Ok(id)
        })
    }
    pub(crate) fn playlist_build_capture(
        &self,
        scope: i64,
        id: i64,
    ) -> Result<(usize, bool, u64), LibraryError> {
        check(self.c(), id)?;
        self.runtime_transaction(|tx| {
            let (state,descending,after,mut count):(i64,bool,i64,u64)=tx.query_row("SELECT state,descending,after_id,row_count FROM playlist_sets WHERE id=?1 AND kind=1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
            if state==1 {return Ok((0,true,count));}
            if state!=0 {return Err(CollectionError::Stale.into());}
            let sql=if descending {"SELECT playlist_id,CASE WHEN frozen_epoch=?3 THEN frozen_checked ELSE checked END FROM playlist_rows WHERE set_id=?1 AND playlist_id<=?2 ORDER BY playlist_id DESC LIMIT 128"} else {"SELECT playlist_id,CASE WHEN frozen_epoch=?3 THEN frozen_checked ELSE checked END FROM playlist_rows WHERE set_id=?1 AND playlist_id>?2 ORDER BY playlist_id LIMIT 128"};
            let mut stmt=tx.prepare_cached(sql)?;
            let rows=stmt.query_map(params![scope,after,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?)))?.collect::<Result<Vec<_>,_>>()?;
            drop(stmt);
            for &(pid,selected) in &rows {
                if selected {
                    let (generation,revision)=row(tx,PlaylistId::new(pid)?)?;
                    tx.execute("INSERT INTO playlist_rows(set_id,playlist_id,ordinal,generation,revision,captured_name) VALUES(?1,?2,?3,?4,?5,(SELECT name FROM collections WHERE id=?2))",params![id,pid,count,generation,revision])?;
                    count+=1;
                }
            }
            let complete=rows.len()<128;
            tx.execute("UPDATE playlist_sets SET state=?2,row_count=?3,after_id=?4 WHERE id=?1",params![id,i64::from(complete),count,rows.last().map_or(after,|r|if descending {r.0-1} else {r.0})])?;
            Ok((rows.len(),complete,count))
        })
    }
    pub(crate) fn playlist_ready(&self, id: i64) -> Result<(), LibraryError> {
        check(self.c(), id)?;
        let ready: bool = self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM playlist_sets WHERE id=?1 AND kind=1 AND state=1)",
            [id],
            |r| r.get(0),
        )?;
        if !ready {
            return Err(CollectionError::Stale.into());
        }
        Ok(())
    }
    pub(crate) fn playlist_admit(&self, id: i64, seed: u64) -> Result<(), LibraryError> {
        self.playlist_ready(id)?;
        self.runtime_transaction(|tx| {
            tx.execute(
                "UPDATE playlist_sets SET state=2,rng=?2 WHERE id=?1",
                params![id, seed.to_be_bytes().as_slice()],
            )?;
            Ok(())
        })
    }
    pub(crate) fn playlist_check_source(&self, id: i64) -> Result<(), LibraryError> {
        check(self.c(), id)
    }
    pub(crate) fn playlist_retire(&self, id: i64) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            tx.execute("UPDATE playlist_sets SET state=5 WHERE id=?1", [id])?;
            Ok(())
        })
    }
    pub(crate) fn playlist_begin_delete(&self, id: i64) -> Result<(), LibraryError> {
        self.playlist_ready(id)?;
        self.runtime_transaction(|tx| {
            tx.execute(
                "UPDATE playlist_sets SET state=3,playlist_after=-1,delete_total=row_count WHERE id=?1",
                [id],
            )?;
            Ok(())
        })
    }
    pub(crate) fn playlist_delete_outcome(
        &self,
        receipt: DeleteReceipt,
    ) -> Result<Option<DeleteOutcome>, LibraryError> {
        Ok(self.c().query_row("SELECT delete_total,deleted,skipped,state,cancelled FROM playlist_sets WHERE id=?1 AND kind=1 AND delete_total IS NOT NULL AND state IN (3,4,5)",[receipt.get()],|r|Ok(DeleteOutcome {receipt,total:r.get(0)?,deleted:r.get(1)?,skipped:r.get(2)?,complete:r.get::<_,i64>(3)?!=3,cancelled:r.get(4)?})).optional()?)
    }
    pub(crate) fn playlist_delete_step(&self, id: i64) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            let (state,after):(i64,i64)=tx.query_row("SELECT state,playlist_after FROM playlist_sets WHERE id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?)))?;
            if state==4 {return Ok(());}
            if state!=3 {return Err(CollectionError::Stale.into());}
            let next:Option<(i64,i64,i64,u64)>=tx.query_row("SELECT playlist_id,ordinal,generation,revision FROM playlist_rows WHERE set_id=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 1",params![id,after],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
            let Some((pid,ordinal,generation,revision))=next else {tx.execute("UPDATE playlist_sets SET state=4 WHERE id=?1",[id])?;return Ok(());};
            let current:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM collections WHERE id=?1 AND kind=2 AND head=?2 AND revision=?3 AND name=(SELECT captured_name FROM playlist_rows WHERE set_id=?4 AND playlist_id=?1))",params![pid,generation,revision,id],|r|r.get(0))?;
            if current {
                super::collections::retirement_room(tx)?;
                tx.execute("DELETE FROM collections WHERE id=?1 AND kind=2",[pid])?;
                tx.execute("UPDATE collection_generations SET status=3 WHERE id=?1",[generation])?;
                tx.execute("UPDATE collection_state SET playlist_count=playlist_count-1,catalog_revision=catalog_revision+1 WHERE singleton=1",[])?;
            }
            // Progress and reference release are in the exact deletion transaction.
            tx.execute("UPDATE playlist_rows SET generation=NULL WHERE set_id=?1 AND playlist_id=?2",params![id,pid])?;
            tx.execute("UPDATE playlist_sets SET playlist_after=?2,deleted=deleted+?3,skipped=skipped+?4,state=CASE WHEN deleted+skipped+1=row_count THEN 4 ELSE 3 END WHERE id=?1",params![id,ordinal,i64::from(current),i64::from(!current)])?;
            Ok(())
        })
    }
    pub(crate) fn playlist_cancel_delete(&self, id: i64) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            tx.execute(
                "UPDATE playlist_sets SET state=4,cancelled=1 WHERE id=?1 AND state=3",
                [id],
            )?;
            Ok(())
        })
    }
    pub(crate) fn abandon_playlist_scratch(&self) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            tx.execute("UPDATE playlist_sets SET cancelled=CASE WHEN state=3 THEN 1 ELSE cancelled END,state=CASE WHEN state IN (3,4) THEN 4 ELSE 5 END WHERE state<>5",[])?;Ok(())
        })
    }
    pub(crate) fn cleanup_playlist_chunk(
        &self,
        protected: Option<i64>,
    ) -> Result<(usize, bool), LibraryError> {
        self.runtime_transaction(|tx| {
            let id:Option<i64>=tx.query_row("SELECT id FROM playlist_sets WHERE state=5 AND id<>coalesce(?1,0) ORDER BY id LIMIT 1",[protected],|r|r.get(0)).optional()?;
            let Some(id)=id else {return Ok((0,false));};
            let mut removed=tx.execute("DELETE FROM playlist_order WHERE set_id=?1 AND track_id IN (SELECT track_id FROM playlist_order WHERE set_id=?1 ORDER BY track_id LIMIT 128)",[id])?;
            if removed==0 {removed=tx.execute("DELETE FROM playlist_rows WHERE set_id=?1 AND playlist_id IN (SELECT playlist_id FROM playlist_rows WHERE set_id=?1 ORDER BY playlist_id LIMIT 128)",[id])?;
                tx.execute("UPDATE playlist_sets SET row_count=row_count-?2 WHERE id=?1",params![id,removed])?;
            }
            tx.execute("DELETE FROM playlist_sets WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM playlist_rows WHERE set_id=?1) AND NOT EXISTS(SELECT 1 FROM playlist_order WHERE set_id=?1)",[id])?;
            let pending=tx.query_row("SELECT EXISTS(SELECT 1 FROM playlist_sets WHERE state=5)",[],|r|r.get(0))?;
            Ok((removed,pending))
        })
    }
    pub(crate) fn validate_playlist_scratch(&self) -> Result<(), LibraryError> {
        let bad:bool=self.c().query_row("SELECT (SELECT count(*) FROM playlist_sets)>4 OR EXISTS(SELECT 1 FROM playlist_sets s WHERE row_count<>(SELECT count(*) FROM playlist_rows WHERE set_id=s.id) OR (state<>5 AND union_count<>(SELECT count(*) FROM playlist_order WHERE set_id=s.id))) OR EXISTS(SELECT 1 FROM playlist_rows r WHERE generation IS NOT NULL AND NOT EXISTS(SELECT 1 FROM collection_generations WHERE id=r.generation))",[],|r|r.get(0))?;
        if bad {
            return Err(LibraryError::InvalidSchema);
        }
        // Non-retired capture ordinals are a complete 0..row_count prefix:
        // physical count, uniqueness and the ordinal bounds below establish
        // this before recovery/abandonment. Thus consumed ordinal + 1 must
        // equal deleted + skipped, with exactly that prefix's refs released.
        // Retired cleanup removes rows, but original total/cursor/counters stay
        // immutable; only surviving rows are checked against the original total.
        for sql in [
            "SELECT EXISTS(SELECT 1 FROM playlist_sets WHERE (delete_total IS NULL AND (state IN (3,4) OR deleted<>0 OR skipped<>0 OR cancelled<>0)) OR (delete_total IS NOT NULL AND (kind<>1 OR state NOT IN (3,4,5) OR union_count<>0)))",
            "SELECT EXISTS(SELECT 1 FROM playlist_sets WHERE delete_total IS NOT NULL AND (playlist_after<>deleted+skipped-1 OR (state IN (3,4) AND delete_total<>row_count) OR (state=5 AND row_count>delete_total) OR (state=3 AND (cancelled<>0 OR (delete_total>0 AND deleted+skipped>=delete_total))) OR (state IN (4,5) AND ((cancelled=0 AND deleted+skipped<>delete_total) OR (cancelled=1 AND delete_total>0 AND deleted+skipped=delete_total)))))",
            "SELECT EXISTS(SELECT 1 FROM playlist_rows r JOIN playlist_sets s ON s.id=r.set_id WHERE s.delete_total IS NOT NULL AND (r.ordinal>=s.delete_total OR ((r.ordinal<=s.playlist_after)<>(r.generation IS NULL))))",
            "SELECT EXISTS(SELECT 1 FROM playlist_sets WHERE catalog>(SELECT catalog_revision FROM collection_state WHERE singleton=1) OR library>(SELECT revision FROM library_state WHERE singleton=1) OR (kind=0 AND (state NOT IN (0,5) OR union_count<>0 OR deleted<>0 OR skipped<>0 OR delete_total IS NOT NULL)))",
            "SELECT EXISTS(SELECT 1 FROM playlist_rows r JOIN playlist_sets s ON s.id=r.set_id WHERE (s.kind=0 AND (r.generation IS NOT NULL OR r.captured_name IS NOT NULL)) OR (s.kind=1 AND r.captured_name IS NULL) OR (s.kind=1 AND s.state<>5 AND r.ordinal>=s.row_count) OR (s.kind=1 AND s.state IN (0,1,2) AND r.generation IS NULL) OR (s.state IN (3,4) AND ((r.ordinal<=s.playlist_after)<>(r.generation IS NULL))))",
            "SELECT EXISTS(SELECT 1 FROM playlist_order o JOIN playlist_sets s ON s.id=o.set_id WHERE s.state<>5 AND (s.kind<>1 OR s.state<>2 OR o.ordinal>=s.union_count))",
        ] {
            if self.c().query_row(sql, [], |r| r.get::<_, bool>(0))? {
                return Err(LibraryError::InvalidSchema);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../dev/tests/playlist_persistence_review.rs"]
mod persistence_review_tests;
