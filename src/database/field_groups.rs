//! Unicode16 full-default-fold catalog and incremental original-owner updates.
//! Register this module and its two count triggers through the integration lead.
use super::{Database, LibraryError};
use crate::{
    collections::CollectionError,
    library_fields::{FieldId, MAX_FIELDS, MAX_VALUE_BYTES, MAX_VALUES, projection::RegistryStamp},
    page::{PageBuilder, PageStamp},
    query::{GroupId, TrackId},
};
use caseless::Caseless;
use rusqlite::{Transaction, params};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
const _: () = assert!(
    caseless::UNICODE_VERSION.0 == 16
        && caseless::UNICODE_VERSION.1 == 0
        && caseless::UNICODE_VERSION.2 == 0
);
pub(crate) const MAX_FOLD_BYTES: usize = 12_288;
pub(super) const GROUP_INSERT_TRIGGER: &str = "CREATE TRIGGER field_group_member_insert AFTER INSERT ON field_group_members BEGIN UPDATE field_groups SET track_count=track_count+1 WHERE id=new.group_id; END";
pub(super) const GROUP_DELETE_TRIGGER: &str = "CREATE TRIGGER field_group_member_delete AFTER DELETE ON field_group_members BEGIN UPDATE field_groups SET track_count=track_count-1 WHERE id=old.group_id; END";
fn check(cancel: &AtomicBool) -> Result<(), LibraryError> {
    if cancel.load(Ordering::Acquire) {
        Err(LibraryError::ImportCancelled)
    } else {
        Ok(())
    }
}
/// No normalization, locale transforms or truncated equality. Check expansion
/// before each scalar append. Only one <=12KiB full folded value is live here.
pub(crate) fn fold_key(text: &str) -> Result<Vec<u8>, LibraryError> {
    let mut output = Vec::new();
    fold_key_into(text, &mut output)?;
    Ok(output)
}

/// Reuse one bounded scratch key while streaming a replacement or admission.
/// The caller must not publish or compare the output after a failed fold.
pub(super) fn fold_key_into(text: &str, output: &mut Vec<u8>) -> Result<(), LibraryError> {
    output.clear();
    if text.is_empty() || text.len() > MAX_VALUE_BYTES || text.contains('\0') {
        return Err(LibraryError::InvalidImport);
    }
    // Unicode 16 default folding expands UTF-8 by at most three times (the
    // exhaustive pinned-table control verifies this). Avoid reserving 12 KiB
    // for every ordinary short artist/album/genre label.
    output
        .try_reserve_exact((text.len() * 3).min(MAX_FOLD_BYTES))
        .map_err(|_| crate::page::PageError::AllocationFailed)?;
    for ch in text.chars().default_case_fold() {
        if output
            .len()
            .checked_add(ch.len_utf8())
            .is_none_or(|size| size > MAX_FOLD_BYTES)
        {
            return Err(LibraryError::InvalidImport);
        }
        let mut bytes = [0u8; 4];
        output.extend_from_slice(ch.encode_utf8(&mut bytes).as_bytes());
    }
    if output.is_empty() {
        return Err(LibraryError::InvalidImport);
    }
    Ok(())
}

