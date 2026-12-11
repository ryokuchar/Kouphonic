//! Registry mirror and dynamic selected-value seam, on the original SQL owner.
use super::*;
use crate::library_fields::{self as fields, FieldSnapshot, NativeFamily, NativeSelector};
use crate::metadata::text::TypedValue;
use crate::settings::Settings;
pub(super) mod stored;
pub(super) use stored::{BASES_DDL, RECEIPTS_DDL, STATES_DDL};

pub(super) const REGISTRY_DDL: &str = "CREATE TABLE field_registry(singleton INTEGER PRIMARY KEY CHECK(singleton=1),document BLOB NOT NULL CHECK(length(document) BETWEEN 1 AND 65536),presentation_revision INTEGER NOT NULL CHECK(presentation_revision>0),extraction_revision INTEGER NOT NULL CHECK(extraction_revision>0),next_custom_id INTEGER NOT NULL CHECK(next_custom_id>=14),group_algorithm TEXT NOT NULL CHECK(group_algorithm='unicode16.0.0/default-cf/caseless0.2.2')) STRICT";
pub(super) const DEFINITIONS_DDL: &str = "CREATE TABLE field_definitions(field TEXT PRIMARY KEY CHECK(length(CAST(field AS BLOB)) BETWEEN 1 AND 32),stable_id INTEGER NOT NULL UNIQUE CHECK(stable_id>0),active INTEGER NOT NULL CHECK(active IN (0,1)),position INTEGER CHECK(position BETWEEN 0 AND 32),definition BLOB NOT NULL CHECK(length(definition) BETWEEN 1 AND 65536),CHECK((active=1)=(position IS NOT NULL))) STRICT";
pub(super) const SNAPSHOTS_DDL: &str = "CREATE TABLE field_snapshots(track_id INTEGER PRIMARY KEY REFERENCES track_metadata(track_id) ON DELETE CASCADE,mapping BLOB NOT NULL CHECK(length(mapping) BETWEEN 1 AND 65536)) STRICT";
pub(super) const ORIGINS_DDL: &str = "CREATE TABLE field_value_origins(track_id INTEGER NOT NULL,value_index INTEGER NOT NULL,origin BLOB NOT NULL CHECK(length(origin) BETWEEN 1 AND 32768),PRIMARY KEY(track_id,value_index),FOREIGN KEY(track_id,value_index) REFERENCES selected_values(track_id,value_index) ON DELETE CASCADE) STRICT";
pub(super) const PROJECTIONS_DDL: &str = "CREATE TABLE field_projections(track_id INTEGER NOT NULL REFERENCES track_metadata(track_id) ON DELETE CASCADE,field TEXT NOT NULL CHECK(length(CAST(field AS BLOB)) BETWEEN 1 AND 32),sort_key BLOB NOT NULL CHECK(length(sort_key) BETWEEN 2 AND 49184),PRIMARY KEY(track_id,field)) STRICT";
pub(super) const ORDER_DDL: &str =
    "CREATE INDEX field_projection_order ON field_projections(field,sort_key,track_id)";

// Coordinated DB12 group catalog: pinned Unicode16 fold, stable IDs,
// transactionally maintained counts and separately admitted bounded population.
pub(super) const GROUPS_DDL: &str = "CREATE TABLE field_groups(id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id>0),field TEXT NOT NULL REFERENCES field_definitions(field),missing INTEGER NOT NULL CHECK(missing IN (0,1)),folded_key BLOB NOT NULL CHECK(length(folded_key)<=12288),track_count INTEGER NOT NULL DEFAULT 0 CHECK(track_count>=0),label TEXT NOT NULL CHECK(length(CAST(label AS BLOB))<=4096 AND instr(label,char(0))=0),CHECK((missing=1 AND length(folded_key)=0 AND length(label)=0) OR (missing=0 AND length(folded_key)>0 AND length(label)>0)),UNIQUE(field,missing,folded_key)) STRICT";
pub(super) const GROUP_MEMBERS_DDL: &str = "CREATE TABLE field_group_members(track_id INTEGER NOT NULL REFERENCES track_metadata(track_id) ON DELETE CASCADE,field TEXT NOT NULL REFERENCES field_definitions(field),ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 0 AND 127),group_id INTEGER NOT NULL REFERENCES field_groups(id),PRIMARY KEY(track_id,field,ordinal),UNIQUE(track_id,group_id)) STRICT";
pub(super) const GROUP_ORDER_DDL: &str =
    "CREATE INDEX field_group_members_order ON field_group_members(group_id,track_id)";

