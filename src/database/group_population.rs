//! Exact durable authorization for bounded group population, on the SQL owner.
//! Receipt/cursor commits with memberships; startup never invents a rebuild.
use super::{
    Database, LibraryError,
    field_groups::{fold_key_into, replace_track_groups},
};
use crate::query::TrackId;
use rusqlite::{OptionalExtension, Transaction, params};
use std::sync::atomic::{AtomicBool, Ordering};
pub(super) const STATE_DDL: &str = "CREATE TABLE field_group_population(singleton INTEGER PRIMARY KEY CHECK(singleton=1),document BLOB NOT NULL CHECK(length(document) BETWEEN 1 AND 65536),algorithm TEXT NOT NULL CHECK(algorithm='unicode16.0.0/default-cf/caseless0.2.2'),after_track INTEGER NOT NULL CHECK(after_track>=0),complete INTEGER NOT NULL CHECK(complete IN (0,1))) STRICT";
/// A newly active field authorizes Unknown population for existing tracks.
/// Unrelated document changes preserve progress and rebind its exact witness.
pub(super) fn admit(
    tx: &Transaction<'_>,
    document: &[u8],
    added: bool,
) -> Result<(), LibraryError> {
    tx.execute("INSERT INTO field_group_population VALUES(1,?1,?2,0,0) ON CONFLICT(singleton) DO UPDATE SET document=excluded.document,after_track=CASE WHEN ?3 THEN 0 ELSE after_track END,complete=CASE WHEN ?3 THEN 0 ELSE complete END",params![document,crate::library_fields::GROUP_ALGORITHM,added])?;
    Ok(())
}
/// Complete replacement and brand-new no-snapshot metadata rows only. Existing
/// Partial/Failed rows retain their last-good selected values AND memberships.
pub(super) fn replace_if_registered(
    tx: &Transaction<'_>,
    track: TrackId,
) -> Result<(), LibraryError> {
    let registered: bool =
        tx.query_row("SELECT EXISTS(SELECT 1 FROM field_registry)", [], |r| {
            r.get(0)
        })?;
    if registered {
        replace_track_groups(tx, track, &AtomicBool::new(false))?;
    }
    Ok(())
}
impl Database {
    #[cfg(test)]
    pub(crate) fn seed_group_metadata_fixture(&self) {
        self.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) SELECT id,1,1,2 FROM tracks",[]).unwrap();
    }

    pub(crate) fn group_population_pending(&self) -> Result<bool, LibraryError> {
        let pending: Option<bool> = self
            .c()
            .query_row(
                "SELECT NOT complete FROM field_group_population WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(pending.unwrap_or(false))
    }
    /// One <=128 physical-track transaction. Source Complete/new-row hooks maintain
    /// changes behind this cursor, so ordinary imports do not invalidate progress.
    pub(crate) fn group_population_step(&self, cancel: &AtomicBool) -> Result<bool, LibraryError> {
        if cancel.load(Ordering::Acquire) {
            return Err(LibraryError::ImportCancelled);
        }
        self.runtime_transaction(|tx|{
   let (mut after,complete,current):(i64,bool,bool)=tx.query_row("SELECT p.after_track,p.complete,p.document=r.document AND p.algorithm=r.group_algorithm FROM field_group_population p JOIN field_registry r ON r.singleton=p.singleton WHERE p.singleton=1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
   if !current { return Err(LibraryError::InvalidSchema); }
   if complete { return Ok(true); }
   let document:Vec<u8>=tx.query_row("SELECT document FROM field_registry WHERE singleton=1",[],|r|r.get(0))?;
   let settings:crate::settings::Settings=serde_json::from_slice(&document).map_err(|_|LibraryError::InvalidSchema)?;
   let registry=settings.metadata.registry()?;
   let mut statement=tx.prepare_cached("SELECT track_id FROM track_metadata WHERE track_id>?1 ORDER BY track_id LIMIT 128")?;
   let mut rows=statement.query([after])?;let mut inspected=0;
   while let Some(row)=rows.next()? {
    if cancel.load(Ordering::Acquire) { return Err(LibraryError::ImportCancelled); }
    after=row.get(0)?;super::fields::configure_track(tx,&registry,TrackId::new(after)?)?;replace_track_groups(tx,TrackId::new(after)?,cancel)?;inspected+=1;
   }
   drop(rows);drop(statement);
   let complete=inspected<128;
   tx.execute("UPDATE field_group_population SET after_track=?1,complete=?2 WHERE singleton=1",params![after,complete])?;
   Ok(complete)
  })
    }
    pub(super) fn validate_group_population(&self) -> Result<(), LibraryError> {
        let state:Option<(i64,bool,bool)>=self.c().query_row("SELECT p.after_track,p.complete,p.document=r.document AND p.algorithm=r.group_algorithm FROM field_group_population p LEFT JOIN field_registry r ON r.singleton=p.singleton WHERE p.singleton=1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        let Some((after, complete, current)) = state else {
            let exists:bool=self.c().query_row("SELECT EXISTS(SELECT 1 FROM field_registry) OR EXISTS(SELECT 1 FROM field_groups) OR EXISTS(SELECT 1 FROM field_group_members)",[],|r|r.get(0))?;
            return if exists {
                Err(LibraryError::InvalidSchema)
            } else {
                Ok(())
            };
        };
        if !current {
            return Err(LibraryError::InvalidSchema);
        }
        if complete {
            self.validate_field_groups()
        } else {
            self.validate_group_prefix(after)
        }
    }
    // All present labels/members/counts are strict even in a pending population.
    // Only coverage beyond the transactionally committed cursor is deferred.
    pub(super) fn validate_group_prefix(&self, after: i64) -> Result<(), LibraryError> {
        let bad:bool=self.c().query_row("SELECT EXISTS(SELECT 1 FROM field_groups g WHERE g.track_count<>(SELECT count(*) FROM field_group_members m WHERE m.group_id=g.id)) OR EXISTS(SELECT 1 FROM field_group_members m JOIN field_groups g ON g.id=m.group_id WHERE m.field<>g.field)",[],|r|r.get(0))?;
        if bad {
            return Err(LibraryError::InvalidSchema);
        }
        let algorithm: Option<String> = self
            .c()
            .query_row(
                "SELECT group_algorithm FROM field_registry WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if algorithm
            .as_deref()
            .is_some_and(|value| value != crate::library_fields::GROUP_ALGORITHM)
        {
            return Err(LibraryError::InvalidSchema);
        }
        let mut statement = self
            .c()
            .prepare("SELECT missing,folded_key,label FROM field_groups")?;
        let mut groups = statement.query([])?;
        let mut folded = Vec::new();
        while let Some(group) = groups.next()? {
            let missing: bool = group.get(0)?;
            let key = group
                .get_ref(1)?
                .as_blob()
                .map_err(|_| LibraryError::InvalidSchema)?;
            let label = group
                .get_ref(2)?
                .as_str()
                .map_err(|_| LibraryError::InvalidSchema)?;
            if missing {
                if !key.is_empty() || !label.is_empty() {
                    return Err(LibraryError::InvalidSchema);
                }
            } else {
                fold_key_into(label, &mut folded).map_err(|_| LibraryError::InvalidSchema)?;
                if folded != key {
                    return Err(LibraryError::InvalidSchema);
                }
            }
        }
        drop(groups);
        drop(statement);
        // Stream joined values from SQLite instead of preparing a lookup and
        // allocating a String for every membership. Unknown still rejects any
        // selected occurrence, including one at a different ordinal.
        let mut statement = self.c().prepare(
            "SELECT m.ordinal,g.missing,g.folded_key,v.text,CASE WHEN g.missing=1 THEN EXISTS(SELECT 1 FROM selected_values a WHERE a.track_id=m.track_id AND a.field=m.field) ELSE 0 END FROM field_group_members m JOIN field_groups g ON g.id=m.group_id LEFT JOIN selected_values v ON v.track_id=m.track_id AND v.field=m.field AND v.ordinal=m.ordinal",
        )?;
        let mut members = statement.query([])?;
        while let Some(member) = members.next()? {
            let ordinal: i64 = member.get(0)?;
            let missing: bool = member.get(1)?;
            if missing {
                let any: bool = member.get(4)?;
                if ordinal != 0 || any {
                    return Err(LibraryError::InvalidSchema);
                }
            } else {
                let text = member.get_ref(3)?.as_str()
                    .map_err(|_| LibraryError::InvalidSchema)?;
                fold_key_into(text, &mut folded).map_err(|_| LibraryError::InvalidSchema)?;
                let key = member.get_ref(2)?.as_blob()
                    .map_err(|_| LibraryError::InvalidSchema)?;
                if folded != key {
                    return Err(LibraryError::InvalidSchema);
                }
            }
        }
        drop(members);
        drop(statement);
        // Prove every selected occurrence has exactly its full-fold group, and
        // each active empty field has Unknown. Fold collisions may share the
        // membership of an earlier occurrence, never duplicate track counts.
        let mut statement = self
            .c()
            .prepare("SELECT track_id,field,text FROM selected_values WHERE track_id<=?1")?;
        let mut values = statement.query([after])?;
        // Keep this lookup prepared for the whole scan, rather than compile it
        // once per selected occurrence. Only one bounded folded key is retained.
        let mut membership = self.c().prepare("SELECT EXISTS(SELECT 1 FROM field_group_members m JOIN field_groups g ON g.id=m.group_id WHERE m.track_id=?1 AND m.field=?2 AND g.missing=0 AND g.folded_key=?3)")?;
        while let Some(value) = values.next()? {
            fold_key_into(
                value
                    .get_ref(2)?
                    .as_str()
                    .map_err(|_| LibraryError::InvalidSchema)?,
                &mut folded,
            )
            .map_err(|_| LibraryError::InvalidSchema)?;
            let present:bool=membership.query_row(params![value.get::<_,i64>(0)?,value.get_ref(1)?.as_str().map_err(|_|LibraryError::InvalidSchema)?,folded],|r|r.get(0))?;
            membership.clear_bindings();
            if !present {
                return Err(LibraryError::InvalidSchema);
            }
        }
        drop(values);
        drop(statement);
        let missing:bool=self.c().query_row("SELECT EXISTS(SELECT 1 FROM track_metadata t CROSS JOIN field_definitions d WHERE t.track_id<=?1 AND d.active=1 AND NOT EXISTS(SELECT 1 FROM selected_values v WHERE v.track_id=t.track_id AND v.field=d.field) AND NOT EXISTS(SELECT 1 FROM field_group_members m JOIN field_groups g ON g.id=m.group_id WHERE m.track_id=t.track_id AND m.field=d.field AND g.missing=1))",[after],|r|r.get(0))?;
        if missing {
            return Err(LibraryError::InvalidSchema);
        }
        Ok(())
    }
}
#[cfg(test)]
#[path = "../../dev/tests/field_group_population.rs"]
mod tests;
