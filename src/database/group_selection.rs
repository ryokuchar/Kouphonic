//! Original-connection FILE TEMP group checks, captures and bounded SQL union.
//! No persistent schema, media access, second connection or eager track union.
use super::{
    Database, LibraryError,
    collection_order::{self, OrderCursor, OrderStore},
};
use crate::{
    collections::*,
    library_fields::{FieldId, projection::RegistryStamp},
    query::{Direction, GroupId, Query},
};
use rusqlite::{OptionalExtension, params};
use std::sync::Arc;

pub(crate) const GROUP_BATCH: usize = 128;
pub(crate) const GROUP_SETS: usize = 4;
const DDL: &str = r#"CREATE TEMP TABLE bulk_group_sets (
  id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id>0),
  kind INTEGER NOT NULL CHECK(kind IN (0,1)),
  state INTEGER NOT NULL CHECK(state IN (0,1,2,4)),
  row_count INTEGER NOT NULL DEFAULT 0 CHECK(row_count>=0),
  checked_count INTEGER NOT NULL DEFAULT 0
    CHECK(checked_count BETWEEN 0 AND row_count),
  freeze_id INTEGER NOT NULL DEFAULT 0 CHECK(freeze_id>=0),
  union_count INTEGER NOT NULL DEFAULT 0 CHECK(union_count>=0),
  rng BLOB NOT NULL DEFAULT x'0000000000000000' CHECK(length(rng)=8),
  CHECK(kind=1 OR (state<>2 AND union_count=0))
) STRICT;
CREATE TEMP TABLE bulk_group_rows (
  set_id INTEGER NOT NULL REFERENCES bulk_group_sets(id),
  group_id INTEGER NOT NULL CHECK(group_id>0),
  ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 0 AND 9223372036854775806),
  checked INTEGER NOT NULL DEFAULT 0 CHECK(checked IN (0,1)),
  frozen_epoch INTEGER NOT NULL DEFAULT 0 CHECK(frozen_epoch>=0),
  frozen_checked INTEGER NOT NULL DEFAULT 0 CHECK(frozen_checked IN (0,1)),
  PRIMARY KEY(set_id,group_id), UNIQUE(set_id,ordinal)
) STRICT;
CREATE TEMP TABLE bulk_group_member_order (
  set_id INTEGER NOT NULL REFERENCES bulk_group_sets(id),
  track_id INTEGER NOT NULL CHECK(track_id>0),
  blank INTEGER NOT NULL CHECK(blank IN (0,1)),
  sort_key BLOB NOT NULL CHECK(length(sort_key) BETWEEN 2 AND 49184),
  PRIMARY KEY(set_id,track_id)
) STRICT;
CREATE INDEX temp.bulk_group_member_sort
  ON bulk_group_member_order(set_id,blank,sort_key,track_id);
CREATE TEMP TABLE bulk_group_order (
  set_id INTEGER NOT NULL REFERENCES bulk_group_sets(id),
  track_id INTEGER NOT NULL CHECK(track_id>0),
  ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 0 AND 9223372036854775806),
  random_key BLOB NOT NULL DEFAULT x'' CHECK(length(random_key) IN (0,16)),
  PRIMARY KEY(set_id,track_id), UNIQUE(set_id,ordinal)
) STRICT;
CREATE INDEX temp.bulk_group_random_order
  ON bulk_group_order(set_id,random_key,ordinal);"#;

