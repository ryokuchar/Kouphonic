//! DB13 per-field provenance. Historical receipts never borrow current file facts.
use super::*;
use crate::metadata::text::{CalendarDate, ValueWarning};
use fields::snapshot::{ExtractionBasis, FieldState, ReadReceipt, StoredField, StoredFieldSet};
use fields::{FieldValue, SelectedField, ValueOrigin};

pub(in crate::database) const BASES_DDL: &str = "CREATE TABLE field_read_bases(id INTEGER PRIMARY KEY CHECK(id>0),document BLOB NOT NULL UNIQUE CHECK(length(document) BETWEEN 1 AND 65536)) STRICT";
pub(in crate::database) const RECEIPTS_DDL: &str = "CREATE TABLE field_read_receipts(id INTEGER PRIMARY KEY CHECK(id>0),operation_id INTEGER NOT NULL CHECK(operation_id>0),adapter TEXT NOT NULL CHECK(length(CAST(adapter AS BLOB)) BETWEEN 1 AND 128),object_key BLOB NOT NULL CHECK(length(object_key) BETWEEN 1 AND 128),file_bytes INTEGER NOT NULL CHECK(file_bytes>=0),modified_ns INTEGER NOT NULL,work_epoch INTEGER NOT NULL CHECK(work_epoch>=0),UNIQUE(operation_id,adapter,object_key,file_bytes,modified_ns,work_epoch)) STRICT";
pub(in crate::database) const STATES_DDL: &str = "CREATE TABLE field_snapshot_fields(track_id INTEGER NOT NULL REFERENCES track_metadata(track_id) ON DELETE CASCADE,field TEXT NOT NULL,basis_id INTEGER NOT NULL REFERENCES field_read_bases(id),state INTEGER NOT NULL CHECK(state IN (1,2)),receipt_id INTEGER REFERENCES field_read_receipts(id),PRIMARY KEY(track_id,field),CHECK((state=2)=(receipt_id IS NOT NULL))) STRICT";

