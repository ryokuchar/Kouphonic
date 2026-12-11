//! Collection-only primitives on the existing serialized SQLite/VFS owner.
//! Bulk visibility uses a prepared generation and a constant-row head swap.
use super::{Database, LibraryError};
use crate::{
    collections::*,
    query::{Navigation, TrackId},
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

impl From<CollectionError> for LibraryError {
    fn from(error: CollectionError) -> Self {
        // Keeps policy errors descriptive without extending the worker protocol
        // in this domain/store-only stage. RuntimeCleanup remains unchanged.
        std::io::Error::new(std::io::ErrorKind::InvalidInput, error).into()
    }
}

// Status: 0 preparing, 1 sealed, 2 published head, 3 retired/cancelled.
// Target: 0 temporary replacement, 1 new user queue, 2 new playlist, 3 replacement.
// No generation/member cascade. Dead TrackIds require explicit tombstones.
pub(super) const GENERATIONS_DDL: &str = "CREATE TABLE collection_generations(id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id>0),status INTEGER NOT NULL CHECK(status BETWEEN 0 AND 3),physical_count INTEGER NOT NULL DEFAULT 0 CHECK(physical_count>=0),next_ordinal INTEGER NOT NULL DEFAULT 0 CHECK(next_ordinal>=0),live_count INTEGER CHECK(live_count>=0),count_library_revision INTEGER CHECK(count_library_revision>=0),count_content_revision INTEGER CHECK(count_content_revision>=0),target_kind INTEGER NOT NULL CHECK(target_kind BETWEEN 0 AND 3),target_name TEXT CHECK(length(target_name) BETWEEN 1 AND 128 AND length(CAST(target_name AS BLOB))<=512 AND instr(target_name,char(0))=0),target_id INTEGER CHECK(target_id>0),expected_head INTEGER CHECK(expected_head>0),expected_content_revision INTEGER CHECK(expected_content_revision>=0),expected_library_revision INTEGER NOT NULL CHECK(expected_library_revision>=0),expected_session_revision INTEGER NOT NULL CHECK(expected_session_revision>=0),published_id INTEGER CHECK(published_id>0),published_kind INTEGER CHECK(published_kind BETWEEN 0 AND 2),CHECK((published_id IS NULL)=(published_kind IS NULL)),CHECK((target_kind IN (1,2))=(target_name IS NOT NULL)),CHECK((target_id IS NULL)=(expected_head IS NULL)),CHECK((target_id IS NULL)=(expected_content_revision IS NULL)),CHECK(target_kind<>3 OR target_id IS NOT NULL),CHECK((live_count IS NULL)=(count_library_revision IS NULL)),CHECK((live_count IS NULL)=(count_content_revision IS NULL))) STRICT";
pub(super) const CATALOG_DDL: &str = "CREATE TABLE collections(id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id>0),kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 2),name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 128 AND length(CAST(name AS BLOB))<=512 AND instr(name,char(0))=0),head INTEGER NOT NULL REFERENCES collection_generations(id),revision INTEGER NOT NULL DEFAULT 0 CHECK(revision>=0),last_play INTEGER NOT NULL DEFAULT 0 CHECK(last_play>=0),CHECK(kind<>0 OR name='Temporary Queue'),CHECK(kind<>2 OR last_play=0)) STRICT";
pub(super) const STATE_DDL: &str = "CREATE TABLE collection_state(singleton INTEGER PRIMARY KEY CHECK(singleton=1),catalog_revision INTEGER NOT NULL CHECK(catalog_revision>=0),session_revision INTEGER NOT NULL CHECK(session_revision>=0),play_sequence INTEGER NOT NULL CHECK(play_sequence>=0),selected_queue INTEGER REFERENCES collections(id) ON DELETE SET NULL,playlist_count INTEGER NOT NULL CHECK(playlist_count>=0)) STRICT";
pub(super) const MEMBERS_DDL: &str = "CREATE TABLE collection_members(generation INTEGER NOT NULL REFERENCES collection_generations(id),track_id INTEGER NOT NULL CHECK(track_id>0),ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 0 AND 9223372036854775806),PRIMARY KEY(generation,track_id),UNIQUE(generation,ordinal)) STRICT";
pub(super) const CURSORS_DDL: &str = "CREATE TABLE queue_cursors(queue_id INTEGER PRIMARY KEY REFERENCES collections(id) ON DELETE CASCADE,generation INTEGER NOT NULL,track_id INTEGER NOT NULL,consumed_frames INTEGER NOT NULL CHECK(consumed_frames>=0),sample_rate INTEGER NOT NULL CHECK(sample_rate BETWEEN 1 AND 768000),channels INTEGER NOT NULL CHECK(channels BETWEEN 1 AND 32),total_frames INTEGER CHECK(total_frames>=0),object_key BLOB NOT NULL CHECK(length(object_key) BETWEEN 1 AND 32768),file_bytes INTEGER NOT NULL CHECK(file_bytes>=0),modified_ns INTEGER NOT NULL,stream_fingerprint BLOB NOT NULL CHECK(length(stream_fingerprint) BETWEEN 1 AND 2048),CHECK(total_frames IS NULL OR consumed_frames<=total_frames),FOREIGN KEY(generation,track_id) REFERENCES collection_members(generation,track_id) ON DELETE CASCADE) STRICT";
pub(super) const TOMBSTONES_DDL: &str =
    "CREATE TABLE retired_track_ids(track_id INTEGER PRIMARY KEY CHECK(track_id>0)) STRICT";

#[derive(Default)]
pub(super) struct Pins {
    next: u64,
    slots: Vec<(GenerationPin, MembershipGeneration)>,
}
fn signed(value: u64) -> Result<i64, LibraryError> {
    i64::try_from(value).map_err(|_| CollectionError::Exhausted.into())
}
fn library_revision(c: &Connection) -> Result<u64, LibraryError> {
    Ok(c.query_row(
        "SELECT revision FROM library_state WHERE singleton=1",
        [],
        |r| r.get(0),
    )?)
}
fn typed_id(id: i64, kind: i64) -> Result<CollectionId, LibraryError> {
    Ok(if kind == 2 {
        CollectionId::Playlist(PlaylistId::new(id)?)
    } else {
        CollectionId::Queue(QueueId::new(id)?)
    })
}
fn selected(c: &Connection) -> Result<Option<QueueId>, LibraryError> {
    c.query_row(
        "SELECT selected_queue FROM collection_state WHERE singleton=1",
        [],
        |r| r.get::<_, Option<i64>>(0),
    )?
    .map(QueueId::new)
    .transpose()
    .map_err(Into::into)
}
fn bump_catalog(tx: &Transaction<'_>) -> Result<(), LibraryError> {
    tx.execute(
        "UPDATE collection_state SET catalog_revision=catalog_revision+1 WHERE singleton=1",
        [],
    )?;
    Ok(())
}
fn bump_session(tx: &Transaction<'_>) -> Result<(), LibraryError> {
    tx.execute(
        "UPDATE collection_state SET session_revision=session_revision+1 WHERE singleton=1",
        [],
    )?;
    Ok(())
}
pub(super) fn check_stamp(c: &Connection, stamp: CollectionStamp) -> Result<i64, LibraryError> {
    if library_revision(c)? != stamp.library_revision {
        return Err(CollectionError::Stale.into());
    }
    let kind: Option<i64> = c
        .query_row(
            "SELECT kind FROM collections WHERE id=?1 AND head=?2 AND revision=?3",
            params![
                stamp.id.get(),
                stamp.generation.get(),
                signed(stamp.revision)?
            ],
            |r| r.get(0),
        )
        .optional()?;
    match kind {
        Some(kind) if typed_id(stamp.id.get(), kind)? == stamp.id => Ok(kind),
        _ => Err(CollectionError::Stale.into()),
    }
}
fn stamp_for(c: &Connection, id: CollectionId) -> Result<CollectionStamp, LibraryError> {
    let pair: Option<(i64, i64, u64)> = c
        .query_row(
            "SELECT kind,head,revision FROM collections WHERE id=?1",
            [id.get()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((kind, head, revision)) = pair else {
        return Err(CollectionError::MissingCollection.into());
    };
    if typed_id(id.get(), kind)? != id {
        return Err(CollectionError::MissingCollection.into());
    }
    Ok(CollectionStamp {
        id,
        generation: MembershipGeneration::new(head)?,
        revision,
        library_revision: library_revision(c)?,
    })
}
fn available(c: &Connection, track: TrackId) -> Result<bool, LibraryError> {
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1 AND missing=0 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id))",[track.get()],|r|r.get(0))?)
}
pub(super) fn retirement_room(c: &Connection) -> Result<(), LibraryError> {
    let count: usize = c.query_row(
        "SELECT count(*) FROM collection_generations WHERE status=3",
        [],
        |r| r.get(0),
    )?;
    // The single admitted builder reserves one additional retirement slot so
    // cancellation/publication can always retire its own pending/old generation.
    let builder: usize = c.query_row(
        "SELECT count(*) FROM collection_generations WHERE status IN (0,1)",
        [],
        |r| r.get(0),
    )?;
    if count + builder >= MAX_RETIRED_GENERATIONS {
        return Err(CollectionError::Busy.into());
    }
    Ok(())
}
fn retire(tx: &Transaction<'_>, generation: i64) -> Result<(), LibraryError> {
    tx.execute(
        "UPDATE collection_generations SET status=3 WHERE id=?1",
        [generation],
    )?;
    Ok(())
}
fn queue_room(c: &Connection) -> Result<(), LibraryError> {
    let count: usize = c.query_row("SELECT count(*) FROM collections WHERE kind=1", [], |r| {
        r.get(0)
    })?;
    if count >= MAX_USER_QUEUES {
        return Err(CollectionError::QueueLimit.into());
    }
    Ok(())
}
fn insert_catalog(
    tx: &Transaction<'_>,
    kind: i64,
    name: &CollectionName,
    head: MembershipGeneration,
) -> Result<CollectionStamp, LibraryError> {
    if kind == 1 {
        queue_room(tx)?;
    }
    tx.execute(
        "INSERT INTO collections(kind,name,head) VALUES(?1,?2,?3)",
        params![kind, name.as_str(), head.get()],
    )?;
    let id = typed_id(tx.last_insert_rowid(), kind)?;
    tx.execute("UPDATE collection_generations SET status=2,published_id=?2,published_kind=?3,count_content_revision=CASE WHEN live_count IS NULL THEN NULL ELSE 0 END WHERE id=?1",params![head.get(),id.get(),kind])?;
    if kind == 2 {
        tx.execute(
            "UPDATE collection_state SET playlist_count=playlist_count+1 WHERE singleton=1",
            [],
        )?;
    }
    bump_catalog(tx)?;
    stamp_for(tx, id)
}
fn append(
    tx: &Transaction<'_>,
    head: MembershipGeneration,
    track: TrackId,
) -> Result<bool, LibraryError> {
    if !available(tx, track)? {
        return Err(CollectionError::MissingTrack.into());
    }
    let changed=tx.execute("INSERT INTO collection_members(generation,track_id,ordinal) SELECT ?1,?2,next_ordinal FROM collection_generations WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM collection_members WHERE generation=?1 AND track_id=?2)",params![head.get(),track.get()])?!=0;
    if changed {
        tx.execute("UPDATE collection_generations SET physical_count=physical_count+1,next_ordinal=next_ordinal+1 WHERE id=?1",[head.get()])?;
    }
    Ok(changed)
}
fn member_changed(
    tx: &Transaction<'_>,
    stamp: CollectionStamp,
    delta: i64,
) -> Result<CollectionStamp, LibraryError> {
    tx.execute(
        "UPDATE collections SET revision=revision+1 WHERE id=?1",
        [stamp.id.get()],
    )?;
    tx.execute("UPDATE collection_generations SET live_count=CASE WHEN count_library_revision=?2 AND count_content_revision=?3 THEN live_count+?4 ELSE NULL END,count_library_revision=CASE WHEN count_library_revision=?2 AND count_content_revision=?3 THEN ?2 ELSE NULL END,count_content_revision=CASE WHEN count_library_revision=?2 AND count_content_revision=?3 THEN ?3+1 ELSE NULL END WHERE id=?1",params![stamp.generation.get(),signed(stamp.library_revision)?,signed(stamp.revision)?,delta])?;
    bump_catalog(tx)?;
    stamp_for(tx, stamp.id)
}

/// Called before final library-track deletion in the same existing transaction.
/// Reverse index seeks record evidence without visiting all memberships. Cursor
/// repair touches the bounded queue table; selected identity remains unchanged.
pub(super) fn prepare_track_pruning(tx: &Transaction<'_>) -> Result<(), LibraryError> {
    tx.execute("INSERT OR IGNORE INTO retired_track_ids SELECT id FROM tracks WHERE NOT EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id) AND EXISTS(SELECT 1 FROM collection_members INDEXED BY collection_members_track WHERE track_id=tracks.id)",[])?;
    let cleared=tx.execute("DELETE FROM queue_cursors WHERE EXISTS(SELECT 1 FROM tracks WHERE id=queue_cursors.track_id AND NOT EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id))",[])?;
    if cleared > 0 {
        bump_session(tx)?;
    }
    Ok(())
}

impl Database {
    pub(super) fn validate_collections(&self) -> Result<(), LibraryError> {
        let c = self.c();
        let singleton: bool = c.query_row(
            "SELECT count(*)=1 AND coalesce(min(singleton)=1,0) FROM collection_state",
            [],
            |r| r.get(0),
        )?;
        if !singleton {
            return Err(LibraryError::InvalidSchema);
        }
        for sql in [
            "SELECT (SELECT count(*) FROM collections WHERE kind=1)>16",
            "SELECT (SELECT playlist_count FROM collection_state WHERE singleton=1)<>(SELECT count(*) FROM collections WHERE kind=2)",
            "SELECT (SELECT count(*) FROM collection_generations WHERE status IN (0,1))>1 OR (SELECT count(*) FROM collection_generations WHERE status=3)+(SELECT count(*) FROM collection_generations WHERE status IN (0,1))>8",
            "SELECT EXISTS(SELECT 1 FROM collections c JOIN collection_generations g ON g.id=c.head WHERE g.status<>2 OR g.published_id IS NOT c.id OR g.published_kind IS NOT c.kind)",
            "SELECT EXISTS(SELECT 1 FROM collection_generations g WHERE g.physical_count<>(SELECT count(*) FROM collection_members WHERE generation=g.id) OR g.next_ordinal<=coalesce((SELECT max(ordinal) FROM collection_members WHERE generation=g.id),-1) OR (g.status=2 AND NOT EXISTS(SELECT 1 FROM collections WHERE head=g.id)))",
            "SELECT EXISTS(SELECT 1 FROM queue_cursors q JOIN collections c ON c.id=q.queue_id WHERE c.kind=2 OR q.generation<>c.head OR NOT EXISTS(SELECT 1 FROM tracks WHERE id=q.track_id AND missing=0 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id)))",
            "SELECT EXISTS(SELECT 1 FROM collection_state s JOIN collections c ON c.id=s.selected_queue WHERE c.kind=2)",
            "SELECT EXISTS(SELECT 1 FROM collections c,collection_state s WHERE c.kind=0 AND c.id IS NOT s.selected_queue)",
            "SELECT EXISTS(SELECT 1 FROM collections c,collection_state s WHERE c.last_play>s.play_sequence)",
            "SELECT EXISTS(SELECT 1 FROM collection_members m WHERE NOT EXISTS(SELECT 1 FROM tracks WHERE id=m.track_id) AND NOT EXISTS(SELECT 1 FROM retired_track_ids WHERE track_id=m.track_id))",
            "SELECT EXISTS(SELECT 1 FROM retired_track_ids r WHERE EXISTS(SELECT 1 FROM tracks WHERE id=r.track_id) OR r.track_id>coalesce((SELECT seq FROM sqlite_sequence WHERE name='tracks'),0))",
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE id>coalesce((SELECT seq FROM sqlite_sequence WHERE name='tracks'),0))",
            "SELECT EXISTS(SELECT 1 FROM collection_generations g WHERE g.expected_library_revision>(SELECT revision FROM library_state WHERE singleton=1) OR g.count_library_revision>(SELECT revision FROM library_state WHERE singleton=1) OR (g.live_count IS NOT NULL AND g.live_count>g.physical_count))",
            "SELECT EXISTS(SELECT 1 FROM collection_generations g WHERE g.expected_session_revision>(SELECT session_revision FROM collection_state WHERE singleton=1) OR (g.status IN (0,1) AND g.published_id IS NOT NULL) OR (g.status IN (0,1) AND g.expected_library_revision=(SELECT revision FROM library_state WHERE singleton=1) AND (g.live_count IS NOT g.physical_count OR g.count_library_revision IS NOT g.expected_library_revision OR g.count_content_revision IS NOT 0)))",
            "SELECT EXISTS(SELECT 1 FROM collections c JOIN collection_generations g ON g.id=c.head WHERE g.count_content_revision>c.revision)",
        ] {
            if c.query_row(sql, [], |r| r.get::<_, bool>(0))? {
                return Err(LibraryError::InvalidSchema);
            }
        }
        let mut statement=c.prepare("SELECT name FROM collections UNION ALL SELECT target_name FROM collection_generations WHERE target_name IS NOT NULL")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let name = row
                .get_ref(0)?
                .as_str()
                .map_err(|_| LibraryError::InvalidSchema)?;
            if CollectionName::new(name).is_err() || name.trim() != name {
                return Err(LibraryError::InvalidSchema);
            }
        }
        // A matching cache receipt must describe the same visible live relation.
        let bad:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM collections c JOIN collection_generations g ON g.id=c.head WHERE g.count_library_revision=(SELECT revision FROM library_state WHERE singleton=1) AND g.count_content_revision=c.revision AND g.live_count<>(SELECT count(*) FROM collection_members m WHERE m.generation=g.id AND EXISTS(SELECT 1 FROM tracks t WHERE t.id=m.track_id AND t.missing=0 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=t.id))))",[],|r|r.get(0))?;
        if bad {
            return Err(LibraryError::InvalidSchema);
        }
        Ok(())
    }
    pub(crate) fn collection_state(&self) -> Result<CollectionState, LibraryError> {
        let (catalog_revision, session_revision) = self.c().query_row(
            "SELECT catalog_revision,session_revision FROM collection_state WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(CollectionState {
            catalog_revision,
            session_revision,
            selected_queue: selected(self.c())?,
        })
    }
    pub(crate) fn collection_summary(
        &self,
        id: CollectionId,
    ) -> Result<CollectionSummary, LibraryError> {
        let mut rows = self.catalog_rows("WHERE c.id=?1", id.get(), 1)?;
        let row = rows.pop().ok_or(CollectionError::MissingCollection)?;
        if row.stamp.id != id {
            return Err(CollectionError::MissingCollection.into());
        }
        Ok(row)
    }
    fn catalog_rows(
        &self,
        predicate: &str,
        after: i64,
        limit: usize,
    ) -> Result<Vec<CollectionSummary>, LibraryError> {
        let library_revision = library_revision(self.c())?;
        // Only private constant predicates reach this helper.
        let sql = format!(
            "SELECT c.id,c.kind,c.name,c.head,c.revision,CASE WHEN g.count_library_revision=?3 AND g.count_content_revision=c.revision THEN g.live_count ELSE NULL END,c.last_play,EXISTS(SELECT 1 FROM queue_cursors WHERE queue_id=c.id) FROM collections c JOIN collection_generations g ON g.id=c.head {predicate} LIMIT ?2"
        );
        let mut statement = self.c().prepare(&sql)?;
        let mut rows = statement.query(params![after, limit as i64, signed(library_revision)?])?;
        let mut result = Vec::with_capacity(limit);
        while let Some(r) = rows.next()? {
            let kind: i64 = r.get(1)?;
            result.push(CollectionSummary {
                stamp: CollectionStamp {
                    id: typed_id(r.get(0)?, kind)?,
                    generation: MembershipGeneration::new(r.get(3)?)?,
                    revision: r.get(4)?,
                    library_revision,
                },
                name: CollectionName::new(
                    r.get_ref(2)?
                        .as_str()
                        .map_err(|_| LibraryError::InvalidSchema)?,
                )?,
                temporary: kind == 0,
                count: r.get(5)?,
                last_play_sequence: r.get(6)?,
                has_cursor: r.get(7)?,
            });
        }
        Ok(result)
    }
    pub(crate) fn queue_catalog(&self) -> Result<Vec<CollectionSummary>, LibraryError> {
        self.catalog_rows(
            "WHERE c.kind IN (0,1) AND ?1=0 ORDER BY c.last_play DESC,c.id",
            0,
            MAX_QUEUE_ROWS,
        )
    }
    pub(crate) fn playlist_catalog(
        &self,
        after: Option<PlaylistId>,
    ) -> Result<CollectionCatalogPage, LibraryError> {
        let mut rows = self.catalog_rows(
            "WHERE c.kind=2 AND c.id>?1 ORDER BY c.id",
            after.map_or(0, PlaylistId::get),
            MAX_COLLECTION_PAGE + 1,
        )?;
        let next_after = if rows.len() > MAX_COLLECTION_PAGE {
            rows.pop();
            match rows.last().unwrap().stamp.id {
                CollectionId::Playlist(id) => Some(id),
                _ => unreachable!(),
            }
        } else {
            None
        };
        Ok(CollectionCatalogPage {
            revision: self.collection_state()?.catalog_revision,
            rows,
            next_after,
        })
    }
    /// Constant-row catalog receipt. Track-list live counts use bounded scans.
    pub(crate) fn playlist_count(&self) -> Result<u64, LibraryError> {
        Ok(self.c().query_row(
            "SELECT playlist_count FROM collection_state WHERE singleton=1",
            [],
            |r| r.get(0),
        )?)
    }
    fn create_empty_collection(
        &self,
        kind: i64,
        name: CollectionName,
    ) -> Result<CollectionStamp, LibraryError> {
        self.runtime_transaction(|tx| {
            if kind==1 {queue_room(tx)?;}
            let revision=library_revision(tx)?;
            tx.execute("INSERT INTO collection_generations(status,target_kind,target_name,expected_library_revision,expected_session_revision,live_count,count_library_revision,count_content_revision) VALUES(2,?1,?2,?3,0,0,?3,0)",params![kind,name.as_str(),signed(revision)?])?;
            let head=MembershipGeneration::new(tx.last_insert_rowid())?;
            insert_catalog(tx,kind,&name,head)
        })
    }
    pub(crate) fn create_user_queue(
        &self,
        name: CollectionName,
    ) -> Result<CollectionStamp, LibraryError> {
        self.create_empty_collection(1, name)
    }
    pub(crate) fn create_playlist(
        &self,
        name: CollectionName,
    ) -> Result<CollectionStamp, LibraryError> {
        self.create_empty_collection(2, name)
    }
    pub(crate) fn rename_collection(
        &self,
        stamp: CollectionStamp,
        name: CollectionName,
    ) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            if check_stamp(tx, stamp)? == 0 {
                return Err(CollectionError::TemporaryImmutable.into());
            }
            let changed = tx.execute(
                "UPDATE collections SET name=?2 WHERE id=?1 AND name<>?2",
                params![stamp.id.get(), name.as_str()],
            )?;
            if changed > 0 {
                bump_catalog(tx)?;
            }
            Ok(())
        })
    }
    pub(crate) fn append_member(
        &self,
        stamp: CollectionStamp,
        track: TrackId,
    ) -> Result<CollectionStamp, LibraryError> {
        self.runtime_transaction(|tx| {
            if check_stamp(tx, stamp)? == 0 {
                return Err(CollectionError::TemporaryImmutable.into());
            }
            if append(tx, stamp.generation, track)? {
                member_changed(tx, stamp, 1)
            } else {
                Ok(stamp)
            }
        })
    }
    pub(crate) fn remove_member(
        &self,
        stamp: CollectionStamp,
        track: TrackId,
    ) -> Result<CollectionStamp, LibraryError> {
        self.runtime_transaction(|tx| {
            check_stamp(tx, stamp)?;
            let was_live = available(tx, track)?;
            let cleared = tx.execute(
                "DELETE FROM queue_cursors WHERE queue_id=?1 AND track_id=?2",
                params![stamp.id.get(), track.get()],
            )?;
            let changed = tx.execute(
                "DELETE FROM collection_members WHERE generation=?1 AND track_id=?2",
                params![stamp.generation.get(), track.get()],
            )?;
            if changed == 0 {
                return Ok(stamp);
            }
            tx.execute(
                "UPDATE collection_generations SET physical_count=physical_count-1 WHERE id=?1",
                [stamp.generation.get()],
            )?;
            if cleared > 0 {
                bump_session(tx)?;
            }
            member_changed(tx, stamp, if was_live { -1 } else { 0 })
        })
    }

    /// At most 128 physical candidates are inspected, even if all are dead.
    /// A continuation can accompany an empty visible page.
    pub(crate) fn membership_page(
        &self,
        stamp: CollectionStamp,
        after: Option<u64>,
    ) -> Result<MembershipPage, LibraryError> {
        check_stamp(self.c(), stamp)?;
        let (mut rows, more) =
            physical_candidates(self.c(), stamp.generation, after, Navigation::Next)?;
        let inspected = rows.len();
        let next_after = if more { rows.last().map(|v| v.ordinal) } else { None };
        // Compact into the existing physical buffer. Continuation belongs to
        // the unfiltered range, including when every candidate is unavailable.
        let mut live = 0;
        for index in 0..inspected {
            let member = rows[index];
            if available(self.c(), member.track)? {
                rows[live] = member;
                live += 1;
            }
        }
        rows.truncate(live);
        // A short/empty suffix must not retain the full scratch capacity in
        // its published page. Full pages require no reallocation here.
        rows.shrink_to(inspected);
        Ok(MembershipPage {
            stamp,
            rows,
            next_after,
            inspected,
        })
    }
    /// Call repeatedly with physical continuation. Wrapping is a caller policy;
    /// restart with None only after the first direction reaches exhaustion.
    pub(crate) fn membership_neighbor_step(
        &self,
        stamp: CollectionStamp,
        after: Option<u64>,
        direction: Navigation,
    ) -> Result<NeighborStep, LibraryError> {
        check_stamp(self.c(), stamp)?;
        let mut first = None;
        let (inspected, next_after) = visit_physical_candidates(
            self.c(), stamp.generation, after, direction, |member| {
                if first.is_none() && available(self.c(), member.track)? {
                    first = Some(member);
                }
                Ok(())
            },
        )?;
        Ok(NeighborStep {
            member: first,
            next_after: if first.is_some() { None } else { next_after },
            inspected,
        })
    }
    pub(crate) fn membership_ordinal(
        &self,
        stamp: CollectionStamp,
        track: TrackId,
    ) -> Result<Option<u64>, LibraryError> {
        check_stamp(self.c(), stamp)?;
        if !available(self.c(), track)? {
            return Ok(None);
        }
        Ok(self
            .c()
            .query_row(
                "SELECT ordinal FROM collection_members WHERE generation=?1 AND track_id=?2",
                params![stamp.generation.get(), track.get()],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub(crate) fn membership_count(
        &self,
        stamp: CollectionStamp,
    ) -> Result<Option<u64>, LibraryError> {
        check_stamp(self.c(), stamp)?;
        Ok(self.c().query_row("SELECT CASE WHEN count_library_revision=?2 AND count_content_revision=?3 THEN live_count ELSE NULL END FROM collection_generations WHERE id=?1",params![stamp.generation.get(),signed(stamp.library_revision)?,signed(stamp.revision)?],|r|r.get(0))?)
    }
    pub(crate) fn begin_membership_count(
        &self,
        stamp: CollectionStamp,
    ) -> Result<MembershipScan, LibraryError> {
        check_stamp(self.c(), stamp)?;
        Ok(MembershipScan {
            stamp,
            after: None,
            stop_before: None,
            count: 0,
            complete: false,
        })
    }
    pub(crate) fn begin_membership_rank(
        &self,
        stamp: CollectionStamp,
        track: TrackId,
    ) -> Result<Option<MembershipScan>, LibraryError> {
        Ok(self
            .membership_ordinal(stamp, track)?
            .map(|ordinal| MembershipScan {
                stamp,
                after: None,
                stop_before: Some(ordinal),
                count: 0,
                complete: false,
            }))
    }
    pub(crate) fn step_membership_scan(
        &self,
        scan: &mut MembershipScan,
    ) -> Result<ScanProgress, LibraryError> {
        check_stamp(self.c(), scan.stamp)?;
        if scan.complete {
            return Ok(ScanProgress {
                count: scan.count,
                complete: true,
                inspected: 0,
            });
        }
        let (candidates, more) = physical_candidates(
            self.c(),
            scan.stamp.generation,
            scan.after,
            Navigation::Next,
        )?;
        let mut count = scan.count;
        let mut inspected = 0;
        let mut after = scan.after;
        let mut complete = !more;
        for member in candidates {
            inspected += 1;
            if scan
                .stop_before
                .is_some_and(|limit| member.ordinal >= limit)
            {
                complete = true;
                break;
            }
            after = Some(member.ordinal);
            if available(self.c(), member.track)? {
                count = count.checked_add(1).ok_or(CollectionError::Exhausted)?;
            }
        }
        if complete && scan.stop_before.is_none() {
            self.runtime_transaction(|tx| {
                check_stamp(tx,scan.stamp)?;
                tx.execute("UPDATE collection_generations SET live_count=?2,count_library_revision=?3,count_content_revision=?4 WHERE id=?1",params![scan.stamp.generation.get(),signed(count)?,signed(scan.stamp.library_revision)?,signed(scan.stamp.revision)?])?;
                Ok(())
            })?;
        }
        scan.count = count;
        scan.after = after;
        scan.complete = complete;
        Ok(ScanProgress {
            count,
            complete,
            inspected,
        })
    }
    pub(crate) fn pin_collection_generation(
        &self,
        stamp: CollectionStamp,
    ) -> Result<GenerationPin, LibraryError> {
        check_stamp(self.c(), stamp)?;
        self.pin_generation(stamp.generation)
    }
    /// Retain the indexed operation receipt until its matching result/readback
    /// owner retires it, including cancellation and replacement after publication.
    pub(crate) fn pin_membership_snapshot(
        &self,
        draft: MembershipDraft,
    ) -> Result<GenerationPin, LibraryError> {
        if self.membership_snapshot_outcome(draft)? == SnapshotOutcome::NotRetained {
            return Err(CollectionError::Stale.into());
        }
        self.pin_generation(draft.0)
    }
    fn pin_generation(
        &self,
        generation: MembershipGeneration,
    ) -> Result<GenerationPin, LibraryError> {
        let mut pins = self.collection_pins.borrow_mut();
        if pins.slots.len() >= MAX_GENERATION_PINS {
            return Err(CollectionError::Busy.into());
        }
        pins.next = pins.next.checked_add(1).ok_or(CollectionError::Exhausted)?;
        let pin = GenerationPin(pins.next);
        pins.slots.push((pin, generation));
        Ok(pin)
    }
    pub(crate) fn release_collection_generation(
        &self,
        pin: GenerationPin,
    ) -> Result<(), LibraryError> {
        let mut pins = self.collection_pins.borrow_mut();
        let index = pins
            .slots
            .iter()
            .position(|slot| slot.0 == pin)
            .ok_or(CollectionError::Stale)?;
        pins.slots.swap_remove(index);
        Ok(())
    }

    pub(crate) fn begin_membership_snapshot(
        &self,
        destination: SnapshotDestination,
    ) -> Result<MembershipDraft, LibraryError> {
        self.runtime_transaction(|tx| {
            let building:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM collection_generations WHERE status IN (0,1))",[],|r|r.get(0))?;
            if building {return Err(CollectionError::Busy.into());}
            retirement_room(tx)?;
            let (kind,name,base)=match &destination {
                SnapshotDestination::Replace(stamp)=>{
                    if check_stamp(tx,*stamp)?==0 {return Err(CollectionError::TemporaryImmutable.into());}
                    (3,None,Some(*stamp))
                },
                SnapshotDestination::CreateQueue(name)=>{queue_room(tx)?;(1,Some(name.as_str()),None)},
                SnapshotDestination::CreatePlaylist(name)=>(2,Some(name.as_str()),None),
                SnapshotDestination::ReplaceTemporary=>{
                    let id:Option<i64>=tx.query_row("SELECT id FROM collections WHERE kind=0",[],|r|r.get(0)).optional()?;
                    let base=id.map(|id|stamp_for(tx,CollectionId::Queue(QueueId::new(id)?))).transpose()?;
                    (0,None,base)
                },
            };
            let library=library_revision(tx)?;
            tx.execute("INSERT INTO collection_generations(status,target_kind,target_name,target_id,expected_head,expected_content_revision,expected_library_revision,expected_session_revision,live_count,count_library_revision,count_content_revision) VALUES(0,?1,?2,?3,?4,?5,?6,(SELECT session_revision FROM collection_state WHERE singleton=1),0,?6,0)",params![kind,name,base.map(|s|s.id.get()),base.map(|s|s.generation.get()),base.map(|s|signed(s.revision)).transpose()?,signed(library)?])?;
            Ok(MembershipDraft(MembershipGeneration::new(tx.last_insert_rowid())?))
        })
    }
    pub(crate) fn stage_membership_chunk(
        &self,
        draft: MembershipDraft,
        tracks: &[TrackId],
    ) -> Result<u64, LibraryError> {
        if tracks.len() > MAX_MEMBERSHIP_BATCH {
            return Err(CollectionError::BatchTooLarge.into());
        }
        self.runtime_transaction(|tx| stage_chunk(tx, draft, tracks))
    }
    /// Sealing is constant-row receipt validation, not a final membership scan.
    /// Each bounded build chunk already validated availability and the base stamp.
    pub(crate) fn seal_membership_snapshot(
        &self,
        draft: MembershipDraft,
    ) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            check_draft(tx,draft,0)?;
            let changed=tx.execute("UPDATE collection_generations SET status=1 WHERE id=?1 AND live_count=physical_count AND count_library_revision=expected_library_revision AND count_content_revision=0",[draft.0.get()])?;
            if changed!=1 {return Err(CollectionError::Stale.into());}
            Ok(())
        })
    }
    /// The only membership publication point. No proportional merge, member
    /// deletion, count, sort or member trigger can execute in this transaction.
    pub(crate) fn publish_membership_snapshot(
        &self,
        draft: MembershipDraft,
    ) -> Result<CollectionStamp, LibraryError> {
        self.publish_snapshot(draft, None)
    }
    /// Queue transport supplies its freshly acknowledged session state and
    /// final old-source cursor at the publication boundary. Checkpoint and head
    /// selection then commit atomically, even if cadence checkpoints advanced
    /// the session while the membership snapshot was being prepared.
    pub(crate) fn publish_queue_snapshot(
        &self,
        draft: MembershipDraft,
        expected: CollectionState,
        old_cursor: Option<&QueueCursor>,
    ) -> Result<CollectionStamp, LibraryError> {
        self.publish_snapshot(draft, Some((expected, old_cursor)))
    }
    fn publish_snapshot(
        &self,
        draft: MembershipDraft,
        transition: Option<(CollectionState, Option<&QueueCursor>)>,
    ) -> Result<CollectionStamp, LibraryError> {
        self.runtime_transaction(|tx| {
            let record=check_draft(tx,draft,1)?;
            if let Some((expected,cursor))=transition {
                check_session(tx,expected)?;
                if record.kind!=0 && !(record.kind==3 && record.base.is_some_and(|base|expected.selected_queue.map(QueueId::get)==Some(base.id.get()) && matches!(base.id,CollectionId::Queue(_)))) {
                    return Err(CollectionError::Stale.into());
                }
                if let Some(cursor)=cursor {
                    let old=expected.selected_queue.ok_or(CollectionError::InvalidCursor)?;
                    checkpoint(tx,stamp_for(tx,CollectionId::Queue(old))?,Some(cursor))?;
                }
            }
            let stamp=match record.kind {
                3=>{
                    let base=record.base.ok_or(CollectionError::Stale)?;
                    // An append/rebuild retains a still-present consumed cursor.
                    // These are single indexed membership probes, not a set scan.
                    let cleared=tx.execute("DELETE FROM queue_cursors WHERE queue_id=?1 AND NOT EXISTS(SELECT 1 FROM collection_members WHERE generation=?2 AND track_id=queue_cursors.track_id)",params![base.id.get(),draft.0.get()])?;
                    let rebound=tx.execute("UPDATE queue_cursors SET generation=?2 WHERE queue_id=?1",params![base.id.get(),draft.0.get()])?;
                    if cleared+rebound>0 {bump_session(tx)?;}
                    tx.execute("UPDATE collections SET head=?2,revision=revision+1 WHERE id=?1",params![base.id.get(),draft.0.get()])?;
                    retire(tx,base.generation.get())?;
                    let kind=check_kind(tx,base.id)?;
                    tx.execute("UPDATE collection_generations SET status=2,published_id=?2,published_kind=?3,count_content_revision=?4 WHERE id=?1",params![draft.0.get(),base.id.get(),kind,signed(base.revision.checked_add(1).ok_or(CollectionError::Exhausted)?)?])?;
                    bump_catalog(tx)?;
                    stamp_for(tx,base.id)?
                },
                1|2=>insert_catalog(tx,record.kind,&record.name.ok_or(CollectionError::InvalidName)?,draft.0)?,
                0=>{
                    let session:u64=tx.query_row("SELECT session_revision FROM collection_state WHERE singleton=1",[],|r|r.get(0))?;
                    if transition.is_none() && session!=record.session {return Err(CollectionError::Stale.into());}
                    if let Some(base)=record.base {
                        tx.execute("DELETE FROM collections WHERE id=?1",[base.id.get()])?;
                        retire(tx,base.generation.get())?;
                    }
                    let stamp=insert_catalog(tx,0,&CollectionName::new(TEMPORARY_QUEUE_NAME)?,draft.0)?;
                    tx.execute("UPDATE collection_state SET selected_queue=?1 WHERE singleton=1",[stamp.id.get()])?;
                    bump_session(tx)?;
                    stamp
                },
                _=>return Err(CollectionError::Stale.into()),
            };
            Ok(stamp)
        })
    }
    pub(crate) fn membership_snapshot_outcome(
        &self,
        draft: MembershipDraft,
    ) -> Result<SnapshotOutcome, LibraryError> {
        // A refused rollback can leave a published-looking head visible only
        // inside an uncommitted transaction. It is not a durable readback.
        if !self.c().is_autocommit() {
            return Err(LibraryError::RuntimeCleanup {
                primary: None,
                cleanup: None,
            });
        }
        let row: Option<(i64, Option<i64>, Option<i64>)> = self
            .c()
            .query_row(
                "SELECT status,published_id,published_kind FROM collection_generations WHERE id=?1",
                [draft.0.get()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((status, id, kind)) = row else {
            return Ok(SnapshotOutcome::NotRetained);
        };
        let published = id
            .zip(kind)
            .map(|(id, kind)| typed_id(id, kind))
            .transpose()?;
        Ok(match status {
            0 => SnapshotOutcome::Preparing,
            1 => SnapshotOutcome::Sealed,
            2 => SnapshotOutcome::Published(published.ok_or(CollectionError::Stale)?),
            3 => SnapshotOutcome::Retired(published),
            _ => return Err(LibraryError::InvalidSchema),
        })
    }
    /// Cancellation before publication only; a late cancellation reads back the
    /// Published/Retired receipt and cannot undo or replay the committed head.
    pub(crate) fn discard_membership_snapshot(
        &self,
        draft: MembershipDraft,
    ) -> Result<SnapshotOutcome, LibraryError> {
        self.runtime_transaction(|tx| {
            tx.execute(
                "UPDATE collection_generations SET status=3 WHERE id=?1 AND status IN (0,1)",
                [draft.0.get()],
            )?;
            Ok(())
        })?;
        self.membership_snapshot_outcome(draft)
    }
    /// Invoke once after opening, before accepting a builder. At most one
    /// abandoned preparation is marked; no member cleanup runs at startup.
    pub(crate) fn abandon_membership_draft(&self) -> Result<usize, LibraryError> {
        self.runtime_transaction(|tx| Ok(tx.execute("UPDATE collection_generations SET status=3 WHERE id IN (SELECT id FROM collection_generations WHERE status IN (0,1) LIMIT 1)",[])?))
    }
    pub(crate) fn cleanup_collection_chunk(&self) -> Result<CollectionCleanup, LibraryError> {
        let pins = self.collection_pins.borrow();
        self.runtime_transaction(|tx| {
            let mut statement=tx.prepare("SELECT id FROM collection_generations g WHERE status=3 AND NOT EXISTS(SELECT 1 FROM playlist_rows WHERE generation=g.id) ORDER BY id LIMIT 8")?;
            let ids=statement.query_map([],|r|r.get::<_,i64>(0))?.collect::<Result<Vec<_>,_>>()?;
            drop(statement);
            let Some(id)=ids.into_iter().find(|id|!pins.slots.iter().any(|slot|slot.1.get()==*id)) else {return Ok(CollectionCleanup {removed_members:0,removed_generation:false});};
            let removed_members=tx.execute("DELETE FROM collection_members WHERE generation=?1 AND track_id IN (SELECT track_id FROM collection_members WHERE generation=?1 ORDER BY ordinal LIMIT 128)",[id])?;
            tx.execute("UPDATE collection_generations SET physical_count=physical_count-?2,live_count=NULL,count_library_revision=NULL,count_content_revision=NULL WHERE id=?1",params![id,removed_members as i64])?;
            let removed_generation=tx.execute("DELETE FROM collection_generations WHERE id=?1 AND physical_count=0",[id])?!=0;
            Ok(CollectionCleanup {removed_members,removed_generation})
        })
    }
    /// Tombstones are inspected by reverse-membership keyset, at most 128
    /// physical references per call. Counts remain library-revision-stamped.
    pub(crate) fn cleanup_stale_membership_chunk(
        &self,
        after: Option<(TrackId, MembershipGeneration)>,
    ) -> Result<StaleCleanup, LibraryError> {
        let pins = self.collection_pins.borrow();
        self.runtime_transaction(|tx| {
            let (track,generation)=after.map_or((0,0),|(t,g)|(t.get(),g.get()));
            // Physical candidates first. Do not JOIN/LIMIT live/dead rows.
            let mut candidates=[(0i64,0i64);MAX_MEMBERSHIP_BATCH];
            let mut inspected=0;
            let more={
                let mut statement=tx.prepare_cached("SELECT track_id,generation FROM collection_members INDEXED BY collection_members_track WHERE (track_id,generation)>(?1,?2) ORDER BY track_id,generation LIMIT 129")?;
                let mut rows=statement.query(params![track,generation])?;
                loop {
                    let Some(row)=rows.next()? else {break false;};
                    if inspected==MAX_MEMBERSHIP_BATCH {break true;}
                    candidates[inspected]=(row.get(0)?,row.get(1)?);
                    inspected+=1;
                }
            }; // Finish the physical read before any membership mutation.
            let mut removed=0;
            // Capture authority before the scratch is reused for removed
            // generations. Cleanup continuation always describes physical input.
            let next_after=if more {candidates[..inspected].last().map(|&(t,g)|Ok::<_,LibraryError>((TrackId::new(t)?,MembershipGeneration::new(g)?))).transpose()?} else {None};
            let current_library=signed(library_revision(tx)?)?;
            let mut protected=tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM playlist_rows WHERE generation=?1)")?;
            let mut dead=tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM retired_track_ids WHERE track_id=?1) AND NOT EXISTS(SELECT 1 FROM tracks WHERE id=?1)")?;
            let mut delete=tx.prepare_cached("DELETE FROM collection_members WHERE generation=?1 AND track_id=?2")?;
            let mut update=tx.prepare_cached("UPDATE collection_generations SET physical_count=physical_count-?3,live_count=CASE WHEN count_library_revision=?2 THEN live_count ELSE NULL END,count_library_revision=CASE WHEN count_library_revision=?2 THEN count_library_revision ELSE NULL END,count_content_revision=CASE WHEN count_library_revision=?2 THEN count_content_revision ELSE NULL END WHERE id=?1")?;
            for index in 0..inspected {
                let (track,generation)=candidates[index];
                if pins.slots.iter().any(|slot|slot.1.get()==generation) || protected.query_row([generation],|r|r.get::<_,bool>(0))? {continue;}
                let is_dead:bool=dead.query_row([track],|r|r.get(0))?;
                if is_dead && delete.execute(params![generation,track])?!=0 {
                    // Compaction only writes an already inspected slot.
                    candidates[removed]=(generation,0);
                    removed+=1;
                }
            }
            // One counter write per affected generation, in the same transaction
            // as all member deletes. The fixed scratch also holds this grouping.
            candidates[..removed].sort_unstable_by_key(|&(generation,_)|generation);
            let mut start=0;
            while start<removed {
                let generation=candidates[start].0;
                let mut end=start+1;
                while end<removed && candidates[end].0==generation {end+=1;}
                // Dead references are absent from every current live count.
                // Preserve that exact receipt, but never promote an older
                // library receipt whose count may include the removed rows.
                update.execute(params![generation,current_library,(end-start) as i64])?;
                start=end;
            }
            Ok(StaleCleanup {next_after,inspected,removed})
        })
    }
    pub(crate) fn cleanup_tombstone_chunk(
        &self,
        after: Option<TrackId>,
    ) -> Result<TombstoneCleanup, LibraryError> {
        self.runtime_transaction(|tx| {
            let lower=after.map_or(0,TrackId::get);
            let mut inspected=0;
            let mut last=None;
            let more={
                let mut statement=tx.prepare_cached("SELECT track_id FROM retired_track_ids WHERE track_id>?1 ORDER BY track_id LIMIT 129")?;
                let mut rows=statement.query([lower])?;
                loop {
                    let Some(row)=rows.next()? else {break false;};
                    if inspected==MAX_MEMBERSHIP_BATCH {break true;}
                    last=Some(row.get::<_,i64>(0)?);
                    inspected+=1;
                }
            };
            // The range was captured before deletion in this same transaction.
            // It includes at most 128 physical tombstones, even when none can
            // be removed. The lookahead never authorizes another deletion.
            let removed=if let Some(upper)=last {
                tx.prepare_cached("DELETE FROM retired_track_ids WHERE track_id>?1 AND track_id<=?2 AND NOT EXISTS(SELECT 1 FROM collection_members INDEXED BY collection_members_track WHERE track_id=retired_track_ids.track_id)")?.execute(params![lower,upper])?
            } else {0};
            Ok(TombstoneCleanup {next_after:if more {last.map(TrackId::new).transpose()?} else {None},inspected,removed})
        })
    }

    pub(crate) fn queue_cursor(
        &self,
        stamp: CollectionStamp,
    ) -> Result<Option<QueueCursor>, LibraryError> {
        if check_stamp(self.c(), stamp)? == 2 {
            return Err(CollectionError::MissingCollection.into());
        }
        let mut statement=self.c().prepare_cached("SELECT track_id,consumed_frames,sample_rate,channels,total_frames,object_key,file_bytes,modified_ns,stream_fingerprint FROM queue_cursors WHERE queue_id=?1")?;
        let mut rows = statement.query([stamp.id.get()])?;
        let Some(r) = rows.next()? else {
            return Ok(None);
        };
        let cursor = QueueCursor {
            track: TrackId::new(r.get(0)?)?,
            consumed_frames: r.get(1)?,
            sample_rate: r.get(2)?,
            channels: r.get(3)?,
            total_frames: r.get(4)?,
            object_key: r.get(5)?,
            file_bytes: r.get(6)?,
            modified_ns: r.get(7)?,
            stream_fingerprint: r.get(8)?,
        };
        cursor.validate()?;
        Ok(Some(cursor))
    }
    pub(crate) fn checkpoint_queue(
        &self,
        stamp: CollectionStamp,
        cursor: Option<&QueueCursor>,
    ) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| checkpoint(tx, stamp, cursor))
    }
    /// Storage-only transition, after the caller obtains the acknowledged final
    /// consumed cursor. No decoder/native output ownership is implied here.
    pub(crate) fn select_queue(
        &self,
        expected: CollectionState,
        target: CollectionStamp,
        old_cursor: Option<&QueueCursor>,
    ) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            check_session(tx, expected)?;
            if check_stamp(tx, target)? == 2 {
                return Err(CollectionError::MissingCollection.into());
            }
            let CollectionId::Queue(target_id) = target.id else {
                return Err(CollectionError::MissingCollection.into());
            };
            if expected.selected_queue == Some(target_id) {
                return Ok(());
            }
            if let Some(old) = expected.selected_queue {
                if let Some(cursor) = old_cursor {
                    checkpoint(tx, stamp_for(tx, CollectionId::Queue(old))?, Some(cursor))?;
                }
                let temporary: Option<i64> = tx
                    .query_row(
                        "SELECT head FROM collections WHERE id=?1 AND kind=0",
                        [old.get()],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(head) = temporary {
                    retirement_room(tx)?;
                    tx.execute("DELETE FROM collections WHERE id=?1", [old.get()])?;
                    retire(tx, head)?;
                    bump_catalog(tx)?;
                }
            }
            tx.execute(
                "UPDATE collection_state SET selected_queue=?1 WHERE singleton=1",
                [target_id.get()],
            )?;
            bump_session(tx)
        })
    }
    /// Only an actual acknowledged Playing transition may call this method.
    pub(crate) fn record_queue_playing(&self, stamp: CollectionStamp) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            if check_stamp(tx,stamp)?==2 || selected(tx)?.map(QueueId::get)!=Some(stamp.id.get()) {return Err(CollectionError::Stale.into());}
            tx.execute("UPDATE collection_state SET play_sequence=play_sequence+1 WHERE singleton=1",[])?;
            tx.execute("UPDATE collections SET last_play=(SELECT play_sequence FROM collection_state WHERE singleton=1) WHERE id=?1",[stamp.id.get()])?;
            bump_catalog(tx)?;
            bump_session(tx)
        })
    }
    /// Active deletion chooses the first MRU entry, including an empty queue.
    /// Inactive/playlist deletion preserves selected identity and every other cursor.
    pub(crate) fn delete_collection(
        &self,
        stamp: CollectionStamp,
        expected: CollectionState,
    ) -> Result<Option<QueueId>, LibraryError> {
        self.runtime_transaction(|tx| {
            check_stamp(tx,stamp)?;
            check_session(tx,expected)?;
            retirement_room(tx)?;
            let active=expected.selected_queue.map(QueueId::get)==Some(stamp.id.get());
            tx.execute("DELETE FROM collections WHERE id=?1",[stamp.id.get()])?;
            if matches!(stamp.id,CollectionId::Playlist(_)) {tx.execute("UPDATE collection_state SET playlist_count=playlist_count-1 WHERE singleton=1",[])?;}
            retire(tx,stamp.generation.get())?;
            if active {
                tx.execute("UPDATE collection_state SET selected_queue=(SELECT id FROM collections WHERE kind IN (0,1) ORDER BY last_play DESC,id LIMIT 1) WHERE singleton=1",[])?;
                bump_session(tx)?;
            }
            bump_catalog(tx)?;
            selected(tx)
        })
    }
}