/// Called inside the SAME transaction after accepted Complete selected-values
/// replacement (or on one admitted rebuild track). Cancellation rolls it back
/// together with the complete snapshot. The count triggers also handle FK
/// cascades from source final-loss, including transaction rollback.
pub(crate) fn replace_track_groups(
    tx: &Transaction<'_>,
    track: TrackId,
    cancel: &AtomicBool,
) -> Result<(), LibraryError> {
    check(cancel)?;
    tx.execute(
        "DELETE FROM field_group_members WHERE track_id=?1",
        [track.get()],
    )?;
    // Reuse each write only within this replacement. Prepare lazily so empty
    // fields do not compile the known-value pair, and release all four possible
    // statements before the caller's transaction fence. They occupy no runtime
    // cache entries. Clear bindings after each write to retire copied full keys
    // and labels before folding the next selected value.
    let mut known = None;
    let mut unknown = None;
    let mut folded = Vec::new();
    let mut fields=tx.prepare_cached("SELECT field FROM field_definitions WHERE active=1 OR field IN (SELECT field FROM selected_values WHERE track_id=?1) ORDER BY stable_id LIMIT 67")?;
    let mut values=tx.prepare_cached("SELECT ordinal,text FROM selected_values WHERE track_id=?1 AND field=?2 ORDER BY ordinal LIMIT 129")?;
    let mut rows = fields.query([track.get()])?;
    let mut count = 0;
    while let Some(field) = rows.next()? {
        check(cancel)?;
        count += 1;
        if count > 2 * MAX_FIELDS {
            return Err(LibraryError::InvalidSchema);
        }
        let key = field
            .get_ref(0)?
            .as_str()
            .map_err(|_| LibraryError::InvalidSchema)?;
        let mut selected = values.query(params![track.get(), key])?;
        let mut any = false;
        let mut inspected = 0;
        while let Some(value) = selected.next()? {
            check(cancel)?;
            inspected += 1;
            if inspected > MAX_VALUES {
                return Err(LibraryError::InvalidSchema);
            }
            let ordinal: i64 = value.get(0)?;
            let label = value
                .get_ref(1)?
                .as_str()
                .map_err(|_| LibraryError::InvalidSchema)?;
            fold_key_into(label, &mut folded)?;
            if known.is_none() {
                // Both labels are strict TEXT with BINARY collation. Preserve
                // the bytewise minimum without rewriting an unchanged label.
                known = Some((
                    tx.prepare("INSERT INTO field_groups(field,missing,folded_key,label) VALUES(?1,0,?2,?3) ON CONFLICT(field,missing,folded_key) DO UPDATE SET label=excluded.label WHERE excluded.label<field_groups.label")?,
                    tx.prepare("INSERT INTO field_group_members(track_id,field,ordinal,group_id) SELECT ?1,?2,?3,id FROM field_groups WHERE field=?2 AND missing=0 AND folded_key=?4 ON CONFLICT(track_id,group_id) DO NOTHING")?,
                ));
            }
            let (group, member) = known.as_mut().unwrap();
            group.execute(params![key,folded,label])?;
            group.clear_bindings();
            member.execute(params![track.get(),key,ordinal,folded])?;
            member.clear_bindings();
            any = true;
        }
        if !any {
            if unknown.is_none() {
                unknown = Some((
                    tx.prepare("INSERT INTO field_groups(field,missing,folded_key,label) VALUES(?1,1,x'','') ON CONFLICT(field,missing,folded_key) DO NOTHING")?,
                    tx.prepare("INSERT INTO field_group_members(track_id,field,ordinal,group_id) SELECT ?1,?2,0,id FROM field_groups WHERE field=?2 AND missing=1")?,
                ));
            }
            let (group, member) = unknown.as_mut().unwrap();
            group.execute([key])?;
            group.clear_bindings();
            member.execute(params![track.get(),key])?;
            member.clear_bindings();
        }
    }
    check(cancel)
}