#[derive(Clone, Debug)]
pub(crate) struct GroupSource {
    pub field: FieldId,
    pub registry: RegistryStamp,
    pub library: u64,
    pub epoch: u64,
    document: Arc<[u8]>,
}
impl GroupSource {
    pub(crate) fn matches_document(&self, document: &[u8]) -> bool {
        self.document.as_ref() == document
    }
}
#[derive(Clone, Debug)]
pub(crate) struct GroupScope {
    pub id: i64,
    pub source: GroupSource,
    after: Option<GroupId>,
}
#[derive(Clone, Debug)]
pub(crate) struct GroupCapture {
    pub id: i64,
    pub source: GroupSource,
    scope: i64,
    copy_after: i64,
    group_after: i64,
    current: Option<(GroupId, i64)>,
    member_after: i64,
    draining: bool,
    pub union_complete: bool,
    shuffle_after: i64,
    feed: OrderCursor,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct GroupProgress {
    pub inspected: usize,
    pub complete: bool,
    pub count: u64,
    pub checked: u64,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct TempPolicy {
    #[cfg(test)]
    pub page_size: u64,
    #[cfg(test)]
    pub max_pages: u64,
}
fn exhausted() -> LibraryError {
    CollectionError::Exhausted.into()
}
fn allocate(tx: &rusqlite::Transaction<'_>, kind: i64) -> Result<i64, LibraryError> {
    let n: usize = tx.query_row("SELECT count(*) FROM bulk_group_sets", [], |r| r.get(0))?;
    if n >= GROUP_SETS {
        return Err(CollectionError::Busy.into());
    }
    tx.execute(
        "INSERT INTO bulk_group_sets(kind,state) VALUES(?1,0)",
        [kind],
    )?;
    Ok(tx.last_insert_rowid())
}
impl Database {
    /// Called lazily only on an already admitted runtime Database connection.
    pub(crate) fn group_scratch_init(&self) -> Result<TempPolicy, LibraryError> {
        let forced: bool = self.c().query_row(
            "SELECT sqlite_compileoption_used('TEMP_STORE=3')",
            [],
            |r| r.get(0),
        )?;
        let mode: i64 = self.c().query_row("PRAGMA temp_store", [], |r| r.get(0))?;
        let cache: i64 = self
            .c()
            .query_row("PRAGMA temp.cache_size", [], |r| r.get(0))?;
        if forced || mode != 1 || cache != -64 {
            return Err(LibraryError::ReadOnlyStorage);
        }
        let page_size: u64 = self
            .c()
            .query_row("PRAGMA temp.page_size", [], |r| r.get(0))?;
        if page_size == 0 {
            return Err(LibraryError::InvalidSchema);
        }
        let max_pages = super::MAX_STARTUP_DATABASE_BYTES / page_size;
        let exists: bool = self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE name='bulk_group_sets')",
            [],
            |r| r.get(0),
        )?;
        if !exists {
            let actual: u64 = self.c().query_row(
                &format!("PRAGMA temp.max_page_count={max_pages}"),
                [],
                |r| r.get(0),
            )?;
            if actual != max_pages {
                return Err(LibraryError::ReadOnlyStorage);
            }
            self.runtime_transaction(|tx| {
                tx.execute_batch(DDL)?;
                Ok(())
            })?;
        }
        let actual: u64 = self
            .c()
            .query_row("PRAGMA temp.max_page_count", [], |r| r.get(0))?;
        if actual == 0 || actual > max_pages {
            return Err(LibraryError::ReadOnlyStorage);
        }
        Ok(TempPolicy {
            #[cfg(test)]
            page_size,
            #[cfg(test)]
            max_pages: actual,
        })
    }
    pub(crate) fn group_source(
        &self,
        field: FieldId,
        registry: RegistryStamp,
        library: u64,
        epoch: u64,
    ) -> Result<GroupSource, LibraryError> {
        if registry.incarnation == 0 || epoch == 0 {
            return Err(CollectionError::Stale.into());
        }
        let document: Vec<u8> = self.c().query_row(
            "SELECT document FROM field_registry WHERE singleton=1",
            [],
            |r| r.get(0),
        )?;
        if document.len() > crate::settings::MAX_SETTINGS_BYTES {
            return Err(LibraryError::InvalidSchema);
        }
        let settings: crate::settings::Settings =
            serde_json::from_slice(&document).map_err(|_| LibraryError::InvalidSchema)?;
        let definition = settings.metadata.registry()?;
        if definition.presentation_revision != registry.presentation_revision
            || definition.extraction_revision != registry.extraction_revision
        {
            return Err(CollectionError::Stale.into());
        }
        let source = GroupSource {
            field,
            registry,
            library,
            epoch,
            document: document.into(),
        };
        self.check_group_source(&source)?;
        Ok(source)
    }
    pub(crate) fn check_group_source(&self, source: &GroupSource) -> Result<(), LibraryError> {
        // GroupSource's private document is minted from current SQL by
        // group_source; fresh OpenScope additionally compares its caller's exact
        // document before registration. Only these admitted objects reach here.
        let current: Vec<u8> = self.c().query_row(
            "SELECT document FROM field_registry WHERE singleton=1",
            [],
            |r| r.get(0),
        )?;
        if source.document.as_ref() != current.as_slice()
            && !super::fields::documents_compatible(&source.document, &current)?
        {
            return Err(CollectionError::Stale.into());
        }
        let valid:bool=self.c().query_row("SELECT EXISTS(SELECT 1 FROM field_registry WHERE singleton=1 AND presentation_revision=?1 AND extraction_revision=?2) AND EXISTS(SELECT 1 FROM field_definitions WHERE stable_id=?3 AND active=1) AND (SELECT revision FROM library_state WHERE singleton=1)=?4",params![source.registry.presentation_revision,source.registry.extraction_revision,source.field.get(),source.library],|r|r.get(0))?;
        if !valid || self.group_population_pending()? {
            return Err(CollectionError::Stale.into());
        }
        Ok(())
    }
    pub(crate) fn group_open_scope(&self, source: GroupSource) -> Result<GroupScope, LibraryError> {
        self.check_group_source(&source)?;
        self.group_scratch_init()?;
        let id = self.runtime_transaction(|tx| {
            let id = allocate(tx, 0)?;
            self.check_group_source(&source)?;
            Ok(id)
        })?;
        Ok(GroupScope {
            id,
            source,
            after: None,
        })
    }
    pub(crate) fn group_summary(&self, id: i64) -> Result<GroupProgress, LibraryError> {
        self.c().query_row("SELECT row_count,checked_count,state FROM bulk_group_sets WHERE id=?1 AND state<>4",[id],|r|Ok(GroupProgress{count:r.get(0)?,checked:r.get(1)?,complete:r.get::<_,i64>(2)?>0,inspected:0})).optional()?.ok_or_else(||CollectionError::Stale.into())
    }
    fn group_scope_ready(&self, scope: &GroupScope) -> Result<GroupProgress, LibraryError> {
        self.check_group_source(&scope.source)?;
        let summary = self.group_summary(scope.id)?;
        if !summary.complete {
            return Err(CollectionError::Busy.into());
        }
        Ok(summary)
    }
    pub(crate) fn group_scope_step(
        &self,
        scope: &mut GroupScope,
    ) -> Result<GroupProgress, LibraryError> {
        self.check_group_source(&scope.source)?;
        if self.group_summary(scope.id)?.complete {
            return self.group_summary(scope.id);
        }
        let rows = self.group_catalog_ids(scope.source.field, scope.after)?;
        let after = rows.last().map(|r| r.0).or(scope.after);
        self.runtime_transaction(|tx| {
            let mut count: u64 = tx.query_row(
                "SELECT row_count FROM bulk_group_sets WHERE id=?1 AND kind=0 AND state=0",
                [scope.id],
                |r| r.get(0),
            )?;
            for &(id, tracks) in &rows {
                if tracks > 0 {
                    if count >= i64::MAX as u64 - 1 {
                        return Err(exhausted());
                    }
                    tx.execute(
                        "INSERT INTO bulk_group_rows(set_id,group_id,ordinal) VALUES(?1,?2,?3)",
                        params![scope.id, id.get(), count],
                    )?;
                    count += 1;
                }
            }
            tx.execute(
                "UPDATE bulk_group_sets SET row_count=?2,state=?3 WHERE id=?1",
                params![scope.id, count, i64::from(rows.len() < GROUP_BATCH)],
            )?;
            Ok(())
        })?;
        self.check_group_source(&scope.source)?;
        scope.after = after;
        Ok(GroupProgress {
            inspected: rows.len(),
            ..self.group_summary(scope.id)?
        })
    }
    pub(crate) fn group_point(
        &self,
        scope: &GroupScope,
        group: GroupId,
    ) -> Result<bool, LibraryError> {
        self.group_scope_ready(scope)?;
        self.c()
            .query_row(
                "SELECT checked FROM bulk_group_rows WHERE set_id=?1 AND group_id=?2",
                params![scope.id, group.get()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| CollectionError::Stale.into())
    }
    pub(crate) fn group_click(
        &self,
        scope: &GroupScope,
        group: GroupId,
        checked: bool,
    ) -> Result<(), LibraryError> {
        self.group_scope_ready(scope)?;
        self.runtime_transaction(|tx| {
            set_checked(tx, scope.id, group.get(), checked)?;
            Ok(())
        })?;
        self.check_group_source(&scope.source)
    }
    pub(crate) fn group_all_step(
        &self,
        scope: &GroupScope,
        after: i64,
        checked: bool,
    ) -> Result<(i64, usize, u64), LibraryError> {
        self.group_scope_ready(scope)?;
        let result=self.runtime_transaction(|tx|{
            let rows={let mut s=tx.prepare_cached("SELECT group_id,ordinal FROM bulk_group_rows WHERE set_id=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 128")?;s.query_map(params![scope.id,after],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?.collect::<Result<Vec<_>,_>>()?};
            for &(id,_) in &rows {set_checked(tx,scope.id,id,checked)?;}
            let count=tx.query_row("SELECT checked_count FROM bulk_group_sets WHERE id=?1",[scope.id],|r|r.get(0))?;
            Ok((rows.last().map_or(after,|r|r.1),rows.len(),count))
        })?;
        self.check_group_source(&scope.source)?;
        Ok(result)
    }
    pub(crate) fn group_open_capture(
        &self,
        scope: &GroupScope,
        single: Option<GroupId>,
    ) -> Result<GroupCapture, LibraryError> {
        self.group_scope_ready(scope)?;
        if let Some(g) = single {
            self.group_point(scope, g)?;
        }
        let id = self.runtime_transaction(|tx| {
            let frozen: i64 = tx.query_row(
                "SELECT freeze_id FROM bulk_group_sets WHERE id=?1",
                [scope.id],
                |r| r.get(0),
            )?;
            if frozen != 0 {
                return Err(CollectionError::Busy.into());
            }
            let id = allocate(tx, 1)?;
            if let Some(group) = single {
                tx.execute(
                    "INSERT INTO bulk_group_rows(set_id,group_id,ordinal) VALUES(?1,?2,0)",
                    params![id, group.get()],
                )?;
                tx.execute(
                    "UPDATE bulk_group_sets SET state=1,row_count=1 WHERE id=?1",
                    [id],
                )?;
            } else {
                tx.execute(
                    "UPDATE bulk_group_sets SET freeze_id=?2 WHERE id=?1",
                    params![scope.id, id],
                )?;
            }
            self.check_group_source(&scope.source)?;
            Ok(id)
        })?;
        Ok(GroupCapture {
            id,
            source: scope.source.clone(),
            scope: scope.id,
            copy_after: -1,
            group_after: -1,
            current: None,
            member_after: 0,
            draining: false,
            union_complete: false,
            shuffle_after: -1,
            feed: Database::group_order_cursor(),
        })
    }
    pub(crate) fn group_capture_step(
        &self,
        capture: &mut GroupCapture,
    ) -> Result<GroupProgress, LibraryError> {
        self.check_group_source(&capture.source)?;
        if self.group_summary(capture.id)?.complete {
            return self.group_summary(capture.id);
        }
        let (after,inspected)=self.runtime_transaction(|tx|{
            let active:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM bulk_group_sets WHERE id=?1 AND kind=0 AND state=1 AND freeze_id=?2)",params![capture.scope,capture.id],|r|r.get(0))?;
            if !active{return Err(CollectionError::Stale.into());}
            let rows={let mut s=tx.prepare_cached("SELECT group_id,ordinal,CASE WHEN frozen_epoch=?3 THEN frozen_checked ELSE checked END FROM bulk_group_rows WHERE set_id=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 128")?;s.query_map(params![capture.scope,capture.copy_after,capture.id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,bool>(2)?)))?.collect::<Result<Vec<_>,_>>()?};
            let mut count:u64=tx.query_row("SELECT row_count FROM bulk_group_sets WHERE id=?1 AND state=0",[capture.id],|r|r.get(0))?;
            for &(id,_,checked) in &rows {if checked {
                if count>=i64::MAX as u64-1{return Err(exhausted());}
                tx.execute("INSERT INTO bulk_group_rows(set_id,group_id,ordinal) VALUES(?1,?2,?3)",params![capture.id,id,count])?;count+=1;
            }}
            let complete=rows.len()<GROUP_BATCH;
            tx.execute("UPDATE bulk_group_sets SET row_count=?2,state=?3 WHERE id=?1",params![capture.id,count,i64::from(complete)])?;
            if complete {tx.execute("UPDATE bulk_group_sets SET freeze_id=0 WHERE id=?1 AND freeze_id=?2",params![capture.scope,capture.id])?;}
            Ok((rows.last().map_or(capture.copy_after,|r|r.1),rows.len()))
        })?;
        self.check_group_source(&capture.source)?;
        capture.copy_after = after;
        Ok(GroupProgress {
            inspected,
            ..self.group_summary(capture.id)?
        })
    }
    pub(crate) fn group_capture_ready(&self, capture: &GroupCapture) -> Result<(), LibraryError> {
        self.check_group_source(&capture.source)?;
        let ready: bool = self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM bulk_group_sets WHERE id=?1 AND kind=1 AND state=1)",
            [capture.id],
            |r| r.get(0),
        )?;
        if !ready {
            return Err(CollectionError::Stale.into());
        }
        Ok(())
    }
    pub(crate) fn group_admit(
        &self,
        capture: &GroupCapture,
        seed: u64,
    ) -> Result<(), LibraryError> {
        self.group_capture_ready(capture)?;
        self.runtime_transaction(|tx| {
            tx.execute(
                "UPDATE bulk_group_sets SET state=2,rng=?2 WHERE id=?1",
                params![capture.id, seed.to_be_bytes().as_slice()],
            )?;
            self.check_group_source(&capture.source)?;
            Ok(())
        })
    }
    pub(crate) fn group_check_action(&self, capture: &GroupCapture) -> Result<(), LibraryError> {
        self.check_group_source(&capture.source)?;
        let active: bool = self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM bulk_group_sets WHERE id=?1 AND kind=1 AND state=2)",
            [capture.id],
            |r| r.get(0),
        )?;
        if !active {
            return Err(CollectionError::Stale.into());
        }
        Ok(())
    }
    pub(crate) fn group_union_step(
        &self,
        capture: &mut GroupCapture,
    ) -> Result<(usize, bool), LibraryError> {
        self.group_check_action(capture)?;
        if capture.union_complete {
            return Ok((0, true));
        }
        let Some((group, ordinal)) = capture.current else {
            let next:Option<(i64,i64)>=self.c().query_row("SELECT group_id,ordinal FROM bulk_group_rows WHERE set_id=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 1",params![capture.id,capture.group_after],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            self.check_group_source(&capture.source)?;
            if let Some((id, ordinal)) = next {
                capture.current = Some((GroupId::new(id)?, ordinal));
                capture.member_after = 0;
                capture.draining = false;
            } else {
                capture.union_complete = true;
            }
            return Ok((0, capture.union_complete));
        };
        if !capture.draining {
            let query = Query::for_field("", FieldId::TITLE, Direction::Ascending)?.in_group(group);
            let key = super::collection_selection::field_sort_key_sql(FieldId::TITLE);
            let insert = format!(
                "INSERT INTO bulk_group_member_order(set_id,track_id,blank,sort_key) SELECT ?1,id,(substr({key},1,1)=x'00'),{key} FROM tracks WHERE id=?2 AND missing=0 AND ({}) AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id)",
                query.predicate_sql("tracks", "?3")
            );
            let (last,n)=self.runtime_transaction(|tx|{
                let rows={let mut s=tx.prepare_cached("SELECT track_id FROM field_group_members INDEXED BY field_group_members_order WHERE group_id=?1 AND track_id>?2 ORDER BY track_id LIMIT 128")?;s.query_map(params![group.get(),capture.member_after],|r|r.get::<_,i64>(0))?.collect::<Result<Vec<_>,_>>()?};
                for id in &rows {tx.execute(&insert,params![capture.id,id,query.search()])?;}
                Ok((rows.last().copied().unwrap_or(capture.member_after),rows.len()))
            })?;
            self.check_group_source(&capture.source)?;
            capture.member_after = last;
            capture.draining = n < GROUP_BATCH;
            Ok((n, false))
        } else {
            let n=self.runtime_transaction(|tx|{
                let ids={let mut s=tx.prepare_cached("SELECT track_id FROM bulk_group_member_order INDEXED BY bulk_group_member_sort WHERE set_id=?1 ORDER BY blank,sort_key,track_id LIMIT 128")?;s.query_map([capture.id],|r|r.get::<_,i64>(0))?.collect::<Result<Vec<_>,_>>()?};
                let mut count:u64=tx.query_row("SELECT union_count FROM bulk_group_sets WHERE id=?1",[capture.id],|r|r.get(0))?;
                for id in &ids {count+=collection_order::insert_first(tx,OrderStore::Group,capture.id,*id,count)?;tx.execute("DELETE FROM bulk_group_member_order WHERE set_id=?1 AND track_id=?2",params![capture.id,id])?;}
                tx.execute("UPDATE bulk_group_sets SET union_count=?2 WHERE id=?1",params![capture.id,count])?;Ok(ids.len())
            })?;
            self.check_group_source(&capture.source)?;
            if n < GROUP_BATCH {
                capture.current = None;
                capture.group_after = ordinal;
            }
            Ok((n, false))
        }
    }
    pub(crate) fn group_shuffle_step(
        &self,
        capture: &mut GroupCapture,
    ) -> Result<(usize, bool), LibraryError> {
        self.group_check_action(capture)?;
        if !capture.union_complete {
            return Err(CollectionError::Busy.into());
        }
        let (after, n) = self.runtime_transaction(|tx| {
            let rng: Vec<u8> = tx.query_row(
                "SELECT rng FROM bulk_group_sets WHERE id=?1",
                [capture.id],
                |r| r.get(0),
            )?;
            let state =
                u64::from_be_bytes(rng.try_into().map_err(|_| LibraryError::InvalidSchema)?);
            let (after, state, n) = collection_order::shuffle(
                tx,
                OrderStore::Group,
                capture.id,
                capture.shuffle_after,
                state,
            )?;
            tx.execute(
                "UPDATE bulk_group_sets SET rng=?2 WHERE id=?1",
                params![capture.id, state.to_be_bytes().as_slice()],
            )?;
            Ok((after, n))
        })?;
        self.check_group_source(&capture.source)?;
        capture.shuffle_after = after;
        Ok((n, n < GROUP_BATCH))
    }
    pub(crate) fn group_feed_step(
        &self,
        capture: &mut GroupCapture,
        draft: MembershipDraft,
        shuffle: bool,
    ) -> Result<(usize, bool), LibraryError> {
        self.group_check_action(capture)?;
        if !capture.union_complete {
            return Err(CollectionError::Busy.into());
        }
        let (next, n) = self.runtime_transaction(|tx| {
            collection_order::feed(
                tx,
                OrderStore::Group,
                capture.id,
                draft,
                shuffle,
                &capture.feed,
            )
        })?;
        self.check_group_source(&capture.source)?;
        capture.feed = next;
        Ok((n, n < GROUP_BATCH))
    }
    /// Terminal cleanup intentionally works after source currency is lost.
    pub(crate) fn group_retire_set(&self, id: i64) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            let freeze: Option<i64> = tx
                .query_row(
                    "SELECT freeze_id FROM bulk_group_sets WHERE id=?1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            if freeze.is_some_and(|v| v != 0) {
                return Err(CollectionError::Busy.into());
            }
            tx.execute(
                "UPDATE bulk_group_sets SET freeze_id=0 WHERE freeze_id=?1",
                [id],
            )?;
            tx.execute("UPDATE bulk_group_sets SET state=4 WHERE id=?1", [id])?;
            Ok(())
        })
    }
    pub(crate) fn group_reclaim(&self) -> Result<(usize, bool), LibraryError> {
        let exists: bool = self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE name='bulk_group_sets')",
            [],
            |r| r.get(0),
        )?;
        if !exists {
            return Ok((0, false));
        }
        self.runtime_transaction(|tx|{
            let id:Option<i64>=tx.query_row("SELECT id FROM bulk_group_sets WHERE state=4 ORDER BY id LIMIT 1",[],|r|r.get(0)).optional()?;
            let Some(id)=id else{return Ok((0,false));};
            let mut n=tx.execute("DELETE FROM bulk_group_member_order WHERE set_id=?1 AND track_id IN (SELECT track_id FROM bulk_group_member_order WHERE set_id=?1 ORDER BY track_id LIMIT 128)",[id])?;
            if n==0 {
                n=tx.execute("DELETE FROM bulk_group_order WHERE set_id=?1 AND track_id IN (SELECT track_id FROM bulk_group_order WHERE set_id=?1 ORDER BY track_id LIMIT 128)",[id])?;
                if n>0 {tx.execute("UPDATE bulk_group_sets SET union_count=union_count-?2 WHERE id=?1",params![id,n])?;}
                else {
                    let rows={let mut s=tx.prepare_cached("SELECT group_id,checked FROM bulk_group_rows WHERE set_id=?1 ORDER BY group_id LIMIT 128")?;s.query_map([id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?)))?.collect::<Result<Vec<_>,_>>()?};
                    for (group,_) in &rows {tx.execute("DELETE FROM bulk_group_rows WHERE set_id=?1 AND group_id=?2",params![id,group])?;}
                    n=rows.len();let checked=rows.iter().filter(|r|r.1).count();
                    tx.execute("UPDATE bulk_group_sets SET row_count=row_count-?2,checked_count=checked_count-?3 WHERE id=?1",params![id,n,checked])?;
                }
            }
            tx.execute("DELETE FROM bulk_group_sets WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM bulk_group_rows WHERE set_id=?1) AND NOT EXISTS(SELECT 1 FROM bulk_group_order WHERE set_id=?1) AND NOT EXISTS(SELECT 1 FROM bulk_group_member_order WHERE set_id=?1)",[id])?;
            Ok((n,tx.query_row("SELECT EXISTS(SELECT 1 FROM bulk_group_sets WHERE state=4)",[],|r|r.get(0))?))
        })
    }
}
fn set_checked(
    tx: &rusqlite::Transaction<'_>,
    scope: i64,
    group: i64,
    checked: bool,
) -> Result<(), LibraryError> {
    let old: bool = tx
        .query_row(
            "SELECT checked FROM bulk_group_rows WHERE set_id=?1 AND group_id=?2",
            params![scope, group],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(CollectionError::Stale)?;
    let capture: i64 = tx.query_row(
        "SELECT freeze_id FROM bulk_group_sets WHERE id=?1 AND kind=0 AND state=1",
        [scope],
        |r| r.get(0),
    )?;
    tx.execute("UPDATE bulk_group_rows SET frozen_checked=CASE WHEN ?4>0 AND frozen_epoch<>?4 THEN checked ELSE frozen_checked END,frozen_epoch=CASE WHEN ?4>0 THEN ?4 ELSE frozen_epoch END,checked=?3 WHERE set_id=?1 AND group_id=?2",params![scope,group,checked,capture])?;
    tx.execute(
        "UPDATE bulk_group_sets SET checked_count=checked_count+?2 WHERE id=?1",
        params![scope, i64::from(checked) - i64::from(old)],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "../../dev/tests/group_selection_store.rs"]
pub(crate) mod tests;

#[cfg(test)]
mod mirror_m1_tests {
    use super::*;
    use crate::settings::{self, Settings};
    #[test]
    fn mirror_m1_original_group_checks_capture_and_all_survive_unrelated_document() {
        let (_sandbox, db, stamp) = super::tests::fixture(260, true);
        let scope = super::tests::open(&db, stamp);
        let (after, n, count) = db.group_all_step(&scope, -1, true).unwrap();
        assert_eq!(n, 128);
        assert_eq!(count, 128);
        let mut capture = db.group_open_capture(&scope, None).unwrap();
        db.group_capture_step(&mut capture).unwrap();
        let before_scope = scope.id;
        let before_capture = capture.id;
        let a = settings::serialized_settings(&Settings::default()).unwrap();
        let mut b = Settings::default();
        b.volume_percent = 71;
        settings::save_settings_owned(&db.paths, &b, db.installation.as_ref().unwrap()).unwrap();
        db.install_field_registry(&b).unwrap();
        assert!(!db.group_population_pending().unwrap());
        db.check_group_source(&scope.source).unwrap();
        let fresh = db
            .group_source(FieldId::ARTIST, stamp, db.revision().unwrap(), 2)
            .unwrap();
        assert!(!fresh.matches_document(&a)); // existing worker OpenScope exact check refuses A
        let (_, n, count) = db.group_all_step(&scope, after, true).unwrap();
        assert_eq!(n, 128);
        assert_eq!(count, 256);
        while !db.group_capture_step(&mut capture).unwrap().complete {}
        db.group_capture_ready(&capture).unwrap();
        assert_eq!(scope.id, before_scope);
        assert_eq!(capture.id, before_capture);
        // Complete metadata equality includes presentation revisions and widths.
        let registry = b.metadata.registry().unwrap();
        let mut draft = registry.clone();
        draft.fields[1].name = "Changed Artist".into();
        b.metadata =
            settings::MetadataSettings::from_registry(draft.saved_after(&registry).unwrap())
                .unwrap();
        settings::save_settings_owned(&db.paths, &b, db.installation.as_ref().unwrap()).unwrap();
        db.install_field_registry(&b).unwrap();
        assert!(db.check_group_source(&scope.source).is_err());
    }
    #[test]
    fn mirror_m1_readback_distinguishes_exact_candidate_prior_and_other() {
        let (_sandbox, db, _) = super::tests::fixture(1, true);
        let a = Settings::default();
        let prior = settings::serialized_settings(&a).unwrap();
        let mut b = a.clone();
        b.volume_percent = 71;
        assert!(matches!(
            db.field_mirror_outcome(&b, Some(&prior)).unwrap(),
            super::super::fields::MirrorOutcome::ExactPrior
        ));
        settings::save_settings_owned(&db.paths, &b, db.installation.as_ref().unwrap()).unwrap();
        db.install_field_registry(&b).unwrap();
        let mut c = b.clone();
        c.volume_percent = 72;
        // Saved file C does not prevent readback of original committed B.
        settings::save_settings_owned(&db.paths, &c, db.installation.as_ref().unwrap()).unwrap();
        assert!(matches!(
            db.field_mirror_outcome(&b, Some(&prior)).unwrap(),
            super::super::fields::MirrorOutcome::ExactCandidate(_)
        ));
        assert!(matches!(
            db.field_mirror_outcome(&c, Some(&prior)).unwrap(),
            super::super::fields::MirrorOutcome::Other
        ));
    }
}

#[cfg(test)]
mod mirror_m1_track_tests {
    use super::*;
    use crate::settings::{self, MetadataSettings, Settings};
    fn scope(db: &Database) -> super::super::collection_selection::Scope {
        let scope = db
            .begin_selection_scope(crate::collections::selection::Source::Songs(
                Query::for_field("", FieldId::TITLE, Direction::Ascending).unwrap(),
            ))
            .unwrap();
        while !db.step_selection_scope(&scope).unwrap().complete {}
        scope
    }
    fn install(db: &Database, settings: &Settings) {
        settings::save_settings_owned(&db.paths, settings, db.installation.as_ref().unwrap())
            .unwrap();
        db.install_field_registry(settings).unwrap();
    }
    #[test]
    fn mirror_m1_retained_track_scope_capture_and_all_survive_compatible_document() {
        let (_sandbox, db, _) = super::tests::fixture(260, true);
        let scope = scope(&db);
        let original_id = scope.id;
        let original_document = scope.registry_document.clone().unwrap();
        let (mut after, n, count, total) = db.step_selection_all(&scope, 0, true, None).unwrap();
        assert_eq!((n, count, total), (128, 128, 260));
        let capture = db.begin_selection_capture(&scope, None).unwrap();
        assert_eq!(
            db.step_selection_capture(&scope, capture)
                .unwrap()
                .inspected,
            128
        );
        let mut b = Settings::default();
        b.volume_percent = 71;
        install(&db, &b);
        db.check_selection_scope(&scope).unwrap();
        assert!(Arc::ptr_eq(
            &original_document,
            scope.registry_document.as_ref().unwrap()
        ));
        loop {
            let (next, n, count, total) = db
                .step_selection_all(&scope, after, true, Some(capture))
                .unwrap();
            assert!(n <= 128);
            after = next;
            if n < 128 {
                assert_eq!((count, total), (260, 260));
                break;
            }
        }
        while !db.step_selection_capture(&scope, capture).unwrap().complete {}
        db.check_capture_ready(&scope, capture).unwrap();
        assert_eq!(scope.id, original_id);
        assert_eq!(db.selection_progress(scope.id, 0).unwrap().checked, 260);
        assert_eq!(db.selection_progress(capture, 0).unwrap().checked, 128);
        assert_eq!(
            db.selection_page(&scope, capture, None)
                .unwrap()
                .rows()
                .len(),
            128
        );
        let sets: usize = db
            .c()
            .query_row("SELECT count(*) FROM selection_sets", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sets, 2); // original scope and original capture only
        // Current fresh scope mints today's exact B witness, never retained A.
        let fresh = db.begin_selection_scope(scope.source.clone()).unwrap();
        assert_ne!(
            fresh.registry_document.as_deref(),
            Some(original_document.as_ref())
        );
    }
    #[test]
    fn mirror_m1_track_original_rejects_real_mapping_roundtrip_and_library_change() {
        let (_sandbox, db, _) = super::tests::fixture(4, true);
        let original = scope(&db);
        let capture = db
            .begin_selection_capture(&original, Some(crate::query::TrackId::new(1).unwrap()))
            .unwrap();
        let baseline = Settings::default().metadata.registry().unwrap();
        let mut draft = baseline.clone();
        for selectors in &mut draft.fields[1].selectors {
            selectors.clear();
        }
        let changed = draft.saved_after(&baseline).unwrap();
        let mut b = Settings::default();
        b.metadata = MetadataSettings::from_registry(changed.clone()).unwrap();
        install(&db, &b);
        assert!(db.check_selection_scope(&original).is_err());
        assert!(db.check_capture_ready(&original, capture).is_err());
        // A->different->A definitions with later revisions cannot revive A.
        b.metadata =
            MetadataSettings::from_registry(baseline.saved_after(&changed).unwrap()).unwrap();
        install(&db, &b);
        assert!(db.check_selection_scope(&original).is_err());
        assert!(db.check_capture_ready(&original, capture).is_err());
        let fresh = scope(&db);
        db.check_selection_scope(&fresh).unwrap();
        db.c()
            .execute("UPDATE library_state SET revision=revision+1", [])
            .unwrap();
        assert!(db.check_selection_scope(&fresh).is_err());
    }
    #[test]
    fn mirror_m1_track_missing_present_document_witness_is_not_compatible() {
        let sandbox = crate::test_support::Sandbox::new("mirror-m1-track-no-registry");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        crate::database::tests::seed(&db, 1).unwrap();
        let scope = db
            .begin_selection_scope(crate::collections::selection::Source::Songs(
                Query::new("", Direction::Ascending).unwrap(),
            ))
            .unwrap();
        assert!(scope.registry_document.is_none());
        install(&db, &Settings::default());
        assert!(db.check_selection_scope(&scope).is_err());
    }
}
