//! Source IDs and object membership are authoritative. No music I/O occurs here.
use super::{Database, LibraryError, import::bump_revision};
use crate::{
    query::TrackId,
    worker::{
        MAX_SOURCE_PATH_SCALARS, MAX_SOURCE_ROWS, RegisteredSource, SourceId, SourceKind,
        SourcePage, SourceRemoval, SourceStatus,
    },
};
use rusqlite::{Transaction, params};
#[cfg(test)]
#[path = "../../dev/tests/playback_boundary_source_queries.rs"]
mod playback_boundary_source_queries;

/// Drop unreferenced metadata and choose a retained membership path. SQL owns the
/// set: no all-track vectors or unbounded orphan cache are materialized in Rust.
pub(super) fn prune_unreferenced(tx: &Transaction<'_>) -> Result<u64, LibraryError> {
    super::collections::prepare_track_pruning(tx)?;
    let deleted=tx.execute("DELETE FROM tracks WHERE NOT EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id)",[])?;
    tx.execute("UPDATE tracks SET original_path=(SELECT original_path FROM source_memberships WHERE track_id=tracks.id ORDER BY source_id LIMIT 1) WHERE original_path IS NOT (SELECT original_path FROM source_memberships WHERE track_id=tracks.id ORDER BY source_id LIMIT 1)",[])?;
    Ok(deleted as u64)
}

