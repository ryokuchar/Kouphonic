//! Table-only point authority and bounded rich metadata. No playback lookup,
//! filesystem/image work, second connection or complete frontend ID join.
use super::{Database, LibraryError, collection_selection::Scope, filename_projection, projection};
use crate::{
    collections::{
        CollectionError, CollectionMember, CollectionStamp, MAX_COLLECTION_PAGE, MembershipPage,
    },
    import_source::{IdentifiedSource, MAX_PATH_BYTES, decode_path},
    page::{PageBuilder, PageStamp},
    query::TrackId,
    worker::artwork_authority::MAX_SOURCE_KEY_BYTES,
    worker::collections::{selection::ScopeStamp, views::RichPage},
};
use rusqlite::{params, types::ValueRef};

// The stored (track_id,field,ordinal) index streams each field's values in
// order. The active definition join preserves the original visibility fence;
// only the display prefix is copied into the original fixed stack scratch.
const FIELD_PAGE_VALUES_SQL: &str = "SELECT d.stable_id,v.text FROM selected_values v JOIN field_definitions d ON d.field=v.field AND d.active=1 WHERE v.track_id=?1 AND v.field>?3 AND ((?2 >> d.position) & 1)=1 ORDER BY v.field,v.ordinal LIMIT 128";

impl Database {
    /// Dynamic projection over the original prepared scope. Logical spans may
    /// begin at any rank; stored collection candidates still advance physically
    /// through unavailable rows and must be densely assembled by the UI owner.
    pub(crate) fn field_selection_page(
        &self,
        scope: &Scope,
        stamp: crate::library_fields::projection::ProjectionStamp,
        start: u64,
        mut builder: crate::page::FieldPageBuilder,
    ) -> Result<std::sync::Arc<crate::page::FieldPage>, LibraryError> {
        use crate::collections::CollectionError;
        self.check_selection_scope(scope)?;
        let document = scope
            .registry_document
            .as_deref()
            .ok_or(CollectionError::Stale)?;
        let settings: crate::settings::Settings =
            serde_json::from_slice(document).map_err(|_| LibraryError::InvalidSchema)?;
        let registry = settings.metadata.registry()?;
        if stamp.registry.incarnation == 0
            || stamp.registry.presentation_revision != registry.presentation_revision
            || stamp.registry.extraction_revision != registry.extraction_revision
            || stamp.database_revision != scope.library
            || stamp.scope_revision != scope.library
            || stamp.scope_id != scope.id as u64
            || builder.columns() != &crate::page::FieldColumns::from_registry(&registry)?
        {
            return Err(CollectionError::Stale.into());
        }
        let start_sql = i64::try_from(start).map_err(|_| CollectionError::InvalidPage)?;
        let (source, candidates) = if scope.stored_order() {
            (
                scope.collection().unwrap().generation.get(),
                "SELECT track_id,ordinal FROM collection_members WHERE generation=?1 AND ordinal>=?2 ORDER BY ordinal LIMIT 128",
            )
        } else {
            self.ready_selection_scope(scope)?;
            (
                scope.id,
                "SELECT track_id,ordinal FROM selection_rows WHERE set_id=?1 AND ranked=1 AND ordinal>=?2 ORDER BY ordinal LIMIT 128",
            )
        };
        let filter = scope.query().predicate_sql("t", "?3");
        let sql = format!(
            "WITH candidates AS MATERIALIZED ({candidates}) SELECT c.track_id,c.ordinal,coalesce(s.checked,0),coalesce(t.missing=0 AND ({filter}) AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=c.track_id),0),t.original_path FROM candidates c LEFT JOIN tracks t ON t.id=c.track_id LEFT JOIN selection_rows s ON s.set_id=?4 AND s.track_id=c.track_id ORDER BY c.ordinal"
        );
        let mut statement = self.c().prepare_cached(&sql)?;
        let mut rows =
            statement.query(params![source, start_sql, scope.query().search(), scope.id])?;
        // Positions come from the same captured registry checked against the
        // builder above. A 33-bit filter avoids a variable SQL statement/cache
        // entry and rebuilding an IN-list on every track execution.
        let visible = registry.fields.iter().enumerate().fold(
            0i64,
            |mask, (index, field)| {
                if field.songs { mask | (1i64 << index) } else { mask }
            },
        );
        let mut values = self.c().prepare_cached(FIELD_PAGE_VALUES_SQL)?;
        let mut inspected = 0;
        let mut last = start;
        while let Some(row) = rows.next()? {
            inspected += 1;
            last = row.get(1)?;
            if !row.get::<_, bool>(3)? {
                continue;
            }
            let track = TrackId::new(row.get(0)?)?;
            // Stack scratch is bounded independently of value length/count.
            let mut scratch = [0u8; 1536];
            let mut spans = [(0usize, 0usize); 33];
            let mut markers = [None; 33];
            let mut present = [false; 33];
            let mut truncated = [false; 33];
            let mut offset = 0;
            for (index, _) in builder.columns().fields().enumerate() {
                spans[index].0 = offset;
                offset += builder.columns().text_budget(index);
            }
            let mut after_field = String::new();
            let mut truncated_count = 0;
            loop {
                let mut selected = values.query(params![track.get(), visible, &after_field])?;
                let mut skip = None;
                while let Some(value) = selected.next()? {
                    let field = crate::library_fields::FieldId::new(value.get(0)?)?;
                    let index = builder
                        .columns()
                        .fields()
                        .position(|id| id == field)
                        .ok_or(LibraryError::InvalidSchema)?;
                    if truncated[index] {
                        continue;
                    }
                    let (offset, length) = spans[index];
                    let budget = builder.columns().text_budget(index);
                    let mut text = DisplayCell::new(&mut scratch[offset..offset + budget]);
                    text.len = length;
                    if present[index] {
                        text.append("\0");
                    }
                    text.append(
                        value
                            .get_ref(1)?
                            .as_str()
                            .map_err(|_| LibraryError::InvalidSchema)?,
                    );
                    present[index] = true;
                    truncated[index] = text.truncated;
                    spans[index].1 = text.len;
                    if text.truncated {
                        skip = Some(field);
                        truncated_count += 1;
                        break;
                    }
                }
                drop(selected);
                let Some(field) = skip else { break };
                if truncated_count == builder.columns().len() {
                    break;
                }
                // The field/ordinal index skips the rest of a completed prefix.
                // Untruncated rows use one stream; heavily multivalued rows
                // execute at most once per visible column, as before.
                after_field = field.storage_key();
            }
            for (index, field) in builder.columns().fields().enumerate() {
                let (offset, length) = spans[index];
                let budget = builder.columns().text_budget(index);
                let mut text = DisplayCell {
                    bytes: &mut scratch[offset..offset + budget],
                    len: length,
                    truncated: truncated[index],
                };
                if !present[index] && field == crate::library_fields::FieldId::TITLE {
                    let fallback = filename_projection(
                        row.get_ref(4)?
                            .as_blob()
                            .map_err(|_| LibraryError::InvalidSource)?,
                    );
                    text.append(&fallback);
                }
                let (length, marker) = text.finish();
                markers[index] = marker;
                spans[index].1 = length;
            }
            let mut cells = [""; 33];
            for (index, (offset, length)) in spans
                .iter()
                .copied()
                .take(builder.columns().len())
                .enumerate()
            {
                cells[index] = std::str::from_utf8(&scratch[offset..offset + length])
                    .map_err(|_| LibraryError::InvalidSchema)?;
            }
            builder.push_display(track, last, row.get(2)?, &cells[..builder.columns().len()], &markers[..builder.columns().len()])?;
        }
        drop(values);
        drop(rows);
        drop(statement);
        self.check_selection_scope(scope)?;
        Ok(builder.finish(
            stamp,
            start,
            inspected,
            if inspected == 128 {
                Some(last.checked_add(1).ok_or(CollectionError::InvalidPage)?)
            } else {
                None
            },
        ))
    }

