//! Current-only, bounded selected-stream facts. Publication shares the same
//! transaction as technical row, selected-text attempt, membership and revision.
use super::{Database, LibraryError, import::ImportRow};
use crate::{metadata::technical::Facts, query::TrackId};
use rusqlite::{Transaction, params};

pub(super) const DDL: &str = "CREATE TABLE track_technical(track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,payload BLOB NOT NULL CHECK(length(payload) BETWEEN 1 AND 4096),stream_fingerprint BLOB NOT NULL CHECK(length(stream_fingerprint) BETWEEN 1 AND 2048)) STRICT";

pub(crate) fn validate_row(facts: &Facts, row: &ImportRow) -> Result<(), LibraryError> {
    facts.validate().map_err(|_| LibraryError::InvalidImport)?;
    if facts.object_key != row.path_key
        || row.file_bytes != Some(facts.file_bytes as i64)
        || row.modified_ns != Some(facts.modified_ns)
        || row.sample_rate != Some(i64::from(facts.stream.sample_rate))
        || row.channels != Some(i64::from(facts.stream.channels()))
        || row.duration_frames != facts.stream.total_frames.map(|v| v as i64)
    {
        return Err(LibraryError::InvalidImport);
    }
    Ok(())
}
pub(crate) fn replace(tx: &Transaction<'_>, id: i64, facts: &Facts) -> Result<(), LibraryError> {
    let payload = facts.encode().map_err(|_| LibraryError::InvalidImport)?;
    let fingerprint = facts
        .stream
        .fingerprint()
        .map_err(|_| LibraryError::InvalidImport)?;
    tx.execute("INSERT INTO track_technical VALUES(?1,?2,?3) ON CONFLICT(track_id) DO UPDATE SET payload=excluded.payload,stream_fingerprint=excluded.stream_fingerprint", params![id,payload,fingerprint])?;
    Ok(())
}
impl Database {
    /// Cached admission may select a text carrier only when it still matches
    /// both the captured observation and the current persisted row projection.
    /// None requires a real probe; malformed stored facts remain a schema error.
    /// This is never a fresh playback/decode credential or a technical rewrite.
    pub(crate) fn refresh_technical_facts(
        &self,
        target: &super::metadata::RefreshTarget,
    ) -> Result<Option<Facts>, LibraryError> {
        self.observed_technical_facts(target.id, &target.key, target.bytes, target.mtime)
    }
    /// Compare borrowed observation hints without constructing a refresh target
    /// or retaining a path that cannot affect technical cache coherence.
    pub(super) fn observed_technical_facts(
        &self,
        track: TrackId,
        key: &[u8],
        bytes: Option<i64>,
        mtime: Option<i64>,
    ) -> Result<Option<Facts>, LibraryError> {
        let Some(facts) = self.technical_facts(track)? else {
            return Ok(None);
        };
        if facts.object_key != key
            || bytes != Some(facts.file_bytes as i64)
            || mtime != Some(facts.modified_ns)
        {
            return Ok(None);
        }
        let matches: bool = self.c().prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1 AND path_key=?2 AND file_bytes IS ?3 AND modified_ns IS ?4 AND sample_rate IS ?5 AND channels IS ?6 AND duration_frames IS ?7)",
        )?.query_row(
            params![track.get(),key,bytes,mtime,i64::from(facts.stream.sample_rate),i64::from(facts.stream.channels()),facts.stream.total_frames.map(|v| v as i64)],
            |r| r.get(0),
        )?;
        Ok(matches.then_some(facts))
    }
    pub(crate) fn technical_facts(&self, track: TrackId) -> Result<Option<Facts>, LibraryError> {
        let mut statement = self.c().prepare_cached(
            "SELECT payload,stream_fingerprint FROM track_technical WHERE track_id=?1",
        )?;
        let mut rows = statement.query([track.get()])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let payload = row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?;
        let fingerprint = row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?;
        // Bound before decoding even if storage changed after startup. Decode
        // while the row owns both blobs instead of copying them into two Vecs.
        if payload.len() > crate::metadata::technical::MAX_FACT_BYTES
            || fingerprint.len() > crate::metadata::technical::MAX_FINGERPRINT_BYTES
        {
            return Err(rusqlite::Error::InvalidQuery.into());
        }
        let facts = Facts::decode(payload).map_err(|_| LibraryError::InvalidSchema)?;
        if facts
            .stream
            .fingerprint()
            .map_err(|_| LibraryError::InvalidSchema)?
            != fingerprint
        {
            return Err(LibraryError::InvalidSchema);
        }
        Ok(Some(facts))
    }
    pub(super) fn validate_technical_facts(&self) -> Result<(), LibraryError> {
        // Stream one bounded descriptor at a time. SQL's installed startup
        // progress/cancellation handler bounds native traversal independently.
        let mut statement=self.c().prepare("SELECT q.payload,q.stream_fingerprint,t.path_key,t.file_bytes,t.modified_ns,t.sample_rate,t.channels,t.duration_frames FROM track_technical q JOIN tracks t ON t.id=q.track_id")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if let Some(startup) = &self.startup {
                startup.phase("technical-facts")?;
            }
            let payload = row
                .get_ref(0)?
                .as_blob()
                .map_err(|_| LibraryError::InvalidSchema)?;
            let facts = Facts::decode(payload).map_err(|_| LibraryError::InvalidSchema)?;
            let fingerprint = row
                .get_ref(1)?
                .as_blob()
                .map_err(|_| LibraryError::InvalidSchema)?;
            if facts
                .stream
                .fingerprint()
                .map_err(|_| LibraryError::InvalidSchema)?
                != fingerprint
                || facts.object_key
                    != row
                        .get_ref(2)?
                        .as_blob()
                        .map_err(|_| LibraryError::InvalidSchema)?
                || row.get::<_, Option<i64>>(3)? != Some(facts.file_bytes as i64)
                || row.get::<_, Option<i64>>(4)? != Some(facts.modified_ns)
                || row.get::<_, Option<i64>>(5)? != Some(i64::from(facts.stream.sample_rate))
                || row.get::<_, Option<i64>>(6)? != Some(i64::from(facts.stream.channels()))
                || row.get::<_, Option<i64>>(7)? != facts.stream.total_frames.map(|v| v as i64)
            {
                return Err(LibraryError::InvalidSchema);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../dev/tests/metadata_refresh_cache.rs"]
mod refresh_cache_tests;

#[cfg(test)]
#[path = "../../dev/tests/library_cache_path_20261023.rs"]
mod cache_path_tests;