/// Exact canonical complete-settings identity, including unrelated preferences.
/// The caller sends only its matching durable/readback ACK candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryAck {
    pub document: Vec<u8>,
    pub presentation_revision: u64,
    pub extraction_revision: u64,
}

/// An original source/job owner rechecks its verified handle before this seam.
/// SQL also checks metadata revision and observed object bytes/time atomically.
#[derive(Clone, Debug)]
pub(crate) struct SnapshotTarget {
    pub track: TrackId,
    pub metadata_revision: u64,
    pub object_key: Vec<u8>,
    pub file_bytes: u64,
    pub modified_ns: i64,
}

/// Both documents must be complete, bounded canonical Settings. Revision/ID,
/// mapping, order, widths, visibility and algorithm participate in equality.
pub(crate) fn documents_compatible(a: &[u8], b: &[u8]) -> Result<bool, LibraryError> {
    fn metadata(bytes: &[u8]) -> Result<crate::settings::MetadataSettings, LibraryError> {
        if bytes.is_empty() || bytes.len() > crate::settings::MAX_SETTINGS_BYTES {
            return Err(LibraryError::InvalidSchema);
        }
        let settings: Settings =
            serde_json::from_slice(bytes).map_err(|_| LibraryError::InvalidSchema)?;
        if crate::settings::serialized_settings(&settings)? != bytes {
            return Err(LibraryError::InvalidSchema);
        }
        Ok(settings.metadata.normalized()?)
    }
    Ok(metadata(a)?.selection_compatible(&metadata(b)?))
}

#[derive(Debug)]
pub enum MirrorOutcome {
    ExactCandidate(RegistryAck),
    ExactPrior,
    Other,
}