pub(in crate::database) fn read(
    c: &Connection,
    track: TrackId,
) -> Result<StoredFieldSet, LibraryError> {
    let mut set = StoredFieldSet::default();
    set.fields
        .try_reserve_exact(fields::MAX_FIELDS)
        .map_err(|_| crate::page::PageError::AllocationFailed)?;
    let mut s = c.prepare_cached("SELECT f.field,f.state,b.document,r.operation_id,r.adapter,r.object_key,r.file_bytes,r.modified_ns,r.work_epoch FROM field_snapshot_fields f JOIN field_read_bases b ON b.id=f.basis_id LEFT JOIN field_read_receipts r ON r.id=f.receipt_id WHERE f.track_id=?1 ORDER BY f.field LIMIT 34")?;
    let mut rows = s.query([track.get()])?;
    while let Some(r) = rows.next()? {
        if set.fields.len() == fields::MAX_FIELDS {
            return Err(LibraryError::InvalidSchema);
        }
        let raw = r.get_ref(2)?.as_blob().map_err(|_| LibraryError::InvalidSchema)?;
        let basis: ExtractionBasis =
            serde_json::from_slice(raw).map_err(|_| LibraryError::InvalidSchema)?;
        if serde_json::to_vec(&basis).map_err(|_| LibraryError::InvalidSchema)? != raw
            || basis.field.storage_key() != r.get::<_, String>(0)?
        {
            return Err(LibraryError::InvalidSchema);
        }
        let state = match r.get::<_, i64>(1)? {
            1 => FieldState::ConfiguredEmpty,
            2 => FieldState::MediaComplete,
            _ => return Err(LibraryError::InvalidSchema),
        };
        let receipt = if state == FieldState::MediaComplete {
            Some(ReadReceipt {
                operation_id: r.get(3)?,
                adapter: r.get(4)?,
                object_key: r.get(5)?,
                file_bytes: r.get(6)?,
                modified_ns: r.get(7)?,
                work_epoch: r.get(8)?,
            })
        } else {
            None
        };
        let id = basis.field;
        set.fields.push(StoredField {
            basis,
            state,
            receipt,
            selected: SelectedField {
                id,
                values: Vec::new(),
            },
        });
    }
    drop(rows);
    drop(s);
    set.fields.sort_by_key(|f| f.basis.field);
    let mut s = c.prepare_cached("SELECT v.value_index,v.field,v.ordinal,v.text,v.family,v.selector_key,v.description,v.id3_version,v.number,v.year,v.month,v.day,v.warnings,o.origin,v.decimal FROM selected_values v LEFT JOIN field_value_origins o ON o.track_id=v.track_id AND o.value_index=v.value_index WHERE v.track_id=?1 ORDER BY v.value_index LIMIT 129")?;
    let mut rows = s.query([track.get()])?;
    let mut count = 0;
    let mut bytes = 0;
    while let Some(r) = rows.next()? {
        if count == fields::MAX_VALUES || r.get::<_, usize>(0)? != count {
            return Err(LibraryError::InvalidSchema);
        }
        count += 1;
        let key: String = r.get(1)?;
        let f = set
            .fields
            .iter_mut()
            .find(|f| f.basis.field.storage_key() == key)
            .ok_or(LibraryError::InvalidSchema)?;
        if r.get::<_, usize>(2)? != f.selected.values.len() {
            return Err(LibraryError::InvalidSchema);
        }
        let text: String = r.get(3)?;
        let raw = r.get_ref(13)?.as_blob().map_err(|_| LibraryError::InvalidSchema)?;
        let origin: ValueOrigin =
            serde_json::from_slice(raw).map_err(|_| LibraryError::InvalidSchema)?;
        if serde_json::to_vec(&origin).map_err(|_| LibraryError::InvalidSchema)? != raw {
            return Err(LibraryError::InvalidSchema);
        }
        let family = match origin.family {
            NativeFamily::Vorbis => 0,
            NativeFamily::Id3v2 => 1,
            NativeFamily::RiffInfo => 2,
            NativeFamily::Ape => 3,
            NativeFamily::Mp4 => 4,
        };
        let description = match origin.selector.identity() {
            NativeSelector::Id3UserText { description } => Some(description.as_str()),
            _ => None,
        };
        if r.get::<_, i64>(4)? != family
            || r.get::<_, String>(5)? != origin.selector.key()
            || r.get::<_, Option<String>>(6)?.as_deref() != description
            || r.get::<_, Option<u8>>(7)? != origin.id3_version
        {
            return Err(LibraryError::InvalidSchema);
        }
        let number: Option<u32> = r.get(8)?;
        let year: Option<u16> = r.get(9)?;
        let month: Option<u8> = r.get(10)?;
        let day: Option<u8> = r.get(11)?;
        let decimal: Option<String> = r.get(14)?;
        if number.is_some() || decimal.is_some() && year.is_some()
            || year.is_none() && (month.is_some() || day.is_some())
        {
            return Err(LibraryError::InvalidSchema);
        }
        let typed = decimal
            .map(TypedValue::Decimal)
            .or_else(|| year.map(|year| TypedValue::Date(CalendarDate { year, month, day })));
        let warnings: Vec<u8> = r.get(12)?;
        let warnings = warnings
            .into_iter()
            .map(|n| {
                Ok(match n {
                    1 => ValueWarning::ScalarConflict,
                    2 => ValueWarning::InvalidNumber,
                    3 => ValueWarning::InvalidDate,
                    4 => ValueWarning::ConflictingTotal,
                    5 => ValueWarning::NumberExceedsTotal,
                    6 => ValueWarning::LiteralId3Genre,
                    _ => return Err(LibraryError::InvalidSchema),
                })
            })
            .collect::<Result<Vec<_>, LibraryError>>()?;
        let value = FieldValue { text, origin, typed, warnings };
        bytes += value.payload_bytes();
        if bytes > fields::MAX_SNAPSHOT_TEXT_BYTES {
            return Err(LibraryError::InvalidSchema);
        }
        f.selected.values.push(value);
    }
    set.validate().map_err(|_| LibraryError::InvalidSchema)?;
    Ok(set)
}