fn check_kind(c: &Connection, id: CollectionId) -> Result<i64, LibraryError> {
    Ok(c.query_row(
        "SELECT kind FROM collections WHERE id=?1",
        [id.get()],
        |r| r.get(0),
    )?)
}
fn check_session(c: &Connection, expected: CollectionState) -> Result<(), LibraryError> {
    let revision: u64 = c.query_row(
        "SELECT session_revision FROM collection_state WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    if revision != expected.session_revision || selected(c)? != expected.selected_queue {
        return Err(CollectionError::Stale.into());
    }
    Ok(())
}
struct DraftRecord {
    kind: i64,
    name: Option<CollectionName>,
    base: Option<CollectionStamp>,
    library: u64,
    session: u64,
}
fn check_draft(
    c: &Connection,
    draft: MembershipDraft,
    status: i64,
) -> Result<DraftRecord, LibraryError> {
    let mut statement=c.prepare_cached("SELECT target_kind,target_name,target_id,expected_head,expected_content_revision,expected_library_revision,expected_session_revision FROM collection_generations WHERE id=?1 AND status=?2")?;
    let mut rows = statement.query(params![draft.0.get(), status])?;
    let Some(r) = rows.next()? else {
        return Err(CollectionError::Stale.into());
    };
    let kind: i64 = r.get(0)?;
    let name = r
        .get::<_, Option<String>>(1)?
        .as_deref()
        .map(CollectionName::new)
        .transpose()?;
    let id: Option<i64> = r.get(2)?;
    let library: u64 = r.get(5)?;
    let base = match id {
        Some(id) => Some(CollectionStamp {
            id: typed_id(
                id,
                if kind == 0 {
                    0
                } else {
                    c.query_row("SELECT kind FROM collections WHERE id=?1", [id], |r| {
                        r.get(0)
                    })
                    .optional()?
                    .ok_or(CollectionError::Stale)?
                },
            )?,
            generation: MembershipGeneration::new(r.get(3)?)?,
            revision: r.get(4)?,
            library_revision: library,
        }),
        None => None,
    };
    let session = r.get(6)?;
    drop(rows);
    drop(statement);
    if library_revision(c)? != library {
        return Err(CollectionError::Stale.into());
    }
    if let Some(base) = base {
        check_stamp(c, base)?;
    }
    if kind == 0 {
        let temporary: Option<i64> = c
            .query_row("SELECT id FROM collections WHERE kind=0", [], |r| r.get(0))
            .optional()?;
        if temporary != base.map(|s| s.id.get()) {
            return Err(CollectionError::Stale.into());
        }
    }
    Ok(DraftRecord {
        kind,
        name,
        base,
        library,
        session,
    })
}
fn checkpoint(
    tx: &Transaction<'_>,
    stamp: CollectionStamp,
    cursor: Option<&QueueCursor>,
) -> Result<(), LibraryError> {
    if check_stamp(tx, stamp)? == 2 {
        return Err(CollectionError::MissingCollection.into());
    }
    match cursor {
        None => {
            tx.execute(
                "DELETE FROM queue_cursors WHERE queue_id=?1",
                [stamp.id.get()],
            )?;
        }
        Some(cursor) => {
            cursor.validate()?;
            let current:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM tracks t JOIN track_technical f ON f.track_id=t.id JOIN collection_members m ON m.track_id=t.id WHERE m.generation=?1 AND t.id=?2 AND t.missing=0 AND t.path_key=?3 AND t.file_bytes=?4 AND t.modified_ns=?5 AND t.sample_rate=?6 AND t.channels=?7 AND t.duration_frames IS ?8 AND f.stream_fingerprint=?9 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=t.id))",params![stamp.generation.get(),cursor.track.get(),cursor.object_key,signed(cursor.file_bytes)?,cursor.modified_ns,cursor.sample_rate,cursor.channels,cursor.total_frames.map(signed).transpose()?,cursor.stream_fingerprint],|r|r.get(0))?;
            if !current {
                return Err(CollectionError::InvalidCursor.into());
            }
            tx.execute("INSERT INTO queue_cursors VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11) ON CONFLICT(queue_id) DO UPDATE SET generation=excluded.generation,track_id=excluded.track_id,consumed_frames=excluded.consumed_frames,sample_rate=excluded.sample_rate,channels=excluded.channels,total_frames=excluded.total_frames,object_key=excluded.object_key,file_bytes=excluded.file_bytes,modified_ns=excluded.modified_ns,stream_fingerprint=excluded.stream_fingerprint",params![stamp.id.get(),stamp.generation.get(),cursor.track.get(),signed(cursor.consumed_frames)?,cursor.sample_rate,cursor.channels,cursor.total_frames.map(signed).transpose()?,cursor.object_key,signed(cursor.file_bytes)?,cursor.modified_ns,cursor.stream_fingerprint])?;
        }
    }
    bump_session(tx)
}

