use super::*;
use crate::{
    library_fields::*,
    metadata::text::TypedValue,
    test_support::Sandbox,
    worker::{LibraryWorker, SourceKind},
};
use std::sync::atomic::AtomicBool;

fn fixture() -> (Sandbox, Database, SnapshotTarget) {
    let sandbox = Sandbox::new("field-foundation");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let path = sandbox.paths.root().join("owned-empty-fixture.bin");
    std::fs::write(&path, b"owned generated fixture").unwrap();
    let source = crate::import_source::identify(&path).unwrap();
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
        .begin_source(SourceKind::File, &row.path_key, &row.original_path)
        .unwrap();
    db.apply_batch(&[row], Some(scan), &AtomicBool::new(false))
        .unwrap();
    let id = db
        .c()
        .query_row("SELECT id FROM tracks", [], |r| r.get(0))
        .unwrap();
    db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) VALUES(?1,1,1,2)",[id]).unwrap();
    (
        sandbox,
        db,
        SnapshotTarget {
            track: TrackId::new(id).unwrap(),
            metadata_revision: 1,
            object_key: source.path_key.clone(),
            file_bytes: source.size,
            modified_ns: source.mtime_ns,
        },
    )
}
fn snapshot() -> FieldSnapshot {
    let mapping = FieldRegistry::default();
    let mut fields = mapping
        .fields
        .iter()
        .map(|f| SelectedField {
            id: f.id,
            values: Vec::new(),
        })
        .collect::<Vec<_>>();
    fields[1].values.push(FieldValue {
        text: "Last good 演奏者".into(),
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
        warnings: vec![],
    });
    FieldSnapshot {
        mapping,
        adapter: "foundation-fixture/1".into(),
        fields,
    }
}
fn stage1_current_default_field_ids() -> Vec<FieldId> {
    // An explicit product-set oracle: deriving only a length from the registry
    // would let an accidental default removal make these controls pass.
    let expected = vec![
        FieldId::TITLE, FieldId::ARTIST, FieldId::ALBUM, FieldId::DATE,
        FieldId::ALBUM_ARTIST, FieldId::TRACK_NUMBER, FieldId::TRACK_TOTAL,
        FieldId::DISC_NUMBER, FieldId::DISC_TOTAL, FieldId::GENRE,
        FieldId::COMPOSER, FieldId::ORIGINAL_ARTIST, FieldId::LYRICS,
    ];
    assert_eq!(FieldRegistry::default().fields.iter().map(|f| f.id).collect::<Vec<_>>(), expected);
    expected
}
fn save(db: &Database, settings: &Settings) {
    crate::settings::save_settings_owned(&db.paths, settings, db.installation.as_ref().unwrap())
        .unwrap();
}

#[test]
fn maintenance_update_full_registry_reclaims_only_retired_rows_to_publish_replacement() {
    use crate::application::library_maintenance::LibraryReadIntent;
    let (_sandbox, db, target) = fixture();
    let mut first = snapshot();
    while first.mapping.fields.len() < MAX_FIELDS {
        let id = first.mapping.add_custom(format!("Extra {}", first.mapping.fields.len())).unwrap();
        first.fields.push(SelectedField { id, values: Vec::new() });
    }
    let mut settings = Settings::default();
    settings.metadata = crate::settings::MetadataSettings::from_registry(first.mapping.clone()).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    assert!(db.apply_field_snapshot(&target, &first, &AtomicBool::new(false)).unwrap());
    let original = stored::read(db.c(), target.track).unwrap();
    let retired = first.fields.last().unwrap().id;
    assert_eq!(original.fields.len(), MAX_FIELDS);
    let mut changed = first.mapping.clone();
    changed.delete(retired).unwrap();
    let replacement = changed.add_custom("Replacement".into()).unwrap();
    let changed = changed.saved_after(&first.mapping).unwrap();
    settings.metadata = crate::settings::MetadataSettings::from_registry(changed.clone()).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    let operation = db.maintenance_capture(LibraryReadIntent::ApplyPending(
        db.maintenance_view().unwrap().pending_token,
    )).unwrap();
    let (_, count) = db.begin_metadata_refresh_adapter(operation.operation_id, changed.extraction_revision, FIELD_ADAPTER_ID).unwrap();
    assert_eq!(count, 1);
    db.maintenance_configure(operation.operation_id, target.track, &[replacement], operation.operation_id, changed.extraction_revision).unwrap();
    let result = stored::read(db.c(), target.track).unwrap();
    assert_eq!(result.fields.len(), MAX_FIELDS);
    assert!(result.fields.iter().any(|field| field.basis.field == replacement));
    assert!(result.fields.iter().all(|field| field.basis.field != retired));
    assert_eq!(&result.fields[..MAX_FIELDS - 1], &original.fields[..MAX_FIELDS - 1]);
    db.maintenance_finish(operation.operation_id, false).unwrap();
    db.close().unwrap();
}

#[test]
fn maintenance_update_scoped_capture_is_read_once_and_scope_stays_strict() {
    use crate::application::library_maintenance::LibraryReadIntent;
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    let (_sb, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    let capture = db.maintenance_capture(LibraryReadIntent::ForceAll(
        db.maintenance_view().unwrap().saved_token,
    )).unwrap();
    db.c().flush_prepared_statement_cache();
    let count = Arc::new(AtomicUsize::new(0));
    let observed = count.clone();
    db.c().authorizer(Some(move |ctx: AuthContext<'_>| {
        // This column occurs once in capture(); capture itself also appears in
        // its non-null predicate and would count twice per SQL compilation.
        if matches!(ctx.action, AuthAction::Read { table_name: "library_maintenance", column_name: "registration_ceiling" }) {
            observed.fetch_add(1, Ordering::Relaxed);
        }
        Authorization::Allow
    }));
    let fields = db.maintenance_fields_scoped(capture.operation_id, target.track, &[FieldId::ARTIST]).unwrap();
    db.c().authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    assert_eq!(fields, vec![FieldId::ARTIST]);
    let reads = count.load(Ordering::Relaxed);
    println!("maintenance scoped capture compilation reads: {reads}");
    for invalid in [vec![FieldId::ARTIST, FieldId::ARTIST], vec![FieldId::ARTIST, FieldId::TITLE]] {
        assert!(db.maintenance_fields_scoped(capture.operation_id, target.track, &invalid).is_err());
    }
    assert!(db.maintenance_fields_scoped(capture.operation_id, target.track, &[]).unwrap().is_empty());
    db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false)).unwrap();
    assert!(db.maintenance_fields_scoped(capture.operation_id, target.track, &[FieldId::ARTIST]).unwrap().is_empty());
    db.maintenance_finish(capture.operation_id, true).unwrap();
    assert!(db.maintenance_fields_scoped(capture.operation_id, target.track, &[FieldId::ARTIST]).is_err());
    assert_eq!(reads, 1, "one validated durable capture per scoped decision");
}

fn maintenance_update_snapshot(values: usize) -> FieldSnapshot {
    let mut s = snapshot();
    let value = s.fields[1].values[0].clone();
    s.fields[1].values = (0..values).map(|index| {
        let mut v = value.clone();
        v.text = format!("Generated {index} 演奏者");
        v.origin.occurrence = index as u32;
        v
    }).collect();
    s
}

#[test]
fn maintenance_update_snapshot_insert_preparations_are_bounded() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    let mut all_counts = Vec::new();
    for values in [2, 128] {
        let (_sb, db, target) = fixture();
        db.install_field_registry(&Settings::default()).unwrap();
        let tables = ["field_read_bases", "field_read_receipts", "field_snapshot_fields", "field_projections", "selected_values", "field_value_origins"];
        let counts = Arc::new(std::array::from_fn::<_, 6, _>(|_| AtomicUsize::new(0)));
        let observed = counts.clone();
        db.c().flush_prepared_statement_cache();
        db.c().authorizer(Some(move |ctx: AuthContext<'_>| {
            if let AuthAction::Insert { table_name } = ctx.action {
                if let Some(index) = tables.iter().position(|name| *name == table_name) {
                    observed[index].fetch_add(1, Ordering::Relaxed);
                }
            }
            Authorization::Allow
        }));
        db.apply_field_snapshot(&target, &maintenance_update_snapshot(values), &AtomicBool::new(false)).unwrap();
        db.c().authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        let counts = std::array::from_fn::<_, 6, _>(|i| counts[i].load(Ordering::Relaxed));
        println!("maintenance snapshot {values} values insert compilations: {counts:?}");
        all_counts.push(counts);
        assert_eq!(super::stored::read(db.c(), target.track).unwrap().fields.iter().map(|f| f.selected.values.len()).sum::<usize>(), values);
        db.validate_field_snapshots().unwrap();
    }
    assert!(all_counts.iter().all(|counts| *counts == [1; 6]), "{all_counts:?}");
}

#[test]
fn maintenance_update_failed_value_insert_preserves_last_good_and_retry() {
    let (sb, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false)).unwrap();
    let before = super::stored::read(db.c(), target.track).unwrap();
    let revision = db.revision().unwrap();
    let target = stage1_target(&db, &target);
    db.c().execute_batch("CREATE TEMP TRIGGER maintenance_update_failure BEFORE INSERT ON field_value_origins WHEN new.value_index=80 BEGIN SELECT RAISE(ABORT,'generated maintenance update failure'); END").unwrap();
    assert!(db.apply_field_snapshot(&target, &maintenance_update_snapshot(128), &AtomicBool::new(false)).is_err());
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(super::stored::read(db.c(), target.track).unwrap(), before);
    db.validate_field_snapshots().unwrap();
    db.c().execute_batch("DROP TRIGGER temp.maintenance_update_failure").unwrap();
    assert!(db.apply_field_snapshot(&target, &maintenance_update_snapshot(128), &AtomicBool::new(false)).unwrap());
    db.validate_field_snapshots().unwrap();
    db.close().unwrap();
    let db = Database::open(sb.paths.clone()).unwrap();
    assert_eq!(super::stored::read(db.c(), target.track).unwrap().fields.iter().map(|f| f.selected.values.len()).sum::<usize>(), 128);
    db.close().unwrap();
}

