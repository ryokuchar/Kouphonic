//! SQL-owned track scope, display order and checkbox state. No worker SQL.
use super::{Database, LibraryError};
use crate::{
    collections::{selection::*, *},
    query::{Direction, Query, SortColumn, TrackId},
};
use rusqlite::{OptionalExtension, Transaction, params};

#[cfg(test)]
#[path = "../../dev/tests/sidebar_group_search.rs"]
mod sidebar_group_search_tests;

pub(super) const SETS_DDL: &str = "CREATE TABLE selection_sets(id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id>0),kind INTEGER NOT NULL CHECK(kind IN (0,1)),state INTEGER NOT NULL CHECK(state BETWEEN 0 AND 3),row_count INTEGER NOT NULL DEFAULT 0 CHECK(row_count>=0),rank_count INTEGER NOT NULL DEFAULT 0 CHECK(rank_count BETWEEN 0 AND row_count),checked_count INTEGER NOT NULL DEFAULT 0 CHECK(checked_count BETWEEN 0 AND row_count),scan_after INTEGER NOT NULL DEFAULT 0 CHECK(scan_after>=0),anchor INTEGER CHECK(anchor>0)) STRICT";
pub(super) const ROWS_DDL: &str = "CREATE TABLE selection_rows(set_id INTEGER NOT NULL REFERENCES selection_sets(id),track_id INTEGER NOT NULL CHECK(track_id>0),ordinal INTEGER NOT NULL DEFAULT -1 CHECK(ordinal>=-1),ranked INTEGER NOT NULL DEFAULT 0 CHECK(ranked IN (0,1)),blank INTEGER NOT NULL DEFAULT 0 CHECK(blank IN (0,1)),sort_key BLOB NOT NULL DEFAULT x'' CHECK(length(sort_key)<=49184),tie INTEGER NOT NULL DEFAULT 0,checked INTEGER NOT NULL DEFAULT 0 CHECK(checked IN (0,1)),frozen_epoch INTEGER NOT NULL DEFAULT 0 CHECK(frozen_epoch>=0),frozen_checked INTEGER NOT NULL DEFAULT 0 CHECK(frozen_checked IN (0,1)),PRIMARY KEY(set_id,track_id),CHECK((ordinal=-1)=(ranked=0))) STRICT";
pub(crate) const MAX_SELECTION_SETS: usize = 4;
pub(crate) const SELECTION_BATCH: usize = 128;

/// Shared exact full field key. Group bulk ordering must match table ordering.
pub(super) fn field_sort_key_sql(field: crate::library_fields::FieldId) -> String {
    format!(
        "coalesce((SELECT p.sort_key FROM field_projections p JOIN field_definitions d ON d.field=p.field AND d.active=1 WHERE p.track_id=tracks.id AND d.stable_id={}),x'0000')",
        field.get()
    )
}

pub(super) fn insert_selection_set(tx: &Transaction<'_>, kind: i64) -> Result<i64, LibraryError> {
    let count: usize = tx.query_row("SELECT count(*) FROM selection_sets", [], |r| r.get(0))?;
    if count >= MAX_SELECTION_SETS {
        return Err(CollectionError::Busy.into());
    }
    tx.execute(
        "INSERT INTO selection_sets(kind,state) VALUES(?1,0)",
        [kind],
    )?;
    Ok(tx.last_insert_rowid())
}
fn set_checked_row(
    tx: &Transaction<'_>,
    set: i64,
    track: i64,
    checked: bool,
    capture: Option<i64>,
) -> Result<i64, LibraryError> {
    // Range/header chunks revisit this pair for every row. Reuse the existing
    // bounded connection cache; each execution still reads the current value
    // and freezes the first write for the captured epoch in this transaction.
    let old: bool = tx
        .prepare_cached("SELECT checked FROM selection_rows WHERE set_id=?1 AND track_id=?2")?
        .query_row(params![set, track], |r| r.get(0))?;
    // An unchanged value has nothing to preserve yet. The first actual change
    // still freezes this opening value for the active capture epoch. Avoid
    // rewriting already-correct rows in overlapping range/header prefixes.
    if old == checked {
        return Ok(0);
    }
    tx.prepare_cached("UPDATE selection_rows SET frozen_checked=CASE WHEN ?4>0 AND frozen_epoch<>?4 THEN checked ELSE frozen_checked END,frozen_epoch=CASE WHEN ?4>0 THEN ?4 ELSE frozen_epoch END,checked=?3 WHERE set_id=?1 AND track_id=?2")?.execute(params![set,track,checked,capture.unwrap_or(0)])?;
    Ok(i64::from(checked) - i64::from(old))
}

