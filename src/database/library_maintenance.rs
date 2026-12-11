//! One SQL desired state and one retained cohort. No filesystem work on startup.
use super::*;
use crate::application::library_maintenance::*;
use crate::library_fields::{
    FieldId, FieldRegistry,
    snapshot::{ExtractionBasis, FieldState},
};

#[cfg(test)]
#[path = "../../dev/tests/database_maintenance_statements.rs"]
mod statement_tests;

#[cfg(test)]
#[path = "../../dev/tests/library_retry_presentation.rs"]
mod retry_presentation_tests;

pub(super) const STATE_DDL: &str = "CREATE TABLE library_maintenance(singleton INTEGER PRIMARY KEY CHECK(singleton=1),desired_generation INTEGER NOT NULL CHECK(desired_generation>0),next_operation INTEGER NOT NULL CHECK(next_operation>=0),operation_id INTEGER CHECK(operation_id>0),epoch INTEGER CHECK(epoch>0),status INTEGER NOT NULL CHECK(status BETWEEN 0 AND 4),force INTEGER NOT NULL CHECK(force IN (0,1)),capture BLOB CHECK(length(capture) BETWEEN 1 AND 65536),registration_ceiling INTEGER NOT NULL CHECK(registration_ceiling>=0),retained_force INTEGER NOT NULL CHECK(retained_force IN (0,1)),CHECK((operation_id IS NULL)=(capture IS NULL)),CHECK((epoch IS NULL)=(capture IS NULL))) STRICT";
pub(super) const DESIRED_DDL: &str = "CREATE TABLE maintenance_desired_fields(field TEXT PRIMARY KEY,document BLOB NOT NULL CHECK(length(document) BETWEEN 1 AND 65536)) STRICT";
pub(super) const PENDING_ROOTS_DDL: &str = "CREATE TABLE maintenance_pending_roots(source_id INTEGER PRIMARY KEY REFERENCES sources(id) ON DELETE CASCADE,generation INTEGER NOT NULL CHECK(generation>0)) STRICT";
pub(super) const ROOTS_DDL: &str = "CREATE TABLE maintenance_roots(source_id INTEGER PRIMARY KEY REFERENCES sources(id) ON DELETE CASCADE,generation INTEGER NOT NULL CHECK(generation>0),completed INTEGER NOT NULL CHECK(completed IN (0,1)),in_cohort INTEGER NOT NULL CHECK(in_cohort IN (0,1)),active_member INTEGER NOT NULL CHECK(active_member IN (0,1))) STRICT";
pub(super) const COHORT_DDL: &str =
    "CREATE TABLE maintenance_cohort_fields(field TEXT PRIMARY KEY) STRICT";
pub(super) const OBJECTS_DDL: &str = "CREATE TABLE maintenance_objects(track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,force_done INTEGER NOT NULL DEFAULT 0 CHECK(force_done IN (0,1)),completed INTEGER NOT NULL DEFAULT 0 CHECK(completed IN (0,1)),in_cohort INTEGER NOT NULL DEFAULT 1 CHECK(in_cohort IN (0,1)),active_member INTEGER NOT NULL DEFAULT 1 CHECK(active_member IN (0,1))) STRICT";

pub(super) fn admit(
    tx: &rusqlite::Transaction<'_>,
    registry: &FieldRegistry,
) -> Result<(), LibraryError> {
    tx.execute("INSERT INTO library_maintenance VALUES(1,1,0,NULL,NULL,1,0,NULL,0,0) ON CONFLICT(singleton) DO UPDATE SET desired_generation=desired_generation+1", [])?;
    let retaining: bool = tx.query_row(
        "SELECT capture IS NOT NULL FROM library_maintenance WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    if retaining {
        retain_matching_bases(tx, &capture(tx)?.registry, registry)?;
    }
    tx.execute("DELETE FROM maintenance_desired_fields", [])?;
    let mut insert = tx.prepare("INSERT INTO maintenance_desired_fields VALUES(?1,?2)")?;
    for f in &registry.fields {
        let basis = ExtractionBasis::capture(registry, f.id)?;
        let document = serde_json::to_vec(&basis).map_err(|_| LibraryError::InvalidImport)?;
        insert.execute(params![f.id.storage_key(), document])?;
    }
    Ok(())
}