#[test]
fn maintenance_update_configuration_capture_and_progress_share_commit_fence() {
    use crate::application::library_maintenance::LibraryReadIntent;
    use crate::library_fields::snapshot::FieldState;
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    let (_sb, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    let mut artist = snapshot();
    artist.fields.retain(|f| f.id == FieldId::ARTIST);
    db.apply_field_snapshot(&target, &artist, &AtomicBool::new(false)).unwrap();
    let before = super::stored::read(db.c(), target.track).unwrap();
    let capture = db.maintenance_capture(LibraryReadIntent::ForceAll(db.maintenance_view().unwrap().saved_token)).unwrap();
    let mapping = capture.registry.extraction_revision;
    let (_, target_count) = db.begin_metadata_refresh_adapter(capture.operation_id, mapping, FIELD_ADAPTER_ID).unwrap();
    assert_eq!(target_count, 1);
    db.c().commit_hook(Some(|| true));
    assert!(db.maintenance_configure(capture.operation_id, target.track, &[FieldId::LYRICS], capture.operation_id, mapping).is_err());
    db.c().commit_hook(None::<fn() -> bool>);
    assert_eq!(super::stored::read(db.c(), target.track).unwrap(), before);
    assert_eq!(scalar(&db, "SELECT processed FROM metadata_job"), 0);
    db.c().flush_prepared_statement_cache();
    let count = Arc::new(AtomicUsize::new(0));
    let observed = count.clone();
    db.c().authorizer(Some(move |ctx: AuthContext<'_>| {
        if matches!(ctx.action, AuthAction::Read { table_name: "library_maintenance", column_name: "registration_ceiling" }) {
            observed.fetch_add(1, Ordering::Relaxed);
        }
        Authorization::Allow
    }));
    db.maintenance_configure(capture.operation_id, target.track, &[FieldId::LYRICS], capture.operation_id, mapping).unwrap();
    db.c().authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    let reads = count.load(Ordering::Relaxed);
    println!("maintenance configuration capture compilation reads: {reads}");
    assert_eq!(reads, 1);
    let after = super::stored::read(db.c(), target.track).unwrap();
    assert_eq!(after.fields.iter().find(|f| f.basis.field == FieldId::ARTIST).unwrap(), &before.fields[0]);
    let lyrics = after.fields.iter().find(|f| f.basis.field == FieldId::LYRICS).unwrap();
    assert_eq!(lyrics.state, FieldState::ConfiguredEmpty);
    assert!(lyrics.receipt.is_none());
    assert_eq!(scalar(&db, "SELECT processed FROM metadata_job"), 1);
    assert_eq!(scalar(&db, "SELECT committed FROM metadata_job"), 0);
    let revision = db.revision().unwrap();
    assert!(db.maintenance_configure(capture.operation_id, target.track, &[FieldId::LYRICS], capture.operation_id, mapping).is_err());
    assert_eq!(db.revision().unwrap(), revision);
    db.maintenance_finish(capture.operation_id, true).unwrap();
    db.validate_field_snapshots().unwrap();
}

#[test]
fn maintenance_update_cancellation_during_values_rolls_back_snapshot_and_revision() {
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    let (sb, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false)).unwrap();
    let before = super::stored::read(db.c(), target.track).unwrap();
    let revision = db.revision().unwrap();
    let target = stage1_target(&db, &target);
    let cancel = Arc::new(AtomicBool::new(false));
    let callback = cancel.clone();
    let count = Arc::new(AtomicUsize::new(0));
    let observed = count.clone();
    db.c().update_hook(Some(move |_: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
        if table == "field_value_origins" && observed.fetch_add(1, Ordering::Relaxed) == 79 {
            callback.store(true, Ordering::Release);
        }
    }));
    let result = db.apply_field_snapshot(&target, &maintenance_update_snapshot(128), &cancel);
    db.c().update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>);
    assert!(matches!(result, Err(LibraryError::ImportCancelled)));
    assert!(count.load(Ordering::Relaxed) >= 80);
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(super::stored::read(db.c(), target.track).unwrap(), before);
    db.validate_field_snapshots().unwrap();
    db.close().unwrap();
    let db = Database::open(sb.paths.clone()).unwrap();
    assert_eq!(db.revision().unwrap(), revision);
    assert_eq!(super::stored::read(db.c(), target.track).unwrap(), before);
    db.close().unwrap();
}