impl Database {
    pub(super) fn validate_field_snapshots(&self) -> Result<(), LibraryError> {
        let invalid_bridge:bool=self.c().query_row("SELECT EXISTS(SELECT 1 FROM selected_values v JOIN track_metadata m ON m.track_id=v.track_id WHERE NOT EXISTS(SELECT 1 FROM field_snapshots s WHERE s.track_id=v.track_id) AND (v.decimal IS NOT NULL OR m.applied_mapping IS NULL OR v.family>2 OR v.field NOT IN ('title','artist','album','date','album_artist','track_number','track_total','disc_number','disc_total','genre','composer','original_artist'))) OR EXISTS(SELECT 1 FROM field_value_origins o WHERE NOT EXISTS(SELECT 1 FROM field_snapshots s WHERE s.track_id=o.track_id)) OR EXISTS(SELECT 1 FROM field_snapshot_fields f WHERE NOT EXISTS(SELECT 1 FROM field_snapshots s WHERE s.track_id=f.track_id))",[],|r|r.get(0))?;
        if invalid_bridge {
            return Err(LibraryError::InvalidSchema);
        }
        let invalid: bool = self.c().query_row("SELECT EXISTS(SELECT 1 FROM selected_values v WHERE EXISTS(SELECT 1 FROM field_snapshots s WHERE s.track_id=v.track_id) AND NOT EXISTS(SELECT 1 FROM field_snapshot_fields f WHERE f.track_id=v.track_id AND f.field=v.field)) OR EXISTS(SELECT 1 FROM field_projections p WHERE NOT EXISTS(SELECT 1 FROM field_snapshot_fields f WHERE f.track_id=p.track_id AND f.field=p.field))", [], |r| r.get(0))?;
        if invalid {
            return Err(LibraryError::InvalidSchema);
        }
        // Registry admission bounds the active catalog. Keep one worker-local
        // snapshot for the read-only scan, rather than querying it per value.
        let mut active = [0u64; fields::MAX_FIELDS];
        let mut active_count = 0;
        let mut definitions = self.c().prepare(
            "SELECT stable_id FROM field_definitions WHERE active=1 LIMIT 34",
        )?;
        let mut definitions_rows = definitions.query([])?;
        while let Some(row) = definitions_rows.next()? {
            if active_count == active.len() {
                return Err(LibraryError::InvalidSchema);
            }
            active[active_count] = row.get(0)?;
            active_count += 1;
        }
        drop(definitions_rows);
        drop(definitions);
        let covered_through: Option<i64> = self.c().query_row(
            "SELECT CASE WHEN complete THEN NULL ELSE after_track END FROM field_group_population WHERE singleton=1",
            [], |r| r.get(0),
        ).optional()?.flatten();
        let mut projections = self.c().prepare(
            "SELECT field,sort_key FROM field_projections WHERE track_id=?1 ORDER BY field LIMIT 34",
        )?;
        let mut statement = self
            .c()
            .prepare("SELECT track_id,mapping FROM field_snapshots ORDER BY track_id")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let track: i64 = row.get(0)?;
            let raw = row.get_ref(1)?.as_blob().map_err(|_| LibraryError::InvalidSchema)?;
            let mapping: fields::FieldRegistry =
                serde_json::from_slice(raw).map_err(|_| LibraryError::InvalidSchema)?;
            if mapping
                .normalized()
                .map_err(|_| LibraryError::InvalidSchema)?
                != mapping
                || serde_json::to_vec(&mapping).map_err(|_| LibraryError::InvalidSchema)? != raw
            {
                return Err(LibraryError::InvalidSchema);
            }

            let set = stored::read(self.c(), TrackId::new(track)?)?;
            // read() has already validated the complete bounded set.
            let mut keys = Vec::new();
            keys.try_reserve_exact(set.fields.len())
                .map_err(|_| crate::page::PageError::AllocationFailed)?;
            keys.extend(set.fields.iter().map(|f| f.basis.field.storage_key()));
            let mut projection_rows = projections.query([track])?;
            let mut count = 0;
            while let Some(projection) = projection_rows.next()? {
                let key = projection.get_ref(0)?.as_str().map_err(|_| LibraryError::InvalidSchema)?;
                let index = keys.iter().position(|expected| expected == key)
                    .ok_or(LibraryError::InvalidSchema)?;
                let field = &set.fields[index];
                let actual = projection.get_ref(1)?.as_blob().map_err(|_| LibraryError::InvalidSchema)?;
                if actual != fields::snapshot::field_sort_key(&field.selected)? {
                    return Err(LibraryError::InvalidSchema);
                }
                count += 1;
            }
            if count != set.fields.len() {
                return Err(LibraryError::InvalidSchema);
            }
            if covered_through.is_none_or(|after| track <= after) {
                stored::validate_bridge(self.c(), TrackId::new(track)?, &set, &active[..active_count])?;
            }
        }
        stored::validate_interned(self.c())?;
        Ok(())
    }
    pub(crate) fn lyric_source(
        &self,
        track: TrackId,
    ) -> Result<Option<(u64, crate::import_source::IdentifiedSource)>, LibraryError> {
        self.c().query_row("SELECT coalesce(m.revision,0),t.original_path,t.path_key,t.file_bytes,t.modified_ns FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id WHERE t.id=?1 AND t.missing=0 AND EXISTS(SELECT 1 FROM source_memberships s WHERE s.track_id=t.id)",[track.get()],|r| {
            let revision=r.get(0)?;
            let raw_path=r.get_ref(1)?.as_blob().map_err(|_|rusqlite::Error::InvalidQuery)?;
            let raw_key=r.get_ref(2)?.as_blob().map_err(|_|rusqlite::Error::InvalidQuery)?;
            if raw_path.len()>crate::import_source::MAX_PATH_BYTES || raw_key.is_empty() || raw_key.len()>crate::worker::lyrics_authority::MAX_SOURCE_KEY_BYTES {return Err(rusqlite::Error::InvalidQuery);}
            let path_bytes=raw_path.to_vec();let path_key=raw_key.to_vec();let size=r.get(3)?;let mtime_ns=r.get(4)?;
            let path=crate::import_source::decode_path(&path_bytes).map_err(|e|rusqlite::Error::FromSqlConversionFailure(1,rusqlite::types::Type::Blob,Box::new(e)))?;
            if !path.is_absolute() {return Err(rusqlite::Error::InvalidQuery);}
            Ok((revision,crate::import_source::IdentifiedSource{path,path_bytes,path_key,size,mtime_ns}))
        }).optional().map_err(Into::into)
    }
    pub(crate) fn thumbnail_fill_source(&self, source: i64, track: TrackId)
        -> Result<Option<crate::import_source::IdentifiedSource>, LibraryError> {
        // Use this registration's Unicode spelling, rather than whichever
        // alias happened to update tracks.original_path most recently.
        self.c().prepare_cached("SELECT m.original_path,t.path_key,t.file_bytes,t.modified_ns FROM source_memberships m JOIN tracks t ON t.id=m.track_id WHERE m.source_id=?1 AND m.track_id=?2 AND t.missing=0")?.query_row(
            params![source, track.get()], |r| {
                let path_bytes: Vec<u8> = r.get(0)?; let path_key: Vec<u8> = r.get(1)?;
                if path_bytes.len() > crate::import_source::MAX_PATH_BYTES || path_key.is_empty()
                    || path_key.len() > crate::worker::artwork_authority::MAX_SOURCE_KEY_BYTES {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                let path = crate::import_source::decode_path(&path_bytes)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
                if !path.is_absolute() { return Err(rusqlite::Error::InvalidQuery); }
                Ok(crate::import_source::IdentifiedSource { path, path_bytes, path_key,
                    size: r.get(2)?, mtime_ns: r.get(3)? })
            }).optional().map_err(Into::into)
    }
    pub(crate) fn install_field_registry(
        &self,
        settings: &Settings,
    ) -> Result<RegistryAck, LibraryError> {
        let document = crate::settings::serialized_settings(settings)?;
        let registry = settings.metadata.registry()?;
        let installation = self
            .installation
            .as_ref()
            .ok_or(LibraryError::InvalidSchema)?;
        let admitted =
            crate::settings::read_settings_owned(&self.paths, installation)?.unwrap_or_default();
        if crate::settings::serialized_settings(&admitted)? != document {
            return Err(crate::library_fields::invalid(
                "Registry candidate does not match admitted saved settings; mirror unchanged",
            )
            .into());
        }

        self.runtime_transaction(|tx| {
            let previous:Option<Vec<u8>>=tx.query_row("SELECT document FROM field_registry WHERE singleton=1",[],|r|r.get(0)).optional()?;
            if previous.as_ref()==Some(&document) {return Ok(());}
            let mut extraction_changed = false;
            if let Some(previous)=previous {
                let previous:Settings=serde_json::from_slice(&previous).map_err(|_|LibraryError::InvalidSchema)?;
                let old=previous.metadata.registry()?;
                extraction_changed = !registry.same_extraction(&old);
                // Startup may reinstall the authoritative document after a crash.
                // Equal revision numbers cannot cover a different registry.
                if registry.roles.revision<old.roles.revision || (registry.roles.revision==old.roles.revision && registry.roles!=old.roles) || registry.presentation_revision<old.presentation_revision || registry.extraction_revision<old.extraction_revision || (registry.presentation_revision==old.presentation_revision && !registry.same_collection_definition(&old)) || (registry.extraction_revision==old.extraction_revision && !registry.same_extraction(&old)) || registry.validate_id_transition(&old).is_err() {return Err(LibraryError::InvalidSchema);}
            }
            let added = registry.fields.iter().try_fold(false, |added, field| {
                let existed:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM field_definitions WHERE stable_id=?1 AND active=1)",[field.id.get()],|r|r.get(0))?;
                Ok::<_,LibraryError>(added || !existed)
            })?;
            tx.execute("UPDATE field_definitions SET active=0,position=NULL",[])?;
            for (position,field) in registry.fields.iter().enumerate() {
                let bytes=serde_json::to_vec(field).map_err(|_|LibraryError::InvalidImport)?;
                tx.execute("INSERT INTO field_definitions(field,stable_id,active,position,definition) VALUES(?1,?2,1,?3,?4) ON CONFLICT(field) DO UPDATE SET active=1,position=excluded.position,definition=excluded.definition",params![field.id.storage_key(),field.id.get() as i64,position as i64,bytes])?;
            }
            tx.execute("INSERT INTO field_registry VALUES(1,?1,?2,?3,?4,'unicode16.0.0/default-cf/caseless0.2.2') ON CONFLICT(singleton) DO UPDATE SET document=excluded.document,presentation_revision=excluded.presentation_revision,extraction_revision=excluded.extraction_revision,next_custom_id=excluded.next_custom_id",params![document,registry.presentation_revision as i64,registry.extraction_revision as i64,registry.next_custom_id as i64])?;
            super::library_maintenance::admit(tx, &registry)?;
            super::group_population::admit(tx, &document, added || extraction_changed)?;
            Ok(())
        })?;
        Ok(RegistryAck {
            document,
            presentation_revision: registry.presentation_revision,
            extraction_revision: registry.extraction_revision,
        })
    }
    pub(super) fn validate_field_registry(&self) -> Result<(), LibraryError> {
        let data:Option<(Vec<u8>,u64,u64,u64)>=self.c().query_row("SELECT document,presentation_revision,extraction_revision,next_custom_id FROM field_registry",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
        let Some((document, presentation, extraction, next)) = data else {
            let count: i64 =
                self.c()
                    .query_row("SELECT count(*) FROM field_definitions", [], |r| r.get(0))?;
            return if count == 0 {
                Ok(())
            } else {
                Err(LibraryError::InvalidSchema)
            };
        };
        let settings: Settings =
            serde_json::from_slice(&document).map_err(|_| LibraryError::InvalidSchema)?;
        let registry = settings
            .metadata
            .registry()
            .map_err(|_| LibraryError::InvalidSchema)?;
        if crate::settings::serialized_settings(&settings)
            .map_err(|_| LibraryError::InvalidSchema)?
            != document
            || (presentation, extraction, next)
                != (
                    registry.presentation_revision,
                    registry.extraction_revision,
                    registry.next_custom_id,
                )
        {
            return Err(LibraryError::InvalidSchema);
        }
        let mut active = 0usize;
        let mut statement = self
            .c()
            .prepare("SELECT field,stable_id,active,position,definition FROM field_definitions")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let id: u64 = row.get(1)?;
            let enabled: bool = row.get(2)?;
            let position: Option<usize> = row.get(3)?;
            let bytes: Vec<u8> = row.get(4)?;
            let definition: fields::FieldDefinition =
                serde_json::from_slice(&bytes).map_err(|_| LibraryError::InvalidSchema)?;
            if definition
                .normalized()
                .map_err(|_| LibraryError::InvalidSchema)?
                != definition
                || definition.id.get() != id
                || definition.id.storage_key() != key
                || id >= registry.next_custom_id
            {
                return Err(LibraryError::InvalidSchema);
            }
            if enabled {
                active += 1;
                if position.and_then(|i| registry.fields.get(i)) != Some(&definition) {
                    return Err(LibraryError::InvalidSchema);
                }
            } else if registry.field(definition.id).is_some() {
                return Err(LibraryError::InvalidSchema);
            }
        }
        if active != registry.fields.len() {
            return Err(LibraryError::InvalidSchema);
        }
        Ok(())
    }
    /// Complete only. Partial/Failed/cancelled reads do not call replacement.
    #[allow(dead_code)] // Stage 2 reader/attempt integration consumes this seam.
    pub(crate) fn apply_field_snapshot(
        &self,
        target: &SnapshotTarget,
        snapshot: &FieldSnapshot,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<bool, LibraryError> {
        snapshot.validate()?;
        let mapping =
            serde_json::to_vec(&snapshot.mapping).map_err(|_| LibraryError::InvalidImport)?;
        if mapping.len() > 65536 {
            return Err(LibraryError::InvalidImport);
        }
        self.runtime_transaction(|tx| {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {return Err(LibraryError::ImportCancelled);}
            let current:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM tracks t JOIN track_metadata m ON m.track_id=t.id WHERE t.id=?1 AND t.missing=0 AND m.revision=?2 AND t.file_bytes=?3 AND t.modified_ns=?4 AND t.path_key=?5 AND EXISTS(SELECT 1 FROM source_memberships sm WHERE sm.track_id=t.id))",params![target.track.get(),i64::try_from(target.metadata_revision).map_err(|_|LibraryError::InvalidImport)?,i64::try_from(target.file_bytes).map_err(|_|LibraryError::InvalidImport)?,target.modified_ns,target.object_key],|r|r.get(0))?;
            if !current {return Ok(false);}
            replace_snapshot(tx,target.track,snapshot,&mapping)?;
            let revision=super::import::bump_revision(tx)?;
            tx.execute("UPDATE track_metadata SET revision=?2,snapshot_revision=?2,applied_mapping=?3,attempted_mapping=?3,attempt_status=0,diagnostic=NULL,adapter=?4,applied_file_bytes=?5,applied_modified_ns=?6 WHERE track_id=?1",params![target.track.get(),revision,snapshot.mapping.extraction_revision as i64,snapshot.adapter,target.file_bytes as i64,target.modified_ns])?;
            if cancel.load(std::sync::atomic::Ordering::Acquire) {return Err(LibraryError::ImportCancelled);}
            Ok(true)
        })
    }
}
#[allow(dead_code)]
pub(super) fn replace_snapshot(
    tx: &rusqlite::Transaction<'_>,
    track: TrackId,
    snapshot: &FieldSnapshot,
    mapping: &[u8],
) -> Result<(), LibraryError> {
    if try_replace_snapshot(tx, track, snapshot, mapping)? {
        Ok(())
    } else {
        Err(fields::invalid("Merged snapshot exceeds stored bounds").into())
    }
}