fn retain_matching_bases(
    tx: &rusqlite::Transaction<'_>,
    captured: &FieldRegistry,
    desired: &FieldRegistry,
) -> Result<(), LibraryError> {
    // The live job still owns its original scope. Only future retries drop
    // superseded bases, whose current definitions remain independently pending.
    let mut superseded = Vec::new();
    for field in &captured.fields {
        if desired.field(field.id).is_none()
            || ExtractionBasis::capture(captured, field.id)?
                != ExtractionBasis::capture(desired, field.id)?
        {
            superseded.push(field.id);
        }
    }
    // Earlier captures could already have been overwritten by Apply pending.
    // A field absent from that capture cannot gain retained retry authority.
    superseded.extend(
        desired
            .fields
            .iter()
            .filter_map(|f| captured.field(f.id).is_none().then_some(f.id)),
    );
    if !superseded.is_empty() {
        let mut remove = tx.prepare("DELETE FROM maintenance_cohort_fields WHERE field=?1")?;
        for id in superseded {
            remove.execute([id.storage_key()])?;
        }
    }
    Ok(())
}
/// An incomplete explicit source operation is independently actionable. Merely
/// listing/refreshing source status does not invent a new registration mutation.
pub(super) fn root_outcome(
    tx: &rusqlite::Transaction<'_>,
    id: i64,
    generation: i64,
    complete: bool,
) -> Result<(), LibraryError> {
    if complete {
        tx.execute(
            "DELETE FROM maintenance_pending_roots WHERE source_id=?1 AND generation<=?2",
            params![id, generation],
        )?;
        tx.execute(
            "UPDATE maintenance_roots SET completed=1 WHERE source_id=?1",
            [id],
        )?;
    } else {
        tx.execute(
            "UPDATE library_maintenance SET desired_generation=desired_generation+1",
            [],
        )?;
        tx.execute("INSERT INTO maintenance_pending_roots VALUES(?1,?2) ON CONFLICT(source_id) DO UPDATE SET generation=excluded.generation", params![id,generation])?;
    }
    Ok(())
}
fn saved(c: &Connection) -> Result<FieldRegistry, LibraryError> {
    let document: Vec<u8> = c.query_row(
        "SELECT document FROM field_registry WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    let settings: crate::settings::Settings =
        serde_json::from_slice(&document).map_err(|_| LibraryError::InvalidSchema)?;
    settings.metadata.registry().map_err(Into::into)
}
pub(super) fn capture(c: &Connection) -> Result<CapturedRead, LibraryError> {
    let (operation_id, work_epoch, force, raw, registration_ceiling): (u64,u64,bool,Vec<u8>,i64) = c.query_row("SELECT operation_id,epoch,force,capture,registration_ceiling FROM library_maintenance WHERE singleton=1 AND capture IS NOT NULL", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
    let registry: FieldRegistry =
        serde_json::from_slice(&raw).map_err(|_| LibraryError::InvalidSchema)?;
    if registry.normalized()? != registry
        || serde_json::to_vec(&registry).map_err(|_| LibraryError::InvalidSchema)? != raw
    {
        return Err(LibraryError::InvalidSchema);
    }
    Ok(CapturedRead {
        operation_id,
        work_epoch,
        fields: registry.fields.iter().map(|f| f.id).collect(),
        registry,
        force,
        registration_ceiling,
    })
}
impl Database {
    pub(crate) fn maintenance_capture(
        &self,
        intent: LibraryReadIntent,
    ) -> Result<CapturedRead, LibraryError> {
        self.runtime_transaction(|tx| {
            let (generation,next,status,epoch): (u64,u64,u8,Option<u64>) = tx.query_row("SELECT desired_generation,next_operation,status,epoch FROM library_maintenance WHERE singleton=1", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
            if status == 0 { return Err(LibraryError::InvalidImport); }
            let registry = saved(tx)?;
            let retry = matches!(intent, LibraryReadIntent::RetryRemaining(..));
            let retaining = epoch.is_some() && matches!(status,2..=4);
            match intent {
                LibraryReadIntent::ApplyPending(t) if t.0 == generation => {},
                LibraryReadIntent::ForceAll(t) if t.0 == generation => {},
                LibraryReadIntent::RetryRemaining(t,s) if s.0 == generation && Some(t.0) == epoch && retaining => {},
                _ => return Err(LibraryError::InvalidImport),
            }
            let operation = next.checked_add(1).filter(|n| *n <= i64::MAX as u64).ok_or(LibraryError::InvalidImport)?;
            let ceiling: i64 = tx.query_row("SELECT coalesce(max(id),0) FROM sources", [], |r| r.get(0))?;
            let preserve = retry || retaining && matches!(intent,LibraryReadIntent::ApplyPending(_));
            let retained_force = if preserve {tx.query_row("SELECT retained_force FROM library_maintenance",[],|r|r.get::<_,bool>(0))?} else {matches!(intent,LibraryReadIntent::ForceAll(_))};
            let force = matches!(intent,LibraryReadIntent::ForceAll(_)) || retry && retained_force;
            if !preserve {
                tx.execute("DELETE FROM maintenance_roots", [])?;
                tx.execute("DELETE FROM maintenance_objects", [])?;
                tx.execute("DELETE FROM maintenance_cohort_fields",[])?;
                {
                    let mut insert = tx.prepare("INSERT INTO maintenance_cohort_fields VALUES(?1)")?;
                    for f in &registry.fields {insert.execute([f.id.storage_key()])?;}
                }
                if force {
                    tx.execute("INSERT INTO maintenance_roots SELECT id,active_generation,0,1,1 FROM sources WHERE id<=?1", [ceiling])?;
                } else {
                    tx.execute("INSERT INTO maintenance_roots SELECT source_id,generation,0,1,1 FROM maintenance_pending_roots WHERE source_id<=?1", [ceiling])?;
                }
                tx.execute("INSERT INTO maintenance_objects(track_id) SELECT id FROM tracks WHERE EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id)", [])?;
            } else if retry {
                tx.execute("UPDATE maintenance_roots SET active_member=in_cohort",[])?;
                tx.execute("UPDATE maintenance_objects SET active_member=in_cohort,completed=0",[])?;
            } else {
                tx.execute("UPDATE maintenance_roots SET active_member=0",[])?;
                tx.execute("UPDATE maintenance_objects SET active_member=0",[])?;
                tx.execute("INSERT INTO maintenance_roots SELECT source_id,generation,0,0,1 FROM maintenance_pending_roots WHERE source_id<=?1 ON CONFLICT(source_id) DO UPDATE SET active_member=1,generation=excluded.generation,completed=0",[ceiling])?;
                tx.execute("INSERT INTO maintenance_objects(track_id,in_cohort,active_member) SELECT id,0,1 FROM tracks WHERE EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id) ON CONFLICT(track_id) DO UPDATE SET active_member=1,completed=0",[])?;
            }
            let document = serde_json::to_vec(&registry).map_err(|_| LibraryError::InvalidImport)?;
            let registration_ceiling = if preserve {
                let retained = capture(tx)?;
                retain_matching_bases(tx, &retained.registry, &registry)?;
                retained.registration_ceiling.max(ceiling)
            } else {ceiling};
            tx.execute("UPDATE library_maintenance SET next_operation=?1,operation_id=?1,epoch=?2,status=0,force=?3,capture=?4,registration_ceiling=?5,retained_force=?6 WHERE singleton=1", params![operation,if preserve {epoch.unwrap()} else {operation},force,document,registration_ceiling,retained_force])?;
            let mut captured = capture(tx)?;
            if retry {
                let mut retained = Vec::with_capacity(captured.fields.len());
                let mut member = tx.prepare("SELECT EXISTS(SELECT 1 FROM maintenance_cohort_fields WHERE field=?1)")?;
                for id in &captured.fields {
                    if member.query_row([id.storage_key()],|r|r.get::<_,bool>(0))? {
                        retained.push(*id);
                    }
                }
                captured.fields = retained;
            }
            Ok(captured)
        })
    }
    pub(crate) fn maintenance_root(
        &self,
        operation: u64,
        after: i64,
    ) -> Result<Option<(i64, crate::worker::SourceKind, Vec<u8>)>, LibraryError> {
        self.maintenance_check(operation)?;
        self.c().query_row("SELECT s.id,s.kind,s.original_path FROM maintenance_roots r JOIN sources s ON s.id=r.source_id WHERE r.completed=0 AND r.active_member=1 AND s.id>?1 ORDER BY s.id LIMIT 1", [after], |r| Ok((r.get(0)?,r.get::<_,i64>(1)?,r.get::<_,Vec<u8>>(2)?))).optional()?.map(|(id,kind,path)| { super::import::validate_path(&path,&path)?; Ok((id,match kind {0=>crate::worker::SourceKind::Folder,1=>crate::worker::SourceKind::File,_=>return Err(LibraryError::InvalidSchema)},path)) }).transpose()
    }
    pub(crate) fn maintenance_check(&self, operation: u64) -> Result<(), LibraryError> {
        // Reuse SQL, never its result: every target rechecks the current owner.
        // The bounded connection cache receives only the reset, unbound statement.
        if self.c().prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM library_maintenance WHERE operation_id=?1 AND status=0)",
        )?.query_row(
            [operation],
            |r| r.get::<_, bool>(0),
        )? {
            Ok(())
        } else {
            Err(LibraryError::InvalidImport)
        }
    }
    pub(crate) fn maintenance_scope(&self, operation: u64) -> Result<CapturedRead, LibraryError> {
        self.maintenance_check(operation)?;
        self.runtime_transaction(|tx| {
            tx.execute("INSERT INTO maintenance_objects(track_id,in_cohort,active_member) SELECT sm.track_id,max(r.in_cohort),1 FROM source_memberships sm JOIN maintenance_roots r ON r.source_id=sm.source_id WHERE r.active_member=1 GROUP BY sm.track_id ON CONFLICT(track_id) DO UPDATE SET active_member=1,in_cohort=max(in_cohort,excluded.in_cohort)", [])?;
            capture(tx)
        })
    }
    #[cfg(test)]
    pub(crate) fn maintenance_fields(
        &self,
        operation: u64,
        track: TrackId,
    ) -> Result<Vec<FieldId>, LibraryError> {
        self.maintenance_check(operation)?;
        let captured = capture(self.c())?;
        self.maintenance_fields_captured(&captured, track, &captured.fields)
    }
    /// The SQL owner cannot replace the capture during this synchronous call.
    /// Validate the requested order once, then inspect only those read bases.
    fn maintenance_fields_captured(
        &self,
        captured: &CapturedRead,
        track: TrackId,
        scope: &[FieldId],
    ) -> Result<Vec<FieldId>, LibraryError> {
        let mut previous = None;
        for id in scope {
            let index = captured.registry.fields.iter().position(|f| f.id == *id)
                .ok_or(LibraryError::InvalidImport)?;
            if previous.is_some_and(|prior| index <= prior) {
                return Err(LibraryError::InvalidImport);
            }
            previous = Some(index);
        }
        let dynamic: bool = self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM field_snapshots WHERE track_id=?1)",
            [track.get()],
            |r| r.get(0),
        )?;
        let set = if dynamic {
            super::fields::stored::read(self.c(), track)?
        } else {
            Default::default()
        };
        let (key, bytes, mtime): (Vec<u8>, Option<u64>, Option<i64>) = self.c().query_row(
            "SELECT path_key,file_bytes,modified_ns FROM tracks WHERE id=?1",
            [track.get()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let mut fields = Vec::new();
        for &id in scope {
            let basis = ExtractionBasis::capture(&captured.registry, id)?;
            let matching = set.fields.iter().any(|f| {
                f.basis == basis
                    && (f.state == FieldState::ConfiguredEmpty
                        || f.receipt.as_ref().is_some_and(|r| {
                            (!captured.force || r.work_epoch == captured.work_epoch)
                                && r.object_key == key
                                && Some(r.file_bytes) == bytes
                                && Some(r.modified_ns) == mtime
                        }))
            });
            if !matching {
                fields.push(id);
            }
        }
        Ok(fields)
    }
    /// The original importer owns the captured read scope. The durable capture
    /// remains a complete valid registry, including roles outside a retry cohort.
    pub(crate) fn maintenance_fields_scoped(
        &self,
        operation: u64,
        track: TrackId,
        scope: &[FieldId],
    ) -> Result<Vec<FieldId>, LibraryError> {
        self.maintenance_check(operation)?;
        let captured = capture(self.c())?;
        self.maintenance_fields_captured(&captured, track, scope)
    }
    pub(crate) fn maintenance_finish(
        &self,
        operation: u64,
        cancelled: bool,
    ) -> Result<(), LibraryError> {
        self.runtime_transaction(|tx| {
            let pending = remaining(tx)?;
            let active_remaining:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM maintenance_objects WHERE active_member=1 AND completed=0) OR EXISTS(SELECT 1 FROM maintenance_roots WHERE active_member=1 AND completed=0)",[],|r|r.get(0))?;
            tx.execute("UPDATE library_maintenance SET status=?2 WHERE operation_id=?1 AND status=0", params![operation,if cancelled {2} else if pending == (0,0) && !active_remaining {1} else {3}])?;
            let complete:bool=tx.query_row("SELECT status=1 FROM library_maintenance WHERE operation_id=?1",[operation],|r|r.get(0))?;
            if complete {
                tx.execute("DELETE FROM maintenance_roots",[])?;tx.execute("DELETE FROM maintenance_objects",[])?;tx.execute("DELETE FROM maintenance_cohort_fields",[])?;
                tx.execute("UPDATE library_maintenance SET operation_id=NULL,epoch=NULL,capture=NULL,force=0,retained_force=0 WHERE singleton=1",[])?;
            }
            tx.execute("UPDATE field_group_population SET after_track=0,complete=0",[])?;
            Ok(())
        })
    }
    pub(crate) fn maintenance_view(&self) -> Result<LibraryReadView, LibraryError> {
        let state:Option<(u64,Option<u64>,Option<u64>,u8)> = self.c().query_row("SELECT desired_generation,operation_id,epoch,status FROM library_maintenance WHERE singleton=1", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
        let Some((generation, operation, epoch, status)) = state else {
            return Ok(LibraryReadView::default());
        };
        let (roots, objects) = if status == 0 {
            (self.c().query_row("SELECT count(*) FROM maintenance_roots WHERE active_member=1 AND completed=0",[],|r|r.get(0))?,self.c().query_row("SELECT count(*) FROM maintenance_objects WHERE active_member=1 AND completed=0",[],|r|r.get(0))?)
        } else {
            remaining(self.c())?
        };
        let pending_fields: Option<u64> = if status == 0 {
            None
        } else {
            Some(self.c().query_row("SELECT count(*) FROM tracks t CROSS JOIN maintenance_desired_fields d WHERE EXISTS(SELECT 1 FROM source_memberships sm WHERE sm.track_id=t.id) AND NOT EXISTS(SELECT 1 FROM field_snapshot_fields f JOIN field_read_bases b ON b.id=f.basis_id LEFT JOIN field_read_receipts r ON r.id=f.receipt_id WHERE f.track_id=t.id AND f.field=d.field AND b.document=d.document AND (f.state=1 OR (r.object_key=t.path_key AND r.file_bytes=t.file_bytes AND r.modified_ns=t.modified_ns)))", [], |r| r.get(0))?)
        };
        let committed: u64 = self.c().query_row(
            "SELECT count(*) FROM maintenance_objects WHERE force_done=1",
            [],
            |r| r.get(0),
        )?;
        let pending_roots: u64 =
            self.c()
                .query_row("SELECT count(*) FROM maintenance_pending_roots", [], |r| {
                    r.get(0)
                })?;
        Ok(LibraryReadView {
            saved_token: SavedRegistryToken(generation),
            pending_token: PendingToken(generation),
            retained_work_token: if matches!(status, 2..=4) && (roots > 0 || objects > 0) {
                epoch.map(RetainedWorkToken)
            } else {
                None
            },
            active_id: if status == 0 { operation } else { None },
            phase: match status {
                0 => LibraryReadPhase::Reading,
                1 => LibraryReadPhase::Complete,
                _ => LibraryReadPhase::Interrupted,
            },
            pending_fields,
            pending_roots,
            remaining_roots: roots,
            remaining_objects: objects,
            committed_progress: committed,
            error: None,
            terminal_failure: None,
            retired: status != 0,
        })
    }
    pub(super) fn validate_library_maintenance(&self) -> Result<(), LibraryError> {
        let exists: bool = self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM library_maintenance)",
            [],
            |r| r.get(0),
        )?;
        if !exists {
            let other:bool=self.c().query_row("SELECT EXISTS(SELECT 1 FROM field_registry) OR EXISTS(SELECT 1 FROM maintenance_desired_fields) OR EXISTS(SELECT 1 FROM maintenance_roots) OR EXISTS(SELECT 1 FROM maintenance_objects) OR EXISTS(SELECT 1 FROM maintenance_cohort_fields)",[],|r|r.get(0))?;
            return if other {
                Err(LibraryError::InvalidSchema)
            } else {
                Ok(())
            };
        }
        let registry = saved(self.c())?;
        let mut s = self
            .c()
            .prepare("SELECT field,document FROM maintenance_desired_fields")?;
        let mut rows = s.query([])?;
        let mut count = 0;
        while let Some(r) = rows.next()? {
            count += 1;
            let key: String = r.get(0)?;
            let raw: Vec<u8> = r.get(1)?;
            let id = registry
                .fields
                .iter()
                .find(|f| f.id.storage_key() == key)
                .ok_or(LibraryError::InvalidSchema)?
                .id;
            if serde_json::to_vec(&ExtractionBasis::capture(&registry, id)?)
                .map_err(|_| LibraryError::InvalidSchema)?
                != raw
            {
                return Err(LibraryError::InvalidSchema);
            }
        }
        if count != registry.fields.len() {
            return Err(LibraryError::InvalidSchema);
        }
        let has: bool = self.c().query_row(
            "SELECT capture IS NOT NULL FROM library_maintenance",
            [],
            |r| r.get(0),
        )?;
        if has {
            let captured = capture(self.c())?;
            let (next, retained_force): (u64, bool) = self.c().query_row(
                "SELECT next_operation,retained_force FROM library_maintenance",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if captured.work_epoch > captured.operation_id
                || captured.operation_id > next
                || captured.force && !retained_force
                || captured.registry.next_custom_id > registry.next_custom_id
                || captured.registry.presentation_revision > registry.presentation_revision
                || captured.registry.extraction_revision > registry.extraction_revision
            {
                return Err(LibraryError::InvalidSchema);
            }
        } else {
            let invalid:bool=self.c().query_row("SELECT EXISTS(SELECT 1 FROM library_maintenance WHERE status<>1 OR force<>0 OR retained_force<>0) OR EXISTS(SELECT 1 FROM maintenance_roots) OR EXISTS(SELECT 1 FROM maintenance_objects) OR EXISTS(SELECT 1 FROM maintenance_cohort_fields)",[],|r|r.get(0))?;
            if invalid {
                return Err(LibraryError::InvalidSchema);
            }
        }
        let invalid_roots:bool=self.c().query_row("SELECT EXISTS(SELECT 1 FROM maintenance_roots r JOIN sources s ON s.id=r.source_id WHERE r.generation>s.active_generation) OR EXISTS(SELECT 1 FROM maintenance_pending_roots p JOIN sources s ON s.id=p.source_id WHERE p.generation>s.active_generation)",[],|r|r.get(0))?;
        if invalid_roots {
            return Err(LibraryError::InvalidSchema);
        }
        let mut s = self
            .c()
            .prepare("SELECT field FROM maintenance_cohort_fields LIMIT 34")?;
        let mut rows = s.query([])?;
        let mut count = 0;
        while let Some(r) = rows.next()? {
            count += 1;
            let key: String = r.get(0)?;
            let id = if let Some(id) = FieldId::INITIAL_FIELDS
                .into_iter()
                .find(|id| id.storage_key() == key)
            {
                id
            } else {
                FieldId::new(
                    key.strip_prefix("custom_")
                        .and_then(|s| s.parse().ok())
                        .ok_or(LibraryError::InvalidSchema)?,
                )
                .map_err(|_| LibraryError::InvalidSchema)?
            };
            if id.storage_key() != key
                || id.get() >= registry.next_custom_id
                || count > crate::library_fields::MAX_FIELDS
            {
                return Err(LibraryError::InvalidSchema);
            }
        }
        // A later settings edit can supersede every retained field. Any
        // unfinished root reconciliation remains independently retryable.
        Ok(())
    }
}
fn remaining(c: &Connection) -> Result<(u64, u64), LibraryError> {
    let roots = c.query_row(
        "SELECT count(*) FROM maintenance_roots WHERE in_cohort=1 AND completed=0",
        [],
        |r| r.get(0),
    )?;
    let objects=c.query_row("SELECT count(*) FROM maintenance_objects o JOIN tracks t ON t.id=o.track_id WHERE o.in_cohort=1 AND EXISTS(SELECT 1 FROM maintenance_cohort_fields cf JOIN maintenance_desired_fields d ON d.field=cf.field WHERE NOT EXISTS(SELECT 1 FROM field_snapshot_fields f JOIN field_read_bases b ON b.id=f.basis_id LEFT JOIN field_read_receipts r ON r.id=f.receipt_id JOIN library_maintenance m ON m.singleton=1 WHERE f.track_id=t.id AND f.field=d.field AND b.document=d.document AND (f.state=1 OR (r.object_key=t.path_key AND r.file_bytes=t.file_bytes AND r.modified_ns=t.modified_ns AND (m.retained_force=0 OR r.work_epoch=m.epoch)))))",[],|r|r.get(0))?;
    Ok((roots, objects))
}
/// Called in the successful snapshot's transaction, including ordinary imports.
pub(super) fn object_published(
    tx: &rusqlite::Transaction<'_>,
    track: TrackId,
) -> Result<(), LibraryError> {
    tx.execute("UPDATE maintenance_objects SET force_done=1,completed=1 WHERE track_id=?1 AND EXISTS(SELECT 1 FROM library_maintenance WHERE status=0)",[track.get()])?;
    Ok(())
}