#[test]
#[cfg(not(feature = "application-queue-tests"))]
fn integration_review_details_mixed_large_bases_share_reply_and_retiring_ui_admission() {
    use crate::library_fields::snapshot::{ExtractionBasis, FieldState};
    use crate::ui::metadata_ui::details_text::DetailsTextRows;
    use crate::worker::metadata::budget::*;
    use slint::{Model, ModelRc};
    let (_sandbox, db, target) = fixture();
    let mut registry = FieldRegistry::default();
    while registry.fields.len() < MAX_FIELDS {
        registry
            .add_custom(format!("History {}", registry.fields.len()))
            .unwrap();
    }
    for field in registry.fields.iter_mut().skip(1) {
        field.selectors = Default::default();
        field.value_kind = Some(crate::library_fields::FieldValueKind::TextList);
    }
    registry = registry.normalized().unwrap();
    let mut settings = Settings::default();
    settings.metadata = crate::settings::MetadataSettings::from_registry(registry.clone()).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    let mut expected = Vec::new();
    for field in registry.fields.iter().skip(1) {
        let mut captured = registry.clone();
        captured
            .fields
            .retain(|f| f.id == FieldId::TITLE || f.id == field.id);
        captured.roles.artist = captured.roles.artist.filter(|id| *id == field.id);
        captured.roles.lyrics = captured.roles.lyrics.filter(|id| *id == field.id);
        for role in &mut captured.roles.information.as_mut().unwrap().fields {
            *role = role.filter(|id| *id == field.id);
        }
        let definition = captured
            .fields
            .iter_mut()
            .find(|f| f.id == field.id)
            .unwrap();
        // Near the admitted 33,792-byte field draft, with JSON expansion and
        // distinct historical identities. The current document remains small.
        for n in 0..MAX_SELECTORS {
            let suffix = char::from(b'A' + n as u8);
            for family in [NativeFamily::Vorbis, NativeFamily::Ape] {
                definition.selectors[family.index()].push(NativeSelector::Text {
                    key: format!("{}{suffix}", "\\".repeat(127)),
                });
            }
            definition.selectors[NativeFamily::Id3v2.index()].push(NativeSelector::Id3UserText {
                description: format!("{}{suffix}", "\u{1}".repeat(127)),
            });
            definition.selectors[NativeFamily::Mp4.index()].push(NativeSelector::Mp4Freeform {
                mean: format!("{}{suffix}", "\u{1}".repeat(60)),
                name: format!("{}{suffix}", "\u{2}".repeat(60)),
            });
            definition.selectors[NativeFamily::RiffInfo.index()].push(NativeSelector::Text {
                key: format!("I{n:03}"),
            });
        }
        let draft = definition
            .selectors
            .iter()
            .flatten()
            .map(|s| s.editor_line().len() + 1)
            .sum::<usize>()
            + definition.name.len();
        assert!(
            draft > MAX_DRAFT_BYTES * 95 / 100 && draft <= MAX_DRAFT_BYTES,
            "draft={draft}"
        );
        captured = captured.normalized().unwrap();
        let basis = ExtractionBasis::capture(&captured, field.id).unwrap();
        assert!(serde_json::to_vec(&basis).unwrap().len() > 32 * 1024);
        let selector = basis.selectors[0][0].clone();
        let value = FieldValue {
            text: format!("Field {} {}", field.id.get(), "v".repeat(480)),
            origin: ValueOrigin {
                family: NativeFamily::Vorbis,
                selector,
                id3_version: None,
                occurrence: 0,
                data_type: None,
                original_text: None, value_position: None, original_code: None,
            },
            typed: None,
            warnings: vec![],
        };
        let snapshot = FieldSnapshot {
            mapping: captured,
            adapter: format!("mixed-history/{}", field.id.get()),
            fields: vec![SelectedField {
                id: field.id,
                values: vec![value.clone()],
            }],
        };
        assert!(
            db.apply_field_snapshot(
                &stage1_target(&db, &target),
                &snapshot,
                &AtomicBool::new(false)
            )
            .unwrap()
        );
        expected.push((basis, value));
    }
    let budget = DetailsBudget::default();
    let first = db
        .metadata_details_admitted(target.track, 0, None, budget.reserve().unwrap())
        .unwrap()
        .unwrap();
    assert!(first.mixed_provenance && first.applied_file_bytes.is_none());
    assert_eq!(first.field_states.len(), MAX_FIELDS);
    assert_eq!(first.field_states[0].state, FieldState::Unread);
    for (state, (basis, _)) in first.field_states.iter().skip(1).zip(&expected) {
        assert_eq!(state.basis.as_ref(), Some(basis));
        assert_eq!(state.state, FieldState::MediaComplete);
        assert!(state.pending);
        assert_eq!(
            state.receipt.as_ref().unwrap().adapter,
            format!("mixed-history/{}", basis.field.get())
        );
    }
    assert!(first.retained_payload_bytes() > 256 * 1024);
    assert!(first.retained_payload_bytes() <= DETAILS_REPLY_BYTES);
    let body = DetailsTextRows::capture(&first, &registry)
        .unwrap()
        .unwrap();
    assert!(body.text.len() > 1024 * 1024 && body.text.len() <= DETAILS_TEXT_BYTES);
    for (basis, _) in &expected {
        for selector in basis.selectors.iter().flatten() {
            assert!(body.text.contains(selector.editor_line().as_str()));
        }
        assert!(body.text.contains(
            format!("Successful adapter: mixed-history/{};", basis.field.get()).as_str()
        ));
    }
    let second_projection = DetailsTextRows::capture(&first, &registry)
        .unwrap()
        .unwrap();
    assert!(
        DetailsTextRows::capture(&first, &registry)
            .unwrap()
            .is_none()
    );
    drop(second_projection);
    let held: ModelRc<slint::SharedString> = ModelRc::new(body);
    let accessible_held = held.clone();
    let second = db
        .metadata_details_admitted(
            target.track,
            first.next_after_value.unwrap(),
            Some(first.metadata_revision),
            budget.reserve().unwrap(),
        )
        .unwrap()
        .unwrap();
    assert!(second.next_after_value.is_none());
    assert!(second.retained_payload_bytes() <= DETAILS_REPLY_BYTES);
    let values = first
        .field_values
        .as_ref()
        .unwrap()
        .iter()
        .chain(second.field_values.as_ref().unwrap())
        .map(|v| (v.field, v.value.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        values,
        expected
            .iter()
            .map(|(basis, value)| (basis.field, value.clone()))
            .collect::<Vec<_>>()
    );
    assert!(budget.reserve().is_none());
    assert_eq!(budget.reserved_bytes(), DETAILS_SLOTS * DETAILS_PAGE_BYTES);
    drop(second);
    drop(first);
    assert_eq!(budget.reserved_bytes(), DETAILS_PAGE_BYTES);
    assert_eq!(accessible_held.row_data(0), held.row_data(0));
    assert!(
        accessible_held
            .row_data(0)
            .unwrap()
            .contains("Selected field provenance: Mixed")
    );
    drop(held);
    assert_eq!(budget.reserved_bytes(), DETAILS_PAGE_BYTES);
    drop(accessible_held);
    assert_eq!(budget.reserved_bytes(), 0);
}
fn scalar(db: &Database, sql: &str) -> i64 {
    db.c().query_row(sql, [], |r| r.get(0)).unwrap()
}
#[test]
fn field_integration_dynamic_attempt_uses_original_whole_snapshot_transaction() {
    use crate::database::metadata::TextAttempt;
    let (_sandbox, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    let row = || {
        db.c()
            .query_row(
                "SELECT path_key,original_path,file_bytes,modified_ns FROM tracks",
                [],
                |r| {
                    Ok(super::super::import::ImportRow {
                        path_key: r.get(0)?,
                        original_path: r.get(1)?,
                        title: String::new(),
                        artist: String::new(),
                        album: String::new(),
                        date: String::new(),
                        sort_key: String::new(),
                        search_key: String::new(),
                        duration_frames: None,
                        sample_rate: None,
                        channels: None,
                        file_bytes: r.get(2)?,
                        modified_ns: r.get(3)?,
                    })
                },
            )
            .unwrap()
    };
    let mut good = snapshot();
    good.adapter = crate::library_fields::FIELD_ADAPTER_ID.into();
    let complete = TextAttempt::read_fields(
        FieldReadOutcome::Complete {
            snapshot: good,
            stats: Default::default(),
        },
        1,
    );
    db.apply_text_batch(&[row()], &[complete], None, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(scalar(&db, "SELECT count(*) FROM field_snapshots"), 1);
    assert_eq!(scalar(&db, "SELECT count(*) FROM field_value_origins"), 1);
    let groups_before: Vec<(String, i64, i64, bool)> = db
        .c()
        .prepare("SELECT m.field,m.group_id,m.ordinal,g.missing FROM field_group_members m JOIN field_groups g ON g.id=m.group_id ORDER BY m.field,m.ordinal")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut expected_fields = stage1_current_default_field_ids().into_iter()
        .map(FieldId::storage_key).collect::<Vec<_>>();
    expected_fields.sort();
    assert_eq!(groups_before.iter().map(|g| g.0.clone()).collect::<Vec<_>>(), expected_fields);
    // Every active empty field, including Lyrics, has Unknown membership.
    // Only Artist has a selected value in this complete synthetic observation.
    assert!(groups_before.iter().all(|g| g.2 == 0 && g.3 == (g.0 != "artist")));
    let previous = scalar(&db, "SELECT snapshot_revision FROM track_metadata");
    let partial = TextAttempt::read_fields(
        FieldReadOutcome::Partial {
            reason: "generated incomplete read",
            stats: Default::default(),
        },
        2,
    );
    db.apply_text_batch(&[row()], &[partial], None, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(scalar(&db, "SELECT applied_mapping FROM track_metadata"), 1);
    assert_eq!(
        scalar(&db, "SELECT snapshot_revision FROM track_metadata"),
        previous
    );
    assert_eq!(scalar(&db, "SELECT count(*) FROM selected_values"), 1);
    let groups_after: Vec<(String, i64, i64, bool)> = db
        .c()
        .prepare("SELECT m.field,m.group_id,m.ordinal,g.missing FROM field_group_members m JOIN field_groups g ON g.id=m.group_id ORDER BY m.field,m.ordinal")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(groups_after, groups_before);
    db.validate_group_population().unwrap();
    assert_eq!(
        db.c()
            .query_row(
                "SELECT artist FROM tracks WHERE id=?1",
                [target.track.get()],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        "Last good 演奏者"
    );
    db.close().unwrap();
}
#[test]
fn field_foundation_storage_reopen_checks_full_snapshot_and_projection_bytes() {
    let (sandbox, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false))
        .unwrap();
    db.validate_field_snapshots().unwrap();
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.c()
        .execute(
            "UPDATE field_projections SET sort_key=x'010000' WHERE field='artist'",
            [],
        )
        .unwrap();
    db.close().unwrap();
    let before = std::fs::read(sandbox.paths.database_path()).unwrap();
    assert!(Database::open(sandbox.paths.clone()).is_err());
    assert_eq!(
        std::fs::read(sandbox.paths.database_path()).unwrap(),
        before
    );
}
#[test]
fn field_foundation_storage_unsaved_candidate_and_changed_object_cannot_publish() {
    let (_sandbox, db, target) = fixture();
    let mut unsaved = Settings::default();
    unsaved.volume_percent = 17;
    assert!(
        db.install_field_registry(&unsaved)
            .unwrap_err()
            .to_string()
            .contains("admitted saved settings")
    );
    assert_eq!(scalar(&db, "SELECT count(*) FROM field_registry"), 0);
    let changed = SnapshotTarget {
        object_key: vec![42],
        ..target.clone()
    };
    assert!(
        !db.apply_field_snapshot(&changed, &snapshot(), &AtomicBool::new(false))
            .unwrap()
    );
    assert_eq!(scalar(&db, "SELECT count(*) FROM selected_values"), 0);
    db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false))
        .unwrap();
    db.c().execute_batch("DELETE FROM field_projections; DELETE FROM field_value_origins; DELETE FROM field_snapshots;").unwrap();
    assert!(db.validate_field_snapshots().is_err()); // DB13 state cannot outlive its snapshot marker.
    db.c()
        .execute("DELETE FROM field_snapshot_fields", [])
        .unwrap();
    db.validate_field_snapshots().unwrap();
    db.c()
        .execute("UPDATE selected_values SET field='custom_13'", [])
        .unwrap();
    assert!(db.validate_field_snapshots().is_err());
    db.close().unwrap();
}
#[test]
fn field_foundation_storage_mirror_exact_document_delete_restore_and_failed_install() {
    let (_sandbox, db, target) = fixture();
    let mut settings = Settings::default();
    let original = db.install_field_registry(&settings).unwrap();
    assert_eq!(db.install_field_registry(&settings).unwrap(), original);
    let active_ids = db.c().prepare("SELECT stable_id FROM field_definitions WHERE active=1 ORDER BY position")
        .unwrap().query_map([], |r| r.get::<_, u64>(0)).unwrap()
        .map(|id| FieldId::new(id.unwrap()).unwrap()).collect::<Vec<_>>();
    assert_eq!(active_ids, stage1_current_default_field_ids());
    let snapshot = snapshot();
    assert!(
        db.apply_field_snapshot(&target, &snapshot, &AtomicBool::new(false))
            .unwrap()
    );
    let mut registry = settings.metadata.registry().unwrap();
    registry.delete(FieldId::ARTIST).unwrap();
    registry = registry
        .saved_after(&settings.metadata.registry().unwrap())
        .unwrap();
    settings.metadata = crate::settings::MetadataSettings::from_registry(registry).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) FROM selected_values v JOIN field_definitions d ON d.field=v.field WHERE d.active=1"
        ),
        0
    );
    assert_eq!(scalar(&db, "SELECT count(*) FROM selected_values"), 1);
    let mut restored = settings.metadata.registry().unwrap();
    restored = restored.reset_fields().unwrap();
    restored = restored
        .saved_after(&settings.metadata.registry().unwrap())
        .unwrap();
    settings.metadata = crate::settings::MetadataSettings::from_registry(restored).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) FROM selected_values v JOIN field_definitions d ON d.field=v.field WHERE d.active=1"
        ),
        1
    );
    let before: Vec<u8> = db
        .c()
        .query_row("SELECT document FROM field_registry", [], |r| r.get(0))
        .unwrap();
    settings.volume_percent = 42;
    save(&db, &settings);
    db.c().commit_hook(Some(|| true));
    assert!(db.install_field_registry(&settings).is_err());
    db.c().commit_hook(None::<fn() -> bool>);
    assert_eq!(
        db.c()
            .query_row("SELECT document FROM field_registry", [], |r| r
                .get::<_, Vec<u8>>(0))
            .unwrap(),
        before
    );
    db.validate_field_registry().unwrap();
    db.close().unwrap();
}
#[test]
fn field_foundation_storage_whole_snapshot_invalid_stale_cancel_and_empty_clear() {
    let (_sandbox, db, target) = fixture();
    let good = snapshot();
    assert!(
        db.apply_field_snapshot(&target, &good, &AtomicBool::new(false))
            .unwrap()
    );
    let revision = scalar(&db, "SELECT revision FROM track_metadata") as u64;
    let target = SnapshotTarget {
        metadata_revision: revision,
        ..target.clone()
    };
    let mut invalid = good.clone();
    invalid.fields[1].values[0].typed = Some(TypedValue::Number(1));
    assert!(
        db.apply_field_snapshot(&target, &invalid, &AtomicBool::new(false))
            .is_err()
    );
    assert!(
        db.apply_field_snapshot(&target, &good, &AtomicBool::new(true))
            .is_err()
    );
    assert!(
        !db.apply_field_snapshot(
            &SnapshotTarget {
                metadata_revision: 1,
                ..target.clone()
            },
            &good,
            &AtomicBool::new(false)
        )
        .unwrap()
    );
    assert_eq!(scalar(&db, "SELECT count(*) FROM selected_values"), 1);
    let mut empty = good.clone();
    empty.fields[1].values.clear();
    db.c().commit_hook(Some(|| true));
    assert!(
        db.apply_field_snapshot(&target, &empty, &AtomicBool::new(false))
            .is_err()
    );
    db.c().commit_hook(None::<fn() -> bool>);
    assert_eq!(scalar(&db, "SELECT count(*) FROM selected_values"), 1);
    assert!(
        db.apply_field_snapshot(&target, &empty, &AtomicBool::new(false))
            .unwrap()
    );
    assert_eq!(scalar(&db, "SELECT count(*) FROM selected_values"), 0);
    assert_eq!(scalar(&db, "SELECT count(*) FROM field_value_origins"), 0);
    db.close().unwrap();
}
#[test]
fn field_foundation_storage_sort_overflow_rejects_entire_snapshot_before_sql() {
    let (_sandbox, db, target) = fixture();
    let good = snapshot();
    db.apply_field_snapshot(&target, &good, &AtomicBool::new(false))
        .unwrap();
    let mut huge = good.clone();
    huge.fields[1].values = vec![
        FieldValue {
            text: "x".repeat(384),
            origin: good.fields[1].values[0].origin.clone(),
            typed: None,
            warnings: vec![]
        };
        128
    ];
    let target = SnapshotTarget {
        metadata_revision: scalar(&db, "SELECT revision FROM track_metadata") as u64,
        ..target.clone()
    };
    let error = db
        .apply_field_snapshot(&target, &huge, &AtomicBool::new(false))
        .unwrap_err()
        .to_string();
    assert!(error.contains("49184"));
    assert_eq!(scalar(&db, "SELECT count(*) FROM selected_values"), 1);
    db.close().unwrap();
}
#[test]
fn field_foundation_storage_old_and_mixed_formats_preserve_bytes() {
    for (db_version, settings_version) in [(14, 14), (15, 13)] {
        let sandbox = Sandbox::new("mixed-metadata-format");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        db.c().pragma_update(None, "user_version", db_version).unwrap();
        db.close().unwrap();
        let mut document = serde_json::to_value(Settings::default()).unwrap();
        document["schema_version"] = settings_version.into();
        let settings = serde_json::to_vec(&document).unwrap();
        std::fs::write(sandbox.paths.settings_path(), &settings).unwrap();
        let before = std::fs::read(sandbox.paths.database_path()).unwrap();
        assert!(Database::open(sandbox.paths.clone()).is_err());
        assert_eq!(std::fs::read(sandbox.paths.database_path()).unwrap(), before);
        assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), settings);
    }
}
#[test]
fn field_foundation_storage_worker_mirror_ticket_and_lyric_lane_are_independent() {
    let sandbox = Sandbox::new("field-worker-lanes");
    let installation =
        Arc::new(crate::ownership::InstallationGuard::acquire(&sandbox.paths).unwrap());
    let worker = LibraryWorker::start_owned(sandbox.paths.clone(), installation.clone()).unwrap();
    let mut settings = Settings::default();
    settings.volume_percent = 42;
    crate::settings::save_settings_owned(&sandbox.paths, &settings, &installation).unwrap();
    let mut ticket = worker.try_install_fields(&settings).unwrap();
    assert!(worker.try_install_fields(&settings).is_err());
    let started = std::time::Instant::now();
    let ack = loop {
        if let Some(result) = ticket.try_complete() {
            break result.unwrap();
        }
        assert!(started.elapsed().as_secs() < 15);
        std::thread::yield_now();
    };
    assert_eq!(
        ack.document,
        crate::settings::serialized_settings(&settings).unwrap()
    );
    assert!(ticket.try_complete().is_none());
    drop(ticket);
    let client = worker.lyrics_authority();
    let request = crate::worker::lyrics_authority::Request {
        request_id: 1,
        document: crate::lyrics_contract::DocumentIdentity {
            track: TrackId::new(1).unwrap(),
            source_session: 1,
            incarnation: 1,
        },
        expected_metadata_revision: None,
    };
    let cancel = crate::worker::lyrics_authority::Cancellation::default();
    let reply = client.resolve(request, &cancel).unwrap();
    assert!(matches!(
        reply.observation(),
        crate::worker::lyrics_authority::Observation::Unavailable
    ));
    drop(reply);
    cancel.cancel();
    let reply = client.resolve(request, &cancel).unwrap();
    assert!(matches!(
        reply.observation(),
        crate::worker::lyrics_authority::Observation::Cancelled
    ));
    drop(reply);
    worker.shutdown().unwrap();
}

