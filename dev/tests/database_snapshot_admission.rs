//! Synthetic snapshot admission controls; no media reads or playback.
use super::*;
use crate::library_fields::snapshot::ExtractionBasis;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

// The isolated algorithm probe replaces only this fixture owner, keeping the
// population and tests below unchanged. Root tests use the real Database/VFS.
fn snapshot_fixture(count: i64) -> (crate::test_support::Sandbox, Database) {
    let sandbox = crate::test_support::Sandbox::new("snapshot-admission");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    populate(db.c(), count);
    (sandbox, db)
}

fn populate(c: &Connection, count: i64) {
    let mapping = fields::FieldRegistry::default();
    populate_registry(c, count, &mapping);
}

fn populate_registry(c: &Connection, count: i64, mapping: &fields::FieldRegistry) {
    let raw_mapping = serde_json::to_vec(&mapping).unwrap();
    let mut settings = Settings::default();
    settings.metadata = crate::settings::MetadataSettings::from_registry(mapping.clone()).unwrap();
    let document = crate::settings::serialized_settings(&settings).unwrap();
    c.execute(
        "INSERT INTO field_registry VALUES(1,?1,1,1,?3,?2)",
        params![document, fields::GROUP_ALGORITHM, mapping.next_custom_id],
    )
    .unwrap();
    for (position, field) in mapping.fields.iter().enumerate() {
        c.execute(
            "INSERT INTO field_definitions VALUES(?1,?2,1,?3,?4)",
            params![
                field.id.storage_key(),
                field.id.get(),
                position,
                serde_json::to_vec(field).unwrap()
            ],
        )
        .unwrap();
        let basis = ExtractionBasis::capture(&mapping, field.id).unwrap();
        c.execute(
            "INSERT INTO field_read_bases VALUES(?1,?2)",
            params![field.id.get(), serde_json::to_vec(&basis).unwrap()],
        )
        .unwrap();
    }
    c.execute_batch("BEGIN").unwrap();
    for track in 1..=count {
        c.execute("INSERT INTO tracks(id,path_key,original_path,title,artist,album,sort_key,search_key) VALUES(?1,?2,?2,'','演奏者; STRASSE','','','演奏者\nstrasse')",params![track,track.to_be_bytes().as_slice()]).unwrap();
        c.execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) VALUES(?1,1,1,2)",[track]).unwrap();
        c.execute(
            "INSERT INTO field_snapshots VALUES(?1,?2)",
            params![track, raw_mapping],
        )
        .unwrap();
        c.execute(
            "INSERT INTO field_read_receipts VALUES(?1,1,'synthetic/1',?2,0,0,0)",
            params![track, track.to_be_bytes().as_slice()],
        )
        .unwrap();
        for field in &mapping.fields {
            c.execute(
                "INSERT INTO field_snapshot_fields VALUES(?1,?2,?3,2,?1)",
                params![track, field.id.storage_key(), field.id.get()],
            )
            .unwrap();
            let mut selected = fields::SelectedField {
                id: field.id,
                values: vec![],
            };
            if field.id == fields::FieldId::ARTIST {
                for (index, text) in ["演奏者", "STRASSE"].into_iter().enumerate() {
                    let origin = fields::ValueOrigin {
                        family: NativeFamily::Vorbis,
                        selector: NativeSelector::Text {
                            key: "ARTIST".into(),
                        },
                        id3_version: None,
                        occurrence: index as u32,
                        data_type: None,
                        original_text: None, value_position: None, original_code: None,
                    };
                    c.execute("INSERT INTO selected_values(track_id,value_index,field,ordinal,text,family,selector_key,warnings) VALUES(?1,?2,'artist',?2,?3,0,'ARTIST',x'')",params![track,index,text]).unwrap();
                    c.execute(
                        "INSERT INTO field_value_origins VALUES(?1,?2,?3)",
                        params![track, index, serde_json::to_vec(&origin).unwrap()],
                    )
                    .unwrap();
                    selected.values.push(fields::FieldValue {
                        text: text.into(),
                        origin,
                        typed: None,
                        warnings: vec![],
                    });
                }
            }
            c.execute(
                "INSERT INTO field_projections VALUES(?1,?2,?3)",
                params![
                    track,
                    field.id.storage_key(),
                    fields::snapshot::field_sort_key(&selected).unwrap()
                ],
            )
            .unwrap();
        }
    }
    c.execute_batch("COMMIT").unwrap();
}