impl Database {
    pub(crate) fn maintenance_skip(
        &self,
        operation: u64,
        track: TrackId,
        job: u64,
        mapping: u64,
    ) -> Result<(), LibraryError> {
        self.maintenance_check(operation)?;
        if capture(self.c())?.registry.extraction_revision != mapping {
            return Err(LibraryError::InvalidImport);
        }
        self.runtime_transaction(|tx| {
            let changed = tx.execute(
                "UPDATE maintenance_objects SET completed=1 WHERE track_id=?1 AND active_member=1",
                [track.get()],
            )?;
            if changed != 1 {
                return Err(LibraryError::InvalidImport);
            }
            super::metadata::advance_maintenance_prefix(tx, job, mapping)?;
            Ok(())
        })
    }
}

impl Database {
    pub(crate) fn maintenance_configure(
        &self,
        operation: u64,
        track: TrackId,
        scope: &[FieldId],
        job: u64,
        mapping_revision: u64,
    ) -> Result<(), LibraryError> {
        self.maintenance_check(operation)?;
        let captured = capture(self.c())?;
        if captured.registry.extraction_revision != mapping_revision {
            return Err(LibraryError::InvalidImport);
        }
        let fields = self.maintenance_fields_captured(&captured, track, scope)?;
        let mut selected = Vec::with_capacity(fields.len());
        for field in fields {
            if !ExtractionBasis::capture(&captured.registry, field)?.configured_empty() {
                return Err(LibraryError::InvalidImport);
            }
            selected.push(crate::library_fields::SelectedField {
                id: field,
                values: Vec::new(),
            });
        }
        let snapshot = crate::library_fields::FieldSnapshot {
            mapping: captured.registry,
            adapter: "configuration-only".into(),
            fields: selected,
        };
        let mapping =
            serde_json::to_vec(&snapshot.mapping).map_err(|_| LibraryError::InvalidImport)?;
        self.runtime_transaction(|tx| {
            super::fields::replace_snapshot(tx, track, &snapshot, &mapping)?;
            let revision = super::import::bump_revision(tx)?;
            tx.execute(
                "UPDATE track_metadata SET revision=?2 WHERE track_id=?1",
                params![track.get(), revision],
            )?;
            let changed = tx.execute(
                "UPDATE maintenance_objects SET completed=1 WHERE track_id=?1 AND active_member=1",
                [track.get()],
            )?;
            if changed != 1 {
                return Err(LibraryError::InvalidImport);
            }
            super::metadata::advance_maintenance_prefix(tx, job, mapping_revision)?;
            Ok(())
        })
    }

    #[cfg(test)]
    pub(crate) fn maintenance_refuse_commit_for_test(&self, refuse: bool) {
        if refuse {
            self.c().commit_hook(Some(|| true));
        } else {
            self.c().commit_hook(None::<fn() -> bool>);
        }
    }
}