#[test]
fn final_integration_details_dynamic_custom_mp4_origin_and_retired_field_visibility() {
    let (_sandbox, db, target) = fixture();
    let mut selected = snapshot();
    let custom = selected
        .mapping
        .add_custom("Custom provenance".into())
        .unwrap();
    selected.mapping.fields.last_mut().unwrap().selectors[NativeFamily::Mp4.index()] =
        vec![NativeSelector::Mp4Freeform {
            mean: "org.example".into(),
            name: "role".into(),
        }];
    selected.fields.push(SelectedField {
        id: custom,
        values: vec![FieldValue {
            text: "Complete Unicode 値".into(),
            origin: ValueOrigin {
                family: NativeFamily::Mp4,
                selector: NativeSelector::Mp4Freeform {
                    mean: "org.example".into(),
                    name: "role".into(),
                },
                id3_version: None,
                occurrence: 3,
                data_type: Some(1),
                original_text: None, value_position: None, original_code: None,
            },
            typed: None,
            warnings: vec![],
        }],
    });
    let mut settings = Settings::default();
    settings.metadata.registry = selected.mapping.clone();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    assert!(
        db.apply_field_snapshot(&target, &selected, &AtomicBool::new(false))
            .unwrap()
    );
    let page = db.metadata_details(target.track, 0, None).unwrap().unwrap();
    assert_eq!(page.values.capacity(), 0, "Dynamic Details retains no unused legacy array");
    println!("DETAILS_UNUSED_LEGACY_ARRAY_BYTES {}", 16 * std::mem::size_of::<crate::worker::metadata::MetadataDetailValue>());
    let values = page.field_values.unwrap();
    let custom_value = values.iter().find(|v| v.field == custom).unwrap();
    assert_eq!(custom_value.value.text, "Complete Unicode 値");
    assert_eq!(custom_value.value.origin.occurrence, 3);
    assert_eq!(custom_value.value.origin.data_type, Some(1));
    assert!(values.iter().any(|v| v.field == FieldId::ARTIST));
    let previous = settings.metadata.registry().unwrap();
    let mut deleted = previous.clone();
    deleted.delete(FieldId::ARTIST).unwrap();
    let deleted = deleted.saved_after(&previous).unwrap();
    assert_eq!(deleted.roles.artist, None);
    assert_eq!(deleted.roles.revision, previous.roles.revision + 1);
    let mut stale_roles = deleted.clone();
    stale_roles.roles.revision = previous.roles.revision;
    let mut stale_settings = settings.clone();
    stale_settings.metadata = crate::settings::MetadataSettings::from_registry(stale_roles).unwrap();
    save(&db, &stale_settings);
    let stale_bytes = std::fs::read(db.paths.settings_path()).unwrap();
    let mirror_before = crate::settings::serialized_settings(&settings).unwrap();
    let snapshot_before = super::stored::read(db.c(), target.track).unwrap();
    assert!(matches!(db.install_field_registry(&stale_settings), Err(LibraryError::InvalidSchema)));
    let mirror_after: Vec<u8> = db.c().query_row("SELECT document FROM field_registry WHERE singleton=1", [], |r| r.get(0)).unwrap();
    assert_eq!(mirror_after, mirror_before);
    assert_eq!(super::stored::read(db.c(), target.track).unwrap(), snapshot_before);
    assert_eq!(std::fs::read(db.paths.settings_path()).unwrap(), stale_bytes);
    settings.metadata = crate::settings::MetadataSettings::from_registry(deleted).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    let page = db.metadata_details(target.track, 0, None).unwrap().unwrap();
    assert!(
        page.field_values
            .unwrap()
            .iter()
            .all(|v| v.field != FieldId::ARTIST)
    );
    db.close().unwrap();
}