fn physical_candidates(
    c: &Connection,
    generation: MembershipGeneration,
    after: Option<u64>,
    direction: Navigation,
) -> Result<(Vec<CollectionMember>, bool), LibraryError> {
    let mut result = Vec::with_capacity(MAX_COLLECTION_PAGE);
    let (_, next_after) = visit_physical_candidates(c, generation, after, direction, |member| {
        result.push(member);
        Ok(())
    })?;
    Ok((result, next_after.is_some()))
}

/// Read the same bounded physical range without retaining another row owner.
/// The 129th row is only a lookahead; dead rows still advance continuation.
fn visit_physical_candidates(
    c: &Connection,
    generation: MembershipGeneration,
    after: Option<u64>,
    direction: Navigation,
    mut visit: impl FnMut(CollectionMember) -> Result<(), LibraryError>,
) -> Result<(usize, Option<u64>), LibraryError> {
    let (sql, bound) = match direction {
        Navigation::Next => (
            "SELECT track_id,ordinal FROM collection_members WHERE generation=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 129",
            after.map(signed).transpose()?.unwrap_or(-1),
        ),
        Navigation::Previous => (
            "SELECT track_id,ordinal FROM collection_members WHERE generation=?1 AND ordinal<?2 ORDER BY ordinal DESC LIMIT 129",
            after.map(signed).transpose()?.unwrap_or(i64::MAX),
        ),
    };
    let mut statement = c.prepare_cached(sql)?;
    let mut rows = statement.query(params![generation.get(), bound])?;
    let mut inspected = 0;
    let mut last = None;
    while let Some(row) = rows.next()? {
        if inspected == MAX_COLLECTION_PAGE {
            return Ok((inspected, last));
        }
        let member = CollectionMember {
            track: TrackId::new(row.get(0)?)?,
            ordinal: row.get(1)?,
        };
        inspected += 1;
        last = Some(member.ordinal);
        visit(member)?;
    }
    Ok((inspected, None))
}

