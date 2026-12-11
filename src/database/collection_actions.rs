//! Admitted immutable track captures. Navigation owns the scope, while the
//! action independently owns capture rows and generation lifetime pins.
use super::{Database, LibraryError, collection_selection::Scope};
use crate::{collections::*, query::TrackId};
use rusqlite::params;

impl Database {
    pub(crate) fn shuffle_action_capture_step(
        &self,
        scope: &Scope,
        capture: i64,
        after: Option<u64>,
        seed: u64,
    ) -> Result<(Option<u64>, usize), LibraryError> {
        self.check_action_source(scope, capture)?;
        self.runtime_transaction(|tx| {
            let ids = {
                let mut stmt = tx.prepare_cached("SELECT track_id FROM selection_rows WHERE set_id=?1 AND track_id>?2 ORDER BY track_id LIMIT 128")?;
                stmt.query_map(params![capture, after.unwrap_or(0)], |r| r.get::<_, i64>(0))?
                    .collect::<Result<Vec<_>, _>>()?
            };
            // One statement per bounded transaction avoids per-member prepares
            // without retaining another connection-cache entry between chunks.
            if !ids.is_empty() {
                let mut update = tx.prepare("UPDATE selection_rows SET ordinal=-1,ranked=0,blank=0,sort_key=?3,tie=track_id WHERE set_id=?1 AND track_id=?2")?;
                for id in &ids {
                    // A fixed keyed permutation gives reproducible random order;
                    // SQL's existing captured-order index owns sorting and bounds.
                    let mut x = (*id as u64).wrapping_add(seed).wrapping_add(0x9e3779b97f4a7c15);
                    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
                    x ^= x >> 31;
                    update.execute(params![capture, id, x.to_be_bytes().as_slice()])?;
                }
            }
            Ok((
                if ids.len() == MAX_MEMBERSHIP_BATCH {
                    ids.last().map(|id| *id as u64)
                } else {
                    None
                },
                ids.len(),
            ))
        })
    }
    pub(crate) fn feed_shuffled_action_capture(
        &self,
        scope: &Scope,
        capture: i64,
        draft: MembershipDraft,
    ) -> Result<(usize, bool), LibraryError> {
        self.check_action_source(scope, capture)?;
        self.runtime_transaction(|tx| {
            let mut tracks = Vec::new();
            {
                let mut stmt = tx.prepare_cached("SELECT track_id FROM selection_rows INDEXED BY selection_order_asc WHERE set_id=?1 AND ranked=0 ORDER BY blank,sort_key,tie LIMIT 128")?;
                let mut rows = stmt.query([capture])?;
                while let Some(row) = rows.next()? {
                    tracks.push(TrackId::new(row.get(0)?)?);
                }
            }
            // Staging and the consumed capture bits share the original
            // transaction. A late marking failure must roll back both.
            super::collections::stage_chunk(tx, draft, &tracks)?;
            if !tracks.is_empty() {
                let mut update = tx.prepare("UPDATE selection_rows SET ranked=1,ordinal=track_id WHERE set_id=?1 AND track_id=?2")?;
                for track in &tracks {
                    update.execute(params![capture, track.get()])?;
                }
            }
            Ok((tracks.len(), tracks.len() < MAX_MEMBERSHIP_BATCH))
        })
    }
    /// Constant-size handoff from the sealed generation. No membership scan or
    /// count runs here; count was accumulated during the bounded Stage1 build.
    pub(crate) fn prepared_action_head(
        &self,
        draft: MembershipDraft,
    ) -> Result<(Option<TrackId>, u64), LibraryError> {
        if self.membership_snapshot_outcome(draft)? != SnapshotOutcome::Sealed {
            return Err(CollectionError::Stale.into());
        }
        let (first, count): (Option<i64>, u64) = self.c().query_row(
            "SELECT (SELECT track_id FROM collection_members WHERE generation=?1 ORDER BY ordinal LIMIT 1),physical_count FROM collection_generations WHERE id=?1 AND status=1",
            [draft.0.get()], |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((first.map(TrackId::new).transpose()?, count))
    }
    // Only the focused state tests can inject transaction failures and inspect
    // retained staging counters. No connection escapes in production.
    #[cfg(test)]
    pub(crate) fn action_test_connection(&self) -> &rusqlite::Connection {
        self.c()
    }
    pub(crate) fn check_action_source(
        &self,
        scope: &Scope,
        capture: i64,
    ) -> Result<(), LibraryError> {
        // Deliberately do not require a live scope row after action admission.
        // Retiring UI navigation cannot revoke the transferred capture.
        if self.revision()? != scope.library {
            return Err(CollectionError::Stale.into());
        }
        if let Some(stamp) = scope.collection()
            && self.collection_summary(stamp.id)?.stamp != stamp
        {
            return Err(CollectionError::Stale.into());
        }
        let ready: bool = self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM selection_sets WHERE id=?1 AND kind=1 AND state=2)",
            [capture],
            |r| r.get(0),
        )?;
        if !ready {
            return Err(CollectionError::Stale.into());
        }
        Ok(())
    }

    /// SQL owns the full set. This fixed batch and the continuation advance only
    /// after Stage1's transactional availability/dedup work succeeds.
    pub(crate) fn stage_action_capture(
        &self,
        draft: MembershipDraft,
        scope: &Scope,
        capture: i64,
        after: Option<u64>,
    ) -> Result<(Option<u64>, usize), LibraryError> {
        self.check_action_source(scope, capture)?;
        // Capture order belongs to SQL. Retain only this bounded track batch
        // and its final ordinal, rather than a second vector of row tuples.
        let mut tracks = Vec::new();
        let mut last = None;
        {
            let mut statement = self.c().prepare_cached(
                "SELECT track_id,ordinal FROM selection_rows WHERE set_id=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 128",
            )?;
            let mut rows = statement.query(params![capture, after.map_or(-1, |v| v as i64)])?;
            while let Some(row) = rows.next()? {
                tracks.push(TrackId::new(row.get(0)?)?);
                last = Some(row.get(1)?);
            }
        }
        self.stage_membership_chunk(draft, &tracks)?;
        let next = if tracks.len() == MAX_MEMBERSHIP_BATCH {
            last
        } else {
            None
        };
        Ok((next, tracks.len()))
    }
}
