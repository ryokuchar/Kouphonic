//! SQL-owner-only bounded loudness persistence and capture. No file reads.
use super::*;
use crate::{
    eq_contract::*,
    metadata::{loudness as adapter, technical::Facts},
};
use std::num::NonZeroU64;

pub(crate) const DDL: &str = "CREATE TABLE track_loudness(track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,revision INTEGER NOT NULL CHECK(revision>0),attempt_status INTEGER NOT NULL CHECK(attempt_status BETWEEN 0 AND 2),reason INTEGER CHECK(reason BETWEEN 0 AND 13),snapshot_revision INTEGER CHECK(snapshot_revision>0 AND snapshot_revision<=revision),payload BLOB CHECK(length(payload) BETWEEN 1 AND 1024),CHECK((payload IS NULL)=(snapshot_revision IS NULL)),CHECK((attempt_status=0)=(reason IS NULL))) STRICT";
const REASONS: [LoudnessReason; 14] = [
    LoudnessReason::Malformed,
    LoudnessReason::Conflict,
    LoudnessReason::Duplicate,
    LoudnessReason::Limit,
    LoudnessReason::UnsupportedCarrier,
    LoudnessReason::MultiplicityLost,
    LoudnessReason::UnsupportedEncoding,
    LoudnessReason::AmbiguousStream,
    LoudnessReason::SourceChanged,
    LoudnessReason::Canceled,
    LoudnessReason::Io,
    LoudnessReason::Parser,
    LoudnessReason::HeaderAccountingUnqualified,
    LoudnessReason::PeakBasisUnknown,
];
pub(super) fn replace(
    tx: &Transaction<'_>,
    id: i64,
    revision: i64,
    domain: &DomainRead<LoudnessSnapshot>,
) -> Result<(), LibraryError> {
    let (status, reason, payload) = match domain {
        DomainRead::Complete(snapshot) => {
            let facts_bytes: Vec<u8> = tx.query_row(
                "SELECT payload FROM track_technical WHERE track_id=?1",
                [id],
                |r| r.get(0),
            )?;
            let facts = Facts::decode(&facts_bytes).map_err(|_| LibraryError::InvalidSchema)?;
            if !snapshot.source.matches_facts(&facts) {
                return Err(LibraryError::InvalidImport);
            }
            let payload = adapter::encode(snapshot).map_err(|_| LibraryError::InvalidImport)?;
            (0, None, Some(payload))
        }
        DomainRead::Partial(reason) => (1, Some(*reason), None),
        DomainRead::Failed(reason) => (2, Some(*reason), None),
    };
    let reason = reason.map(|r| REASONS.iter().position(|v| *v == r).unwrap() as i64);
    tx.execute("INSERT INTO track_loudness(track_id,revision,attempt_status,reason) VALUES(?1,?2,?3,?4) ON CONFLICT(track_id) DO UPDATE SET revision=excluded.revision,attempt_status=excluded.attempt_status,reason=excluded.reason",params![id,revision,status,reason])?;
    if let Some(payload) = payload {
        tx.execute(
            "UPDATE track_loudness SET payload=?2,snapshot_revision=?3 WHERE track_id=?1",
            params![id, payload.as_bytes(), revision],
        )?;
    }
    Ok(())
}
impl Database {
    /// Called by the SQL playback authority after its current membership/facts
    /// admission. The caller owns at most current and successor captures; this
    /// method creates no cache and schedules no metadata read/backfill.
    pub(crate) fn capture_loudness(
        &self,
        track: TrackId,
        facts: &Facts,
    ) -> Result<CapturedLoudness, LibraryError> {
        let source = SourceVersion::from_facts(facts).map_err(|_| LibraryError::InvalidImport)?;
        let mut result = CapturedLoudness {
            track,
            source,
            metadata_revision: None,
            availability: LoudnessAvailability::Missing,
            snapshot: None,
        };
        let current:bool=self.c().query_row("SELECT EXISTS(SELECT 1 FROM tracks t WHERE t.id=?1 AND t.path_key=?2 AND t.file_bytes IS ?3 AND t.modified_ns IS ?4 AND t.missing=0 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=t.id))",params![track.get(),facts.object_key,facts.file_bytes as i64,facts.modified_ns],|r|r.get(0))?;
        if !current || self.technical_facts(track)?.as_ref() != Some(facts) {
            result.availability = LoudnessAvailability::Stale;
            return Ok(result);
        }
        let stored=self.c().query_row("SELECT snapshot_revision,attempt_status,payload FROM track_loudness WHERE track_id=?1",[track.get()],|r|{
            let payload=match r.get_ref(2)?{rusqlite::types::ValueRef::Null=>None,rusqlite::types::ValueRef::Blob(b) if !b.is_empty()&&b.len()<=MAX_LOUDNESS_BYTES=>Some(b.to_vec()),_=>return Err(rusqlite::Error::InvalidQuery)};
            Ok((r.get::<_,Option<u64>>(0)?,r.get::<_,i64>(1)?,payload))
        }).optional()?;
        let Some((revision, status, payload)) = stored else {
            return Ok(result);
        };
        result.metadata_revision = revision.and_then(NonZeroU64::new);
        result.snapshot = payload
            .map(|b| adapter::decode(&b).map_err(|_| LibraryError::InvalidSchema))
            .transpose()?;
        result.availability = if result
            .snapshot
            .as_ref()
            .is_some_and(|s| s.source != result.source)
        {
            LoudnessAvailability::Stale
        } else {
            match status {
                0 if result.snapshot.is_some() => LoudnessAvailability::Available,
                0 => return Err(LibraryError::InvalidSchema),
                1 => LoudnessAvailability::Partial,
                2 => LoudnessAvailability::Failed,
                _ => return Err(LibraryError::InvalidSchema),
            }
        };
        Ok(result)
    }
    pub(crate) fn validate_loudness_snapshots(&self) -> Result<(), LibraryError> {
        let mut statement=self.c().prepare("SELECT l.payload,l.revision,l.snapshot_revision,l.attempt_status,t.path_key FROM track_loudness l JOIN tracks t ON t.id=l.track_id")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if let Some(startup) = &self.startup {
                startup.phase("loudness-snapshots")?;
            }
            let revision: u64 = row.get(1)?;
            let snapshot_revision: Option<u64> = row.get(2)?;
            let status: i64 = row.get(3)?;
            let payload = row.get_ref(0)?;
            match payload {
                rusqlite::types::ValueRef::Null if snapshot_revision.is_none() && status != 0 => {}
                rusqlite::types::ValueRef::Blob(b)
                    if snapshot_revision.is_some_and(|r| r > 0 && r <= revision) =>
                {
                    let snapshot = adapter::decode(b).map_err(|_| LibraryError::InvalidSchema)?;
                    if snapshot.source.object_key.as_slice()
                        != row
                            .get_ref(4)?
                            .as_blob()
                            .map_err(|_| LibraryError::InvalidSchema)?
                    {
                        return Err(LibraryError::InvalidSchema);
                    }
                }
                _ => return Err(LibraryError::InvalidSchema),
            }
        }
        Ok(())
    }
}