#[cfg(test)]
#[path = "../../dev/tests/collections_database.rs"]
mod tests;

// Shared transaction body lets SQL-owned ordering couple its continuation to
// the unchanged Stage1 availability/dedup/counter transaction.
pub(super) fn stage_chunk(
    tx: &Transaction<'_>,
    draft: MembershipDraft,
    tracks: &[TrackId],
) -> Result<u64, LibraryError> {
    let record = check_draft(tx, draft, 0)?;
    let mut ordinal: i64 = tx.query_row(
        "SELECT next_ordinal FROM collection_generations WHERE id=?1",
        [draft.0.get()],
        |r| r.get(0),
    )?;
    let mut added = 0i64;
    // Prepare once per bounded chunk. Duplicates still require availability,
    // and only the first occurrence consumes an ordinal. Keep the explicit
    // duplicate predicate so a duplicate at the ordinal ceiling stays a no-op
    // without suppressing CHECK/UNIQUE failures for a genuinely new member.
    let mut available = tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1 AND missing=0 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id))")?;
    let mut insert = tx.prepare_cached("INSERT INTO collection_members(generation,track_id,ordinal) SELECT ?1,?2,?3 WHERE NOT EXISTS(SELECT 1 FROM collection_members WHERE generation=?1 AND track_id=?2)")?;
    for &track in tracks {
        if !available.query_row([track.get()], |r| r.get::<_, bool>(0))? {
            return Err(CollectionError::MissingTrack.into());
        }
        if insert.execute(params![draft.0.get(), track.get(), ordinal])? != 0 {
            ordinal = ordinal.checked_add(1).ok_or(CollectionError::Exhausted)?;
            added += 1;
        }
    }
    // Members and the entire counter receipt commit or roll back together.
    // SQL-owned feed cursors remain in their caller's same transaction.
    Ok(tx.query_row(
        "UPDATE collection_generations SET physical_count=physical_count+?3,next_ordinal=?4,live_count=physical_count+?3,count_library_revision=?2,count_content_revision=0 WHERE id=?1 RETURNING physical_count",
        params![draft.0.get(), signed(record.library)?, added, ordinal],
        |r| r.get(0),
    )?)
}