fn stage1_target(db: &Database, old: &SnapshotTarget) -> SnapshotTarget {
    SnapshotTarget {
        metadata_revision: db
            .c()
            .query_row(
                "SELECT revision FROM track_metadata WHERE track_id=?1",
                [old.track.get()],
                |r| r.get(0),
            )
            .unwrap(),
        ..old.clone()
    }
}
#[test]
fn settings_library_stage1_first_artist_then_mixed_album_preserves_receipts() {
    use crate::library_fields::snapshot::FieldState;
    let (sandbox, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    let mut first = snapshot();
    first.fields.retain(|f| f.id == FieldId::ARTIST);
    assert!(
        db.apply_field_snapshot(&target, &first, &AtomicBool::new(false))
            .unwrap()
    );
    let page = db.metadata_details(target.track, 0, None).unwrap().unwrap();
    assert_eq!(
        page.field_states
            .iter()
            .find(|f| f.field == FieldId::ALBUM)
            .unwrap()
            .state,
        FieldState::Unread
    );
    let before = super::stored::read(db.c(), target.track).unwrap();
    let mut album = snapshot();
    album.adapter = "second-observation".into();
    album.fields.retain(|f| f.id == FieldId::ALBUM);
    album.fields[0].values.push(FieldValue {
        text: "Retained Album".into(),
        origin: ValueOrigin {
            family: NativeFamily::Vorbis,
            selector: NativeSelector::Text {
                key: "ALBUM".into(),
            },
            id3_version: None,
            occurrence: 0,
            data_type: None,
            original_text: None, value_position: None, original_code: None,
        },
        typed: None,
        warnings: vec![],
    });
    assert!(
        db.apply_field_snapshot(
            &stage1_target(&db, &target),
            &album,
            &AtomicBool::new(false)
        )
        .unwrap()
    );
    let after = super::stored::read(db.c(), target.track).unwrap();
    assert_eq!(
        before.fields[0],
        *after
            .fields
            .iter()
            .find(|f| f.basis.field == FieldId::ARTIST)
            .unwrap()
    );
    let page = db.metadata_details(target.track, 0, None).unwrap().unwrap();
    assert!(page.mixed_provenance);
    assert_eq!(page.adapter.as_deref(), Some("Mixed"));
    assert!(page.applied_file_bytes.is_none());
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.validate_field_snapshots().unwrap();
    db.close().unwrap();
}
#[test]
fn settings_library_stage1_scoped_overflow_stale_and_cancel_preserve_all() {
    let (_sandbox, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    let mut initial = snapshot();
    initial.fields[2].values = vec![FieldValue {
        text: "Album".into(),
        origin: ValueOrigin {
            family: NativeFamily::Vorbis,
            selector: NativeSelector::Text {
                key: "ALBUM".into(),
            },
            id3_version: None,
            occurrence: 0,
            data_type: None,
            original_text: None, value_position: None, original_code: None,
        },
        typed: None,
        warnings: vec![],
    }];
    db.apply_field_snapshot(&target, &initial, &AtomicBool::new(false))
        .unwrap();
    let before = super::stored::read(db.c(), target.track).unwrap();
    let mut scoped = snapshot();
    scoped.fields.retain(|f| f.id == FieldId::ARTIST);
    let value = scoped.fields[0].values[0].clone();
    scoped.fields[0].values = vec![value; 128];
    scoped.validate().unwrap();
    assert!(
        db.apply_field_snapshot(
            &stage1_target(&db, &target),
            &scoped,
            &AtomicBool::new(false)
        )
        .is_err()
    );
    assert!(
        !db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false))
            .unwrap()
    );
    assert!(
        db.apply_field_snapshot(
            &stage1_target(&db, &target),
            &snapshot(),
            &AtomicBool::new(true)
        )
        .is_err()
    );
    assert_eq!(super::stored::read(db.c(), target.track).unwrap(), before);
    db.validate_field_snapshots().unwrap();
    db.close().unwrap();
}
#[test]
fn settings_library_stage1_save_reclaims_deleted_rows_and_keeps_disabled_last_good() {
    use crate::library_fields::snapshot::FieldState;
    let (_sandbox, db, target) = fixture();
    let mut settings = Settings::default();
    db.install_field_registry(&settings).unwrap();
    db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false))
        .unwrap();
    let previous = settings.metadata.registry().unwrap();
    let mut registry = previous.clone();
    registry.fields[1].selectors = Default::default();
    registry.delete(FieldId::ALBUM).unwrap();
    registry = registry.saved_after(&previous).unwrap();
    settings.metadata = crate::settings::MetadataSettings::from_registry(registry).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    while !db.group_population_step(&AtomicBool::new(false)).unwrap() {}
    let stored = super::stored::read(db.c(), target.track).unwrap();
    let artist = stored
        .fields
        .iter()
        .find(|f| f.basis.field == FieldId::ARTIST)
        .unwrap();
    assert_eq!(artist.state, FieldState::MediaComplete);
    assert!(artist.receipt.is_some());
    assert_eq!(artist.selected.values[0].text, "Last good 演奏者");
    assert!(
        !stored
            .fields
            .iter()
            .any(|f| f.basis.field == FieldId::ALBUM)
    );
    db.validate_field_snapshots().unwrap();
    db.validate_group_population().unwrap();
    db.close().unwrap();
}
#[test]
fn settings_library_stage1_saved_ahead_and_lost_mirror_ack_recover_without_media() {
    let (sandbox, db, _target) = fixture();
    let mut settings = Settings::default();
    db.install_field_registry(&settings).unwrap();
    let token = db.maintenance_view().unwrap().pending_token;
    let previous = settings.metadata.registry().unwrap();
    let mut changed = previous.clone();
    changed.fields[1].selectors[0].reverse();
    changed.fields[1].selectors[0] = vec![NativeSelector::Text {
        key: "PERFORMER".into(),
    }];
    settings.metadata =
        crate::settings::MetadataSettings::from_registry(changed.saved_after(&previous).unwrap())
            .unwrap();
    save(&db, &settings);
    assert_eq!(db.maintenance_view().unwrap().pending_token, token);
    db.c().commit_hook(Some(|| true));
    assert!(db.install_field_registry(&settings).is_err());
    db.c().commit_hook(None::<fn() -> bool>);
    assert_eq!(db.maintenance_view().unwrap().pending_token, token);
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let view = worker.library_read_view();
    assert!(view.pending_token.0 > token.0);
    assert_eq!(worker.import_progress().request_id, 0);
    assert!(view.pending_fields.unwrap() > 0);
    worker.shutdown().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let token = db.maintenance_view().unwrap().pending_token;
    db.install_field_registry(&settings).unwrap();
    assert_eq!(db.maintenance_view().unwrap().pending_token, token);
    db.close().unwrap();
}
#[test]
fn settings_library_stage1_capture_cancel_restart_retry_retains_cohort_and_later_edits() {
    use crate::application::library_maintenance::*;
    let (sandbox, db, target) = fixture();
    let mut settings = Settings::default();
    db.install_field_registry(&settings).unwrap();
    let view = db.maintenance_view().unwrap();
    let captured = db
        .maintenance_capture(LibraryReadIntent::ForceAll(view.saved_token))
        .unwrap();
    assert_eq!(captured.registry, settings.metadata.registry().unwrap());
    assert!(
        db.maintenance_root(captured.operation_id, 0)
            .unwrap()
            .is_some()
    );
    db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false))
        .unwrap();
    assert!(
        db.maintenance_fields(captured.operation_id, target.track)
            .unwrap()
            .is_empty()
    );
    let previous = settings.metadata.registry().unwrap();
    let mut changed = previous.clone();
    changed.fields[1].selectors[0] = vec![NativeSelector::Text {
        key: "PERFORMER".into(),
    }];
    settings.metadata =
        crate::settings::MetadataSettings::from_registry(changed.saved_after(&previous).unwrap())
            .unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    assert_eq!(captured.registry, previous);
    // Abrupt restart after publication: no finishing reply and no automatic I/O.
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let view = db.maintenance_view().unwrap();
    assert!(view.retired);
    assert_eq!(
        view.retained_work_token,
        Some(RetainedWorkToken(captured.work_epoch))
    );
    let retry = db
        .maintenance_capture(LibraryReadIntent::RetryRemaining(
            view.retained_work_token.unwrap(),
            view.saved_token,
        ))
        .unwrap();
    assert_eq!(retry.work_epoch, captured.work_epoch);
    assert_ne!(retry.operation_id, captured.operation_id);
    assert_eq!(
        db.maintenance_fields(retry.operation_id, target.track)
            .unwrap(),
        vec![FieldId::ARTIST]
    );
    db.maintenance_finish(retry.operation_id, true).unwrap();
    assert!(db.maintenance_view().unwrap().retained_work_token.is_some());
    db.close().unwrap();
}
#[test]
fn settings_library_stage1_mapping_only_has_no_roots_and_force_zero_is_noop() {
    use crate::application::library_maintenance::*;
    let expected = stage1_current_default_field_ids();
    let (_sandbox, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    db.c()
        .execute("DELETE FROM maintenance_pending_roots", [])
        .unwrap();
    let view = db.maintenance_view().unwrap();
    let capture = db
        .maintenance_capture(LibraryReadIntent::ApplyPending(view.pending_token))
        .unwrap();
    assert!(
        db.maintenance_root(capture.operation_id, 0)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        db.maintenance_fields_scoped(capture.operation_id, target.track, &capture.fields)
            .unwrap(),
        expected
    );
    db.maintenance_finish(capture.operation_id, true).unwrap();
    db.close().unwrap();
    let sandbox = Sandbox::new("stage1-zero");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.install_field_registry(&Settings::default()).unwrap();
    let view = db.maintenance_view().unwrap();
    let capture = db
        .maintenance_capture(LibraryReadIntent::ForceAll(view.saved_token))
        .unwrap();
    assert!(
        db.maintenance_root(capture.operation_id, 0)
            .unwrap()
            .is_none()
    );
    db.maintenance_finish(capture.operation_id, false).unwrap();
    assert!(db.maintenance_view().unwrap().retained_work_token.is_none());
    db.close().unwrap();
    eprintln!("FIELD_FIXTURE_MAPPING_SUFFIX: mapping cancel and zero-track Force retired normally");
}

#[test]
fn settings_library_stage1_apply_keeps_retained_force_and_field_epoch_coverage() {
    use crate::application::library_maintenance::*;
    let expected = stage1_current_default_field_ids();
    let (sb, db, target) = fixture();
    let mut settings = Settings::default();
    db.install_field_registry(&settings).unwrap();
    let force = db
        .maintenance_capture(LibraryReadIntent::ForceAll(
            db.maintenance_view().unwrap().saved_token,
        ))
        .unwrap();
    let mut title = snapshot();
    title.fields.retain(|f| f.id == FieldId::TITLE);
    db.apply_field_snapshot(&target, &title, &AtomicBool::new(false))
        .unwrap();
    db.maintenance_finish(force.operation_id, true).unwrap();
    let old = settings.metadata.registry().unwrap();
    let mut changed = old.clone();
    changed.fields[1].selectors[0] = vec![NativeSelector::Text {
        key: "PERFORMER".into(),
    }];
    let custom = changed.add_custom("Later active field".into()).unwrap();
    changed.fields.last_mut().unwrap().selectors[0] = vec![NativeSelector::Text {
        key: "LATER".into(),
    }];
    settings.metadata =
        crate::settings::MetadataSettings::from_registry(changed.saved_after(&old).unwrap())
            .unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    let apply = db
        .maintenance_capture(LibraryReadIntent::ApplyPending(
            db.maintenance_view().unwrap().pending_token,
        ))
        .unwrap();
    assert_eq!(apply.work_epoch, force.work_epoch);
    assert!(!apply.force);
    let artist = FieldSnapshot {
        mapping: settings.metadata.registry().unwrap(),
        adapter: "fixture-apply".into(),
        fields: vec![
            SelectedField {
                id: FieldId::ARTIST,
                values: Vec::new(),
            },
            SelectedField {
                id: custom,
                values: vec![FieldValue {
                    text: "Later successful value".into(),
                    typed: None,
                    warnings: Vec::new(),
                    origin: ValueOrigin {
                        family: NativeFamily::Vorbis,
                        selector: NativeSelector::Text {
                            key: "LATER".into(),
                        },
                        occurrence: 0,
                        id3_version: None,
                        data_type: None,
                        original_text: None, value_position: None, original_code: None,
                    },
                }],
            },
        ],
    };
    db.apply_field_snapshot(
        &stage1_target(&db, &target),
        &artist,
        &AtomicBool::new(false),
    )
    .unwrap();
    db.maintenance_finish(apply.operation_id, false).unwrap();
    let view = db.maintenance_view().unwrap();
    assert_eq!(
        view.retained_work_token,
        Some(RetainedWorkToken(force.work_epoch))
    );
    let retry = db
        .maintenance_capture(LibraryReadIntent::RetryRemaining(
            view.retained_work_token.unwrap(),
            view.saved_token,
        ))
        .unwrap();
    assert_eq!(retry.registry, settings.metadata.registry().unwrap());
    assert_eq!(retry.registry.normalized().unwrap(), retry.registry);
    assert!(retry.registry.field(custom).is_some());
    assert_eq!(retry.fields, expected.iter().copied().filter(|id| *id != FieldId::ARTIST).collect::<Vec<_>>());
    assert!(!retry.fields.contains(&custom));
    let scope = db
        .maintenance_fields_scoped(retry.operation_id, target.track, &retry.fields)
        .unwrap();
    assert_eq!(scope, expected.into_iter().filter(|id| !matches!(*id, FieldId::TITLE | FieldId::ARTIST)).collect::<Vec<_>>());
    assert!(!scope.contains(&FieldId::TITLE));
    assert!(!scope.contains(&FieldId::ARTIST));
    let before = stored::read(db.c(), target.track)
        .unwrap()
        .fields
        .into_iter()
        .find(|f| f.basis.field == custom)
        .unwrap();
    let mut retry_snapshot = FieldSnapshot {
        mapping: retry.registry.clone(),
        adapter: "retry-fixture".into(),
        fields: Vec::new(),
    };
    retry_snapshot.fields = scope
        .iter()
        .map(|id| SelectedField {
            id: *id,
            values: Vec::new(),
        })
        .collect();
    db.apply_field_snapshot(
        &stage1_target(&db, &target),
        &retry_snapshot,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        stored::read(db.c(), target.track)
            .unwrap()
            .fields
            .into_iter()
            .find(|f| f.basis.field == custom)
            .unwrap(),
        before
    );
    db.maintenance_finish(retry.operation_id, true).unwrap();
    db.close().unwrap();
    let db = Database::open(sb.paths.clone()).unwrap();
    assert_eq!(
        stored::read(db.c(), target.track)
            .unwrap()
            .fields
            .into_iter()
            .find(|f| f.basis.field == custom)
            .unwrap(),
        before
    );
    db.close().unwrap();
    eprintln!("FIELD_FIXTURE_RETRY_SUFFIX: scoped publication preserves exact custom value/basis/receipt through reopen");
}
#[test]
fn settings_library_stage1_strict_admission_rejects_normalized_basis_and_capture_drift_preserving_file()
 {
    for corruption in 0..3 {
        let (sb, db, target) = fixture();
        db.install_field_registry(&Settings::default()).unwrap();
        db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false))
            .unwrap();
        match corruption {
            0 => {
                let mut basis = crate::library_fields::snapshot::ExtractionBasis::capture(
                    &FieldRegistry::default(),
                    FieldId::ARTIST,
                )
                .unwrap();
                basis.selectors[0][0] = NativeSelector::Text {
                    key: "artist".into(),
                };
                db.c().execute("UPDATE field_read_bases SET document=?1 WHERE id=(SELECT basis_id FROM field_snapshot_fields WHERE field='artist')",[serde_json::to_vec(&basis).unwrap()]).unwrap();
            }
            1 => {
                db.c()
                    .execute("DELETE FROM library_maintenance", [])
                    .unwrap();
            }
            _ => {
                use crate::application::library_maintenance::*;
                db.maintenance_capture(LibraryReadIntent::ForceAll(
                    db.maintenance_view().unwrap().saved_token,
                ))
                .unwrap();
                db.c()
                    .execute("UPDATE library_maintenance SET capture=x'7b7d'", [])
                    .unwrap();
            }
        }
        db.close().unwrap();
        let before = std::fs::read(sb.paths.database_path()).unwrap();
        assert!(Database::open(sb.paths.clone()).is_err());
        assert_eq!(std::fs::read(sb.paths.database_path()).unwrap(), before);
    }
}
#[test]
fn settings_library_stage1_db12_is_refused_without_migration_or_reset() {
    let sb = Sandbox::new("stage1-db12-refusal");
    let db = Database::open(sb.paths.clone()).unwrap();
    db.c().pragma_update(None, "user_version", 12).unwrap();
    db.close().unwrap();
    let before = std::fs::read(sb.paths.database_path()).unwrap();
    assert!(matches!(
        Database::open(sb.paths.clone()),
        Err(LibraryError::InvalidSchema)
    ));
    assert_eq!(std::fs::read(sb.paths.database_path()).unwrap(), before);
}
#[test]
fn settings_library_stage1_legacy_details_remains_an_explicit_bridge() {
    let (_sb, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    db.c().execute("UPDATE track_metadata SET applied_mapping=1,adapter='legacy-fixture',snapshot_revision=1",[]).unwrap();
    db.c().execute("INSERT INTO selected_values VALUES(?1,0,'artist',0,'Legacy performer',0,'ARTIST',NULL,NULL,NULL,NULL,NULL,NULL,x'',NULL)",[target.track.get()]).unwrap();
    let page = db.metadata_details(target.track, 0, None).unwrap().unwrap();
    assert_eq!(page.adapter.as_deref(), Some("legacy-fixture"));
    assert_eq!(page.values.capacity(), 0, "Field bridge retains no unused legacy array");
    assert!(page.field_states.is_empty());
    assert_eq!(page.field_values.unwrap()[0].value.text, "Legacy performer");
    db.validate_field_snapshots().unwrap();
    db.close().unwrap();
}

#[test]
fn settings_library_stage1_capture_and_publication_commit_failures_keep_original_receipts() {
    use crate::application::library_maintenance::*;
    let expected = stage1_current_default_field_ids();
    let (_sb, db, target) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    let view = db.maintenance_view().unwrap();
    db.c().commit_hook(Some(|| true));
    assert!(
        db.maintenance_capture(LibraryReadIntent::ForceAll(view.saved_token))
            .is_err()
    );
    db.c().commit_hook(None::<fn() -> bool>);
    assert!(db.maintenance_view().unwrap().active_id.is_none());
    assert_eq!(
        scalar(&db, "SELECT next_operation FROM library_maintenance"),
        0
    );
    let capture = db
        .maintenance_capture(LibraryReadIntent::ForceAll(view.saved_token))
        .unwrap();
    db.c().commit_hook(Some(|| true));
    assert!(
        db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false))
            .is_err()
    );
    db.c().commit_hook(None::<fn() -> bool>);
    assert_eq!(scalar(&db, "SELECT count(*) FROM field_snapshot_fields"), 0);
    assert_eq!(scalar(&db, "SELECT count(*) FROM field_read_receipts"), 0);
    assert_eq!(
        db.maintenance_fields_scoped(capture.operation_id, target.track, &capture.fields)
            .unwrap(),
        expected
    );
    db.maintenance_finish(capture.operation_id, true).unwrap();
    db.close().unwrap();
    eprintln!("FIELD_FIXTURE_ROLLBACK_SUFFIX: capture/publication COMMIT refusals preserve receipts and cancel retires");
}

