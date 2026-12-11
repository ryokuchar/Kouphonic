//! Selected metadata only. Every replacement is one current-target transaction.
use super::{
    Database, LibraryError,
    import::{ImportRow, RootScan, bump_revision},
};
use crate::{
    metadata::text::{self, FieldId, Snapshot, TypedValue, ValueWarning},
    query::TrackId,
    worker::metadata::{AttemptStatus, MetadataDetailValue, MetadataDetails, RefreshSummary},
};
use rusqlite::{OptionalExtension, Transaction, params};
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "loudness.rs"]
mod loudness;
pub(super) use loudness::DDL as LOUDNESS_DDL;

mod attempt;
pub(crate) use attempt::{TextAttempt, TextFailure};

fn append_role_label(out: &mut String, remaining: &mut usize, text: &str) {
    if !out.is_empty() {
        for ch in "; ".chars().take(*remaining) {
            out.push(ch);
            *remaining -= 1;
        }
    }
    for ch in text.chars().take(*remaining) {
        out.push(ch);
        *remaining -= 1;
    }
}

#[derive(Debug)]
pub(crate) struct RefreshTarget {
    pub id: TrackId,
    pub key: Vec<u8>,
    pub path: Vec<u8>,
    pub source_id: i64,
    pub bytes: Option<i64>,
    pub mtime: Option<i64>,
    pub revision: u64,
}

pub(super) const STATE_DDL: &str = "CREATE TABLE track_metadata(track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,revision INTEGER NOT NULL CHECK(revision>0),applied_mapping INTEGER CHECK(applied_mapping>0),adapter TEXT CHECK(adapter IS NULL OR length(CAST(adapter AS BLOB))<=128),attempted_mapping INTEGER NOT NULL CHECK(attempted_mapping>0),attempt_status INTEGER NOT NULL CHECK(attempt_status BETWEEN 0 AND 5),snapshot_revision INTEGER CHECK(snapshot_revision>0),applied_file_bytes INTEGER CHECK(applied_file_bytes>=0),applied_modified_ns INTEGER,diagnostic BLOB CHECK(diagnostic IS NULL OR (attempt_status=2 AND length(diagnostic) BETWEEN 1 AND 2048)),CHECK((applied_mapping IS NULL)=(adapter IS NULL)),CHECK((applied_mapping IS NULL)=(snapshot_revision IS NULL))) STRICT";
pub(super) const VALUES_DDL: &str = "CREATE TABLE selected_values(track_id INTEGER NOT NULL REFERENCES track_metadata(track_id) ON DELETE CASCADE,value_index INTEGER NOT NULL CHECK(value_index BETWEEN 0 AND 127),field TEXT NOT NULL CHECK(length(CAST(field AS BLOB)) BETWEEN 1 AND 32),ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 0 AND 127),text TEXT NOT NULL CHECK(length(CAST(text AS BLOB)) BETWEEN 1 AND 4096 AND instr(text,char(0))=0),family INTEGER NOT NULL CHECK(family BETWEEN 0 AND 4),selector_key TEXT NOT NULL CHECK(length(CAST(selector_key AS BLOB)) BETWEEN 1 AND 128),description TEXT CHECK(description IS NULL OR length(CAST(description AS BLOB)) BETWEEN 1 AND 128),id3_version INTEGER CHECK(id3_version IN (2,3,4)),number INTEGER CHECK(number BETWEEN 1 AND 4294967295),year INTEGER CHECK(year BETWEEN 1 AND 9999),month INTEGER CHECK(month BETWEEN 1 AND 12),day INTEGER CHECK(day BETWEEN 1 AND 31),warnings BLOB NOT NULL CHECK(length(warnings)<=128),decimal TEXT CHECK(decimal IS NULL OR (number IS NULL AND year IS NULL AND month IS NULL AND day IS NULL AND length(CAST(decimal AS BLOB)) BETWEEN 1 AND 4096 AND decimal=text)),PRIMARY KEY(track_id,value_index),UNIQUE(track_id,field,ordinal)) STRICT";
pub(super) const JOB_DDL: &str = "CREATE TABLE metadata_job(singleton INTEGER PRIMARY KEY CHECK(singleton=1),job_id INTEGER NOT NULL CHECK(job_id>0),mapping INTEGER NOT NULL CHECK(mapping>0),adapter TEXT NOT NULL CHECK(length(CAST(adapter AS BLOB))<=128),status INTEGER NOT NULL CHECK(status BETWEEN 0 AND 4),target INTEGER NOT NULL CHECK(target>=0),processed INTEGER NOT NULL CHECK(processed BETWEEN 0 AND target),committed INTEGER NOT NULL CHECK(committed BETWEEN 0 AND processed),errors INTEGER NOT NULL CHECK(errors>=0),offline INTEGER NOT NULL CHECK(offline>=0),stale INTEGER NOT NULL CHECK(stale>=0)) STRICT";

fn decode_diagnostic(
    raw: &[u8], mapping: Option<u64>, status: Option<i64>,
) -> Result<crate::library_fields::snapshot::NumberDiagnostic, LibraryError> {
    let diagnostic: crate::library_fields::snapshot::NumberDiagnostic =
        serde_json::from_slice(raw).map_err(|_| LibraryError::InvalidSchema)?;
    if status != Some(AttemptStatus::Failed as i64) || Some(diagnostic.mapping) != mapping
        || diagnostic.validate().is_err()
        || serde_json::to_vec(&diagnostic).map_err(|_| LibraryError::InvalidSchema)? != raw
    {
        return Err(LibraryError::InvalidSchema);
    }
    Ok(diagnostic)
}

