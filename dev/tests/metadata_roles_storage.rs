use super::*;
use crate::{library_fields::*, test_support::Sandbox};
use std::sync::atomic::AtomicBool;

#[test]
fn metadata_roles_storage_empty_unread_selected_and_exact_mirror() {
    let sandbox = Sandbox::new("metadata-roles-storage");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let source_path = sandbox.paths.root().join("generated.bin");
    std::fs::write(&source_path, b"Generated source").unwrap();
    let source = crate::import_source::identify(&source_path).unwrap();
    let row = super::super::import::ImportRow {
        path_key: source.path_key.clone(),
        original_path: source.path_bytes.clone(),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        sort_key: String::new(),
        search_key: String::new(),
        duration_frames: None,
        sample_rate: None,
        channels: None,
        file_bytes: Some(source.size as i64),
        modified_ns: Some(source.mtime_ns),
    };
    let scan = db
        .begin_source(
            crate::worker::SourceKind::File,
            &row.path_key,
            &row.original_path,
        )
        .unwrap();
    db.apply_batch(&[row], Some(scan), &AtomicBool::new(false))
        .unwrap();
    let id = db
        .c()
        .query_row("SELECT id FROM tracks", [], |r| r.get::<_, i64>(0))
        .unwrap();
    db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) VALUES(?1,1,1,2)",[id]).unwrap();
    let track = TrackId::new(id).unwrap();
    let mut settings = Settings::default();
    crate::settings::save_settings_owned(&db.paths, &settings, db.installation.as_ref().unwrap())
        .unwrap();
    db.install_field_registry(&settings).unwrap();
    assert_eq!(db.lyric_role_text(track).unwrap(), RoleText::Empty);
    let old = crate::settings::serialized_settings(&settings).unwrap();
    let mut changed = settings.metadata.registry.clone();
    changed.roles.lyrics = Some(FieldId::ARTIST);
    settings.metadata = crate::settings::MetadataSettings::from_registry(
        changed.saved_after(&settings.metadata.registry).unwrap(),
    )
    .unwrap();
    crate::settings::save_settings_owned(&db.paths, &settings, db.installation.as_ref().unwrap())
        .unwrap();
    let ack = db.install_field_registry(&settings).unwrap();
    assert!(documents_compatible(&old, &ack.document).unwrap());
    assert_ne!(old, ack.document);
    assert_eq!(db.lyric_role_text(track).unwrap(), RoleText::Unavailable);
    let registry = settings.metadata.registry.clone();
    let values = vec![
        FieldValue {
            text: "Selected first".into(),
            origin: ValueOrigin {
                family: NativeFamily::Vorbis,
                selector: NativeSelector::Text {
                    key: "ARTIST".into(),
                },
                id3_version: None,
                occurrence: 0,
                data_type: None,
                original_text: None, value_position: None, original_code: None,
            },
            typed: None,
            warnings: Vec::new(),
        },
        FieldValue {
            text: "Selected second".into(),
            origin: ValueOrigin {
                family: NativeFamily::Vorbis,
                selector: NativeSelector::Text {
                    key: "ARTIST".into(),
                },
                id3_version: None,
                occurrence: 1,
                data_type: None,
                original_text: None, value_position: None, original_code: None,
            },
            typed: None,
            warnings: Vec::new(),
        },
    ];
    let snapshot = FieldSnapshot {
        mapping: registry.clone(),
        adapter: "generated-role-test/1".into(),
        fields: vec![SelectedField {
            id: FieldId::ARTIST,
            values,
        }],
    };
    let target = SnapshotTarget {
        track,
        metadata_revision: 1,
        object_key: source.path_key,
        file_bytes: source.size,
        modified_ns: source.mtime_ns,
    };
    assert!(
        db.apply_field_snapshot(&target, &snapshot, &AtomicBool::new(false))
            .unwrap()
    );
    assert_eq!(
        db.lyric_role_text(track).unwrap(),
        RoleText::Present {
            field: FieldId::ARTIST,
            text: "Selected first".into()
        }
    );
    assert_eq!(
        db.canonical_metadata(track).unwrap().unwrap().artist,
        "Selected first; Selected second"
    );
    let mut changed = registry.clone();
    changed.roles.artist = Some(FieldId::TITLE);
    changed.roles.lyrics = None;
    settings.metadata =
        crate::settings::MetadataSettings::from_registry(changed.saved_after(&registry).unwrap())
            .unwrap();
    crate::settings::save_settings_owned(&db.paths, &settings, db.installation.as_ref().unwrap())
        .unwrap();
    db.install_field_registry(&settings).unwrap();
    assert_eq!(db.lyric_role_text(track).unwrap(), RoleText::Disabled);
    assert!(
        db.canonical_metadata(track)
            .unwrap()
            .unwrap()
            .artist
            .is_empty()
    );
    let mut changed = settings.metadata.registry.clone();
    changed.roles.artist = None;
    settings.metadata = crate::settings::MetadataSettings::from_registry(
        changed.saved_after(&settings.metadata.registry).unwrap(),
    )
    .unwrap();
    crate::settings::save_settings_owned(&db.paths, &settings, db.installation.as_ref().unwrap())
        .unwrap();
    db.install_field_registry(&settings).unwrap();
    assert_eq!(
        db.canonical_metadata(track).unwrap().unwrap().artist,
        ARTIST_DISABLED
    );
    db.close().unwrap();
}

#[test]
fn metadata_roles_storage_refuses_old_and_mixed_pairs_before_mutation() {
    use std::io::{Seek, SeekFrom, Write};
    for old_settings in [true, false] {
        let sandbox = Sandbox::new("metadata-roles-refusal");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let settings = Settings::default();
        crate::settings::save_settings_owned(
            &db.paths,
            &settings,
            db.installation.as_ref().unwrap(),
        )
        .unwrap();
        db.install_field_registry(&settings).unwrap();
        db.close().unwrap();
        if old_settings {
            let mut json = serde_json::to_value(&settings).unwrap();
            json["schema_version"] = 7.into();
            std::fs::write(
                sandbox.paths.settings_path(),
                serde_json::to_vec(&json).unwrap(),
            )
            .unwrap();
        } else {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .open(sandbox.paths.database_path())
                .unwrap();
            file.seek(SeekFrom::Start(60)).unwrap();
            file.write_all(&13u32.to_be_bytes()).unwrap();
            file.sync_all().unwrap();
        }
        let db_before = std::fs::read(sandbox.paths.database_path()).unwrap();
        let settings_before = std::fs::read(sandbox.paths.settings_path()).unwrap();
        assert!(Database::open(sandbox.paths.clone()).is_err());
        assert_eq!(
            std::fs::read(sandbox.paths.database_path()).unwrap(),
            db_before
        );
        assert_eq!(
            std::fs::read(sandbox.paths.settings_path()).unwrap(),
            settings_before
        );
    }
}