#[test]
fn split_values_storage_pending_scopes_groups_and_last_good_fences() {
    use crate::application::library_maintenance::LibraryReadIntent;
    let (_sandbox, db, target) = fixture();
    let mut initial = snapshot();
    initial.mapping.delimiters = Some(vec![]);
    initial.fields[1].values[0].text = "A; B".into();
    let mut settings = Settings::default();
    settings.metadata = crate::settings::MetadataSettings::from_registry(initial.mapping.clone()).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    db.apply_field_snapshot(&target, &initial, &AtomicBool::new(false)).unwrap();
    // The shared fixture deliberately leaves its synthetic registration pending.
    // Clear that unrelated work before exercising a policy-only Apply.
    db.c().execute("DELETE FROM maintenance_pending_roots", []).unwrap();
    let before = super::stored::read(db.c(), target.track).unwrap();
    let prior_target = stage1_target(&db, &target);
    let mut changed = initial.mapping.clone(); changed.delimiters = Some(vec![";".into()]);
    changed = changed.saved_after(&initial.mapping).unwrap();
    settings.metadata = crate::settings::MetadataSettings::from_registry(changed.clone()).unwrap();
    save(&db, &settings); db.install_field_registry(&settings).unwrap();
    assert_eq!(super::stored::read(db.c(), target.track).unwrap(), before, "Save must not replace selected values or receipts");
    let view = db.maintenance_view().unwrap();
    assert!(view.pending_fields.is_some_and(|n| n > 0));
    let capture = db.maintenance_capture(LibraryReadIntent::ApplyPending(view.pending_token)).unwrap();
    assert!(db.maintenance_root(capture.operation_id, 0).unwrap().is_none(), "Policy-only Apply must not enumerate registrations");
    let affected = db.maintenance_fields(capture.operation_id, target.track).unwrap();
    assert!(affected.contains(&FieldId::ARTIST) && affected.contains(&FieldId::ALBUM));
    assert!(!affected.contains(&FieldId::TITLE) && !affected.contains(&FieldId::LYRICS));
    let mut split = initial.clone(); split.mapping = changed;
    split.fields.retain(|f| f.id == FieldId::ARTIST);
    let value = split.fields[0].values[0].clone();
    split.fields[0].values = ["A", "B", "A"].into_iter().map(|text| FieldValue {text: text.into(), ..value.clone()}).collect();
    assert!(db.apply_field_snapshot(&prior_target, &split, &AtomicBool::new(false)).unwrap());
    let after = super::stored::read(db.c(), target.track).unwrap();
    assert_eq!(after.fields.iter().find(|f| f.basis.field == FieldId::ARTIST).unwrap().selected.values.len(), 3);
    for old in before.fields.iter().filter(|f| f.basis.field != FieldId::ARTIST) {
        assert_eq!(after.fields.iter().find(|f| f.basis.field == old.basis.field).unwrap(), old);
    }
    let labels: Vec<(String,u64)> = db.c().prepare("SELECT label,track_count FROM field_groups WHERE field='artist' AND missing=0 AND track_count>0 ORDER BY label").unwrap()
        .query_map([], |r| Ok((r.get(0)?,r.get(1)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(labels, [("A".into(),1),("B".into(),1)]);
    assert!(!db.apply_field_snapshot(&prior_target, &split, &AtomicBool::new(false)).unwrap());
    assert!(db.apply_field_snapshot(&stage1_target(&db,&target), &split, &AtomicBool::new(true)).is_err());
    let mut overflow = split.clone(); overflow.fields[0].values = vec![value;129];
    assert!(db.apply_field_snapshot(&stage1_target(&db,&target), &overflow, &AtomicBool::new(false)).is_err());
    assert_eq!(super::stored::read(db.c(), target.track).unwrap(), after);
    split.fields[0].values.clear();
    assert!(db.apply_field_snapshot(&stage1_target(&db,&target), &split, &AtomicBool::new(false)).unwrap());
    assert!(super::stored::read(db.c(), target.track).unwrap().fields.iter().find(|f| f.basis.field == FieldId::ARTIST).unwrap().selected.values.is_empty());
    db.maintenance_finish(capture.operation_id, true).unwrap();
    db.validate_field_snapshots().unwrap(); db.close().unwrap();
}
#[test]
fn split_values_historical_stored_basis_is_unchanged_by_scoped_new_policy_read() {
    let (sandbox, db, target) = fixture(); db.install_field_registry(&Settings::default()).unwrap();
    let mut legacy = snapshot(); legacy.mapping.delimiters = None;
    for f in &mut legacy.mapping.fields { if f.value_kind() != crate::library_fields::FieldValueKind::Number { f.split_values = None; } }
    legacy.fields[1].values[0].text = "Historical; Artist".into();
    db.apply_field_snapshot(&target,&legacy,&AtomicBool::new(false)).unwrap();
    let basis_bytes = |db: &Database| db.c().query_row("SELECT b.document FROM field_snapshot_fields f JOIN field_read_bases b ON b.id=f.basis_id WHERE f.track_id=?1 AND f.field='artist'",[target.track.get()],|r|r.get::<_,Vec<u8>>(0)).unwrap();
    let original = basis_bytes(&db);
    assert!(!String::from_utf8_lossy(&original).contains("split_delimiters"));
    let mut fresh = snapshot(); fresh.fields.retain(|f| f.id == FieldId::ALBUM);
    db.apply_field_snapshot(&stage1_target(&db,&target),&fresh,&AtomicBool::new(false)).unwrap();
    assert_eq!(basis_bytes(&db),original);
    db.validate_field_snapshots().unwrap(); db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(basis_bytes(&db),original); db.validate_field_snapshots().unwrap(); db.close().unwrap();
}

#[test]
fn split_values_old_active_mirror_is_refused_without_rewriting_storage() {
    for old_version in [true,false] {
        let (sandbox,db,_target)=fixture(); let settings=Settings::default();save(&db,&settings);db.install_field_registry(&settings).unwrap();
        let mut old=serde_json::to_value(&settings).unwrap();
        if old_version {old["schema_version"]=10.into();}
        else {old["metadata"].as_object_mut().unwrap().remove("delimiters");}
        db.c().execute("UPDATE field_registry SET document=?1",[serde_json::to_vec(&old).unwrap()]).unwrap();
        db.close().unwrap();
        let original_db=std::fs::read(sandbox.paths.database_path()).unwrap();
        let original_settings=std::fs::read(sandbox.paths.settings_path()).unwrap();
        assert!(Database::open(sandbox.paths.clone()).is_err());
        assert_eq!(std::fs::read(sandbox.paths.database_path()).unwrap(),original_db);
        assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(),original_settings);
    }
}

#[test]
fn scoped_number_attempt_diagnostic_obeys_stale_cancel_and_complete_empty_fences() {
    use crate::{
        database::metadata::TextAttempt,
        library_fields::{decimal::NumberError, snapshot::NumberDiagnostic},
        worker::metadata::AttemptStatus,
    };
    let (_sandbox, db, original) = fixture();
    db.install_field_registry(&Settings::default()).unwrap();
    let cancelled = AtomicBool::new(false);
    let id = FieldId::TRACK_NUMBER;
    let good = |text: &str| FieldValue {
        text: text.into(),
        origin: ValueOrigin {
            family: NativeFamily::Vorbis,
            selector: NativeSelector::component(0, "TRACKNUMBER"),
            id3_version: None,
            occurrence: 0,
            data_type: None,
            original_text: Some(text.into()),
            value_position: None,
            original_code: None,
        },
        typed: Some(TypedValue::Decimal(text.into())),
        warnings: vec![],
    };
    let mut snapshot = snapshot();
    let mapping = snapshot.mapping.extraction_revision;
    snapshot.fields.iter_mut().find(|f| f.id == id).unwrap().values.push(good("5.5"));
    assert!(db.apply_field_snapshot(&original, &snapshot, &cancelled).unwrap());
    let before = db.metadata_details(original.track, 0, None).unwrap().unwrap();
    let receipt = |details: &crate::worker::metadata::MetadataDetails, id| {
        details.field_states.iter().find(|f| f.field == id).unwrap().receipt.clone()
    };
    let number_receipt = receipt(&before, id);
    let artist_receipt = receipt(&before, FieldId::ARTIST);
    drop(before);

    let (ceiling, _) = db.begin_metadata_refresh_adapter(81, mapping, FIELD_ADAPTER_ID).unwrap();
    let old_target = db.metadata_target(0, ceiling).unwrap().unwrap();
    let diagnostic = |reason| TextAttempt::read_fields(FieldReadOutcome::InvalidNumber {
        diagnostic: Box::new(NumberDiagnostic {
            field: id,
            mapping,
            adapter: FIELD_ADAPTER_ID.into(),
            family: NativeFamily::Vorbis,
            selector: NativeSelector::component(0, "TRACKNUMBER"),
            occurrence: 0,
            value_position: None,
            reason,
        }),
        stats: Default::default(),
    }, mapping);
    assert!(db.commit_metadata_refresh(&old_target, 81, None, &diagnostic(NumberError::Malformed), &cancelled).unwrap());
    assert!(!db.commit_metadata_refresh(&old_target, 81, None, &diagnostic(NumberError::NonAscii), &cancelled).unwrap());

    let current = db.metadata_target(0, ceiling).unwrap().unwrap();
    let cancel = AtomicBool::new(true);
    assert!(matches!(
        db.commit_metadata_refresh(&current, 81, None, &diagnostic(NumberError::NonAscii), &cancel),
        Err(LibraryError::ImportCancelled)
    ));
    let failed = db.metadata_details(original.track, 0, None).unwrap().unwrap();
    assert_eq!(failed.attempt_status, Some(AttemptStatus::Failed));
    assert_eq!(failed.diagnostic.as_ref().unwrap().reason, NumberError::Malformed);
    assert_eq!(receipt(&failed, id), number_receipt);
    assert_eq!(receipt(&failed, FieldId::ARTIST), artist_receipt);
    assert_eq!(failed.field_values.as_ref().unwrap().iter().find(|v| v.field == id).unwrap().value, good("5.5"));
    drop(failed);

    snapshot.adapter = FIELD_ADAPTER_ID.into();
    snapshot.fields.retain(|field| field.id == id);
    snapshot.fields[0].values.clear();
    let complete = TextAttempt::read_fields(FieldReadOutcome::Complete { snapshot, stats: Default::default() }, mapping);
    let (ceiling, _) = db.begin_metadata_refresh_adapter(82, mapping, FIELD_ADAPTER_ID).unwrap();
    let current = db.metadata_target(0, ceiling).unwrap().unwrap();
    assert!(db.commit_metadata_refresh(&current, 82, None, &complete, &cancelled).unwrap());
    let after = db.metadata_details(original.track, 0, None).unwrap().unwrap();
    assert_eq!(after.attempt_status, Some(AttemptStatus::Complete));
    assert!(after.diagnostic.is_none());
    assert_ne!(receipt(&after, id), number_receipt);
    assert_eq!(receipt(&after, FieldId::ARTIST), artist_receipt);
    assert!(after.field_values.as_ref().unwrap().iter().all(|v| v.field != id));
    db.close().unwrap();
}

#[test]
fn deep_review_save_disabled_mapping_keeps_last_good_until_apply() {
    use crate::application::library_maintenance::LibraryReadIntent;
    let (sandbox, db, target) = fixture();
    let mut settings = Settings::default();
    db.install_field_registry(&settings).unwrap();
    db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false)).unwrap();
    let before = stored::read(db.c(), target.track).unwrap();
    let old = settings.metadata.registry().unwrap();
    let mut next = old.clone();
    next.roles.lyrics = Some(FieldId::ARTIST);
    next.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap().selectors = Default::default();
    let next = next.saved_after(&old).unwrap();
    settings.metadata = crate::settings::MetadataSettings::from_registry(next.clone()).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    while !db.group_population_step(&AtomicBool::new(false)).unwrap() {}
    assert_eq!(stored::read(db.c(), target.track).unwrap(), before, "Save must preserve last-good values and receipts before Apply pending");
    assert_eq!(db.maintenance_view().unwrap().pending_fields, Some(1));
    assert_eq!(db.lyric_role_text(target.track).unwrap(), RoleText::Present {
        field: FieldId::ARTIST, text: "Last good 演奏者".into(),
    });
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(stored::read(db.c(), target.track).unwrap(), before);
    assert!(matches!(db.lyric_role_text(target.track).unwrap(), RoleText::Present { .. }));
    let operation = db.maintenance_capture(LibraryReadIntent::ApplyPending(db.maintenance_view().unwrap().pending_token)).unwrap();
    assert_eq!(db.maintenance_fields(operation.operation_id, target.track).unwrap(), [FieldId::ARTIST]);
    db.begin_metadata_refresh_adapter(operation.operation_id, next.extraction_revision, FIELD_ADAPTER_ID).unwrap();
    db.maintenance_configure(operation.operation_id, target.track, &[FieldId::ARTIST], operation.operation_id, next.extraction_revision).unwrap();
    db.maintenance_finish(operation.operation_id, false).unwrap();
    let after = stored::read(db.c(), target.track).unwrap();
    let artist = after.fields.iter().find(|f| f.basis.field == FieldId::ARTIST).unwrap();
    assert!(artist.selected.values.is_empty());
    assert!(artist.receipt.is_none());
    assert_eq!(artist.state, crate::library_fields::snapshot::FieldState::ConfiguredEmpty);
    assert_eq!(db.lyric_role_text(target.track).unwrap(), RoleText::Empty);
    for old_field in before.fields.iter().filter(|f| f.basis.field != FieldId::ARTIST) {
        assert_eq!(after.fields.iter().find(|f| f.basis.field == old_field.basis.field), Some(old_field));
    }
    assert_eq!(db.maintenance_view().unwrap().pending_fields, Some(0));
    db.close().unwrap();
}