    /// At most 128 physical rows before availability. No selection scope, rank
    /// aggregate, source I/O or schema mutation is needed for queue metadata.
    pub(crate) fn rich_members_page(
        &self,
        stamp: CollectionStamp,
        after: Option<u64>,
        mut builder: PageBuilder,
    ) -> Result<crate::worker::collections::views::Members, LibraryError> {
        super::collections::check_stamp(self.c(), stamp)?;
        let after = after
            .map(i64::try_from)
            .transpose()
            .map_err(|_| CollectionError::InvalidPage)?
            .unwrap_or(-1);
        let mut statement = self.c().prepare_cached(
            "WITH candidates AS MATERIALIZED (SELECT track_id,ordinal FROM collection_members WHERE generation=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 128) SELECT t.id,CASE WHEN length(t.title)>256 THEN substr(t.title,1,255)||'…' ELSE substr(t.title,1,256) END,CASE WHEN length(t.artist)>128 THEN substr(t.artist,1,127)||'…' ELSE substr(t.artist,1,128) END,CASE WHEN length(t.album)>128 THEN substr(t.album,1,127)||'…' ELSE substr(t.album,1,128) END,CASE WHEN t.title='' THEN t.original_path ELSE NULL END,substr(coalesce((SELECT date FROM track_dates WHERE track_id=t.id),''),1,32),c.ordinal,coalesce(t.missing=0 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=c.track_id),0) FROM candidates c LEFT JOIN tracks t ON t.id=c.track_id ORDER BY c.ordinal"
        )?;
        let mut rows = statement.query(params![stamp.generation.get(), after])?;
        let mut members = Vec::with_capacity(MAX_COLLECTION_PAGE);
        let mut inspected = 0;
        let mut last = None;
        while let Some(row) = rows.next()? {
            inspected += 1;
            let ordinal: u64 = row.get(6)?;
            last = Some(ordinal);
            if !row.get::<_, bool>(7)? {
                continue;
            }
            push_metadata(&mut builder, row)?;
            members.push(CollectionMember {
                track: TrackId::new(row.get(0)?)?,
                ordinal,
            });
        }
        drop(rows);
        drop(statement);
        super::collections::check_stamp(self.c(), stamp)?;
        Ok(crate::worker::collections::views::Members::rich(
            MembershipPage {
                stamp,
                rows: members,
                inspected,
                next_after: if inspected == MAX_COLLECTION_PAGE {
                    last
                } else {
                    None
                },
            },
            builder.finish(PageStamp {
                query_generation: stamp.revision,
                db_generation: stamp.library_revision,
            }),
        ))
    }

