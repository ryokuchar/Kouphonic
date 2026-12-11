//! Generated selected-field provenance inside real abrupt-exit SQLite sidecars.
use super::*;
use std::sync::atomic::AtomicBool;
use crate::library_fields::{FieldId, FieldRegistry, FieldSnapshot, FieldValue, NativeFamily, NativeSelector, SelectedField, ValueOrigin, FIELD_ADAPTER_ID};

pub(super) fn prepare(db: &Database, scenario: &str) {
    if !scenario.contains("field-origin") { return; }
    let mapping = FieldRegistry::default();
    db.c().execute("UPDATE tracks SET file_bytes=1,modified_ns=1 WHERE id=1", []).unwrap();
    db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) VALUES(1,1,1,2)", []).unwrap();
    let mut fields: Vec<_> = mapping.fields.iter().map(|f| SelectedField { id: f.id, values: vec![] }).collect();
    for (occurrence, text) in [(1, "First 雪"), (2, "Second α")] {
        fields[1].values.push(FieldValue {
            text: text.into(), typed: None, warnings: vec![],
            origin: ValueOrigin {
                family: NativeFamily::Vorbis, selector: NativeSelector::Text { key: "ARTIST".into() },
                id3_version: None, occurrence, data_type: None, original_text: None,
                value_position: None, original_code: None,
            },
        });
    }
    let snapshot = FieldSnapshot { mapping, adapter: FIELD_ADAPTER_ID.into(), fields };
    let target = crate::database::fields::SnapshotTarget {
        track: TrackId::new(1).unwrap(), metadata_revision: 1,
        object_key: b"synthetic-0".to_vec(), file_bytes: 1, modified_ns: 1,
    };
    assert!(db.apply_field_snapshot(&target, &snapshot, &AtomicBool::new(false)).unwrap());
    while !db.group_population_step(&AtomicBool::new(false)).unwrap() {}
    db.validate_field_snapshots().unwrap();
    if scenario == "journal-field-origin-invalid" { corrupt(db); }
}

pub(super) fn corrupt(db: &Database) {
    let raw: Vec<u8> = db.c().query_row("SELECT origin FROM field_value_origins WHERE track_id=1 AND value_index=1", [], |r| r.get(0)).unwrap();
    let mut origin: ValueOrigin = serde_json::from_slice(&raw).unwrap();
    origin.occurrence = 0;
    db.c().execute("UPDATE field_value_origins SET origin=?1 WHERE track_id=1 AND value_index=1", [serde_json::to_vec(&origin).unwrap()]).unwrap();
}

#[test]
fn deep_review_field_provenance_recovery_refuses_logical_corruption_and_preserves_originals() {
    for scenario in ["wal-field-origin-valid", "wal-field-origin-invalid", "journal-field-origin-valid", "journal-field-origin-invalid"] {
        let sandbox = Sandbox::new(scenario);
        assert_eq!(child(&sandbox.paths, scenario, None, false), 80);
        let settings = fs::read(sandbox.paths.settings_path()).unwrap();
        let artifacts = snapshot(&sandbox.paths);
        let suffix = if scenario.starts_with("wal") { "-wal" } else { "-journal" };
        assert!(artifacts.iter().any(|(name, _)| name == suffix), "Missing real SQLite sidecar: {scenario}");
        if scenario.starts_with("wal") {
            let shm = sandbox.paths.data_dir().join("library.db-shm");
            if !shm.exists() { fs::write(shm, [0; 32768]).unwrap(); }
        }
        let artifacts = snapshot(&sandbox.paths);
        if scenario.ends_with("invalid") {
            assert!(Database::open(sandbox.paths.clone()).is_err(), "{scenario}");
            assert_eq!(snapshot(&sandbox.paths), artifacts, "Refusal changed original SQLite artifacts: {scenario}");
        } else {
            let db = Database::open(sandbox.paths.clone()).unwrap();
            let stored = crate::database::fields::stored::read(db.c(), TrackId::new(1).unwrap()).unwrap();
            let artist = stored.fields.iter().find(|f| f.basis.field == FieldId::ARTIST).unwrap();
            assert_eq!(artist.selected.values.iter().map(|v| (v.text.as_str(), v.origin.occurrence)).collect::<Vec<_>>(),
                [("First 雪", 1), ("Second α", 2)]);
            db.close().unwrap();
        }
        assert_eq!(fs::read(sandbox.paths.settings_path()).unwrap(), settings, "{scenario}");
    }
}