pub(in crate::database) fn merge(
    tx: &rusqlite::Transaction<'_>,
    track: TrackId,
    snapshot: &FieldSnapshot,
) -> Result<Option<StoredFieldSet>, LibraryError> {
    snapshot.validate()?;
    let dynamic: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM field_snapshots WHERE track_id=?1)",
        [track.get()],
        |r| r.get(0),
    )?;
    if !dynamic
        && snapshot.fields.len() != snapshot.mapping.fields.len()
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM selected_values WHERE track_id=?1)",
            [track.get()],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(LibraryError::InvalidImport);
    }
    let mut set = if dynamic {
        read(tx, track)?
    } else {
        StoredFieldSet::default()
    };
    // A scoped capture is replacement authority only for its own fields.
    // Current admitted definitions and actual capture retirement govern inactive
    // reclamation; absence from this captured registry grants no deletion.
    let running: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM library_maintenance WHERE status=0)",
        [],
        |r| r.get(0),
    )?;
    let added = snapshot.fields.iter().filter(|selected| {
        !set.fields.iter().any(|stored| stored.basis.field == selected.id)
    }).count();
    if !running || set.fields.len() + added > fields::MAX_FIELDS {
        // When the bounded set is full, release only rows outside both the
        // durable current registry and the original running capture.
        let captured = running.then(|| super::super::library_maintenance::capture(tx)).transpose()?;
        for index in (0..set.fields.len()).rev() {
            let id = set.fields[index].basis.field;
            if captured.as_ref().is_some_and(|capture| capture.registry.field(id).is_some()) {
                continue;
            }
            let active: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM field_definitions WHERE stable_id=?1 AND active=1)",
                [id.get()],
                |r| r.get(0),
            )?;
            if !active {
                set.fields.remove(index);
            }
        }
    }
    let (object_key, file_bytes, modified_ns, revision): (Vec<u8>, u64, i64, u64) = tx.query_row("SELECT t.path_key,t.file_bytes,t.modified_ns,max(1,m.revision) FROM tracks t JOIN track_metadata m ON m.track_id=t.id WHERE t.id=?1", [track.get()], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    let (operation_id, work_epoch): (u64, u64) = tx
        .query_row(
            "SELECT operation_id,epoch FROM library_maintenance WHERE status=0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or((revision, 0));
    for selected in &snapshot.fields {
        let basis = ExtractionBasis::capture(&snapshot.mapping, selected.id)?;
        let empty = basis.configured_empty();
        let stored = StoredField {
            basis,
            state: if empty {
                FieldState::ConfiguredEmpty
            } else {
                FieldState::MediaComplete
            },
            receipt: (!empty).then(|| ReadReceipt {
                operation_id,
                work_epoch,
                adapter: snapshot.adapter.clone(),
                object_key: object_key.clone(),
                file_bytes,
                modified_ns,
            }),
            selected: selected.clone(),
        };
        if let Some(f) = set.fields.iter_mut().find(|f| f.basis.field == selected.id) {
            *f = stored;
        } else {
            set.fields.push(stored);
        }
    }
    set.fields.sort_by_key(|f| f.basis.field);
    if !set.within_limits() {
        return Ok(None);
    }
    set.validate()?;
    Ok(Some(set))
}

pub(in crate::database) fn write_states(
    tx: &rusqlite::Transaction<'_>,
    track: TrackId,
    set: &StoredFieldSet,
) -> Result<(), LibraryError> {
    tx.execute(
        "DELETE FROM field_snapshot_fields WHERE track_id=?1",
        [track.get()],
    )?;
    // One set of statements per bounded publication; every execution still
    // belongs to the caller's snapshot/revision transaction.
    let mut insert_basis = tx.prepare("INSERT INTO field_read_bases(document) VALUES(?1) ON CONFLICT(document) DO NOTHING")?;
    let mut find_basis = tx.prepare("SELECT id FROM field_read_bases WHERE document=?1")?;
    let mut insert_receipt = tx.prepare("INSERT INTO field_read_receipts(operation_id,adapter,object_key,file_bytes,modified_ns,work_epoch) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT DO NOTHING")?;
    let mut find_receipt = tx.prepare("SELECT id FROM field_read_receipts WHERE operation_id=?1 AND adapter=?2 AND object_key=?3 AND file_bytes=?4 AND modified_ns=?5 AND work_epoch=?6")?;
    let mut insert_state = tx.prepare("INSERT INTO field_snapshot_fields VALUES(?1,?2,?3,?4,?5)")?;
    for f in &set.fields {
        let bytes = serde_json::to_vec(&f.basis).map_err(|_| LibraryError::InvalidImport)?;
        insert_basis.execute([&bytes])?;
        let basis: i64 = find_basis.query_row(
            [&bytes],
            |r| r.get(0),
        )?;
        let receipt = if let Some(r) = &f.receipt {
            insert_receipt.execute(params![r.operation_id,r.adapter,r.object_key,r.file_bytes,r.modified_ns,r.work_epoch])?;
            Some(find_receipt.query_row(params![r.operation_id,r.adapter,r.object_key,r.file_bytes,r.modified_ns,r.work_epoch], |r| r.get::<_, i64>(0))?)
        } else {
            None
        };
        insert_state.execute(
            params![
                track.get(),
                f.basis.field.storage_key(),
                basis,
                if f.state == FieldState::MediaComplete {
                    2
                } else {
                    1
                },
                receipt
            ],
        )?;
    }
    Ok(())
}
pub(in crate::database) fn validate_interned(c: &Connection) -> Result<(), LibraryError> {
    let mut s = c.prepare("SELECT document FROM field_read_bases")?;
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        let raw = r.get_ref(0)?.as_blob().map_err(|_| LibraryError::InvalidSchema)?;
        let b: ExtractionBasis =
            serde_json::from_slice(raw).map_err(|_| LibraryError::InvalidSchema)?;
        b.validate().map_err(|_| LibraryError::InvalidSchema)?;
        if serde_json::to_vec(&b).map_err(|_| LibraryError::InvalidSchema)? != raw {
            return Err(LibraryError::InvalidSchema);
        }
    }
    let invalid_receipt: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM field_read_receipts WHERE instr(adapter,char(0))>0)",
        [],
        |r| r.get(0),
    )?;
    if invalid_receipt {
        return Err(LibraryError::InvalidSchema);
    }
    Ok(())
}