    pub(crate) fn table_source(
        &self,
        scope: &Scope,
        track: TrackId,
    ) -> Result<IdentifiedSource, LibraryError> {
        self.validate_selection_point(scope, track)?;
        let mut statement = self.c().prepare_cached(
            "SELECT original_path,path_key,file_bytes,modified_ns FROM tracks WHERE id=?1",
        )?;
        let mut rows = statement.query([track.get()])?;
        let row = rows.next()?.ok_or(CollectionError::Stale)?;
        let path_bytes = row
            .get_ref(0)?
            .as_blob()
            .map_err(|_| LibraryError::InvalidSource)?;
        let key = row
            .get_ref(1)?
            .as_blob()
            .map_err(|_| LibraryError::InvalidSource)?;
        // Bound SQL blobs before copies/UTF16 decoding. The reserved lane also
        // admits up to 2*MAX_PATH_BYTES for Windows' encoded PathBuf capacity.
        if path_bytes.is_empty()
            || path_bytes.len() > MAX_PATH_BYTES
            || key.is_empty()
            || key.len() > MAX_SOURCE_KEY_BYTES
        {
            return Err(LibraryError::InvalidSource);
        }
        let mut path = decode_path(path_bytes).map_err(|_| LibraryError::InvalidSource)?;
        path.shrink_to_fit();
        if path.capacity() > 2 * MAX_PATH_BYTES {
            return Err(LibraryError::InvalidSource);
        }
        if !path.is_absolute() {
            return Err(LibraryError::InvalidSource);
        }
        let size: i64 = row
            .get::<_, Option<i64>>(2)?
            .ok_or(LibraryError::InvalidSource)?;
        let mtime_ns = row
            .get::<_, Option<i64>>(3)?
            .ok_or(LibraryError::InvalidSource)?;
        Ok(IdentifiedSource {
            path,
            path_bytes: path_bytes.to_vec(),
            path_key: key.to_vec(),
            size: size.try_into().map_err(|_| LibraryError::InvalidSource)?,
            mtime_ns,
        })
    }