#[derive(Clone, Debug)]
pub(crate) struct Scope {
    pub id: i64,
    pub source: crate::collections::selection::Source,
    pub library: u64,
    // Exact complete-document mirror identity; clones share this bounded owner.
    pub registry_document: Option<std::sync::Arc<[u8]>>,
}

#[cfg(test)]
#[path = "../../dev/tests/collection_selection_store.rs"]
mod tests;
#[derive(Debug)]
pub(crate) struct Range {
    pub scope: i64,
    pub after: i64,
    pub through: i64,
    pub checked: bool,
    pub anchor: TrackId,
    pub target: TrackId,
    pub positioned: bool,
}

impl Scope {
    pub(crate) fn stored_order(&self) -> bool {
        matches!(
            self.source,
            Source::Members {
                order: MemberOrder::Stored,
                ..
            }
        )
    }
    fn insert_sql(&self) -> String {
        let (key, blank, tie, ordinal, ranked) = if self.stored_order() {
            (
                "x''".to_owned(),
                "0".to_owned(),
                "0",
                "(SELECT ordinal FROM collection_members WHERE generation=?4 AND track_id=tracks.id)",
                1,
            )
        } else {
            let legacy_key = match self.query().column() {
                SortColumn::Title => "CAST(sort_key AS BLOB)",
                SortColumn::Artist => "kouphonic_order_key(artist)",
                SortColumn::Album => "kouphonic_order_key(album)",
                SortColumn::Date => "kouphonic_order_blob(date_sort_key)",
            };
            let field = self.query().field().or_else(|| {
                self.registry_document
                    .as_ref()
                    .map(|_| match self.query().column() {
                        SortColumn::Title => crate::library_fields::FieldId::TITLE,
                        SortColumn::Artist => crate::library_fields::FieldId::ARTIST,
                        SortColumn::Album => crate::library_fields::FieldId::ALBUM,
                        SortColumn::Date => crate::library_fields::FieldId::DATE,
                    })
            });
            let key = field.map_or_else(|| legacy_key.to_owned(), field_sort_key_sql);
            let blank = if field.is_some() {
                format!("(substr({key},1,1)=x'00')")
            } else if self.query().column() == SortColumn::Title {
                "0".to_owned()
            } else {
                format!("({key}=x'')")
            };
            let tie = if field.map_or(self.query().column() == SortColumn::Title, |f| {
                f == crate::library_fields::FieldId::TITLE
            }) && self.query().direction() == Direction::Descending
            {
                "-id"
            } else {
                "id"
            };
            (key, blank, tie, "-1", 0)
        };
        let filter = self.query().predicate_sql("tracks", "?3");
        format!(
            "INSERT INTO selection_rows(set_id,track_id,blank,sort_key,tie,ordinal,ranked) SELECT ?1,id,{blank},{key},{tie},{ordinal},{ranked} FROM tracks WHERE id=?2 AND missing=0 AND ({filter}) AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id) AND (?4 IS NULL OR EXISTS(SELECT 1 FROM collection_members WHERE generation=?4 AND track_id=tracks.id)) ON CONFLICT(set_id,track_id) DO NOTHING"
        )
    }
    pub(crate) fn query(&self) -> &Query {
        match &self.source {
            crate::collections::selection::Source::Songs(query) => query,
            crate::collections::selection::Source::Members { query, .. } => query,
        }
    }
    pub(crate) fn collection(&self) -> Option<CollectionStamp> {
        match self.source {
            crate::collections::selection::Source::Songs(_) => None,
            crate::collections::selection::Source::Members { stamp, .. } => Some(stamp),
        }
    }
}
impl Database {
    /// Resolve a scalar rank anchor from this exact immutable prepared SQL set.
    /// The application/worker still validates its registry incarnation and
    /// display token before sending or publishing an action.
    pub(crate) fn field_scope_anchor(
        &self,
        scope: &Scope,
        stamp: crate::library_fields::projection::ProjectionStamp,
        track: TrackId,
    ) -> Result<crate::library_fields::projection::FieldAnchor, LibraryError> {
        self.ready_selection_scope(scope)?;
        self.check_field_projection_stamp(scope, stamp)?;
        Ok(crate::library_fields::projection::FieldAnchor {
            stamp,
            rank: self.selection_ordinal(scope, track)? as u64,
            track,
        })
    }
    pub(crate) fn check_field_projection_stamp(
        &self,
        scope: &Scope,
        stamp: crate::library_fields::projection::ProjectionStamp,
    ) -> Result<(), LibraryError> {
        if stamp.registry.incarnation == 0
            || stamp.scope_id != scope.id as u64
            || stamp.scope_revision != scope.library
            || stamp.database_revision != scope.library
        {
            return Err(CollectionError::Stale.into());
        }
        let document = scope
            .registry_document
            .as_deref()
            .ok_or(CollectionError::Stale)?;
        let settings: crate::settings::Settings =
            serde_json::from_slice(document).map_err(|_| LibraryError::InvalidSchema)?;
        let registry = settings.metadata.registry()?;
        if stamp.registry.presentation_revision != registry.presentation_revision
            || stamp.registry.extraction_revision != registry.extraction_revision
        {
            return Err(CollectionError::Stale.into());
        }
        Ok(())
    }
    /// SQL owns the full frozen keys and rank. Frontend strings, cells and hashes
    /// cannot serve as continuations. Capture a distinct playback scope before
    /// retiring a table scope; held callbacks never renew their stamps.
    pub(crate) fn field_scope_neighbor(
        &self,
        scope: &Scope,
        anchor: crate::library_fields::projection::FieldAnchor,
        navigation: crate::query::Navigation,
    ) -> Result<Option<crate::library_fields::projection::FieldAnchor>, LibraryError> {
        self.ready_selection_scope(scope)?;
        self.check_field_projection_stamp(scope, anchor.stamp)?;
        let rank = self.selection_ordinal(scope, anchor.track)?;
        if rank as u64 != anchor.rank {
            return Err(CollectionError::Stale.into());
        }
        let sql = match navigation {
            crate::query::Navigation::Next => {
                "SELECT track_id,ordinal FROM selection_rows WHERE set_id=?1 AND ordinal>?2 AND track_id<>?3 ORDER BY ordinal LIMIT 1"
            }
            crate::query::Navigation::Previous => {
                "SELECT track_id,ordinal FROM selection_rows WHERE set_id=?1 AND ordinal<?2 AND track_id<>?3 ORDER BY ordinal DESC LIMIT 1"
            }
        };
        let next: Option<(i64, u64)> = self
            .c()
            .query_row(sql, params![scope.id, rank, anchor.track.get()], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        next.map(|(track, rank)| {
            Ok(crate::library_fields::projection::FieldAnchor {
                stamp: anchor.stamp,
                rank,
                track: TrackId::new(track)?,
            })
        })
        .transpose()
    }
    pub(crate) fn validate_selection_scratch(&self) -> Result<(), LibraryError> {
        let bad: bool = self.c().query_row("SELECT (SELECT count(*) FROM selection_sets)>4 OR EXISTS(SELECT 1 FROM selection_sets s WHERE s.row_count<>(SELECT count(*) FROM selection_rows WHERE set_id=s.id) OR s.rank_count<>(SELECT count(*) FROM selection_rows WHERE set_id=s.id AND ranked=1) OR s.checked_count<>(SELECT count(*) FROM selection_rows WHERE set_id=s.id AND checked=1) OR (s.state=2 AND s.rank_count<>s.row_count)) OR EXISTS(SELECT 1 FROM selection_rows WHERE ordinal>=0 GROUP BY set_id,ordinal HAVING count(*)>1)", [], |r| r.get(0))?;
        if bad {
            return Err(LibraryError::InvalidSchema);
        }
        Ok(())
    }
    pub(crate) fn abandon_selection_scratch(&self) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            // At most four metadata rows, regardless of scratch size.
            tx.execute("UPDATE selection_sets SET state=3 WHERE state<>3", [])?;
            Ok(())
        })
    }
    pub(crate) fn check_selection_scope(&self, scope: &Scope) -> Result<(), LibraryError> {
        if self.revision()? != scope.library {
            return Err(CollectionError::Stale.into());
        }
        let current: Option<Vec<u8>> = self
            .c()
            .query_row(
                "SELECT document FROM field_registry WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if current.as_deref() != scope.registry_document.as_deref() {
            // Scope is the original SQL/worker-owned registration. Fresh scope
            // construction captures today's SQL document; callers cannot supply
            // old document bytes through OpenScope. Keep original checks and
            // captures across unrelated settings only, including all metadata
            // revisions/IDs/definitions in this complete canonical comparison.
            match (scope.registry_document.as_deref(), current.as_deref()) {
                (Some(admitted), Some(current))
                    if super::fields::documents_compatible(admitted, current)? => {}
                _ => return Err(CollectionError::Stale.into()),
            }
        }
        if let Some(stamp) = scope.collection()
            && self.collection_summary(stamp.id)?.stamp != stamp
        {
            return Err(CollectionError::Stale.into());
        }
        let live: bool = self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM selection_sets WHERE id=?1 AND kind=0 AND state<>3)",
            [scope.id],
            |r| r.get(0),
        )?;
        if !live {
            return Err(CollectionError::Stale.into());
        }
        Ok(())
    }
    pub(crate) fn new_selection_set(&self, kind: i64) -> Result<i64, LibraryError> {
        self.runtime_transaction(|tx| insert_selection_set(tx, kind))
    }
    /// Only the original selection owner may renew its document. Ordinary scope
    /// checks remain exact-document checks; no old callback gains this exception.
    pub(crate) fn rebind_selection_presentation(
        &self,
        scope: &Scope,
        expected: &crate::library_fields::FieldRegistry,
    ) -> Result<Scope, LibraryError> {
        let previous: crate::settings::Settings = serde_json::from_slice(
            scope
                .registry_document
                .as_deref()
                .ok_or(CollectionError::Stale)?,
        )
        .map_err(|_| LibraryError::InvalidSchema)?;
        let document: Vec<u8> = self.c().query_row(
            "SELECT document FROM field_registry WHERE singleton=1",
            [],
            |r| r.get(0),
        )?;
        let current: crate::settings::Settings =
            serde_json::from_slice(&document).map_err(|_| LibraryError::InvalidSchema)?;
        let registry = current.metadata.registry()?;
        if registry != *expected
            || !registry.preserves_selection_from(&previous.metadata.registry()?)
        {
            return Err(CollectionError::Stale.into());
        }
        let rebound = Scope {
            registry_document: Some(document.into()),
            ..scope.clone()
        };
        self.ready_selection_scope(&rebound)?;
        Ok(rebound)
    }
    pub(crate) fn begin_selection_scope(
        &self,
        source: crate::collections::selection::Source,
    ) -> Result<Scope, LibraryError> {
        let library = self.revision()?;
        let registry_document: Option<Vec<u8>> = self
            .c()
            .query_row(
                "SELECT document FROM field_registry WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let query = match &source {
            Source::Songs(query) | Source::Members { query, .. } => query,
        };
        if let Some(field) = query.field() {
            let active: bool = self.c().query_row(
                "SELECT EXISTS(SELECT 1 FROM field_definitions WHERE stable_id=?1 AND active=1)",
                [field.get()],
                |r| r.get(0),
            )?;
            if !active {
                return Err(CollectionError::Stale.into());
            }
        }
        if let Some(group) = query.group() {
            let active: bool = self.c().query_row("SELECT EXISTS(SELECT 1 FROM field_groups g JOIN field_definitions d ON d.field=g.field AND d.active=1 WHERE g.id=?1 AND g.track_count>0)", [group.get()], |r| r.get(0))?;
            if !active {
                return Err(CollectionError::Stale.into());
            }
        }
        if let crate::collections::selection::Source::Members { stamp, .. } = &source
            && self.collection_summary(stamp.id)?.stamp != *stamp
        {
            return Err(CollectionError::Stale.into());
        }
        Ok(Scope {
            id: self.new_selection_set(0)?,
            source,
            library,
            registry_document: registry_document.map(Into::into),
        })
    }
    pub(crate) fn selection_progress(
        &self,
        id: i64,
        inspected: usize,
    ) -> Result<SelectionProgress, LibraryError> {
        let result = self
            .c()
            .query_row(
                "SELECT row_count,checked_count,state FROM selection_sets WHERE id=?1 AND state<>3",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)?)),
            )
            .optional()?;
        let Some((rows, checked, state)) = result else {
            return Err(CollectionError::Stale.into());
        };
        Ok(SelectionProgress {
            rows,
            checked,
            complete: state == 2,
            inspected,
        })
    }
    pub(crate) fn step_selection_scope(
        &self,
        scope: &Scope,
    ) -> Result<SelectionProgress, LibraryError> {
        self.check_selection_scope(scope)?;
        let (state, after, rank): (i64, i64, i64) = self.c().query_row(
            "SELECT state,scan_after,rank_count FROM selection_sets WHERE id=?1",
            [scope.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        if state == 2 {
            return self.selection_progress(scope.id, 0);
        }
        let mut ids = Vec::with_capacity(SELECTION_BATCH);
        if state == 0 {
            let mut next_after = after;
            if scope.stored_order() {
                let stamp = scope.collection().unwrap();
                let mut s=self.c().prepare_cached("SELECT track_id,ordinal FROM collection_members WHERE generation=?1 AND ordinal>=?2 ORDER BY ordinal LIMIT 128")?;
                for row in s.query_map(params![stamp.generation.get(), after], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
                })? {
                    let (id, ordinal) = row?;
                    ids.push(id);
                    next_after = ordinal + 1;
                }
            } else if let Some(stamp) = scope.collection() {
                let mut s=self.c().prepare_cached("SELECT track_id FROM collection_members WHERE generation=?1 AND track_id>?2 ORDER BY track_id LIMIT 128")?;
                for id in s.query_map(params![stamp.generation.get(), after], |r| {
                    r.get::<_, i64>(0)
                })? {
                    let id = id?;
                    ids.push(id);
                    next_after = id;
                }
            } else if let Some(group) = scope.query().group() {
                // Songs within one group need only its indexed membership,
                // rather than one rejection per track in the whole library.
                // Keep physical 128-row progress and the original insertion
                // predicate: search, visibility, registration and active-group
                // authority are still checked there, before ranking or actions.
                let mut s = self.c().prepare_cached(
                    "SELECT track_id FROM field_group_members WHERE group_id=?1 AND track_id>?2 ORDER BY track_id LIMIT 128",
                )?;
                for id in s.query_map(params![group.get(), after], |r| r.get::<_, i64>(0))? {
                    let id = id?;
                    ids.push(id);
                    next_after = id;
                }
            } else {
                let mut s = self
                    .c()
                    .prepare_cached("SELECT id FROM tracks WHERE id>?1 ORDER BY id LIMIT 128")?;
                for id in s.query_map([after], |r| r.get::<_, i64>(0))? {
                    let id = id?;
                    ids.push(id);
                    next_after = id;
                }
            }
            let sql = scope.insert_sql();
            let generation = scope.collection().map(|s| s.generation.get());
            self.runtime_transaction(|tx| {
                let mut s=tx.prepare_cached(&sql)?;
                let mut inserted=0;
                for id in &ids { inserted+=s.execute(params![scope.id,id,scope.query().search(),generation])?; }
                let state=if ids.len()<SELECTION_BATCH {if scope.stored_order(){2}else{1}}else{0};
                tx.execute("UPDATE selection_sets SET row_count=row_count+?2,scan_after=?3,state=?4,rank_count=rank_count+?5 WHERE id=?1",params![scope.id,inserted,next_after,state,if scope.stored_order(){inserted}else{0}])?;
                Ok(())
            })?;
        } else {
            let (index, order) = if scope.query().direction() == Direction::Descending {
                ("selection_order_desc", "blank,sort_key DESC,tie")
            } else {
                ("selection_order_asc", "blank,sort_key,tie")
            };
            let sql = format!(
                "SELECT track_id FROM selection_rows INDEXED BY {index} WHERE set_id=?1 AND ranked=0 ORDER BY {order} LIMIT 128"
            );
            let mut s = self.c().prepare_cached(&sql)?;
            for id in s.query_map([scope.id], |r| r.get::<_, i64>(0))? {
                ids.push(id?);
            }
            drop(s);
            self.runtime_transaction(|tx| {
                // Compile once for this physical chunk, then retire the
                // statement before the receipt update and transaction fence.
                // Once assigned, ordinal is the display/capture authority. The
                // key has no further reader for this row; release its payload
                // from the row and both order indexes in the same transaction.
                // Unranked rows retain their full keys for subsequent chunks.
                let mut update = tx.prepare_cached("UPDATE selection_rows SET ranked=1,ordinal=?3,sort_key=x'' WHERE set_id=?1 AND track_id=?2")?;
                for (offset,id) in ids.iter().enumerate() {
                    update.execute(params![scope.id,id,rank+offset as i64])?;
                }
                drop(update);
                tx.execute("UPDATE selection_sets SET rank_count=rank_count+?2,state=?3 WHERE id=?1",params![scope.id,ids.len(),if ids.len()<SELECTION_BATCH {2} else {1}])?;
                Ok(())
            })?;
        }
        self.selection_progress(scope.id, ids.len())
    }
    /// One indexed prepared-set prefix. No ordinal/anchor change or recount.
    pub(crate) fn step_selection_all(
        &self,
        scope: &Scope,
        after: i64,
        checked: bool,
        capture: Option<i64>,
    ) -> Result<(i64, usize, u64, u64), LibraryError> {
        self.ready_selection_scope(scope)?;
        self.runtime_transaction(|tx| {
            let mut stmt=tx.prepare_cached("SELECT track_id FROM selection_rows WHERE set_id=?1 AND track_id>?2 ORDER BY track_id LIMIT 128")?;
            let ids=stmt.query_map(params![scope.id,after],|r|r.get::<_,i64>(0))?.collect::<Result<Vec<_>,_>>()?;
            drop(stmt);
            let mut delta=0;
            for id in &ids { delta+=set_checked_row(tx,scope.id,*id,checked,capture)?; }
            tx.execute("UPDATE selection_sets SET checked_count=checked_count+?2 WHERE id=?1",params![scope.id,delta])?;
            let (count,total)=tx.query_row("SELECT checked_count,row_count FROM selection_sets WHERE id=?1",[scope.id],|r|Ok((r.get(0)?,r.get(1)?)))?;
            Ok((ids.last().copied().unwrap_or(after),ids.len(),count,total))
        })
    }
    pub(crate) fn ready_selection_scope(&self, scope: &Scope) -> Result<(), LibraryError> {
        self.check_selection_scope(scope)?;
        if !self.selection_progress(scope.id, 0)?.complete {
            return Err(CollectionError::Busy.into());
        }
        Ok(())
    }
    pub(crate) fn selection_ordinal(
        &self,
        scope: &Scope,
        track: TrackId,
    ) -> Result<i64, LibraryError> {
        self.ready_selection_scope(scope)?;
        self.c()
            .query_row(
                "SELECT ordinal FROM selection_rows WHERE set_id=?1 AND track_id=?2",
                params![scope.id, track.get()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| CollectionError::Stale.into())
    }
    pub(crate) fn validate_selection_point(
        &self,
        scope: &Scope,
        track: TrackId,
    ) -> Result<(), LibraryError> {
        self.check_selection_scope(scope)?;
        let filter = scope.query().predicate_sql("tracks", "?2");
        let sql = format!(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1 AND missing=0 AND ({filter}) AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id) AND (?3 IS NULL OR EXISTS(SELECT 1 FROM collection_members WHERE generation=?3 AND track_id=tracks.id)))"
        );
        let available: bool = self.c().query_row(
            &sql,
            params![
                track.get(),
                scope.query().search(),
                scope.collection().map(|s| s.generation.get())
            ],
            |r| r.get(0),
        )?;
        if !available {
            return Err(CollectionError::Stale.into());
        }
        Ok(())
    }
    pub(crate) fn selection_point(
        &self,
        scope: &Scope,
        track: TrackId,
    ) -> Result<SelectionPoint, LibraryError> {
        self.validate_selection_point(scope, track)?;
        let checked = self
            .c()
            .query_row(
                "SELECT checked FROM selection_rows WHERE set_id=?1 AND track_id=?2",
                params![scope.id, track.get()],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false);
        Ok(SelectionPoint { track, checked })
    }
    fn insert_checked_point(
        &self,
        scope: &Scope,
        track: TrackId,
        checked: bool,
        capture: Option<i64>,
        anchor: bool,
    ) -> Result<(), LibraryError> {
        self.validate_selection_point(scope, track)?;
        self.runtime_transaction(|tx| {
            let inserted=tx.execute(&scope.insert_sql(),params![scope.id,track.get(),scope.query().search(),scope.collection().map(|s|s.generation.get())])?;
            let delta=set_checked_row(tx,scope.id,track.get(),checked,capture)?;
            tx.execute("UPDATE selection_sets SET row_count=row_count+?2,rank_count=rank_count+?3,checked_count=checked_count+?4,anchor=CASE WHEN ?5 THEN ?6 ELSE anchor END WHERE id=?1",params![scope.id,inserted,if scope.stored_order(){inserted}else{0},delta,anchor,track.get()])?;
            Ok(())
        })
    }
    #[cfg(test)]
    pub(crate) fn set_selection_checked(
        &self,
        scope: &Scope,
        track: TrackId,
        checked: bool,
        capture: Option<i64>,
    ) -> Result<(), LibraryError> {
        self.insert_checked_point(scope, track, checked, capture, false)
    }
    pub(crate) fn click_selection(
        &self,
        scope: &Scope,
        track: TrackId,
        checked: bool,
        shift: bool,
        capture: Option<i64>,
    ) -> Result<Option<Range>, LibraryError> {
        self.validate_selection_point(scope, track)?;
        let anchor: Option<i64> = self.c().query_row(
            "SELECT anchor FROM selection_sets WHERE id=?1",
            [scope.id],
            |r| r.get(0),
        )?;
        if shift && let Some(anchor) = anchor {
            let anchor = TrackId::new(anchor).map_err(|_| CollectionError::Stale)?;
            self.validate_selection_point(scope, anchor)?;
            return Ok(Some(Range {
                scope: scope.id,
                after: -1,
                through: 0,
                checked,
                anchor,
                target: track,
                positioned: false,
            }));
        }
        self.insert_checked_point(scope, track, checked, capture, true)?;
        Ok(None)
    }
    pub(crate) fn step_selection_range(
        &self,
        scope: &Scope,
        range: &mut Range,
        capture: Option<i64>,
    ) -> Result<bool, LibraryError> {
        self.check_selection_scope(scope)?;
        if scope.id != range.scope {
            return Err(CollectionError::Stale.into());
        }
        if !self.selection_progress(scope.id, 0)?.complete {
            self.step_selection_scope(scope)?;
            return Ok(false);
        }
        let (after, through) = if range.positioned {
            (range.after, range.through)
        } else {
            let start = self.selection_ordinal(scope, range.anchor)?;
            let end = self.selection_ordinal(scope, range.target)?;
            (start.min(end) - 1, start.max(end))
        };
        let mut s=self.c().prepare_cached("SELECT track_id,ordinal FROM selection_rows WHERE set_id=?1 AND ordinal>?2 AND ordinal<=?3 ORDER BY ordinal LIMIT 128")?;
        let rows: Vec<(i64, i64)> = s
            .query_map(params![scope.id, after, through], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<Result<_, _>>()?;
        drop(s);
        self.runtime_transaction(|tx| {
            let mut delta = 0;
            for (id, _) in &rows {
                delta += set_checked_row(tx, scope.id, *id, range.checked, capture)?;
            }
            tx.execute(
                "UPDATE selection_sets SET checked_count=checked_count+?2 WHERE id=?1",
                params![scope.id, delta],
            )?;
            Ok(())
        })?;
        range.after = rows.last().map_or(through, |v| v.1);
        range.through = through;
        range.positioned = true;
        Ok(rows.len() < SELECTION_BATCH || range.after == range.through)
    }
    pub(crate) fn selection_page(
        &self,
        scope: &Scope,
        set: i64,
        after: Option<u64>,
    ) -> Result<SelectionPage, LibraryError> {
        self.check_selection_scope(scope)?;
        if !self.selection_progress(set, 0)?.complete {
            return Err(CollectionError::Busy.into());
        }
        let after = after
            .map(i64::try_from)
            .transpose()
            .map_err(|_| CollectionError::InvalidPage)?
            .unwrap_or(-1);
        let mut s=self.c().prepare_cached("SELECT track_id,ordinal,checked FROM selection_rows WHERE set_id=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 128")?;
        let mut rows = Vec::with_capacity(SELECTION_BATCH);
        for row in s.query_map(params![set, after], |r| {
            Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?))
        })? {
            let (id, ordinal, checked) = row?;
            rows.push(SelectionRow {
                track: TrackId::new(id).map_err(|_| CollectionError::Stale)?,
                ordinal,
                checked,
            });
        }
        let next_after = if rows.len() == SELECTION_BATCH {
            rows.last().map(|r| r.ordinal)
        } else {
            None
        };
        Ok(SelectionPage::new(rows, next_after))
    }
    pub(crate) fn retire_selection_set(&self, set: i64) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            tx.execute("UPDATE selection_sets SET state=3 WHERE id=?1", [set])?;
            Ok(())
        })
    }
    pub(crate) fn cleanup_selection_chunk(&self) -> Result<SelectionCleanup, LibraryError> {
        self.runtime_transaction(|tx| {
            let set:Option<i64>=tx.query_row("SELECT id FROM selection_sets WHERE state=3 ORDER BY id LIMIT 1",[],|r|r.get(0)).optional()?;
            let mut result=SelectionCleanup{removed_rows:0,removed_set:false,pending:false};
            if let Some(set)=set {
                let mut s=tx.prepare_cached("DELETE FROM selection_rows WHERE set_id=?1 AND track_id IN (SELECT track_id FROM selection_rows WHERE set_id=?1 ORDER BY track_id LIMIT 128) RETURNING ranked,checked")?;
                let mut rows=s.query([set])?;
                let (mut ranked,mut checked)=(0i64,0i64);
                while let Some(row)=rows.next()? {result.removed_rows+=1;ranked+=row.get::<_,i64>(0)?;checked+=row.get::<_,i64>(1)?;}
                drop(rows);drop(s);
                tx.execute("UPDATE selection_sets SET row_count=row_count-?2,rank_count=rank_count-?3,checked_count=checked_count-?4 WHERE id=?1",params![set,result.removed_rows,ranked,checked])?;
                result.removed_set=tx.execute("DELETE FROM selection_sets WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM selection_rows WHERE set_id=?1)",[set])?!=0;
            }
            result.pending=tx.query_row("SELECT EXISTS(SELECT 1 FROM selection_sets WHERE state=3)",[],|r|r.get(0))?;
            Ok(result)
        })
    }
}