impl Database {
    pub(super) fn validate_metadata_diagnostics(&self) -> Result<(), LibraryError> {
        let mut statement = self.c().prepare("SELECT diagnostic,attempted_mapping,attempt_status FROM track_metadata WHERE diagnostic IS NOT NULL")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let raw = row.get_ref(0)?.as_blob().map_err(|_| LibraryError::InvalidSchema)?;
            decode_diagnostic(raw, row.get(1)?, row.get(2)?)?;
        }
        Ok(())
    }
}

fn check(cancel: &AtomicBool) -> Result<(), LibraryError> {
    if cancel.load(Ordering::Acquire) {
        Err(LibraryError::ImportCancelled)
    } else {
        Ok(())
    }
}
fn checked_mapping(value: u64) -> Result<i64, LibraryError> {
    i64::try_from(value)
        .ok()
        .filter(|v| *v > 0)
        .ok_or(LibraryError::InvalidImport)
}
/// Configuration-only and already-covered targets acknowledge processed work,
/// without claiming a media read. Commit this prefix with the target mutation.
pub(super) fn advance_maintenance_prefix(
    tx: &Transaction<'_>,
    job: u64,
    mapping: u64,
) -> Result<(), LibraryError> {
    let changed = tx.execute(
        "UPDATE metadata_job SET processed=processed+1 WHERE singleton=1 AND job_id=?1 AND mapping=?2 AND adapter=?3 AND status=0 AND processed<target",
        params![checked_mapping(job)?, checked_mapping(mapping)?, crate::library_fields::FIELD_ADAPTER_ID],
    )?;
    if changed != 1 {
        return Err(LibraryError::InvalidImport);
    }
    Ok(())
}
pub(super) fn warnings(values: &[ValueWarning]) -> Vec<u8> {
    values.iter().copied().map(warning_code).collect()
}

fn warning_code(value: ValueWarning) -> u8 {
    match value {
        ValueWarning::ScalarConflict => 1,
        ValueWarning::InvalidNumber => 2,
        ValueWarning::InvalidDate => 3,
        ValueWarning::ConflictingTotal => 4,
        ValueWarning::NumberExceedsTotal => 5,
        ValueWarning::LiteralId3Genre => 6,
    }
}