    pub(crate) fn rich_selection_page(
        &self,
        scope: &Scope,
        stamp: ScopeStamp,
        start: u64,
        mut builder: PageBuilder,
    ) -> Result<RichPage, LibraryError> {
        self.check_selection_scope(scope)?;
        let start = i64::try_from(start).map_err(|_| CollectionError::InvalidPage)?;
        // The materialized CTE fixes the physical inspection bound before any
        // availability/filter predicate. Unavailable runs still move the cursor.
        let candidates = if scope.stored_order() {
            "SELECT track_id,ordinal FROM collection_members WHERE generation=?1 AND ordinal>=?2 ORDER BY ordinal LIMIT 128"
        } else {
            self.ready_selection_scope(scope)?;
            "SELECT track_id,ordinal FROM selection_rows WHERE set_id=?1 AND ranked=1 AND ordinal>=?2 ORDER BY ordinal LIMIT 128"
        };
        let filter = scope.query().predicate_sql("t", "?3");
        let sql = format!(
            "WITH candidates AS MATERIALIZED ({candidates}) SELECT t.id,CASE WHEN length(t.title)>256 THEN substr(t.title,1,255)||'…' ELSE substr(t.title,1,256) END,CASE WHEN length(t.artist)>128 THEN substr(t.artist,1,127)||'…' ELSE substr(t.artist,1,128) END,CASE WHEN length(t.album)>128 THEN substr(t.album,1,127)||'…' ELSE substr(t.album,1,128) END,CASE WHEN t.title='' THEN t.original_path ELSE NULL END,substr(coalesce((SELECT date FROM track_dates WHERE track_id=t.id),''),1,32),c.ordinal,coalesce(s.checked,0),coalesce(t.missing=0 AND ({filter}) AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=c.track_id),0) FROM candidates c LEFT JOIN tracks t ON t.id=c.track_id LEFT JOIN selection_rows s ON s.set_id=?4 AND s.track_id=c.track_id ORDER BY c.ordinal"
        );
        let mut statement = self.c().prepare_cached(&sql)?;
        let source = if scope.stored_order() {
            scope.collection().unwrap().generation.get()
        } else {
            scope.id
        };
        let mut rows = statement.query(params![source, start, scope.query().search(), scope.id])?;
        let mut inspected = 0;
        let mut last = start;
        let mut positions = Vec::with_capacity(128);
        while let Some(row) = rows.next()? {
            inspected += 1;
            last = row.get(6)?;
            if !row.get::<_, bool>(8)? {
                continue;
            }
            push_metadata(&mut builder, row)?;
            positions.push((last as u64, row.get(7)?));
        }
        let next = if inspected == 128 {
            Some(u64::try_from(last).map_err(|_| CollectionError::InvalidPage)? + 1)
        } else {
            None
        };
        drop(rows);
        drop(statement);
        self.check_selection_scope(scope)?;
        let page = builder.finish_at(
            PageStamp {
                query_generation: stamp.token.query_epoch(),
                db_generation: scope.library,
            },
            start as u64,
        );
        Ok(RichPage::new(page, stamp, positions, next, inspected))
    }
}

/// Streaming display-only prefix writer. Framing and ellipsis consume the same
/// cell budget; SQL full values and full sort/group keys are never shortened.
struct DisplayCell<'a> {
    bytes: &'a mut [u8],
    len: usize,
    truncated: bool,
}
impl<'a> DisplayCell<'a> {
    fn new(bytes: &'a mut [u8]) -> Self {
        Self {
            bytes,
            len: 0,
            truncated: false,
        }
    }
    fn append(&mut self, text: &str) {
        if self.truncated {
            return;
        }
        let remaining = self.bytes.len() - self.len;
        let mut end = text.len().min(remaining);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.bytes[self.len..self.len + end].copy_from_slice(&text.as_bytes()[..end]);
        self.len += end;
        self.truncated = end < text.len();
    }
    fn finish(mut self) -> (usize, Option<usize>) {
        let mut marker = None;
        if self.truncated && self.bytes.len() >= 3 {
            let mut end = self.len.min(self.bytes.len() - 3);
            while std::str::from_utf8(&self.bytes[..end]).is_err() {
                end -= 1;
            }
            self.bytes[end..end + 3].copy_from_slice("…".as_bytes());
            self.len = end + 3;
            marker = Some(end);
        }
        (self.len, marker)
    }
}

fn push_metadata(builder: &mut PageBuilder, row: &rusqlite::Row<'_>) -> Result<(), LibraryError> {
    let fallback = match (row.get_ref(1)?, row.get_ref(4)?) {
        (ValueRef::Text(b""), ValueRef::Blob(path)) => filename_projection(path),
        _ => String::new(),
    };
    builder.push_projection_with_date(
        TrackId::new(row.get(0)?)?,
        if fallback.is_empty() {
            projection(row.get_ref(1)?, true)
        } else {
            &fallback
        },
        projection(row.get_ref(2)?, false),
        projection(row.get_ref(3)?, false),
        projection(row.get_ref(5)?, false),
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "../../dev/tests/table_projection.rs"]
mod tests;

#[cfg(test)]
#[path = "../../dev/tests/field_query_store.rs"]
mod field_query_tests;
