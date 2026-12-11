// GPL-3.0-only. Generated current-format Complete snapshots; no media/device/user data.
use crate::{database::Database, query::TrackId};
pub(super) fn fixture(
    count: usize,
    unique: bool,
) -> (
    crate::test_support::Sandbox,
    Database,
    crate::library_fields::projection::RegistryStamp,
) {
    use crate::library_fields::{
        FieldId, FieldRegistry, FieldSnapshot, FieldValue, NativeFamily, NativeSelector,
        SelectedField, ValueOrigin,
    };
    let sandbox = crate::test_support::Sandbox::new("group-root-current-snapshots");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, count).unwrap();
    db.close().unwrap();
    // Generated offline observation/initial metadata setup only. Real complete
    // field snapshots below must pass normal current-format production admission.
    let connection = rusqlite::Connection::open(sandbox.paths.database_path()).unwrap();
    connection.execute_batch("BEGIN;UPDATE tracks SET file_bytes=0,modified_ns=1;INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) SELECT id,1,1,2 FROM tracks;COMMIT;").unwrap();
    drop(connection);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.install_field_registry(&crate::settings::Settings::default())
        .unwrap();
    let mapping = FieldRegistry::default();
    for index in 0..count {
        let fields = mapping
            .fields
            .iter()
            .map(|field| {
                let texts: Vec<String> = if field.id == FieldId::TITLE {
                    if !unique && index == 2 {
                        vec![]
                    } else {
                        vec![if unique {
                            format!("Title {index:05}")
                        } else {
                            ["B", "A", "", "C"][index].into()
                        }]
                    }
                } else if field.id == FieldId::ARTIST {
                    if unique {
                        vec![format!("Group {:05}", index + 1)]
                    } else {
                        match index {
                            0 => vec!["A".into()],
                            1 => vec!["A".into(), "B".into()],
                            2 => vec!["B".into()],
                            _ => vec![],
                        }
                    }
                } else {
                    vec![]
                };
                SelectedField {
                    id: field.id,
                    values: texts
                        .into_iter()
                        .enumerate()
                        .map(|(ordinal, text)| FieldValue {
                            text,
                            origin: ValueOrigin {
                                family: NativeFamily::Vorbis,
                                selector: NativeSelector::Text {
                                    key: if field.id == FieldId::TITLE {
                                        "TITLE".into()
                                    } else {
                                        "ARTIST".into()
                                    },
                                },
                                id3_version: None,
                                occurrence: ordinal as u32,
                                data_type: None,
                                original_text: None, value_position: None, original_code: None,
                            },
                            typed: None,
                            warnings: vec![],
                        })
                        .collect(),
                }
            })
            .collect();
        assert!(
            db.apply_field_snapshot(
                &crate::database::fields::SnapshotTarget {
                    track: TrackId::new((index + 1) as i64).unwrap(),
                    metadata_revision: 1,
                    object_key: format!("synthetic-{index}").into_bytes(),
                    file_bytes: 0,
                    modified_ns: 1,
                },
                &FieldSnapshot {
                    mapping: mapping.clone(),
                    adapter: crate::library_fields::FIELD_ADAPTER_ID.into(),
                    fields
                },
                &std::sync::atomic::AtomicBool::new(false)
            )
            .unwrap()
        );
    }
    while !db
        .group_population_step(&std::sync::atomic::AtomicBool::new(false))
        .unwrap()
    {}
    (
        sandbox,
        db,
        crate::library_fields::projection::RegistryStamp {
            incarnation: 7,
            presentation_revision: 1,
            extraction_revision: 1,
        },
    )
}