pub(crate) fn projection(snapshot: &Snapshot, field: FieldId) -> String {
    let mut text = snapshot
        .field(field)
        .values
        .iter()
        .map(|v| v.text.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    let limit = match field {
        FieldId::Artist | FieldId::Album => 16384,
        FieldId::Date => 4096,
        _ => 65536,
    };
    if text.len() > limit {
        let mut end = limit - 3;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}
fn validate(attempt: &TextAttempt) -> Result<(), LibraryError> {
    if let Some(crate::eq_contract::DomainRead::Complete(snapshot)) = &attempt.loudness {
        crate::metadata::loudness::encode(snapshot).map_err(|_| LibraryError::InvalidImport)?;
    }
    checked_mapping(attempt.mapping)?;
    if let Some(snapshot) = attempt.fields_snapshot() {
        snapshot
            .validate()
            .map_err(|_| LibraryError::InvalidImport)?;
        if snapshot.mapping.extraction_revision != attempt.mapping
            || snapshot.adapter != attempt.reader_adapter()
        {
            return Err(LibraryError::InvalidImport);
        }
    }
    if let Some(facts) = &attempt.technical {
        facts.validate().map_err(|_| LibraryError::InvalidImport)?;
    }
    if let Some(s) = attempt.snapshot()
        && (s.mapping_revision() != attempt.mapping
            || s.adapter_id() != text::ADAPTER_ID
            || s.fields().len() != 12
            || s.fields()
                .iter()
                .zip(FieldId::ALL)
                .any(|(f, id)| f.field != id)
            || s.fields().iter().map(|f| f.values.len()).sum::<usize>() > 128
            || s.fields().iter().any(|f| {
                (!f.field.is_list() && f.values.len() > 1)
                    || f.values
                        .iter()
                        .any(|v| v.text.is_empty() || v.text.len() > 4096 || v.text.contains('\0'))
            }))
    {
        return Err(LibraryError::InvalidImport);
    }
    Ok(())
}

/// Caller has already proven current identity/observation/membership/job.
fn replace(
    tx: &Transaction<'_>,
    id: i64,
    revision: i64,
    attempt: &TextAttempt,
) -> Result<AttemptStatus, LibraryError> {
    validate(attempt)?;
    if let Some(facts) = &attempt.technical {
        super::technical::replace(tx, id, facts)?;
    }
    if let Some(domain) = &attempt.loudness {
        loudness::replace(tx, id, revision, domain)?;
    }
    let is_new: bool = tx.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM track_metadata WHERE track_id=?1)",
        [id],
        |r| r.get(0),
    )?;
    let diagnostic = attempt.diagnostic.as_ref().map(|d| {
        d.validate()?;
        if d.mapping != attempt.mapping || d.adapter != attempt.reader_adapter() {
            return Err(LibraryError::InvalidImport);
        }
        let encoded = serde_json::to_vec(d).map_err(|_| LibraryError::InvalidImport)?;
        if encoded.len() > crate::library_fields::snapshot::MAX_DIAGNOSTIC_BYTES {
            return Err(LibraryError::InvalidImport);
        }
        Ok(encoded)
    }).transpose()?;
    tx.execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status,diagnostic) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(track_id) DO UPDATE SET revision=excluded.revision,attempted_mapping=excluded.attempted_mapping,attempt_status=excluded.attempt_status,diagnostic=excluded.diagnostic",params![id,revision,checked_mapping(attempt.mapping)?,attempt.status() as i64,diagnostic])?;
    if let Some(snapshot) = attempt.fields_snapshot() {
        let mapping =
            serde_json::to_vec(&snapshot.mapping).map_err(|_| LibraryError::InvalidImport)?;
        if mapping.len() > 65536 {
            return Err(LibraryError::InvalidImport);
        }
        if !super::fields::try_replace_snapshot(tx, TrackId::new(id)?, snapshot, &mapping)? {
            // The incoming values fit on their own. Keep the committed field
            // set and count this target as a limit under the same revision.
            tx.execute(
                "UPDATE track_metadata SET attempt_status=?2 WHERE track_id=?1",
                params![id, AttemptStatus::Limit as i64],
            )?;
            return Ok(AttemptStatus::Limit);
        }
        tx.execute("UPDATE track_metadata SET applied_mapping=?2,adapter=?3,snapshot_revision=?4,applied_file_bytes=(SELECT file_bytes FROM tracks WHERE id=?1),applied_modified_ns=(SELECT modified_ns FROM tracks WHERE id=?1) WHERE track_id=?1",params![id,checked_mapping(attempt.mapping)?,snapshot.adapter,revision])?;
        return Ok(attempt.status());
    }
    let Some(snapshot) = attempt.snapshot() else {
        if is_new {
            super::group_population::replace_if_registered(tx, TrackId::new(id)?)?;
        }
        return Ok(attempt.status());
    };
    tx.execute("DELETE FROM selected_values WHERE track_id=?1", [id])?;
    tx.execute("DELETE FROM field_snapshots WHERE track_id=?1", [id])?;
    tx.execute("DELETE FROM field_projections WHERE track_id=?1", [id])?;
    tx.execute("UPDATE track_metadata SET applied_mapping=?2,adapter=?3,snapshot_revision=?4,applied_file_bytes=(SELECT file_bytes FROM tracks WHERE id=?1),applied_modified_ns=(SELECT modified_ns FROM tracks WHERE id=?1) WHERE track_id=?1",params![id,checked_mapping(attempt.mapping)?,snapshot.adapter_id(),revision])?;
    let mut statement = tx.prepare_cached(
        "INSERT INTO selected_values VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,NULL)",
    )?;
    let mut index = 0;
    for field in snapshot.fields() {
        for (ordinal, v) in field.values.iter().enumerate() {
            let (number, year, month, day) = match &v.typed {
                Some(TypedValue::Number(n)) => (Some(*n), None, None, None),
                Some(TypedValue::Date(d)) => (None, Some(d.year), d.month, d.day),
                Some(TypedValue::Decimal(_)) => return Err(LibraryError::InvalidImport),
                None => (None, None, None, None),
            };
            let family = match v.selector.family() {
                text::Family::Vorbis => 0,
                text::Family::Id3v2 => 1,
                text::Family::RiffInfo => 2,
            };
            statement.execute(params![
                id,
                index,
                field.field.id(),
                ordinal as i64,
                v.text,
                family,
                v.selector.key(),
                v.selector.description(),
                v.id3_version,
                number,
                year,
                month,
                day,
                warnings(&v.warnings)
            ])?;
            index += 1;
        }
    }
    let title = projection(snapshot, FieldId::Title);
    let artist = projection(snapshot, FieldId::Artist);
    let album = projection(snapshot, FieldId::Album);
    let date = projection(snapshot, FieldId::Date);
    let mut end = title.len().min(1024);
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    let sort = title[..end].to_ascii_lowercase();
    let search = format!("{title}\n{artist}\n{album}").to_ascii_lowercase();
    tx.execute(
        "UPDATE tracks SET title=?2,artist=?3,album=?4,sort_key=?5,search_key=?6 WHERE id=?1",
        params![id, title, artist, album, sort, search],
    )?;
    tx.execute("INSERT INTO track_dates(track_id,date) VALUES(?1,?2) ON CONFLICT(track_id) DO UPDATE SET date=excluded.date WHERE track_dates.date IS NOT excluded.date",params![id,date])?;
    super::group_population::replace_if_registered(tx, TrackId::new(id)?)?;
    Ok(attempt.status())
}