pub(in crate::database) fn reclaim(tx: &rusqlite::Transaction<'_>) -> Result<(), LibraryError> {
    tx.execute("DELETE FROM field_read_receipts WHERE id IN(SELECT id FROM field_read_receipts r WHERE NOT EXISTS(SELECT 1 FROM field_snapshot_fields f WHERE f.receipt_id=r.id) LIMIT 128)",[])?;
    tx.execute("DELETE FROM field_read_bases WHERE id IN(SELECT id FROM field_read_bases b WHERE NOT EXISTS(SELECT 1 FROM field_snapshot_fields f WHERE f.basis_id=b.id) LIMIT 128)",[])?;
    let running: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM library_maintenance WHERE status=0)",
        [],
        |r| r.get(0),
    )?;
    if !running {
        tx.execute("DELETE FROM field_groups WHERE id IN(SELECT g.id FROM field_groups g JOIN field_definitions d ON d.field=g.field WHERE d.active=0 AND g.track_count=0 LIMIT 128)",[])?;
        tx.execute("DELETE FROM field_definitions WHERE field IN(SELECT d.field FROM field_definitions d WHERE active=0 AND NOT EXISTS(SELECT 1 FROM field_groups g WHERE g.field=d.field) AND NOT EXISTS(SELECT 1 FROM field_snapshot_fields f WHERE f.field=d.field) AND NOT EXISTS(SELECT 1 FROM selected_values v WHERE v.field=d.field) LIMIT 33)",[])?;
    }
    Ok(())
}

/// Checked compatibility projections have no extraction/provenance authority.
pub(in crate::database) fn validate_bridge(
    c: &Connection,
    track: TrackId,
    set: &StoredFieldSet,
    active: &[u64],
) -> Result<(), LibraryError> {
    let active = |id: fields::FieldId| active.contains(&id.get());
    let projection = |id: fields::FieldId, limit: usize| -> Result<String, LibraryError> {
        if !active(id) {
            return Ok(String::new());
        }
        let mut text = set
            .fields
            .iter()
            .find(|f| f.basis.field == id)
            .map(|f| {
                f.selected
                    .values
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
    let title = projection(fields::FieldId::TITLE, 65536)?;
    let artist = projection(fields::FieldId::ARTIST, 16384)?;
    let album = projection(fields::FieldId::ALBUM, 16384)?;
    let date = projection(fields::FieldId::DATE, 4096)?;
    let mut search = String::new();
    for f in &set.fields {
        if active(f.basis.field) {
            for v in &f.selected.values {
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
    let actual:(String,String,String,String,String,String)=c.prepare_cached("SELECT t.title,t.artist,t.album,t.sort_key,t.search_key,coalesce(d.date,'') FROM tracks t LEFT JOIN track_dates d ON d.track_id=t.id WHERE t.id=?1")?.query_row([track.get()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
    let sort = title[..end].to_ascii_lowercase();
    if actual
        != (
            title,
            artist,
            album,
            sort,
            search.to_ascii_lowercase(),
            date,
        )
    {
        return Err(LibraryError::InvalidSchema);
    }
    Ok(())
}
