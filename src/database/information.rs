//! Read-only summary and exact selected-value category resolution on SQL owner.
use super::{Database, LibraryError};
use crate::{
    library_fields::{FieldId, information::*},
    query::{GroupId, TrackId},
};
use rusqlite::{OptionalExtension, params};
#[cfg(test)]
#[path = "../../dev/tests/information_numeric_sql.rs"]
mod numeric_sql_fixture;
impl Database {
    pub(crate) fn information_source_current(
        &self,
        track: TrackId,
        target: Option<&crate::metadata::artwork::DisplayTarget>,
    ) -> Result<bool, LibraryError> {
        let Some(target) = target else {
            return Ok(true);
        };
        if target.track != track {
            return Ok(false);
        }
        self.c().query_row("SELECT EXISTS(SELECT 1 FROM tracks t WHERE t.id=?1 AND t.missing=0 AND t.path_key=?2 AND t.file_bytes=?3 AND t.modified_ns=?4 AND EXISTS(SELECT 1 FROM source_memberships s WHERE s.track_id=t.id))",params![track.get(),target.source.object_key,target.source.size,target.source.mtime_ns],|r|r.get(0)).map_err(Into::into)
    }

    pub(crate) fn information(
        &self,
        track: TrackId,
        admission: Lease,
    ) -> Result<Information, LibraryError> {
        let registry = self.active_field_registry()?;
        let roles = registry.information_roles();
        let revision = self.c().query_row("SELECT coalesce(m.revision,0) FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id WHERE t.id=?1 AND t.missing=0 AND EXISTS(SELECT 1 FROM source_memberships s WHERE s.track_id=t.id)", [track.get()], |r| r.get(0))?;
        let source = self.c().query_row(
            "SELECT path_key,file_bytes,modified_ns FROM tracks WHERE id=?1",
            [track.get()],
            |r| {
                Ok(crate::metadata::artwork::SourceObservation {
                    object_key: r.get(0)?,
                    size: r.get(1)?,
                    mtime_ns: r.get(2)?,
                })
            },
        )?;
        let mut result = Information {
            source,
            admission,
            track,
            revision,
            database: self.revision()?,
            roles,
            values: Vec::with_capacity(128),
        };
        let mut statement = self.c().prepare("SELECT d.stable_id,v.ordinal,v.text FROM selected_values v JOIN field_definitions d ON d.field=v.field AND d.active=1 WHERE v.track_id=?1 ORDER BY v.value_index LIMIT 129")?;
        let mut rows = statement.query([track.get()])?;
        let mut inspected = 0;
        while let Some(row) = rows.next()? {
            inspected += 1;
            if inspected > 128 {
                return Err(LibraryError::InvalidSchema);
            }
            let field = FieldId::new(row.get(0)?)?;
            if !roles.fields.contains(&Some(field)) && registry.roles.artist != Some(field) {
                continue;
            }
            let raw = row
                .get_ref(2)?
                .as_str()
                .map_err(|_| LibraryError::InvalidSchema)?;
            result.values.push(Value::project(field, row.get(1)?, raw));
        }
        let retained = std::mem::size_of::<Information>()
            + result.source.object_key.capacity()
            + result.values.capacity() * std::mem::size_of::<Value>()
            + result
                .values
                .iter()
                .map(|v| v.text.capacity())
                .sum::<usize>();
        if retained > MAX_INFORMATION_BYTES {
            return Err(LibraryError::InvalidSchema);
        }
        Ok(result)
    }
    pub(crate) fn selected_value_group(
        &self,
        track: TrackId,
        field: FieldId,
        ordinal: u32,
        database: u64,
    ) -> Result<Option<GroupId>, LibraryError> {
        if self.revision()? != database || ordinal >= 128 || self.group_population_pending()? {
            return Err(crate::collections::CollectionError::Stale.into());
        }
        let registry = self.active_field_registry()?;
        if field == FieldId::TITLE || !registry.field(field).is_some_and(|f| f.sidebar) {
            return Err(crate::collections::CollectionError::Stale.into());
        }
        let key = {
            let mut statement = self.c().prepare_cached("SELECT v.text FROM selected_values v JOIN tracks t ON t.id=v.track_id WHERE v.track_id=?1 AND v.field=?2 AND v.ordinal=?3 AND t.missing=0 AND EXISTS(SELECT 1 FROM source_memberships s WHERE s.track_id=t.id)")?;
            let mut rows = statement.query(params![track.get(), field.storage_key(), ordinal])?;
            let Some(row) = rows.next()? else {
                return Ok(None);
            };
            // Fold the complete SQLite value while its row is alive. Keep only
            // the bounded key across statements, with no second full-text copy.
            let text = row
                .get_ref(0)?
                .as_str()
                .map_err(|_| LibraryError::InvalidSchema)?;
            super::field_groups::fold_key(text)?
        };
        let id:Option<i64> = self.c().prepare_cached("SELECT g.id FROM field_groups g JOIN field_group_members m ON m.group_id=g.id AND m.track_id=?1 WHERE g.field=?2 AND g.missing=0 AND g.folded_key=?3 AND g.track_count>0")?.query_row(params![track.get(),field.storage_key(),key],|r|r.get(0)).optional()?;
        id.map(GroupId::new).transpose().map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{settings::Settings, test_support::Sandbox};
    use std::sync::atomic::AtomicBool;
    #[test]
    fn information_review_historical_snapshot_bytes_survive_current_settings_and_sql_mirror_save() {
        use crate::library_fields::{FieldRegistry, FieldSnapshot, SelectedField};
        let sandbox = Sandbox::new("information-legacy-snapshot");
        let old = Settings::default();
        let active=old.metadata.registry().unwrap();
        let mut registry = FieldRegistry::default();
        registry.roles.information = None;
        crate::settings::save_settings(&sandbox.paths, &old).unwrap();
        let original = std::fs::read(sandbox.paths.settings_path()).unwrap();
        let db = Database::open(sandbox.paths.clone()).unwrap();
        db.install_field_registry(&old).unwrap();
        assert_eq!(
            std::fs::read(sandbox.paths.settings_path()).unwrap(),
            original
        );
        super::super::tests::seed(&db, 1).unwrap();
        db.c()
            .execute("UPDATE tracks SET file_bytes=1,modified_ns=1", [])
            .unwrap();
        db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) VALUES(1,1,1,2)",[]).unwrap();
        let track = TrackId::new(1).unwrap();
        let target = db
            .c()
            .query_row(
                "SELECT path_key,file_bytes,modified_ns FROM tracks WHERE id=1",
                [],
                |r| {
                    Ok(super::super::fields::SnapshotTarget {
                        track,
                        metadata_revision: 1,
                        object_key: r.get(0)?,
                        file_bytes: r.get(1)?,
                        modified_ns: r.get(2)?,
                    })
                },
            )
            .unwrap();
        let snapshot = FieldSnapshot {
            adapter: "generated-information-test".into(),
            fields: registry
                .fields
                .iter()
                .map(|f| SelectedField {
                    id: f.id,
                    values: vec![],
                })
                .collect(),
            mapping: registry.clone(),
        };
        assert!(
            db.apply_field_snapshot(&target, &snapshot, &AtomicBool::new(false))
                .unwrap()
        );
        let historical: Vec<u8> = db
            .c()
            .query_row(
                "SELECT mapping FROM field_snapshots WHERE track_id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(historical, serde_json::to_vec(&registry).unwrap());
        let mut next_registry = active.clone();
        next_registry.materialize_information_roles();
        next_registry.roles.information.as_mut().unwrap().fields[7] = None;
        let mut next = old;
        next.metadata = crate::settings::MetadataSettings::from_registry(
            next_registry.saved_after(&active).unwrap(),
        )
        .unwrap();
        crate::settings::save_settings_owned(
            &sandbox.paths,
            &next,
            db.installation.as_ref().unwrap(),
        )
        .unwrap();
        db.install_field_registry(&next).unwrap();
        db.validate_field_snapshots().unwrap();
        let after: Vec<u8> = db
            .c()
            .query_row(
                "SELECT mapping FROM field_snapshots WHERE track_id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(historical, after);
    }
    #[test]
    fn playback_ui_review_sql_includes_only_configured_artist_and_information_values() {
        let sandbox=Sandbox::new("dock-artist-sql");
        let db=Database::open(sandbox.paths.clone()).unwrap();
        super::super::tests::seed(&db,1).unwrap();
        db.c().execute("UPDATE tracks SET file_bytes=1,modified_ns=1",[]).unwrap();
        db.install_field_registry(&Settings::default()).unwrap();
        db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) VALUES(1,1,1,2)",[]).unwrap();
        db.c().execute("INSERT INTO selected_values(track_id,value_index,field,ordinal,text,family,selector_key,warnings) VALUES(1,0,'artist',0,'First',0,'ARTIST',x''),(1,1,'artist',1,'Second 演奏者',0,'ARTIST',x''),(1,2,'date',0,'2026',0,'DATE',x'')",[]).unwrap();
        let read=||db.information(TrackId::new(1).unwrap(),Budget::default().reserve().unwrap()).unwrap();
        let info=read();assert_eq!(info.values.len(),2);assert_eq!(info.values[1].field,FieldId::ARTIST);assert_eq!(info.values[1].ordinal,1);
        let active=Settings::default().metadata.registry().unwrap();
        let mut registry=active.clone();registry.roles.artist=Some(FieldId::DATE);
        let mut settings=Settings::default();settings.metadata=crate::settings::MetadataSettings::from_registry(registry.saved_after(&active).unwrap()).unwrap();
        crate::settings::save_settings_owned(&sandbox.paths,&settings,db.installation.as_ref().unwrap()).unwrap();
        db.install_field_registry(&settings).unwrap();
        let info=read();assert_eq!(info.values.len(),1);assert_eq!(info.values[0].field,FieldId::DATE);
    }
    #[test]
    fn information_review_sql_full_value_lookup_collision_source_and_sidebar_fences() {
        let sandbox = Sandbox::new("information-sql");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        super::super::tests::seed(&db, 1).unwrap();
        db.c()
            .execute("UPDATE tracks SET file_bytes=1,modified_ns=1", [])
            .unwrap();
        db.install_field_registry(&Settings::default()).unwrap();
        db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) VALUES(1,1,1,2)",[]).unwrap();
        let long = format!("{}A", "音".repeat(100));
        for (index, text) in ["Straße", "STRASSE", long.as_str()].into_iter().enumerate() {
            db.c().execute("INSERT INTO selected_values(track_id,value_index,field,ordinal,text,family,selector_key,warnings) VALUES(1,?1,'composer',?1,?2,0,'COMPOSER',x'')",params![index,text]).unwrap();
        }
        let mut build = db.begin_field_groups().unwrap();
        while !db
            .rebuild_field_groups_step(&mut build, &AtomicBool::new(false))
            .unwrap()
            .complete
        {}
        db.c()
            .execute(
                "UPDATE field_group_population SET complete=1 WHERE singleton=1",
                [],
            )
            .unwrap();
        let track = TrackId::new(1).unwrap();
        let revision = db.revision().unwrap();
        let a = db
            .selected_value_group(track, FieldId::COMPOSER, 0, revision)
            .unwrap()
            .unwrap();
        let b = db
            .selected_value_group(track, FieldId::COMPOSER, 1, revision)
            .unwrap()
            .unwrap();
        assert_eq!(
            a, b,
            "Fold-equivalent later occurrence shares the real membership"
        );
        let c = db
            .selected_value_group(track, FieldId::COMPOSER, 2, revision)
            .unwrap()
            .unwrap();
        assert_ne!(a, c);
        let info = db
            .information(track, Budget::default().reserve().unwrap())
            .unwrap();
        assert_eq!(info.values.len(), 3);
        assert!(info.values[2].text.ends_with('…'));
        let target = crate::metadata::artwork::DisplayTarget {
            track,
            source: info.source.clone(),
            database: revision,
            incarnation: 1,
        };
        assert!(db.information_source_current(track, Some(&target)).unwrap());
        let mut wrong = target.clone();
        wrong.source.size += 1;
        assert!(!db.information_source_current(track, Some(&wrong)).unwrap());
        assert!(
            db.selected_value_group(track, FieldId::ALBUM_ARTIST, 0, revision)
                .is_err()
        );
        assert!(
            db.selected_value_group(track, FieldId::COMPOSER, 0, revision + 1)
                .is_err()
        );
        db.c()
            .execute("DELETE FROM source_memberships WHERE track_id=1", [])
            .unwrap();
        assert!(
            db.selected_value_group(track, FieldId::COMPOSER, 0, revision)
                .unwrap()
                .is_none()
        );
    }
}