impl Database {
    pub(crate) fn active_field_document(&self) -> Result<Vec<u8>, LibraryError> {
        self.c()
            .query_row(
                "SELECT document FROM field_registry WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
    }
    pub(crate) fn active_field_registry(
        &self,
    ) -> Result<crate::library_fields::FieldRegistry, LibraryError> {
        let document = self.active_field_document()?;
        let settings: crate::settings::Settings =
            serde_json::from_slice(&document).map_err(|_| LibraryError::InvalidSchema)?;
        settings.metadata.registry().map_err(Into::into)
    }
    /// Stored selected text only; no native extraction or filesystem work.
    pub(crate) fn lyric_role_text(
        &self,
        track: TrackId,
    ) -> Result<crate::library_fields::RoleText, LibraryError> {
        use crate::library_fields::{RoleText, snapshot::ExtractionBasis};
        let registry = self.active_field_registry()?;
        let Some(field) = registry.roles.lyrics else {
            return Ok(RoleText::Disabled);
        };
        let text: Option<String> = self.c().query_row("SELECT text FROM selected_values WHERE track_id=?1 AND field=?2 ORDER BY ordinal LIMIT 1",params![track.get(),field.storage_key()],|r|r.get(0)).optional()?;
        if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
            return Ok(RoleText::Present { field, text });
        }
        // A disabled saved mapping is pending extraction authority, not a
        // replacement for committed last-good text. Apply pending clears that
        // text explicitly before disabled extraction can advance the fallback.
        let desired = ExtractionBasis::capture(&registry, field)?;
        if desired.configured_empty() {
            return Ok(RoleText::Empty);
        }
        // A successful empty media read is last-good data too. Pending mapping
        // edits do not make that observation unread; ConfiguredEmpty alone is
        // insufficient once extraction has been enabled and awaits a first read.
        let media_complete: bool = self.c().query_row("SELECT EXISTS(SELECT 1 FROM field_snapshot_fields WHERE track_id=?1 AND field=?2 AND state=2)",params![track.get(),field.storage_key()],|r|r.get(0))?;
        if media_complete {
            return Ok(RoleText::Empty);
        }
        Ok(RoleText::Unavailable)
    }
    pub(crate) fn canonical_metadata(
        &self,
        track: TrackId,
    ) -> Result<Option<crate::worker::metadata::CanonicalMetadata>, LibraryError> {
        let revision:Option<u64>=self.c().query_row("SELECT coalesce(m.revision,0) FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id WHERE t.id=?1 AND t.missing=0 AND EXISTS(SELECT 1 FROM source_memberships s WHERE s.track_id=t.id)",[track.get()],|r|r.get(0)).optional()?;
        let Some(metadata_revision) = revision else {
            return Ok(None);
        };
        let mut result = crate::worker::metadata::CanonicalMetadata {
            track,
            metadata_revision,
            title: String::with_capacity(384),
            artist: String::with_capacity(192),
            information: None,
            information_error:None,
        };
        let registry = self.active_field_registry()?;
        let artist = registry.roles.artist.map(|id| id.storage_key());
        if artist.is_none() {
            result.artist = crate::library_fields::ARTIST_DISABLED.into();
        }
        let mut statement=self.c().prepare("SELECT v.field,v.text FROM selected_values v JOIN field_definitions d ON d.field=v.field AND d.active=1 WHERE v.track_id=?1 AND (v.field='title' OR v.field=?2) ORDER BY v.field,v.ordinal LIMIT 128")?;
        let mut rows = statement.query(params![track.get(), artist])?;
        let mut title_remaining = 96usize;
        let mut artist_remaining = 48usize;
        while let Some(row) = rows.next()? {
            let field: String = row.get(0)?;
            let text: String = row.get(1)?;
            if field == "title" {
                append_role_label(&mut result.title, &mut title_remaining, &text);
            }
            if artist.as_deref() == Some(field.as_str()) {
                append_role_label(&mut result.artist, &mut artist_remaining, &text);
            }
        }
        Ok(Some(result))
    }
    pub(crate) fn apply_text_batch(
        &self,
        rows: &[ImportRow],
        text: &[TextAttempt],
        scan: Option<RootScan>,
        cancel: &AtomicBool,
    ) -> Result<usize, LibraryError> {
        use super::import::{MAX_IMPORT_BATCH_BYTES, MAX_IMPORT_ROW_BYTES, MAX_IMPORT_ROWS};
        if rows.len() != text.len() || rows.len() > MAX_IMPORT_ROWS {
            return Err(LibraryError::InvalidImport);
        }
        let mut bytes =
            rows.len() * (std::mem::size_of::<ImportRow>() + std::mem::size_of::<TextAttempt>());
        for (row, attempt) in rows.iter().zip(text) {
            row.validate()?;
            validate(attempt)?;
            if let Some(facts) = &attempt.technical {
                super::technical::validate_row(facts, row)?;
            }
            let charge = row.owned_bytes() + attempt.owned_bytes();
            if charge > MAX_IMPORT_ROW_BYTES {
                return Err(LibraryError::InvalidImport);
            }
            bytes += charge;
        }
        if bytes > MAX_IMPORT_BATCH_BYTES {
            return Err(LibraryError::InvalidImport);
        }
        self.runtime_transaction(|tx| {
            if let Some(scan)=scan {super::import::check_scan(tx,scan,false)?;}
            check(cancel)?;
            let revision=bump_revision(tx)?;
            for (row,attempt) in rows.iter().zip(text) {
                check(cancel)?;
                // Text projections are solely owned by Complete. On a changed
                // object failure, all old projections remain last-good too.
                tx.execute("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key,duration_frames,sample_rate,channels,file_bytes,modified_ns) VALUES(?1,?2,'','','','','',?3,?4,?5,?6,?7) ON CONFLICT(path_key) DO UPDATE SET original_path=excluded.original_path,duration_frames=excluded.duration_frames,sample_rate=excluded.sample_rate,channels=excluded.channels,file_bytes=excluded.file_bytes,modified_ns=excluded.modified_ns,missing=0",params![row.path_key,row.original_path,row.duration_frames,row.sample_rate,row.channels,row.file_bytes,row.modified_ns])?;
                let id:i64=tx.query_row("SELECT id FROM tracks WHERE path_key=?1",[&row.path_key],|r|r.get(0))?;
                if replace(tx,id,revision,attempt)? != attempt.status() {
                    // Batches carry complete field definitions and have no
                    // per-row SQL downgrade acknowledgment.
                    return Err(LibraryError::InvalidImport);
                }
                if let Some(scan)=scan {super::import::attach(tx,scan,&row.path_key,&row.original_path)?;}
            }
            check(cancel)?;
            Ok(rows.len())
        })
    }

