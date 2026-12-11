//! One globally deduplicated union and one persisted SQL indexed shuffle.
use super::collection_order::{self, OrderCursor, OrderStore};
use super::{Database, LibraryError};
use crate::collections::*;
use rusqlite::{OptionalExtension, params};

impl Database {
    pub(crate) fn playlist_union_step(&self, id: i64) -> Result<(usize, bool), LibraryError> {
        self.playlist_check_source(id)?;
        self.runtime_transaction(|tx| {
            let (playlist_after,member_after,mut count):(i64,i64,u64)=tx.query_row("SELECT playlist_after,member_after,union_count FROM playlist_sets WHERE id=?1 AND state=2",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            let next:Option<(i64,i64)>=tx.query_row("SELECT ordinal,generation FROM playlist_rows WHERE set_id=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 1",params![id,playlist_after],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            let Some((ordinal,generation))=next else {return Ok((0,true));};
            // Read physical candidates first, before availability. Empty live
            // pages retain their physical continuation and yield to playback.
            let mut stmt=tx.prepare_cached("SELECT track_id,ordinal FROM collection_members WHERE generation=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 128")?;
            let rows=stmt.query_map(params![generation,member_after],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?.collect::<Result<Vec<_>,_>>()?;
            drop(stmt);
            for &(track,_) in &rows {
                count+=collection_order::insert_first(tx,OrderStore::Playlist,id,track,count)?;
            }
            let more=rows.len()==128;
            tx.execute("UPDATE playlist_sets SET union_count=?2,playlist_after=?3,member_after=?4 WHERE id=?1",params![id,count,if more {playlist_after} else {ordinal},if more {rows.last().unwrap().1} else {-1}])?;
            Ok((rows.len(),false))
        })
    }
    pub(crate) fn playlist_shuffle_step(&self, id: i64) -> Result<(usize, bool), LibraryError> {
        self.playlist_check_source(id)?;
        self.runtime_transaction(|tx| {
            let (after, rng): (i64, Vec<u8>) = tx.query_row(
                "SELECT shuffle_after,rng FROM playlist_sets WHERE id=?1 AND state=2",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let rng = u64::from_be_bytes(rng.try_into().map_err(|_| LibraryError::InvalidSchema)?);
            let (next, state, inspected) =
                collection_order::shuffle(tx, OrderStore::Playlist, id, after, rng)?;
            // No RNG advancement or cursor survives rollback independently.
            tx.execute(
                "UPDATE playlist_sets SET shuffle_after=?2,rng=?3 WHERE id=?1",
                params![id, next, state.to_be_bytes().as_slice()],
            )?;
            Ok((inspected, inspected < 128))
        })
    }
    pub(crate) fn playlist_feed_step(
        &self,
        id: i64,
        draft: MembershipDraft,
        shuffle: bool,
    ) -> Result<(usize, bool), LibraryError> {
        self.playlist_check_source(id)?;
        self.runtime_transaction(|tx| {
            let (after, key): (i64, Vec<u8>) = tx.query_row(
                "SELECT feed_after,feed_key FROM playlist_sets WHERE id=?1 AND state=2",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let (next, inspected) = collection_order::feed(
                tx,
                OrderStore::Playlist,
                id,
                draft,
                shuffle,
                &OrderCursor { after, key },
            )?;
            if inspected > 0 {
                tx.execute(
                    "UPDATE playlist_sets SET feed_after=?2,feed_key=?3 WHERE id=?1",
                    params![id, next.after, next.key],
                )?;
            }
            Ok((inspected, inspected < 128))
        })
    }
}