#[cfg(test)]
#[derive(Debug)]
pub(crate) struct GroupBuild {
    after: i64,
    library: u64,
    document: Arc<[u8]>,
}
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GroupProgress {
    pub inspected: usize,
    pub complete: bool,
    pub after: i64,
}
#[derive(Debug)]
pub struct GroupRow {
    id: GroupId,
    missing: bool,
    label: Box<str>,
    tracks: u64,
}
impl GroupRow {
    pub fn id(&self) -> GroupId {
        self.id
    }
    pub fn missing(&self) -> bool {
        self.missing
    }
    pub fn label(&self) -> &str {
        if self.missing { "Unknown" } else { &self.label }
    }
    pub fn track_count(&self) -> u64 {
        self.tracks
    }
}
#[derive(Debug)]
pub struct GroupPage {
    field: FieldId,
    registry: RegistryStamp,
    library: u64,
    rows: Vec<GroupRow>,
    next_after: Option<GroupId>,
    inspected: usize,
    _lease: Arc<crate::page::Page>,
}
impl GroupPage {
    pub fn field(&self) -> FieldId {
        self.field
    }
    pub fn registry(&self) -> RegistryStamp {
        self.registry
    }
    pub fn library_revision(&self) -> u64 {
        self.library
    }
    pub fn rows(&self) -> &[GroupRow] {
        &self.rows
    }
    pub fn next_after(&self) -> Option<GroupId> {
        self.next_after
    }
    pub fn inspected(&self) -> usize {
        self.inspected
    }
}
impl Database {
    /// Physical scalar counterpart of field_group_page. Do not filter retired
    /// groups before LIMIT; an empty live page still owns its continuation.
    pub(crate) fn group_catalog_ids(
        &self,
        field: FieldId,
        after: Option<GroupId>,
    ) -> Result<Vec<(GroupId, u64)>, LibraryError> {
        let sql = if after.is_some() {
            "SELECT id,track_count FROM field_groups WHERE field=?1 AND (missing,folded_key)>(SELECT missing,folded_key FROM field_groups WHERE field=?1 AND id=?2) ORDER BY missing,folded_key LIMIT 128"
        } else {
            "SELECT id,track_count FROM field_groups WHERE field=?1 AND ?2=0 ORDER BY missing,folded_key LIMIT 128"
        };
        let mut statement = self.c().prepare_cached(sql)?;
        let rows = statement
            .query_map(
                params![field.storage_key(), after.map_or(0, GroupId::get)],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u64>(1)?)),
            )?
            .map(|r| {
                let (id, count) = r?;
                Ok((GroupId::new(id)?, count))
            })
            .collect::<Result<Vec<_>, LibraryError>>()?;
        Ok(rows)
    }

    #[cfg(test)]
    pub(crate) fn begin_field_groups(&self) -> Result<GroupBuild, LibraryError> {
        let document: Vec<u8> = self.c().query_row(
            "SELECT document FROM field_registry WHERE singleton=1",
            [],
            |r| r.get(0),
        )?;
        Ok(GroupBuild {
            after: 0,
            library: self.revision()?,
            document: document.into(),
        })
    }
    /// One physical <=128-track transaction, with a cancel checkpoint per field
    /// and value. The original worker yields between calls; never loop here.
    #[cfg(test)]
    pub(crate) fn rebuild_field_groups_step(
        &self,
        build: &mut GroupBuild,
        cancel: &AtomicBool,
    ) -> Result<GroupProgress, LibraryError> {
        check(cancel)?;
        let document: Vec<u8> = self.c().query_row(
            "SELECT document FROM field_registry WHERE singleton=1",
            [],
            |r| r.get(0),
        )?;
        if self.revision()? != build.library || document.as_slice() != build.document.as_ref() {
            return Err(CollectionError::Stale.into());
        }
        let (after, inspected) = self.runtime_transaction(|tx| {
            let mut statement = tx.prepare_cached(
                "SELECT track_id FROM track_metadata WHERE track_id>?1 ORDER BY track_id LIMIT 128",
            )?;
            let mut rows = statement.query([build.after])?;
            let mut after = build.after;
            let mut inspected = 0;
            while let Some(row) = rows.next()? {
                check(cancel)?;
                after = row.get(0)?;
                replace_track_groups(tx, TrackId::new(after)?, cancel)?;
                inspected += 1;
            }
            Ok((after, inspected))
        })?;
        build.after = after;
        Ok(GroupProgress {
            after,
            inspected,
            complete: inspected < 128,
        })
    }
    pub(crate) fn field_group_page(
        &self,
        field: FieldId,
        registry: RegistryStamp,
        after: Option<GroupId>,
        mut builder: PageBuilder,
    ) -> Result<GroupPage, LibraryError> {
        let library = self.revision()?;
        let current:(u64,u64)=self.c().query_row("SELECT presentation_revision,extraction_revision FROM field_registry WHERE singleton=1",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let active: bool = self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM field_definitions WHERE stable_id=?1 AND active=1)",
            [field.get()],
            |r| r.get(0),
        )?;
        if !active
            || registry.incarnation == 0
            || current != (registry.presentation_revision, registry.extraction_revision)
        {
            return Err(CollectionError::Stale.into());
        }
        builder.charge_external(128 * 192, 128 * std::mem::size_of::<GroupRow>())?;
        if let Some(after) = after {
            let exists: bool = self.c().query_row(
                "SELECT EXISTS(SELECT 1 FROM field_groups WHERE id=?1 AND field=?2)",
                params![after.get(), field.storage_key()],
                |r| r.get(0),
            )?;
            if !exists {
                return Err(CollectionError::Stale.into());
            }
        }
        // Resolve the scalar continuation's complete key only inside SQL. The
        // existing unique(field,missing,folded_key) index supplies this order.
        // Apply the physical limit before skipping zero-count retired groups.
        let sql = if after.is_some() {
            "SELECT id,missing,label,track_count FROM field_groups WHERE field=?1 AND (missing,folded_key)>(SELECT missing,folded_key FROM field_groups WHERE field=?1 AND id=?2) ORDER BY missing,folded_key LIMIT 128"
        } else {
            "SELECT id,missing,label,track_count FROM field_groups WHERE field=?1 AND ?2=0 ORDER BY missing,folded_key LIMIT 128"
        };
        let mut statement = self.c().prepare_cached(sql)?;
        let mut raw =
            statement.query(params![field.storage_key(), after.map_or(0, GroupId::get)])?;
        let mut rows = Vec::new();
        let mut inspected = 0;
        let mut last = None;
        while let Some(row) = raw.next()? {
            inspected += 1;
            let id = GroupId::new(row.get(0)?)?;
            last = Some(id);
            let tracks: u64 = row.get(3)?;
            if tracks == 0 {
                continue;
            }
            // Retired physical candidates still advance the continuation and
            // retain the page lease, but need no visible GroupRow backing.
            if rows.is_empty() {
                rows.try_reserve_exact(128)
                    .map_err(|_| crate::page::PageError::AllocationFailed)?;
                if rows.capacity() * std::mem::size_of::<GroupRow>()
                    > 128 * std::mem::size_of::<GroupRow>()
                {
                    return Err(crate::page::PageError::RowLimit.into());
                }
            }
            let label = crate::library_fields::projection::cell_text(
                row.get_ref(2)?
                    .as_str()
                    .map_err(|_| LibraryError::InvalidSchema)?,
                192,
            )
            .into_boxed_str();
            rows.push(GroupRow {
                id,
                missing: row.get(1)?,
                label,
                tracks,
            });
        }
        let next_after = if inspected == 128 { last } else { None };
        drop(raw);
        drop(statement);
        if self.revision()? != library {
            return Err(CollectionError::Stale.into());
        }
        Ok(GroupPage {
            field,
            registry,
            library,
            rows,
            next_after,
            inspected,
            _lease: builder.finish(PageStamp {
                query_generation: registry.incarnation,
                db_generation: library,
            }),
        })
    }
    /// Startup admission uses the existing original SQL progress bound. It never
    /// repairs, backfills or silently accepts another Unicode table identity.
    pub(crate) fn validate_field_groups(&self) -> Result<(), LibraryError> {
        // Full and interrupted population share the same strict checks. The
        // receipt only limits required coverage, never validation of stored rows.
        self.validate_group_prefix(i64::MAX)
    }
}
#[cfg(test)]
#[path = "../../dev/tests/field_query_groups.rs"]
mod tests;

#[cfg(test)]
#[path = "../../dev/tests/database_group_writes.rs"]
mod write_tests;