#[test]
fn deep_review_pending_mapping_keeps_a_successful_empty_role_observation() {
    let (sandbox, db, target) = fixture();
    let mut settings = Settings::default();
    let old = settings.metadata.registry().unwrap();
    let mut registry = old.clone();
    registry.roles.lyrics = Some(FieldId::ARTIST);
    let registry = registry.saved_after(&old).unwrap();
    settings.metadata = crate::settings::MetadataSettings::from_registry(registry.clone()).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    assert_eq!(db.lyric_role_text(target.track).unwrap(), RoleText::Unavailable);
    let mut empty = snapshot();
    empty.mapping = registry.clone();
    empty.fields[1].values.clear();
    db.apply_field_snapshot(&target, &empty, &AtomicBool::new(false)).unwrap();
    assert_eq!(db.lyric_role_text(target.track).unwrap(), RoleText::Empty);
    let before = stored::read(db.c(), target.track).unwrap();
    let mut changed = registry.clone();
    changed.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap().selectors[0]
        = vec![NativeSelector::Text { key: "NEW_ARTIST".into() }];
    settings.metadata = crate::settings::MetadataSettings::from_registry(changed.saved_after(&registry).unwrap()).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    while !db.group_population_step(&AtomicBool::new(false)).unwrap() {}
    assert_eq!(db.lyric_role_text(target.track).unwrap(), RoleText::Empty,
        "A pending basis does not turn a successful empty observation into unread data");
    assert_eq!(stored::read(db.c(), target.track).unwrap(), before);
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(db.lyric_role_text(target.track).unwrap(), RoleText::Empty);
    assert_eq!(stored::read(db.c(), target.track).unwrap(), before);
    let current = settings.metadata.registry().unwrap();
    let mut enabled = current.clone();
    enabled.roles.lyrics = Some(FieldId::LYRICS);
    enabled.fields.iter_mut().find(|f| f.id == FieldId::LYRICS).unwrap().selectors[0]
        = vec![NativeSelector::Text { key: "CUSTOM_LYRICS".into() }];
    settings.metadata = crate::settings::MetadataSettings::from_registry(enabled.saved_after(&current).unwrap()).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    assert_eq!(db.lyric_role_text(target.track).unwrap(), RoleText::Unavailable,
        "ConfiguredEmpty cannot stand in for a first successful media read after enabling extraction");
    db.close().unwrap();
}