impl Database {
    /// Both observations run without interleaved commands on the sole SQL owner.
    /// Membership is independent of decoder facts, metadata and filesystem I/O.
    pub(crate) fn source_membership(&self, track: TrackId) -> Result<crate::worker::SourceMembership, LibraryError> {
        let available = self.c().query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1 AND missing=0 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id))", [track.get()], |r| r.get(0))?;
        Ok(crate::worker::SourceMembership { track, db_generation: self.revision()?, available })
    }
    /// Original SQL-owner classification before source publication. Raw Queue
    /// membership includes hidden members that can change the next visible row.
    pub(crate) fn playback_source_removal_affects(&self, source:SourceId,
        generation:crate::collections::MembershipGeneration)->Result<bool,LibraryError> {
        Ok(self.c().query_row("SELECT EXISTS(SELECT 1 FROM source_memberships sm JOIN collection_members cm ON cm.track_id=sm.track_id AND cm.generation=?2 WHERE sm.source_id=?1)",params![source.get(),generation.get()],|r|r.get(0))?)
    }
    /// Same removal predicate as finalize_source, excluding unchanged scans.
    pub(crate) fn playback_finalize_affects(&self, scan:super::import::RootScan,
        generation:crate::collections::MembershipGeneration)->Result<bool,LibraryError> {
        Ok(self.c().query_row("SELECT EXISTS(SELECT 1 FROM source_memberships sm JOIN sources s ON s.id=sm.source_id JOIN collection_members cm ON cm.track_id=sm.track_id AND cm.generation=?3 WHERE sm.source_id=?1 AND sm.scan_generation<>?2 AND (s.kind=1 OR sm.pending_missing_generation=?2))",params![scan.id,scan.generation,generation.get()],|r|r.get(0))?)
    }
    pub(crate) fn playback_collection_object_affects(&self,generation:crate::collections::MembershipGeneration,
        object:&[u8], restoration_only:bool)->Result<bool,LibraryError> {
        Ok(self.c().query_row("SELECT EXISTS(SELECT 1 FROM tracks t JOIN collection_members cm ON cm.track_id=t.id AND cm.generation=?1 WHERE t.path_key=?2 AND (?3=0 OR t.missing<>0))",params![generation.get(),object,restoration_only],|r|r.get(0))?)
    }
    pub(crate) fn playback_collection_track_affects(&self,generation:crate::collections::MembershipGeneration,
        track:TrackId)->Result<bool,LibraryError> {
        Ok(self.c().query_row("SELECT EXISTS(SELECT 1 FROM collection_members WHERE generation=?1 AND track_id=?2)",params![generation.get(),track.get()],|r|r.get(0))?)
    }
    pub(crate) fn source_data_counter(&self) -> std::sync::Arc<std::sync::atomic::AtomicU64> {
        self.source_data.clone()
    }
    pub(crate) fn source_anchor(
        &self,
        id: i64,
    ) -> Result<Option<crate::source_viewport::Cursor>, LibraryError> {
        use rusqlite::OptionalExtension;
        let next: Option<i64> = self
            .c()
            .query_row(
                "SELECT id FROM sources WHERE id>=?1 ORDER BY id LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let next = match next {
            Some(id) => Some(id),
            None => self
                .c()
                .query_row("SELECT id FROM sources ORDER BY id DESC LIMIT 1", [], |r| {
                    r.get(0)
                })
                .optional()?,
        };
        next.map(|id| {
            Ok(crate::source_viewport::Cursor {
                id,
                rank: self
                    .c()
                    .query_row("SELECT count(*) FROM sources WHERE id<?1", [id], |r| {
                        r.get::<_, i64>(0)
                    })? as usize,
            })
        })
        .transpose()
    }
    pub(crate) fn source_catalog(&self) -> Result<crate::source_viewport::Catalog, LibraryError> {
        Ok(crate::source_viewport::Catalog {
            incarnation: self.source_incarnation,
            membership: self
                .source_membership
                .load(std::sync::atomic::Ordering::Acquire),
            count: self
                .c()
                .query_row("SELECT count(*) FROM sources", [], |r| r.get::<_, i64>(0))?
                as usize,
        })
    }
    pub(crate) fn source_window(
        &self,
        request: crate::source_viewport::Request,
    ) -> Result<crate::worker::SourceWindow, LibraryError> {
        use crate::source_viewport::{Direction, project_source};
        let fetch = request.fetch;
        if fetch.catalog != self.source_catalog()? {
            return Err(LibraryError::InvalidSource);
        }
        let sql = match fetch.direction {
            Direction::Forward => {
                "SELECT id,kind,original_path,status,(SELECT count(*) FROM source_memberships WHERE source_id=s.id) FROM sources s WHERE id>?1 ORDER BY id LIMIT 32"
            }
            Direction::Backward if fetch.terminal_end() => {
                "SELECT id,kind,original_path,status,(SELECT count(*) FROM source_memberships WHERE source_id=s.id) FROM sources s WHERE ?1>=0 ORDER BY id DESC LIMIT 32"
            }
            Direction::Backward => {
                "SELECT id,kind,original_path,status,(SELECT count(*) FROM source_memberships WHERE source_id=s.id) FROM sources s WHERE id<?1 ORDER BY id DESC LIMIT 32"
            }
        };
        let mut statement = self.c().prepare_cached(sql)?;
        let mut records = statement.query([fetch.cursor.id])?;
        let mut rows = Vec::with_capacity(32);
        while let Some(row) = records.next()? {
            let bytes = row
                .get_ref(2)?
                .as_blob()
                .map_err(|_| LibraryError::InvalidSource)?;
            if bytes.len() > 32768 || !bytes.len().is_multiple_of(2) {
                return Err(LibraryError::InvalidSource);
            }
            // Decode only bounded display text while retaining the original
            // UTF-16 path exclusively in SQL for actual removal/read operations.
            let mut path = String::new();
            for c in char::decode_utf16(
                bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| u16::from_le_bytes(*p)),
            )
            .take(513)
            {
                path.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
            }
            let units = bytes.as_chunks::<2>().0;
            let start = units
                .iter()
                .rposition(|p| matches!(u16::from_le_bytes(*p), 47 | 92))
                .map_or(0, |i| i + 1);
            let name = char::decode_utf16(units[start..].iter().map(|p| u16::from_le_bytes(*p)))
                .take(129)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect::<String>();
            let kind = match row.get::<_, i64>(1)? {
                0 => "Folder",
                1 => "File",
                _ => return Err(LibraryError::InvalidSource),
            };
            let status = match row.get::<_, i64>(3)? {
                0 => "Pending",
                1 => "Ready",
                2 => "Incomplete",
                3 => "Cancelled",
                4 => "Failed",
                5 => "Offline",
                _ => return Err(LibraryError::InvalidSource),
            };
            let details = format!("{status} (last scan) · {} tracks", row.get::<_, i64>(4)?);
            rows.push(project_source(row.get(0)?, &name, &path, kind, &details));
        }
        drop(records);
        drop(statement);
        if fetch.direction == Direction::Backward {
            rows.reverse();
        }
        let first = match fetch.direction {
            Direction::Forward => fetch.cursor.rank,
            Direction::Backward => fetch
                .cursor
                .rank
                .checked_sub(rows.len())
                .ok_or(LibraryError::InvalidSource)?,
        };
        Ok(crate::worker::SourceWindow {
            data_revision: self.source_data.load(std::sync::atomic::Ordering::Acquire),
            request,
            first,
            rows,
        })
    }
    pub(crate) fn list_sources(&self, after_id: i64) -> Result<SourcePage, LibraryError> {
        if after_id < 0 {
            return Err(LibraryError::InvalidOffset);
        }
        let mut statement=self.c().prepare_cached("SELECT id,kind,original_path,status,(SELECT count(*) FROM source_memberships WHERE source_id=s.id) FROM sources s WHERE id>?1 ORDER BY id LIMIT ?2")?;
        let mut rows = statement.query(params![after_id, MAX_SOURCE_ROWS as i64 + 1])?;
        let mut sources = Vec::with_capacity(MAX_SOURCE_ROWS);
        let mut more = false;
        while let Some(row) = rows.next()? {
            if sources.len() == MAX_SOURCE_ROWS {
                more = true;
                break;
            }
            let bytes = row
                .get_ref(2)?
                .as_blob()
                .map_err(|_| LibraryError::InvalidSource)?;
            if bytes.len() > 32768 || !bytes.len().is_multiple_of(2) {
                return Err(LibraryError::InvalidSource);
            }
            let units = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes([p[0], p[1]]));
            let mut chars =
                char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER));
            let mut path = String::with_capacity(MAX_SOURCE_PATH_SCALARS * 4 + 3);
            for c in chars.by_ref().take(MAX_SOURCE_PATH_SCALARS) {
                path.push(c);
            }
            let truncated = chars.next().is_some();
            if truncated {
                path.push('…');
            }
            sources.push(RegisteredSource {
                id: SourceId::new(row.get(0)?)?,
                kind: match row.get::<_, i64>(1)? {
                    0 => SourceKind::Folder,
                    1 => SourceKind::File,
                    _ => return Err(LibraryError::InvalidSource),
                },
                path,
                path_truncated: truncated,
                status: match row.get::<_, i64>(3)? {
                    0 => SourceStatus::Pending,
                    1 => SourceStatus::Ready,
                    2 => SourceStatus::Incomplete,
                    3 => SourceStatus::Cancelled,
                    4 => SourceStatus::Failed,
                    5 => SourceStatus::Offline,
                    _ => return Err(LibraryError::InvalidSource),
                },
                track_count: row.get(4)?,
            });
        }
        Ok(SourcePage {
            db_generation: self.revision()?,
            after_id,
            next_after_id: if more {
                sources.last().map(|s| s.id.get())
            } else {
                None
            },
            sources,
        })
    }
    /// Called only by the serialized SQL owner while holding shared maintenance
    /// admission. No filesystem enumeration, open, prefix or live status check.
    pub(crate) fn remove_source(
        &self,
        id: SourceId,
        watched: Option<TrackId>,
    ) -> Result<SourceRemoval, LibraryError> {
        self.runtime_transaction(|tx| {
            // Capture before the source DELETE cascades its memberships, under
            // the same transaction. Empty registrations cannot orphan tracks or
            // change a retained path, so do not traverse unrelated tracks.
            let had_memberships:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM source_memberships WHERE source_id=?1)",[id.get()],|r|r.get(0))?;
            let existed=tx.execute("DELETE FROM sources WHERE id=?1",[id.get()])?>0;
            let deleted_tracks=if existed && had_memberships {prune_unreferenced(tx)?} else {0};
            if existed {bump_revision(tx)?;tx.execute("UPDATE library_maintenance SET desired_generation=desired_generation+1",[])?;}
            let available=match watched {
                Some(track)=>tx.query_row("SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1 AND missing=0 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id))",[track.get()],|r|r.get(0))?,
                None=>false,
            };
            let revision:i64=tx.query_row("SELECT revision FROM library_state WHERE singleton=1",[],|r|r.get(0))?;
            Ok(SourceRemoval {id,existed,db_generation:revision as u64,deleted_tracks,watched_track_available:available})
        })
    }
}

#[cfg(test)]
#[path = "../../dev/tests/library_sources_database.rs"]
mod tests;

#[cfg(test)]
#[path = "../../dev/tests/library_registration_tracking.rs"]
mod registration_tracking_tests;