    #[cfg(test)]
    pub(crate) fn begin_metadata_refresh(
        &self,
        job: u64,
        mapping: u64,
    ) -> Result<(i64, u64), LibraryError> {
        self.begin_metadata_refresh_adapter(job, mapping, text::ADAPTER_ID)
    }
    pub(crate) fn begin_metadata_refresh_adapter(
        &self,
        job: u64,
        mapping: u64,
        adapter: &str,
    ) -> Result<(i64, u64), LibraryError> {
        self.runtime_transaction(|tx| {
            let (ceiling,target):(i64,u64)=tx.query_row("SELECT coalesce(max(id),0),count(*) FROM tracks WHERE EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id) AND (NOT EXISTS(SELECT 1 FROM library_maintenance WHERE status=0) OR EXISTS(SELECT 1 FROM maintenance_objects WHERE track_id=tracks.id AND active_member=1))",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
            tx.execute("INSERT INTO metadata_job VALUES(1,?1,?2,?3,0,?4,0,0,0,0,0) ON CONFLICT(singleton) DO UPDATE SET job_id=excluded.job_id,mapping=excluded.mapping,adapter=excluded.adapter,status=0,target=excluded.target,processed=0,committed=0,errors=0,offline=0,stale=0",params![checked_mapping(job)?,checked_mapping(mapping)?,adapter,target])?;
            Ok((ceiling,target))
        })
    }
    pub(crate) fn metadata_target(
        &self,
        after: i64,
        ceiling: i64,
    ) -> Result<Option<RefreshTarget>, LibraryError> {
        self.c().query_row("SELECT t.id,t.path_key,(SELECT original_path FROM source_memberships WHERE track_id=t.id ORDER BY source_id LIMIT 1),t.file_bytes,t.modified_ns,coalesce(m.revision,0),(SELECT source_id FROM source_memberships WHERE track_id=t.id ORDER BY source_id LIMIT 1) FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id WHERE t.id>?1 AND t.id<=?2 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=t.id) AND (NOT EXISTS(SELECT 1 FROM library_maintenance WHERE status=0) OR EXISTS(SELECT 1 FROM maintenance_objects WHERE track_id=t.id AND active_member=1)) ORDER BY t.id LIMIT 1",params![after,ceiling],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Vec<u8>>(1)?,r.get::<_,Vec<u8>>(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).optional()?.map(|(id,key,path,bytes,mtime,revision,source_id)|{
            super::import::validate_path(&key,&path)?;
            Ok(RefreshTarget{id:TrackId::new(id)?,key,path,source_id,bytes,mtime,revision})
        }).transpose()
    }
    pub(crate) fn metadata_alias(
        &self,
        track: TrackId,
        after_source: i64,
    ) -> Result<Option<(i64, Vec<u8>)>, LibraryError> {
        // One path per RPC, in registration order. Overlapping registrations
        // of the same spelling must not retry the same filesystem read.
        self.c().query_row("SELECT s.source_id,s.original_path FROM source_memberships s WHERE s.track_id=?1 AND s.source_id>?2 AND NOT EXISTS(SELECT 1 FROM source_memberships earlier WHERE earlier.track_id=s.track_id AND earlier.original_path=s.original_path AND earlier.source_id<s.source_id) ORDER BY s.source_id LIMIT 1",params![track.get(),after_source],|r| {
            let path = r.get_ref(1)?.as_blob()?;
            if path.is_empty() || path.len() > crate::import_source::MAX_PATH_BYTES {
                return Err(rusqlite::Error::InvalidQuery);
            }
            Ok((r.get(0)?,path.to_vec()))
        }).optional().map_err(Into::into)
    }
    #[cfg(test)]
    pub(crate) fn commit_metadata_refresh(
        &self,
        target: &RefreshTarget,
        job: u64,
        row: Option<&ImportRow>,
        attempt: &TextAttempt,
        cancel: &AtomicBool,
    ) -> Result<bool, LibraryError> {
        self.commit_metadata_refresh_outcome(target, job, row, attempt, cancel)
            .map(|outcome| outcome.is_some())
    }
    pub(crate) fn commit_metadata_refresh_outcome(
        &self,
        target: &RefreshTarget,
        job: u64,
        row: Option<&ImportRow>,
        attempt: &TextAttempt,
        cancel: &AtomicBool,
    ) -> Result<Option<AttemptStatus>, LibraryError> {
        validate(attempt)?;
        // An unchanged-source text reread carries no technical row, but its
        // complete snapshot still obeys the independent per-row payload bound.
        if attempt.owned_bytes() > super::import::MAX_IMPORT_ROW_BYTES {
            return Err(LibraryError::InvalidImport);
        }
        if let Some(row) = row {
            row.validate()?;
            if let Some(facts) = &attempt.technical {
                super::technical::validate_row(facts, row)?;
            }
            if row.owned_bytes() + attempt.owned_bytes() > super::import::MAX_IMPORT_ROW_BYTES {
                return Err(LibraryError::InvalidImport);
            }
        }
        if row.is_none() && attempt.technical.is_some() {
            return Err(LibraryError::InvalidImport);
        }
        self.runtime_transaction(|tx| {
            check(cancel)?;
            let current:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id,metadata_job j WHERE t.id=?1 AND t.path_key=?2 AND t.file_bytes IS ?3 AND t.modified_ns IS ?4 AND coalesce(m.revision,0)=?5 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=t.id AND original_path=?6 AND source_id=?10) AND j.singleton=1 AND j.job_id=?7 AND j.mapping=?8 AND j.adapter=?9 AND j.status=0)",params![target.id.get(),target.key,target.bytes,target.mtime,target.revision,target.path,checked_mapping(job)?,checked_mapping(attempt.mapping)?,attempt.reader_adapter(),target.source_id],|r|r.get(0))?;
            if !current {
                tx.execute("UPDATE metadata_job SET processed=processed+1,errors=errors+1,stale=stale+1 WHERE singleton=1 AND job_id=?1 AND mapping=?2 AND status=0 AND processed<target",params![checked_mapping(job)?,checked_mapping(attempt.mapping)?])?;
                return Ok(None);
            }
            let revision=bump_revision(tx)?;
            if let Some(row)=row {
                if row.path_key!=target.key {return Err(LibraryError::InvalidImport);}
                tx.execute("UPDATE tracks SET duration_frames=?2,sample_rate=?3,channels=?4,file_bytes=?5,modified_ns=?6 WHERE id=?1",params![target.id.get(),row.duration_frames,row.sample_rate,row.channels,row.file_bytes,row.modified_ns])?;
            }
            let outcome = replace(tx,target.id.get(),revision,attempt)?;
            tx.execute("UPDATE metadata_job SET processed=processed+1,committed=committed+?2,errors=errors+?3,offline=offline+?4,stale=stale+?5 WHERE singleton=1 AND job_id=?1 AND status=0 AND processed<target",params![checked_mapping(job)?,i64::from(outcome==AttemptStatus::Complete),i64::from(outcome!=AttemptStatus::Complete),i64::from(outcome==AttemptStatus::Offline),i64::from(outcome==AttemptStatus::SourceChanged)])?;
            check(cancel)?;
            Ok(Some(outcome))
        })
    }
    pub(crate) fn finish_metadata_refresh(
        &self,
        progress: &crate::import::ImportProgress,
    ) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            let status=match progress.status {crate::import::ImportStatus::Completed=>1,crate::import::ImportStatus::Cancelled=>2, _=>3};
            tx.execute("UPDATE metadata_job SET status=?2,processed=?3,committed=?4,errors=?5,offline=?6,stale=?7 WHERE singleton=1 AND job_id=?1 AND mapping=?8 AND status=0",params![checked_mapping(progress.request_id)?,status,progress.processed,progress.committed,progress.errors,progress.offline,progress.stale,checked_mapping(progress.mapping_revision)?])?;
            Ok(())
        })
    }
    pub(crate) fn metadata_summary(&self) -> Result<Option<RefreshSummary>, LibraryError> {
        Ok(self.c().query_row("SELECT job_id,mapping,adapter,status,target,processed,committed,errors,offline,stale FROM metadata_job WHERE singleton=1",[],|r|Ok(RefreshSummary{job_id:r.get(0)?,mapping_revision:r.get(1)?,adapter:r.get(2)?,status:r.get(3)?,target:r.get(4)?,processed:r.get(5)?,committed:r.get(6)?,errors:r.get(7)?,offline:r.get(8)?,stale:r.get(9)?})).optional()?)
    }
    #[cfg(test)]
    pub(crate) fn metadata_details(
        &self,
        track: TrackId,
        after: u32,
        expected: Option<u64>,
    ) -> Result<Option<MetadataDetails>, LibraryError> {
        self.metadata_details_admitted(
            track,
            after,
            expected,
            crate::worker::metadata::budget::DetailsBudget::default()
                .reserve()
                .unwrap(),
        )
    }
    pub(crate) fn metadata_details_admitted(
        &self,
        track: TrackId,
        after: u32,
        expected: Option<u64>,
        admission: crate::worker::metadata::budget::DetailsLease,
    ) -> Result<Option<MetadataDetails>, LibraryError> {
        let state=self.c().query_row("SELECT coalesce(m.revision,0),m.applied_mapping,m.adapter,m.attempted_mapping,m.attempt_status,m.snapshot_revision,m.applied_file_bytes,m.applied_modified_ns,m.diagnostic FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id WHERE t.id=?1 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=t.id)",[track.get()],|r|Ok((r.get::<_,u64>(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get::<_,Option<i64>>(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get::<_,Option<Vec<u8>>>(8)?))).optional()?;
        let Some((
            revision,
            applied_mapping_revision,
            adapter,
            attempted_mapping_revision,
            status,
            snapshot_revision,
            applied_file_bytes,
            applied_modified_ns,
            diagnostic,
        )) = state
        else {
            return Ok(None);
        };
        let mut page = MetadataDetails {
            admission: Some(admission),
            field_values: None,
            field_states: Vec::new(),
            mixed_provenance: false,
            technical_observation: None,
            track,
            db_generation: self.revision()?,
            metadata_revision: revision,
            snapshot_revision,
            applied_file_bytes,
            applied_modified_ns,
            applied_mapping_revision,
            adapter,
            attempted_mapping_revision,
            diagnostic: diagnostic.as_deref().map(|raw| decode_diagnostic(raw, attempted_mapping_revision, status)).transpose()?,
            attempt_status: status.map(AttemptStatus::from_sql).transpose()?,
            // Dynamic Details uses field_values; do not retain an unused
            // legacy value array in every paginated or retired reply.
            values: Vec::new(),
            next_after_value: None,
            retired: expected.is_some_and(|e| e != revision),
        };
        if page.retired {
            return Ok(Some(page));
        }
        let dynamic: bool =
            self.c()
                .query_row("SELECT EXISTS(SELECT 1 FROM field_registry)", [], |r| {
                    r.get(0)
                })?;
        if dynamic {
            let has_snapshot: bool = self.c().query_row(
                "SELECT EXISTS(SELECT 1 FROM field_snapshots WHERE track_id=?1)",
                [track.get()],
                |r| r.get(0),
            )?;
            let has_bridge: bool = self.c().query_row(
                "SELECT EXISTS(SELECT 1 FROM selected_values WHERE track_id=?1)",
                [track.get()],
                |r| r.get(0),
            )?;
            if !has_snapshot && has_bridge {
                self.field_detail_page(&mut page, after)?;
                return Ok(Some(page));
            }
            let set = super::fields::stored::read(self.c(), track)?;
            let registry = {
                let mut statement = self.c().prepare(
                    "SELECT document FROM field_registry WHERE singleton=1",
                )?;
                let mut rows = statement.query([])?;
                let row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
                let raw = row.get_ref(0)?.as_blob().map_err(|_| LibraryError::InvalidSchema)?;
                let settings: crate::settings::Settings =
                    serde_json::from_slice(raw).map_err(|_| LibraryError::InvalidSchema)?;
                settings.metadata.registry()?
            };
            page.field_states = Vec::with_capacity(registry.fields.len());
            let (current_key, current_bytes, current_mtime): (Vec<u8>, Option<u64>, Option<i64>) =
                self.c().query_row(
                    "SELECT path_key,file_bytes,modified_ns FROM tracks WHERE id=?1",
                    [track.get()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
            page.technical_observation = current_bytes.zip(current_mtime);
            let mut common = None;
            let mut mixed = false;
            for f in &registry.fields {
                let stored = set.fields.iter().find(|s| s.basis.field == f.id);
                if let Some(s) = stored
                    && s.state == crate::library_fields::snapshot::FieldState::MediaComplete
                {
                    if let Some(previous) = &common {
                        if previous != &s.receipt {
                            mixed = true;
                        }
                    } else {
                        common = Some(s.receipt.clone());
                    }
                }
                page.field_states
                    .push(crate::worker::metadata::FieldProvenance {
                        field: f.id,
                        state: stored
                            .map_or(crate::library_fields::snapshot::FieldState::Unread, |s| {
                                s.state
                            }),
                        basis: stored.map(|s| s.basis.clone()),
                        receipt: stored.and_then(|s| s.receipt.clone()),
                        pending: stored.is_none_or(|s| {
                            crate::library_fields::snapshot::ExtractionBasis::capture(
                                &registry, f.id,
                            )
                            .is_ok_and(|b| b != s.basis)
                                || s.receipt.as_ref().is_some_and(|r| {
                                    r.object_key != current_key
                                        || Some(r.file_bytes) != current_bytes
                                        || Some(r.modified_ns) != current_mtime
                                })
                        }),
                    });
            }
            page.mixed_provenance = mixed;
            if mixed {
                page.adapter = Some("Mixed".into());
                page.applied_file_bytes = None;
                page.applied_modified_ns = None;
                page.applied_mapping_revision = None;
            } else if let Some(Some(r)) = common {
                page.adapter = Some(r.adapter);
                page.applied_file_bytes = Some(r.file_bytes);
                page.applied_modified_ns = Some(r.modified_ns);
                page.applied_mapping_revision = None;
            } else {
                page.adapter = None;
                page.applied_file_bytes = None;
                page.applied_modified_ns = None;
                page.applied_mapping_revision = None;
            }
            self.field_detail_page(&mut page, after)?;
            return Ok(Some(page));
        }
        page.values.try_reserve_exact(16)
            .map_err(|_| crate::page::PageError::AllocationFailed)?;
        let mut s=self.c().prepare_cached("SELECT value_index,field,ordinal,text,family,selector_key,description,id3_version,number,year,month,day,warnings FROM selected_values WHERE track_id=?1 AND value_index>=?2 ORDER BY value_index LIMIT 17")?;
        let mut rows = s.query(params![track.get(), after])?;
        let mut bytes = std::mem::size_of::<MetadataDetails>()
            + page.adapter.as_ref().map_or(0, String::capacity)
            + 16 * std::mem::size_of::<MetadataDetailValue>();
        while let Some(r) = rows.next()? {
            let index: u32 = r.get(0)?;
            let field: String = r.get(1)?;
            let field = FieldId::ALL
                .into_iter()
                .find(|f| f.id() == field)
                .ok_or(LibraryError::InvalidSchema)?;
            let text: String = r.get(3)?;
            let family = match r.get::<_, i64>(4)? {
                0 => text::Family::Vorbis,
                1 => text::Family::Id3v2,
                2 => text::Family::RiffInfo,
                _ => return Err(LibraryError::InvalidSchema),
            };
            let key: String = r.get(5)?;
            let desc: Option<String> = r.get(6)?;
            let selector = text::Selector::new(family, &key, desc.as_deref())
                .map_err(|_| LibraryError::InvalidSchema)?;
            let number: Option<u32> = r.get(8)?;
            let year: Option<u16> = r.get(9)?;
            let month = r.get(10)?;
            let day = r.get(11)?;
            let typed = if let Some(n) = number {
                Some(TypedValue::Number(n))
            } else {
                year.map(|year| text::CalendarDate { year, month, day })
                    .map(TypedValue::Date)
            };
            let encoded: Vec<u8> = r.get(12)?;
            let warnings = encoded
                .into_iter()
                .map(|code| match code {
                    1 => Ok(ValueWarning::ScalarConflict),
                    2 => Ok(ValueWarning::InvalidNumber),
                    3 => Ok(ValueWarning::InvalidDate),
                    4 => Ok(ValueWarning::ConflictingTotal),
                    5 => Ok(ValueWarning::NumberExceedsTotal),
                    6 => Ok(ValueWarning::LiteralId3Genre),
                    _ => Err(LibraryError::InvalidSchema),
                })
                .collect::<Result<Vec<_>, _>>()?;
            let value = text::SelectedValue {
                text,
                selector,
                id3_version: r.get(7)?,
                typed,
                warnings,
            };
            let owned = value.text.capacity()
                + value.selector.key().len()
                + value.selector.description().map_or(0, str::len)
                + value.warnings.capacity() * std::mem::size_of::<ValueWarning>();
            if page.values.len() == 16 || bytes + owned > 32 * 1024 {
                page.next_after_value = Some(index);
                break;
            }
            bytes += owned;
            page.values.push(MetadataDetailValue {
                index,
                field,
                ordinal: r.get(2)?,
                value,
            });
        }
        page.validate_payload()?;
        Ok(Some(page))
    }
}

#[cfg(test)]
#[path = "../../dev/tests/metadata_storage.rs"]
mod tests;

#[cfg(test)]
#[path = "../../dev/tests/loudness_storage.rs"]
mod loudness_tests;

impl Database {
    fn field_detail_page(
        &self,
        page: &mut MetadataDetails,
        after: u32,
    ) -> Result<(), LibraryError> {
        use crate::library_fields::{
            FieldId as Id, FieldValue, NativeFamily, NativeSelector, ValueOrigin,
        };
        use crate::worker::metadata::FieldDetailValue;
        let mut values = Vec::with_capacity(16);
        let mut bytes =
            std::mem::size_of::<MetadataDetails>() + 16 * std::mem::size_of::<FieldDetailValue>();
        let mut stmt=self.c().prepare_cached("SELECT v.value_index,d.stable_id,v.ordinal,v.text,o.origin,v.family,v.selector_key,v.description,v.id3_version,v.number,v.year,v.month,v.day,v.warnings,v.decimal FROM selected_values v JOIN field_definitions d ON d.field=v.field AND d.active=1 LEFT JOIN field_value_origins o ON o.track_id=v.track_id AND o.value_index=v.value_index WHERE v.track_id=?1 AND v.value_index>=?2 ORDER BY v.value_index LIMIT 17")?;
        let mut rows = stmt.query(params![page.track.get(), after])?;
        while let Some(r) = rows.next()? {
            let index = r.get(0)?;
            if values.len() == 16 {
                page.next_after_value = Some(index);
                break;
            }
            let field = Id::new(r.get(1)?).map_err(|_| LibraryError::InvalidSchema)?;
            let text: String = r.get(3)?;
            // Decode provenance while SQLite owns the row, avoiding a second
            // complete encoded blob alongside its parsed owned representation.
            let origin: ValueOrigin = if r.get_ref(4)? != rusqlite::types::ValueRef::Null {
                let encoded = r.get_ref(4)?.as_blob()
                    .map_err(|_| LibraryError::InvalidSchema)?;
                serde_json::from_slice(encoded).map_err(|_| LibraryError::InvalidSchema)?
            } else {
                let key: String = r.get(6)?;
                let family = match r.get::<_, i64>(5)? {
                    0 => NativeFamily::Vorbis,
                    1 => NativeFamily::Id3v2,
                    2 => NativeFamily::RiffInfo,
                    _ => return Err(LibraryError::InvalidSchema),
                };
                let description: Option<String> = r.get(7)?;
                ValueOrigin {
                    family,
                    selector: if let Some(description) = description {
                        NativeSelector::Id3UserText { description }
                    } else {
                        NativeSelector::Text { key }
                    },
                    id3_version: r.get(8)?,
                    occurrence: r.get(2)?,
                    data_type: None,
                    original_text: None, value_position: None, original_code: None,
                }
            };
            let number: Option<u32> = r.get(9)?;
            let year: Option<u16> = r.get(10)?;
            let month = r.get(11)?;
            let day = r.get(12)?;
            let typed = r.get::<_, Option<String>>(14)?.map(TypedValue::Decimal).or_else(|| number.map(TypedValue::Number)).or_else(|| {
                year.map(|year| TypedValue::Date(text::CalendarDate { year, month, day }))
            });
            let encoded: Vec<u8> = r.get(13)?;
            let warnings = encoded
                .into_iter()
                .map(|code| match code {
                    1 => Ok(ValueWarning::ScalarConflict),
                    2 => Ok(ValueWarning::InvalidNumber),
                    3 => Ok(ValueWarning::InvalidDate),
                    4 => Ok(ValueWarning::ConflictingTotal),
                    5 => Ok(ValueWarning::NumberExceedsTotal),
                    6 => Ok(ValueWarning::LiteralId3Genre),
                    _ => Err(LibraryError::InvalidSchema),
                })
                .collect::<Result<Vec<_>, _>>()?;
            let value = FieldValue { text, origin, typed, warnings };
            let owned = value.retained_capacity_bytes() + 256;
            if bytes + owned > 32 * 1024 {
                if values.is_empty() {
                    return Err(LibraryError::InvalidSchema);
                }
                page.next_after_value = Some(index);
                break;
            }
            bytes += owned;
            values.push(FieldDetailValue {
                index,
                field,
                ordinal: r.get(2)?,
                value,
            });
        }
        drop(rows);
        drop(stmt);
        if self.revision()? != page.db_generation {
            page.retired = true;
            return Ok(());
        }
        page.field_values = Some(values);
        page.validate_payload()?;
        Ok(())
    }
}