pub(super) fn try_replace_snapshot(
    tx: &rusqlite::Transaction<'_>,
    track: TrackId,
    snapshot: &FieldSnapshot,
    mapping: &[u8],
) -> Result<bool, LibraryError> {
    let Some(merged) = stored::merge(tx, track, snapshot)? else {
        return Ok(false);
    };
    // Borrow the validated merged payload through publication. A second owned
    // snapshot would duplicate all last-good and newly selected text/origins.
    stored::write_states(tx, track, &merged)?;
    tx.execute(
        "DELETE FROM selected_values WHERE track_id=?1",
        [track.get()],
    )?;
    tx.execute(
        "DELETE FROM field_projections WHERE track_id=?1",
        [track.get()],
    )?;
    tx.execute("INSERT INTO field_snapshots VALUES(?1,?2) ON CONFLICT(track_id) DO UPDATE SET mapping=excluded.mapping",params![track.get(),mapping])?;
    let mut insert_projection = tx.prepare("INSERT INTO field_projections VALUES(?1,?2,?3)")?;
    let mut insert_value = tx.prepare("INSERT INTO selected_values VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,NULL,?10,?11,?12,?13,?14)")?;
    let mut insert_origin = tx.prepare("INSERT INTO field_value_origins VALUES(?1,?2,?3)")?;
    let mut index = 0i64;
    for stored_field in &merged.fields {
        let field = &stored_field.selected;
        let key = field.id.storage_key();
        let sort = fields::snapshot::field_sort_key(field)?;
        insert_projection.execute(
            params![track.get(), key, sort],
        )?;
        for (ordinal, v) in field.values.iter().enumerate() {
            let (decimal, year, month, day) = match &v.typed {
                Some(TypedValue::Decimal(n)) => (Some(n.as_str()), None, None, None),
                Some(TypedValue::Number(_)) => return Err(LibraryError::InvalidImport),
                Some(TypedValue::Date(d)) => (None, Some(d.year), d.month, d.day),
                None => (None, None, None, None),
            };
            let family = match v.origin.family {
                NativeFamily::Vorbis => 0,
                NativeFamily::Id3v2 => 1,
                NativeFamily::RiffInfo => 2,
                NativeFamily::Ape => 3,
                NativeFamily::Mp4 => 4,
            };
            let description = match v.origin.selector.identity() {
                NativeSelector::Id3UserText { description } => Some(description.as_str()),
                _ => None,
            };
            insert_value.execute(params![track.get(),index,key,ordinal as i64,v.text,family,v.origin.selector.key(),description,v.origin.id3_version,year,month,day,super::metadata::warnings(&v.warnings),decimal])?;
            let origin = serde_json::to_vec(&v.origin).map_err(|_| LibraryError::InvalidImport)?;
            insert_origin.execute(
                params![track.get(), index, origin],
            )?;
            index += 1;
        }
    }
    drop(insert_origin);
    drop(insert_value);
    drop(insert_projection);
    // Compatibility columns remain bounded display/old-query projections until
    // the field query owner installs full-key scopes. New authority uses the
    // complete field_projections keys, never these display prefixes.
    let active = |id: fields::FieldId| -> Result<bool, LibraryError> {
        Ok(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM field_definitions WHERE stable_id=?1 AND active=1)",
            [id.get() as i64],
            |r| r.get(0),
        )?)
    };
    let projected = |id: fields::FieldId, limit: usize| -> Result<String, LibraryError> {
        if !active(id)? {
            return Ok(String::new());
        }
        let mut text = merged
            .fields
            .iter()
            .find(|f| f.selected.id == id)
            .map(|f| {
                f.selected.values
                    .iter()
                    .map(|v| v.text.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_default();
        if text.len() > limit {
            let mut end = limit.saturating_sub(3);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push('…');
        }
        Ok(text)
    };
    let title = projected(fields::FieldId::TITLE, 65536)?;
    let artist = projected(fields::FieldId::ARTIST, 16384)?;
    let album = projected(fields::FieldId::ALBUM, 16384)?;
    let date = projected(fields::FieldId::DATE, 4096)?;
    let mut search = String::new();
    for stored_field in &merged.fields {
        let field = &stored_field.selected;
        if active(field.id)? {
            for v in &field.values {
                if !search.is_empty() {
                    search.push('\n');
                }
                search.push_str(&v.text);
            }
        }
    }
    let mut end = title.len().min(1024);
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    tx.execute(
        "UPDATE tracks SET title=?2,artist=?3,album=?4,sort_key=?5,search_key=?6 WHERE id=?1",
        params![
            track.get(),
            title,
            artist,
            album,
            title[..end].to_ascii_lowercase(),
            search.to_ascii_lowercase()
        ],
    )?;
    tx.execute("INSERT INTO track_dates(track_id,date) VALUES(?1,?2) ON CONFLICT(track_id) DO UPDATE SET date=excluded.date",params![track.get(),date])?;
    if merged.fields.iter().any(|f| {
        snapshot
            .mapping
            .field(f.selected.id)
            .is_some_and(|d| d.selectors.iter().any(|s| !s.is_empty()))
    }) {
        super::library_maintenance::object_published(tx, track)?;
    }
    super::group_population::replace_if_registered(tx, track)?;
    stored::reclaim(tx)?;
    Ok(true)
}

#[cfg(test)]
#[path = "../../dev/tests/field_foundation_storage.rs"]
mod tests;

#[cfg(test)]
#[path = "../../dev/tests/metadata_roles_storage.rs"]
mod metadata_roles_tests;

#[cfg(test)]
#[path = "../../dev/tests/database_snapshot_admission.rs"]
mod snapshot_admission_tests;

/// Retire inactive fields during bounded group population. Saved changes to
/// active extraction bases, including disabled mappings, wait for Apply pending.
pub(super) fn configure_track(
    tx: &rusqlite::Transaction<'_>,
    registry: &fields::FieldRegistry,
    track: TrackId,
) -> Result<(), LibraryError> {
    let running: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM library_maintenance WHERE status=0)",
        [],
        |r| r.get(0),
    )?;
    // Original immutable capture owns its inactive definitions until retirement.
    if running {
        return Ok(());
    }
    let (dynamic, applied_mapping): (bool, bool) = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM field_snapshots WHERE track_id=?1), applied_mapping IS NOT NULL FROM track_metadata WHERE track_id=?1",
        [track.get()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if !dynamic {
        // Unapplied tracks can populate Unknown groups. Selected values on
        // such a track have no admitted extraction provenance.
        if !applied_mapping
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM selected_values WHERE track_id=?1)",
                [track.get()],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(LibraryError::InvalidImport);
        }
        return Ok(());
    }
    let set = stored::read(tx, track)?;
    let inactive = set
        .fields
        .iter()
        .any(|s| registry.field(s.basis.field).is_none());
    if !inactive {
        return Ok(());
    }
    let snapshot = FieldSnapshot {
        mapping: registry.clone(),
        adapter: "configuration-only".into(),
        fields: Vec::new(),
    };
    let mapping = serde_json::to_vec(registry).map_err(|_| LibraryError::InvalidImport)?;
    replace_snapshot(tx, track, &snapshot, &mapping)?;
    let revision = super::import::bump_revision(tx)?;
    tx.execute(
        "UPDATE track_metadata SET revision=?2 WHERE track_id=?1",
        params![track.get(), revision],
    )?;
    Ok(())
}