#[test]
fn deep_review_origin_order_corruption_refused_without_rewriting() {
    let (sandbox, db, target) = fixture();
    let mut selected = snapshot();
    let values = &mut selected.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap().values;
    values[0].origin.occurrence = 1;
    let mut second = values[0].clone();
    second.text = "Second artist".into();
    second.origin.occurrence = 2;
    values.push(second);
    db.install_field_registry(&Settings::default()).unwrap();
    db.apply_field_snapshot(&target, &selected, &AtomicBool::new(false)).unwrap();
    db.validate_field_snapshots().unwrap();
    let mut invalid = selected.fields[1].values[1].origin.clone();
    invalid.occurrence = 0;
    db.c().execute("UPDATE field_value_origins SET origin=?2 WHERE track_id=?1 AND value_index=1", params![target.track.get(), serde_json::to_vec(&invalid).unwrap()]).unwrap();
    assert!(db.validate_field_snapshots().is_err());
    db.close().unwrap();
    let before = std::fs::read(sandbox.paths.database_path()).unwrap();
    assert!(Database::open(sandbox.paths.clone()).is_err());
    assert_eq!(std::fs::read(sandbox.paths.database_path()).unwrap(), before);
}

#[test]
fn deep_review_shared_id3_version_corruption_is_refused_without_rewriting() {
    let (sandbox, db, target) = fixture();
    let mut selected = snapshot();
    let artist = &mut selected.fields[1].values[0];
    artist.origin.family = NativeFamily::Id3v2;
    artist.origin.selector = NativeSelector::Text { key: "TPE1".into() };
    artist.origin.id3_version = Some(3);
    let mut album = artist.clone();
    album.origin.selector = NativeSelector::Text { key: "TALB".into() };
    album.origin.occurrence = 1;
    selected.fields[2].values.push(album);
    db.install_field_registry(&Settings::default()).unwrap();
    db.apply_field_snapshot(&target, &selected, &AtomicBool::new(false)).unwrap();
    db.validate_field_snapshots().unwrap();
    let mut invalid = selected.fields[2].values[0].origin.clone();
    invalid.id3_version = Some(4);
    db.c().execute("UPDATE field_value_origins SET origin=?1 WHERE track_id=1 AND value_index=1", [serde_json::to_vec(&invalid).unwrap()]).unwrap();
    db.c().execute("UPDATE selected_values SET id3_version=4 WHERE track_id=1 AND value_index=1", []).unwrap();
    assert!(db.validate_field_snapshots().is_err());
    db.close().unwrap();
    let before = std::fs::read(sandbox.paths.database_path()).unwrap();
    assert!(Database::open(sandbox.paths.clone()).is_err());
    assert_eq!(std::fs::read(sandbox.paths.database_path()).unwrap(), before);
}

fn deep_shared_numeric_snapshot() -> (FieldSnapshot, FieldId) {
    let mut snapshot = snapshot();
    let mut second_id = FieldId::TRACK_TOTAL;
    for (index, text) in ["5", "8"].into_iter().enumerate() {
        let id = snapshot.mapping.add_custom(format!("Shared component {index}")).unwrap();
        second_id = id;
        let definition = snapshot.mapping.fields.last_mut().unwrap();
        definition.value_kind = Some(FieldValueKind::Number);
        definition.split_values = Some(false);
        let selector = NativeSelector::component(index as u16, "NUMBER");
        definition.selectors[0] = vec![selector.clone()];
        snapshot.fields.push(SelectedField { id, values: vec![FieldValue {
            text: text.into(), typed: Some(TypedValue::Decimal(text.into())), warnings: vec![],
            origin: ValueOrigin {
                family: NativeFamily::Vorbis, selector, id3_version: None,
                occurrence: 1, data_type: None, original_text: Some("5/8".into()),
                value_position: None, original_code: None,
            },
        }] });
    }
    (snapshot, second_id)
}

#[test]
fn deep_review_shared_number_source_is_checked_per_original_read_receipt() {
    for corrupt in [false, true] {
        let (sandbox, db, target) = fixture();
        let (snapshot, id) = deep_shared_numeric_snapshot();
        let mut settings = Settings::default();
        settings.metadata = crate::settings::MetadataSettings::from_registry(snapshot.mapping.clone()).unwrap();
        save(&db, &settings);
        db.install_field_registry(&settings).unwrap();
        db.apply_field_snapshot(&target, &snapshot, &AtomicBool::new(false)).unwrap();
        let before = stored::read(db.c(), target.track).unwrap();
        let mut scoped = snapshot.clone();
        scoped.fields.retain(|f| f.id == id);
        scoped.fields[0].values[0].origin.original_text = Some("9/8".into());
        if corrupt {
            let origin = serde_json::to_vec(&scoped.fields[0].values[0].origin).unwrap();
            db.c().execute("UPDATE field_value_origins SET origin=?3 WHERE track_id=?1 AND value_index=(SELECT value_index FROM selected_values WHERE track_id=?1 AND field=?2)", params![target.track.get(), id.storage_key(), origin]).unwrap();
            assert!(db.validate_field_snapshots().is_err(), "One receipt cannot contain incompatible decoded sources");
        } else {
            // A newer scoped read must not rewrite the other field's last-good
            // source/receipt, even when both selectors share a native identity.
            db.apply_field_snapshot(&stage1_target(&db, &target), &scoped, &AtomicBool::new(false)).unwrap();
            let after = stored::read(db.c(), target.track).unwrap();
            for field in before.fields.iter().filter(|f| f.basis.field != id) {
                assert_eq!(after.fields.iter().find(|f| f.basis.field == field.basis.field), Some(field));
            }
            db.validate_field_snapshots().unwrap();
        }
        db.close().unwrap();
        let bytes = std::fs::read(sandbox.paths.database_path()).unwrap();
        if corrupt {
            assert!(Database::open(sandbox.paths.clone()).is_err());
            assert_eq!(std::fs::read(sandbox.paths.database_path()).unwrap(), bytes);
        } else {
            Database::open(sandbox.paths.clone()).unwrap().close().unwrap();
        }
    }
}

#[test]
fn deep_review_new_empty_field_waits_for_explicit_configuration_apply() {
    use crate::application::library_maintenance::LibraryReadIntent;
    let (_sandbox, db, target) = fixture();
    let mut settings = Settings::default();
    db.install_field_registry(&settings).unwrap();
    db.apply_field_snapshot(&target, &snapshot(), &AtomicBool::new(false)).unwrap();
    let before = stored::read(db.c(), target.track).unwrap();
    let old = settings.metadata.registry().unwrap();
    let mut registry = old.clone();
    let added = registry.add_custom("New empty field".into()).unwrap();
    registry = registry.saved_after(&old).unwrap();
    settings.metadata = crate::settings::MetadataSettings::from_registry(registry.clone()).unwrap();
    save(&db, &settings);
    db.install_field_registry(&settings).unwrap();
    while !db.group_population_step(&AtomicBool::new(false)).unwrap() {}
    assert_eq!(stored::read(db.c(), target.track).unwrap(), before);
    assert_eq!(db.maintenance_view().unwrap().pending_fields, Some(1));
    let operation = db.maintenance_capture(LibraryReadIntent::ApplyPending(db.maintenance_view().unwrap().pending_token)).unwrap();
    db.begin_metadata_refresh_adapter(operation.operation_id, registry.extraction_revision, FIELD_ADAPTER_ID).unwrap();
    db.maintenance_configure(operation.operation_id, target.track, &[added], operation.operation_id, registry.extraction_revision).unwrap();
    db.maintenance_finish(operation.operation_id, false).unwrap();
    let after = stored::read(db.c(), target.track).unwrap();
    assert_eq!(after.fields.len(), before.fields.len() + 1);
    assert_eq!(after.fields.last().unwrap().state, crate::library_fields::snapshot::FieldState::ConfiguredEmpty);
    assert!(after.fields.last().unwrap().receipt.is_none());
    assert_eq!(&after.fields[..before.fields.len()], before.fields.as_slice());
    db.close().unwrap();
}