#[test]
fn snapshot_admission_covers_all_33_fields_and_empty_snapshot_sets() {
    let (_sandbox, db) = snapshot_fixture(0);
    db.validate_field_snapshots().unwrap();
    db.c().execute_batch("DELETE FROM field_read_bases; DELETE FROM field_definitions; DELETE FROM field_registry").unwrap();
    let mut mapping = fields::FieldRegistry::default();
    while mapping.fields.len() < fields::MAX_FIELDS {
        mapping
            .add_custom(format!("Synthetic {}", mapping.next_custom_id))
            .unwrap();
    }
    populate_registry(db.c(), 2, &mapping);
    db.validate_field_snapshots().unwrap();
    let fields_count: usize = db
        .c()
        .query_row(
            "SELECT count(*) FROM field_projections WHERE track_id=2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fields_count, 33);
    db.c()
        .execute(
            "DELETE FROM field_projections WHERE track_id=2 AND field=?1",
            [mapping.fields.last().unwrap().id.storage_key()],
        )
        .unwrap();
    assert!(db.validate_field_snapshots().is_err());
}

#[test]
fn snapshot_admission_preparations_are_bounded_across_tracks() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let (_sandbox, db) = snapshot_fixture(24);
    db.c().flush_prepared_statement_cache();
    let counter = Arc::new(AtomicUsize::new(0));
    let observed = counter.clone();
    db.c().authorizer(Some(move |ctx: AuthContext<'_>| {
        if matches!(ctx.action, AuthAction::Select) {
            observed.fetch_add(1, Ordering::Relaxed);
        }
        Authorization::Allow
    }));
    db.validate_field_snapshots().unwrap();
    let preparations = counter.load(Ordering::Relaxed);
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    assert!(
        preparations < 40,
        "SELECT authorization events: {preparations}"
    );
    println!("24 tracks / 312 field projections: {preparations} SELECT authorization events");
}

#[test]
fn snapshot_admission_preserves_strict_projection_provenance_and_bridge_checks() {
    let (_sandbox, db) = snapshot_fixture(3);
    db.validate_field_snapshots().unwrap();
    for sql in [
        "DELETE FROM field_projections WHERE track_id=3 AND field='lyrics'",
        "UPDATE field_projections SET sort_key=x'010000' WHERE track_id=3 AND field='artist'",
        "UPDATE field_projections SET field='alien' WHERE track_id=3 AND field='lyrics'",
        "UPDATE selected_values SET ordinal=9 WHERE track_id=3 AND value_index=1",
        "UPDATE selected_values SET selector_key='ALBUM' WHERE track_id=3 AND value_index=1",
        "UPDATE selected_values SET warnings=x'ff' WHERE track_id=3 AND value_index=1",
        "DELETE FROM field_value_origins WHERE track_id=3 AND value_index=1",
        "UPDATE field_read_bases SET document=CAST('{}' AS BLOB) WHERE id=2",
        "UPDATE field_read_receipts SET adapter='bad'||char(0) WHERE id=3",
        "UPDATE field_snapshots SET mapping=CAST('{}' AS BLOB) WHERE track_id=3",
        "UPDATE tracks SET artist='wrong' WHERE id=3",
        "UPDATE tracks SET search_key='wrong' WHERE id=3",
        "UPDATE field_definitions SET active=0,position=NULL WHERE field='artist'",
    ] {
        db.c().execute_batch("SAVEPOINT corrupt").unwrap();
        db.c().execute(sql, []).unwrap();
        assert!(db.validate_field_snapshots().is_err(), "{sql}");
        db.c()
            .execute_batch("ROLLBACK TO corrupt; RELEASE corrupt")
            .unwrap();
    }
    db.validate_field_snapshots().unwrap();
}

#[test]
fn snapshot_admission_defers_only_the_uncovered_compatibility_bridge() {
    let (_sandbox, db) = snapshot_fixture(3);
    db.c()
        .execute(
            "INSERT INTO field_group_population VALUES(1,x'01',?1,1,0)",
            [fields::GROUP_ALGORITHM],
        )
        .unwrap();
    db.c()
        .execute("UPDATE tracks SET artist='wrong' WHERE id=3", [])
        .unwrap();
    db.validate_field_snapshots().unwrap();
    for sql in [
        "UPDATE field_group_population SET after_track=3",
        "UPDATE field_group_population SET complete=1",
    ] {
        db.c().execute_batch("SAVEPOINT receipt").unwrap();
        db.c().execute(sql, []).unwrap();
        assert!(db.validate_field_snapshots().is_err());
        db.c()
            .execute_batch("ROLLBACK TO receipt; RELEASE receipt")
            .unwrap();
    }
    db.c()
        .execute(
            "UPDATE field_projections SET sort_key=x'010000' WHERE track_id=3 AND field='artist'",
            [],
        )
        .unwrap();
    assert!(db.validate_field_snapshots().is_err());
}

#[test]
fn snapshot_admission_interruption_can_retry_without_mutation() {
    let (_sandbox, db) = snapshot_fixture(3);
    let before = db.c().total_changes();
    db.c().progress_handler(1, Some(|| true));
    assert!(db.validate_field_snapshots().is_err());
    db.c().progress_handler(0, None::<fn() -> bool>);
    db.validate_field_snapshots().unwrap();
    assert_eq!(before, db.c().total_changes());
}