impl Database {
    /// Read only after the original install returned, with no later install
    /// admitted. ExactPrior is a noncommit witness under that one-install fence.
    pub(crate) fn field_mirror_outcome(
        &self,
        settings: &Settings,
        prior: Option<&[u8]>,
    ) -> Result<MirrorOutcome, LibraryError> {
        let expected = crate::settings::serialized_settings(settings)?;
        let document: Option<Vec<u8>> = self
            .c()
            .query_row(
                "SELECT document FROM field_registry WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if document.as_deref() == Some(expected.as_slice()) {
            return self
                .readback_field_registry(settings)
                .map(MirrorOutcome::ExactCandidate);
        }
        if document.as_deref() == prior {
            return Ok(MirrorOutcome::ExactPrior);
        }
        Ok(MirrorOutcome::Other)
    }
    pub(crate) fn readback_field_registry(
        &self,
        settings: &Settings,
    ) -> Result<RegistryAck, LibraryError> {
        let expected = crate::settings::serialized_settings(settings)?;
        let document: Option<Vec<u8>> = self
            .c()
            .query_row(
                "SELECT document FROM field_registry WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if document.as_ref() != Some(&expected) {
            return Err(LibraryError::InvalidImport);
        }
        let registry = settings.metadata.registry()?;
        Ok(RegistryAck {
            document: expected,
            presentation_revision: registry.presentation_revision,
            extraction_revision: registry.extraction_revision,
        })
    }
}
