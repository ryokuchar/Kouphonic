use super::*;
use crate::{
    collections::selection::{MemberOrder, Source},
    database::tests::seed,
    library_fields::*,
    page::{FieldColumns, PageBudget},
    query::{Direction, Query},
    settings::{MetadataSettings, Settings},
    test_support::Sandbox,
};
fn fixture(count: usize, fields: usize) -> (Sandbox, Database, FieldRegistry, FieldId) {
    let sandbox = Sandbox::new("field-query");
    let mut db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, count).unwrap();
    // Current per-field read receipts require a finite source observation.
    // These are generated SQL facts; this fixture never reads a media file.
    db.c()
        .execute("UPDATE tracks SET file_bytes=1,modified_ns=1", [])
        .unwrap();
    let mut registry = FieldRegistry::default();
    let custom = registry.add_custom("Hidden custom".into()).unwrap();
    while registry.fields.len() < fields {
        registry
            .add_custom(format!("Field {}", registry.fields.len()))
            .unwrap();
    }
    for field in registry.fields.iter_mut().filter(|f| !FieldId::INITIAL_FIELDS.contains(&f.id)) {
        field.selectors[0] = vec![NativeSelector::Text {
            key: format!("CUSTOM{}", field.id.get()),
        }];
        field.songs = false;
    }
    let mut settings = Settings::default();
    settings.metadata = MetadataSettings::from_registry(registry.clone()).unwrap();
    crate::settings::save_settings_owned(&db.paths, &settings, db.installation.as_ref().unwrap())
        .unwrap();
    db.install_field_registry(&settings).unwrap();
    let path = r"D:\generated\Untitled 😀.flac"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    db.c()
        .execute("UPDATE tracks SET original_path=?1", [path])
        .unwrap();
    // Match the production worker's Ready handoff before runtime fixture work;
    // otherwise large query fixtures keep spending the startup-only SQL budget.
    db.finish_startup();
    db.set_cancellation(|| false);
    (sandbox, db, registry, custom)
}
fn put(
    tx: &rusqlite::Transaction<'_>,
    registry: &FieldRegistry,
    id: i64,
    data: &[(FieldId, Vec<String>)],
) {
    tx.execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status,applied_mapping,adapter,snapshot_revision) VALUES(?1,1,?2,0,?2,'query-fixture/1',1) ON CONFLICT(track_id) DO NOTHING",params![id,registry.extraction_revision]).unwrap();
    use crate::library_fields::decimal;
    use crate::metadata::text::TypedValue;
    let fields = registry
        .fields
        .iter()
        .map(|f| SelectedField {
            id: f.id,
            values: data
                .iter()
                .find(|(id, _)| *id == f.id)
                .map(|(_, values)| {
                    values
                        .iter()
                        .enumerate()
                        .map(|(occurrence, raw)| {
                            let number = f.value_kind().is_number().then(|| decimal::extract(raw, Some(0)).unwrap().unwrap());
                            FieldValue {
                            text: number.clone().unwrap_or_else(|| raw.clone()),
                            origin: ValueOrigin {
                                family: NativeFamily::Vorbis,
                                selector: f.selectors[0][0].clone(),
                                id3_version: None,
                                occurrence: occurrence as u32,
                                data_type: None,
                                original_text: number.as_ref().map(|_| raw.clone()), value_position: None, original_code: None,
                            },
                            typed: number.map(TypedValue::Decimal),
                            warnings: vec![],
                        }})
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect();
    let snapshot = FieldSnapshot {
        mapping: registry.clone(),
        adapter: "query-fixture/1".into(),
        fields,
    };
    snapshot.validate().unwrap();
    crate::database::fields::replace_snapshot(
        tx,
        TrackId::new(id).unwrap(),
        &snapshot,
        &serde_json::to_vec(registry).unwrap(),
    )
    .unwrap();
}
fn prepare(db: &Database, query: Query) -> Scope {
    let scope = db.begin_selection_scope(Source::Songs(query)).unwrap();
    for _ in 0..100 {
        if db.step_selection_scope(&scope).unwrap().complete {
            return scope;
        }
    }
    panic!("Bounded scope did not complete");
}
fn ids(db: &Database, scope: &Scope) -> Vec<i64> {
    let mut s = db
        .c()
        .prepare("SELECT track_id FROM selection_rows WHERE set_id=?1 ORDER BY ordinal")
        .unwrap();
    s.query_map([scope.id], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}
fn projection_stamp(
    db: &Database,
    scope: &Scope,
    registry: &FieldRegistry,
) -> crate::library_fields::projection::ProjectionStamp {
    crate::library_fields::projection::ProjectionStamp {
        registry: crate::library_fields::projection::RegistryStamp {
            incarnation: 1,
            presentation_revision: registry.presentation_revision,
            extraction_revision: registry.extraction_revision,
        },
        database_revision: db.revision().unwrap(),
        scope_id: scope.id as u64,
        scope_revision: scope.library,
        display_generation: 1,
    }
}
#[test]
fn field_query_hidden_custom_full_search_sort_and_mirror_stale() {
    let (_sandbox, db, registry, custom) = fixture(3, 13);
    let prefix = "x".repeat(500);
    let tx = db.c().unchecked_transaction().unwrap();
    put(
        &tx,
        &registry,
        1,
        &[(custom, vec![prefix.clone() + "z tailneedle"])],
    );
    put(
        &tx,
        &registry,
        2,
        &[(custom, vec![prefix.clone() + "a tailneedle"])],
    );
    put(&tx, &registry, 3, &[]);
    tx.commit().unwrap();
    let scope = prepare(
        &db,
        Query::for_field("TAILNEEDLE", custom, Direction::Ascending).unwrap(),
    );
    assert_eq!(ids(&db, &scope), vec![2, 1]);
    let mut settings: Settings =
        serde_json::from_slice(scope.registry_document.as_deref().unwrap()).unwrap();
    let mut changed = registry.clone();
    changed.delete(custom).unwrap();
    changed = changed.saved_after(&registry).unwrap();
    settings.metadata = MetadataSettings::from_registry(changed).unwrap();
    crate::settings::save_settings_owned(&db.paths, &settings, db.installation.as_ref().unwrap())
        .unwrap();
    db.install_field_registry(&settings).unwrap();
    assert!(db.check_selection_scope(&scope).is_err());
    assert!(
        db.begin_selection_scope(Source::Songs(
            Query::for_field("", custom, Direction::Ascending).unwrap()
        ))
        .is_err()
    );
    let next = prepare(&db, Query::new("tailneedle", Direction::Ascending).unwrap());
    assert!(ids(&db, &next).is_empty());
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM selected_values", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        2
    );
    db.close().unwrap();
}
#[test]
fn field_query_full_value_multivalue_order_blank_last_and_stored_order_unchanged() {
    let (_sandbox, db, registry, custom) = fixture(4, 13);
    let tx = db.c().unchecked_transaction().unwrap();
    put(&tx, &registry, 1, &[(custom, vec!["b".into(), "a".into()])]);
    put(&tx, &registry, 2, &[(custom, vec!["a".into(), "z".into()])]);
    put(&tx, &registry, 3, &[(custom, vec!["a".into(), "b".into()])]);
    put(&tx, &registry, 4, &[]);
    tx.commit().unwrap();
    let a = prepare(
        &db,
        Query::for_field("", custom, Direction::Ascending).unwrap(),
    );
    assert_eq!(ids(&db, &a), vec![3, 2, 1, 4]);
    let d = prepare(
        &db,
        Query::for_field("", custom, Direction::Descending).unwrap(),
    );
    assert_eq!(ids(&db, &d), vec![1, 2, 3, 4]);
    let mut playlist = db
        .create_playlist(crate::collections::CollectionName::new("Stored").unwrap())
        .unwrap();
    for id in [3, 1, 4, 2] {
        playlist = db
            .append_member(playlist, TrackId::new(id).unwrap())
            .unwrap();
    }
    // Collection mutations advance the library; capture a fresh matching stamp.
    playlist = db.collection_summary(playlist.id).unwrap().stamp;
    let stored = db
        .begin_selection_scope(Source::Members {
            stamp: playlist,
            query: Query::for_field("", custom, Direction::Descending).unwrap(),
            order: MemberOrder::Stored,
        })
        .unwrap();
    while !db.step_selection_scope(&stored).unwrap().complete {}
    assert_eq!(ids(&db, &stored), vec![3, 1, 4, 2]);
    db.close().unwrap();
}
#[test]
fn field_query_generated_1k_33_field_unaligned_pages_no_holes_and_stale_stamp() {
    let (_sandbox, db, mut registry, custom) = fixture(1000, 33);
    let old = registry.clone();
    for field in &mut registry.fields {
        field.songs = true;
        if matches!(field.value_kind(), FieldValueKind::Number | FieldValueKind::Date) {
            field.value_kind = Some(FieldValueKind::Text);
            field.selectors = Default::default();
            field.selectors[0] = vec![NativeSelector::Text { key: format!("TEXT{}", field.id.get()) }];
        }
    }
    // The all-values fixture explicitly configures ordinary editable Lyrics;
    // its default empty selector list cannot supply the generated Lyrics value.
    registry.fields.iter_mut().find(|f| f.id == FieldId::LYRICS).unwrap()
        .selectors[NativeFamily::Vorbis.index()] = vec![NativeSelector::Text { key: "LYRICS".into() }];
    let registry = registry.saved_after(&old).unwrap();
    let mut settings = Settings::default();
    settings.metadata = MetadataSettings::from_registry(registry.clone()).unwrap();
    crate::settings::save_settings_owned(&db.paths, &settings, db.installation.as_ref().unwrap())
        .unwrap();
    db.install_field_registry(&settings).unwrap();
    let tx = db.c().unchecked_transaction().unwrap();
    for id in 1..=1000 {
        let data = registry
            .fields
            .iter()
            .map(|f| {
                (
                    f.id,
                    vec![if id == 1 {
                        "😀".repeat(372)
                    } else {
                        format!("{:04} {}", 1001 - id, "😀".repeat(8))
                    }],
                )
            })
            .collect::<Vec<_>>();
        put(&tx, &registry, id, &data);
    }
    tx.commit().unwrap();
    let scope = prepare(
        &db,
        Query::for_field("", custom, Direction::Ascending).unwrap(),
    );
    let stamp = projection_stamp(&db, &scope, &registry);
    let budget = PageBudget::new();
    for start in [0, 1, 127, 128, 129, 872, 999, 1000] {
        let page = db
            .field_selection_page(
                &scope,
                stamp,
                start,
                budget
                    .reserve_fields(FieldColumns::from_registry(&registry).unwrap())
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(page.rows().len(), (1000 - start as usize).min(128));
        for (index, row) in page.rows().iter().enumerate() {
            assert_eq!(row.id().get(), 1000 - start as i64 - index as i64);
            assert_eq!(row.rank(), start + index as u64);
        }
        assert!(page.capacity_bytes() <= 256 * 1024);
        assert_eq!(page.columns().len(), 33);
    }
    let mut stale = stamp;
    stale.registry.extraction_revision += 1;
    assert!(
        db.field_selection_page(
            &scope,
            stale,
            0,
            budget
                .reserve_fields(FieldColumns::from_registry(&registry).unwrap())
                .unwrap()
        )
        .is_err()
    );
    assert_eq!(budget.metrics().used_slots, 0);
    db.close().unwrap();
}
#[test]
fn field_query_streamed_cells_separator_unicode_and_filename_fallback() {
    let (_sandbox, db, registry, _custom) = fixture(2, 13);
    let tx = db.c().unchecked_transaction().unwrap();
    put(
        &tx,
        &registry,
        1,
        &[(FieldId::ARTIST, vec!["A".into(), "曲".repeat(100)])],
    );
    put(&tx, &registry, 2, &[]);
    tx.commit().unwrap();
    let scope = prepare(&db, Query::new("", Direction::Ascending).unwrap());
    let stamp = projection_stamp(&db, &scope, &registry);
    let page = db
        .field_selection_page(
            &scope,
            stamp,
            0,
            PageBudget::new()
                .reserve_fields(FieldColumns::from_registry(&registry).unwrap())
                .unwrap(),
        )
        .unwrap();
    assert_eq!(page.cell(0, 0), Some("Untitled 😀"));
    // The legacy bridge remains semicolon-joined; rich cells retain native
    // value boundaries for independently linked UI segments.
    let legacy: String = db.c().query_row("SELECT artist FROM tracks WHERE id=1", [], |r| r.get(0)).unwrap();
    assert_eq!(legacy, format!("A; {}", "曲".repeat(100)));
    let expected = format!("A\0{}…", "曲".repeat(62));
    assert_eq!(page.cell(0, 1), Some(expected.as_str()));
    assert_eq!(page.cell(0, 1).unwrap().split('\0').count(), 2);
    assert_eq!(page.cell_marker(0, 1), Some(188));
    assert!(page.cell(0, 1).unwrap().ends_with('…'));
    assert!(page.cell(0, 1).unwrap().len() <= 192);
    db.close().unwrap();
}

#[test]
fn field_query_scalar_navigation_filtered_shift_and_frozen_capture() {
    let (_sandbox, db, registry, custom) = fixture(420, 13);
    let tx = db.c().unchecked_transaction().unwrap();
    for id in 1..=420 {
        put(
            &tx,
            &registry,
            id,
            &[(custom, vec![format!("{:04} needle", 421 - id)])],
        );
    }
    tx.commit().unwrap();
    let scope = prepare(
        &db,
        Query::for_field("needle", custom, Direction::Ascending).unwrap(),
    );
    let stamp = projection_stamp(&db, &scope, &registry);
    let anchor = db
        .field_scope_anchor(&scope, stamp, TrackId::new(300).unwrap())
        .unwrap();
    assert_eq!(anchor.rank, 120);
    assert_eq!(
        db.field_scope_neighbor(&scope, anchor, crate::query::Navigation::Next)
            .unwrap()
            .unwrap()
            .track
            .get(),
        299
    );
    assert_eq!(
        db.field_scope_neighbor(&scope, anchor, crate::query::Navigation::Previous)
            .unwrap()
            .unwrap()
            .track
            .get(),
        301
    );
    let mut forged = anchor;
    forged.rank += 1;
    assert!(
        db.field_scope_neighbor(&scope, forged, crate::query::Navigation::Next)
            .is_err()
    );
    db.click_selection(&scope, TrackId::new(410).unwrap(), true, false, None)
        .unwrap();
    let mut range = db
        .click_selection(&scope, TrackId::new(20).unwrap(), true, true, None)
        .unwrap()
        .unwrap();
    while !db.step_selection_range(&scope, &mut range, None).unwrap() {}
    assert_eq!(db.selection_progress(scope.id, 0).unwrap().checked, 391);
    let capture = db.begin_selection_capture(&scope, None).unwrap();
    db.set_selection_checked(&scope, TrackId::new(300).unwrap(), false, Some(capture))
        .unwrap();
    while !db.step_selection_capture(&scope, capture).unwrap().complete {}
    assert_eq!(db.selection_progress(capture, 0).unwrap().rows, 391);
    assert_eq!(
        db.c()
            .query_row(
                "SELECT track_id FROM selection_rows WHERE set_id=?1 ORDER BY ordinal LIMIT 1",
                [capture],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        410
    );
    db.c()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    assert!(
        db.field_scope_neighbor(&scope, anchor, crate::query::Navigation::Next)
            .is_err()
    );
    assert!(db.check_capture_ready(&scope, capture).is_err());
    db.close().unwrap();
}
#[test]
fn field_query_canonical_delete_restore_search_keeps_applied_snapshot() {
    let (_sandbox, db, registry, _custom) = fixture(1, 13);
    let tx = db.c().unchecked_transaction().unwrap();
    put(
        &tx,
        &registry,
        1,
        &[(FieldId::ARTIST, vec!["Retained artist token".into()])],
    );
    tx.commit().unwrap();
    let before = prepare(
        &db,
        Query::new("artist token", Direction::Ascending).unwrap(),
    );
    assert_eq!(ids(&db, &before), vec![1]);
    let mut removed = registry.clone();
    removed.delete(FieldId::ARTIST).unwrap();
    let removed = removed.saved_after(&registry).unwrap();
    let save = |registry: FieldRegistry| {
        let mut settings = Settings::default();
        settings.metadata = MetadataSettings::from_registry(registry).unwrap();
        crate::settings::save_settings_owned(
            &db.paths,
            &settings,
            db.installation.as_ref().unwrap(),
        )
        .unwrap();
        db.install_field_registry(&settings).unwrap();
    };
    save(removed.clone());
    let hidden = prepare(
        &db,
        Query::new("artist token", Direction::Ascending).unwrap(),
    );
    assert!(ids(&db, &hidden).is_empty());
    assert!(db.check_selection_scope(&before).is_err());
    let mut restored = removed.clone();
    restored = restored.reset_fields().unwrap();
    save(restored.saved_after(&removed).unwrap());
    let again = prepare(
        &db,
        Query::new("artist token", Direction::Ascending).unwrap(),
    );
    assert_eq!(ids(&db, &again), vec![1]);
    assert_eq!(
        db.c()
            .query_row(
                "SELECT applied_mapping FROM track_metadata WHERE track_id=1",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        registry.extraction_revision as i64
    );
    db.close().unwrap();
}

#[test]
fn ellipsis_review_sql_prefix_preserves_marker_state_separately_from_literal_text() {
    let mut literal_bytes=[0;192];let mut literal=DisplayCell::new(&mut literal_bytes);
    literal.append(&"a".repeat(188));literal.append("\0");literal.append("…");
    let (literal_len,literal_marker)=literal.finish();assert_eq!(literal_marker,None);
    let mut cut_bytes=[0;192];let mut cut=DisplayCell::new(&mut cut_bytes);
    cut.append(&"a".repeat(188));cut.append("\0");cut.append("hidden");
    let (cut_len,cut_marker)=cut.finish();assert_eq!(cut_marker,Some(189));
    assert_eq!(&literal_bytes[..literal_len],&cut_bytes[..cut_len],"Identical glyphs must retain distinct marker authority");
}


#[test]
fn paging_categories_one_value_stream_per_track_preserves_33_reordered_columns() {
    use rusqlite::StatementStatus;
    let (_sandbox, db, old, _) = fixture(128, 33);
    db.c().execute("UPDATE tracks SET file_bytes=1,modified_ns=1",[]).unwrap();
    let mut registry = old.clone();
    for field in &mut registry.fields {
        field.songs = true;
        // Two distinct native occurrences below need a list definition. Scalar
        // text can contain several delimiter fragments only from one source.
        if field.id != FieldId::TITLE && field.value_kind() == FieldValueKind::Text {
            field.value_kind = Some(FieldValueKind::TextList);
        }
        if matches!(field.value_kind(), FieldValueKind::Number | FieldValueKind::Date) {
            field.value_kind = Some(FieldValueKind::TextList);
            field.selectors = Default::default();
            field.selectors[0] = vec![NativeSelector::Text { key: format!("TEXT{}", field.id.get()) }];
        }
    }
    registry.fields.swap(1, 32);
    let registry = registry.saved_after(&old).unwrap();
    let mut settings = Settings::default();
    settings.metadata = MetadataSettings::from_registry(registry.clone()).unwrap();
    crate::settings::save_settings_owned(&db.paths, &settings, db.installation.as_ref().unwrap()).unwrap();
    db.install_field_registry(&settings).unwrap();
    let tx = db.c().unchecked_transaction().unwrap();
    for track in 1..=128 {
        let data = registry.fields.iter().filter(|field| !field.selectors[0].is_empty()).map(|field| (
            field.id, if field.id == FieldId::TITLE { vec![format!("{}-{track}",field.id.get())] } else { vec![format!("{}-{track}", field.id.get()), "曲…".into()] }
        )).collect::<Vec<_>>();
        put(&tx, &registry, track, &data);
    }
    tx.commit().unwrap();
    let scope = prepare(&db, Query::new("", Direction::Ascending).unwrap());
    let stamp = projection_stamp(&db, &scope, &registry);
    let budget = PageBudget::new();
    let columns = FieldColumns::from_registry(&registry).unwrap();
    let stream_sql = FIELD_PAGE_VALUES_SQL;
    let old_sql = "SELECT v.text FROM selected_values v JOIN field_definitions d ON d.field=v.field AND d.active=1 WHERE v.track_id=?1 AND d.stable_id=?2 ORDER BY v.ordinal LIMIT 128";
    let mut measurements = Vec::new();
    for count in [24, 128] {
        // The final short physical page has exactly 24 candidates.
        let start = 128 - count;
        db.c().flush_prepared_statement_cache();
        let page = db.field_selection_page(&scope, stamp, start, budget.reserve_fields(columns.clone()).unwrap()).unwrap();
        assert_eq!(page.rows().len(), count as usize);
        assert_eq!(page.inspected(), count as usize);
        for (index, row) in page.rows().iter().enumerate() {
            for (column, field) in page.columns().fields().enumerate() {
                let expected = if field == FieldId::LYRICS { String::new() } else if field == FieldId::TITLE { format!("{}-{}",field.get(),row.id().get()) } else { format!("{}-{}\0曲…",field.get(),row.id().get()) };
                assert_eq!(page.cell(index,column), Some(expected.as_str()));
                assert_eq!(page.cell_marker(index,column), None);
            }
        }
        let mut runs = 0;
        let mut steps = 0;
        let mut sorts = 0;
        for sql in [&*stream_sql, old_sql] {
            let statement = db.c().prepare_cached(sql).unwrap();
            runs += statement.get_status(StatementStatus::Run);
            steps += statement.get_status(StatementStatus::VmStep);
            sorts += statement.get_status(StatementStatus::Sort);
        }
        println!("paging_categories rows={count} columns=33 value_query_runs={runs} value_vm_steps={steps} value_sorts={sorts}");
        drop(page);
        assert_eq!(budget.metrics().used_slots, 0);
        measurements.push((count, runs));
        assert!(steps <= count as i32 * 1137, "Wide-page VM work must not exceed the observed original bound: {steps}");
        assert_eq!(sorts, 0, "Value streaming must use stored ordinal order without a temporary sort");
    }
    assert!(measurements.iter().all(|&(count,runs)| runs > 0 && runs <= count as i32), "At most one selected-value execution per presented track: {measurements:?}");
    db.close().unwrap();
}


#[test]
fn paging_categories_stored_gaps_hidden_fields_utf8_markers_and_error_release() {
    use crate::collections::CollectionName;
    use rusqlite::hooks::{AuthAction,AuthContext,Authorization};
    let (_sandbox,db,old,custom) = fixture(130,13);
    db.c().execute("UPDATE tracks SET file_bytes=1,modified_ns=1",[]).unwrap();
    let mut registry = old.clone();
    for field in &mut registry.fields { field.songs = [FieldId::TITLE,FieldId::ARTIST,custom].contains(&field.id); }
    let registry = registry.saved_after(&old).unwrap();
    let mut settings = Settings::default();
    settings.metadata = MetadataSettings::from_registry(registry.clone()).unwrap();
    crate::settings::save_settings_owned(&db.paths,&settings,db.installation.as_ref().unwrap()).unwrap();
    db.install_field_registry(&settings).unwrap();
    let tx = db.c().unchecked_transaction().unwrap();
    for (track,last) in [(129,"…"),(130,"hidden")] {
        put(&tx,&registry,track,&[
            (FieldId::ARTIST,vec!["a".repeat(188),last.into()]),
            (custom,vec!["needle 曲".into()]),
            (FieldId::ALBUM,vec!["Hidden album".into()]),
        ]);
    }
    tx.commit().unwrap();
    let mut playlist = db.create_playlist(CollectionName::new("Generated physical gaps").unwrap()).unwrap();
    for id in 1..=130 { playlist = db.append_member(playlist,TrackId::new(id).unwrap()).unwrap(); }
    db.c().execute("UPDATE tracks SET missing=1 WHERE id<=128",[]).unwrap();
    let scope = db.begin_selection_scope(Source::Members {
        stamp: playlist,
        query: Query::for_field("needle",custom,Direction::Descending).unwrap(),
        order: MemberOrder::Stored,
    }).unwrap();
    while !db.step_selection_scope(&scope).unwrap().complete {}
    db.set_selection_checked(&scope,TrackId::new(130).unwrap(),true,None).unwrap();
    let stamp = projection_stamp(&db,&scope,&registry);
    let columns = FieldColumns::from_registry(&registry).unwrap();
    assert_eq!(columns.fields().collect::<Vec<_>>(),vec![FieldId::TITLE,FieldId::ARTIST,custom]);
    let budget = PageBudget::new();
    let first = db.field_selection_page(&scope,stamp,0,budget.reserve_fields(columns.clone()).unwrap()).unwrap();
    assert_eq!((first.inspected(),first.rows().len(),first.next_start()),(128,0,Some(128)));
    let second = db.field_selection_page(&scope,stamp,128,budget.reserve_fields(columns.clone()).unwrap()).unwrap();
    assert_eq!((second.inspected(),second.rows().len(),second.next_start()),(2,2,None));
    assert_eq!(second.rows().iter().map(|r|(r.id().get(),r.rank(),r.checked())).collect::<Vec<_>>(),vec![(129,128,false),(130,129,true)]);
    assert_eq!(second.cell(0,0),Some("Untitled 😀"));
    assert_eq!(second.cell(1,0),Some("Untitled 😀"));
    assert_eq!(second.cell(0,1),second.cell(1,1));
    assert_eq!(second.cell(0,1),Some(format!("{}\0…","a".repeat(188)).as_str()));
    assert_eq!(second.cell_marker(0,1),None);
    assert_eq!(second.cell_marker(1,1),Some(189));
    assert_eq!(second.cell(0,2),Some("needle 曲"));
    assert_eq!(second.cell(0,3),None);
    assert_eq!(budget.metrics().used_slots,2);
    let revision = db.revision().unwrap();
    db.c().authorizer(Some(|context:AuthContext<'_>| {
        if matches!(context.action,AuthAction::Read{table_name:"selected_values",..}) {Authorization::Deny} else {Authorization::Allow}
    }));
    assert!(db.field_selection_page(&scope,stamp,128,budget.reserve_fields(columns.clone()).unwrap()).is_err());
    db.c().authorizer(None::<fn(AuthContext<'_>)->Authorization>);
    assert_eq!(budget.metrics().used_slots,2,"Failed pages release their own builder and retain original completed leases");
    assert_eq!(db.revision().unwrap(),revision);
    db.c().execute("UPDATE library_state SET revision=revision+1",[]).unwrap();
    assert!(db.field_selection_page(&scope,stamp,128,budget.reserve_fields(columns).unwrap()).is_err());
    assert_eq!(budget.metrics().used_slots,2);
    drop(first);drop(second);
    assert_eq!(budget.metrics().used_slots,0);
    db.close().unwrap();
}


#[test]
fn paging_categories_truncated_dense_field_skips_remaining_value_rows() {
    use rusqlite::StatementStatus;
    let (_sandbox,db,old,custom) = fixture(1,13);
    db.c().execute("UPDATE tracks SET file_bytes=1,modified_ns=1",[]).unwrap();
    let mut registry = old.clone();
    for field in &mut registry.fields { field.songs = [FieldId::TITLE,FieldId::ARTIST,custom].contains(&field.id); }
    let registry = registry.saved_after(&old).unwrap();
    let mut settings = Settings::default();
    settings.metadata = MetadataSettings::from_registry(registry.clone()).unwrap();
    crate::settings::save_settings_owned(&db.paths,&settings,db.installation.as_ref().unwrap()).unwrap();
    db.install_field_registry(&settings).unwrap();
    let tx = db.c().unchecked_transaction().unwrap();
    put(&tx,&registry,1,&[(FieldId::ARTIST,(0..128).map(|i|format!("{i:03}{}","音".repeat(99))).collect())]);
    tx.commit().unwrap();
    let scope = prepare(&db,Query::new("",Direction::Ascending).unwrap());
    let stamp = projection_stamp(&db,&scope,&registry);
    let budget = PageBudget::new();
    db.c().flush_prepared_statement_cache();
    let page = db.field_selection_page(&scope,stamp,0,budget.reserve_fields(FieldColumns::from_registry(&registry).unwrap()).unwrap()).unwrap();
    assert_eq!(page.rows().len(),1);
    assert_eq!(page.cell(0,0),Some("Untitled 😀"));
    assert_eq!(page.cell(0,1),Some(format!("000{}…","音".repeat(62)).as_str()));
    assert_eq!(page.cell_marker(0,1),Some(189));
    assert_eq!(page.cell(0,2),Some(""));
    let statement = db.c().prepare_cached(FIELD_PAGE_VALUES_SQL).unwrap();
    let runs = statement.get_status(StatementStatus::Run);
    let steps = statement.get_status(StatementStatus::VmStep);
    println!("paging_categories dense_field selected_values=128 query_runs={runs} value_vm_steps={steps}");
    assert_eq!(statement.get_status(StatementStatus::Sort),0);
    assert!(runs > 0 && runs <= 3);
    assert!(steps <= 128,"Values beyond a complete display prefix must not all be stepped: {steps}");
    drop(statement);drop(page);
    assert_eq!(budget.metrics().used_slots,0);
    db.close().unwrap();
}


#[test]
fn field_query_fixture_current_receipts_missing_observation_refusal_and_reopen() {
    use crate::library_fields::snapshot::FieldState;
    let (sandbox, db, registry, _) = fixture(1, 13);
    assert!(db.startup.is_none(), "Runtime fixture follows the production Ready handoff");
    let track = TrackId::new(1).unwrap();
    let tx = db.c().unchecked_transaction().unwrap();
    put(&tx, &registry, 1, &[(FieldId::ARTIST, vec!["Keep α".into(), "Keep 曲".into()])]);
    tx.commit().unwrap();
    let before = crate::database::fields::stored::read(db.c(), track).unwrap();
    let artist = before.fields.iter().find(|f| f.basis.field == FieldId::ARTIST).unwrap();
    assert_eq!(artist.state, FieldState::MediaComplete);
    assert_eq!(artist.selected.values.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(), vec!["Keep α", "Keep 曲"]);
    for (ordinal, value) in artist.selected.values.iter().enumerate() {
        assert_eq!(value.origin.family, NativeFamily::Vorbis);
        assert_eq!(value.origin.selector, NativeSelector::Text { key: "ARTIST".into() });
        assert_eq!(value.origin.occurrence, ordinal as u32);
    }
    let receipt = artist.receipt.as_ref().unwrap();
    let key: Vec<u8> = db.c().query_row("SELECT path_key FROM tracks WHERE id=1", [], |r| r.get(0)).unwrap();
    assert_eq!(receipt.object_key, key);
    assert_eq!((receipt.operation_id, receipt.file_bytes, receipt.modified_ns, receipt.work_epoch), (1, 1, 1, 0));
    assert_eq!(receipt.adapter, "query-fixture/1");
    let lyrics = before.fields.iter().find(|f| f.basis.field == FieldId::LYRICS).unwrap();
    assert_eq!(lyrics.state, FieldState::ConfiguredEmpty);
    assert!(lyrics.selected.values.is_empty());
    assert!(lyrics.receipt.is_none());
    assert!(lyrics.basis.configured_empty());
    let mapping: Vec<u8> = db.c().query_row("SELECT mapping FROM field_snapshots WHERE track_id=1", [], |r| r.get(0)).unwrap();
    let revision = db.revision().unwrap();
    let mut replacement = FieldSnapshot {
        mapping: registry.clone(), adapter: "query-fixture/1".into(),
        fields: before.fields.iter().map(|f| f.selected.clone()).collect(),
    };
    replacement.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap().values[0].text = "Next Ω".into();
    replacement.validate().unwrap();
    for (size, mtime, column, name) in [(None, Some(1i64), 1, "file_bytes"), (Some(1i64), None, 2, "modified_ns")] {
        db.c().execute("UPDATE tracks SET file_bytes=?1,modified_ns=?2 WHERE id=1", params![size, mtime]).unwrap();
        let error = db.runtime_transaction(|tx| crate::database::fields::replace_snapshot(tx, track, &replacement, &mapping)).unwrap_err();
        assert!(matches!(error, LibraryError::Sql(rusqlite::Error::InvalidColumnType(index, ref actual, rusqlite::types::Type::Null)) if index == column && actual == name));
        assert!(db.c().is_autocommit());
        assert_eq!(crate::database::fields::stored::read(db.c(), track).unwrap(), before);
        let retained: Vec<u8> = db.c().query_row("SELECT mapping FROM field_snapshots WHERE track_id=1", [], |r| r.get(0)).unwrap();
        assert_eq!(retained, mapping);
        assert_eq!(db.revision().unwrap(), revision);
        let observation: (Option<i64>, Option<i64>) = db.c().query_row("SELECT file_bytes,modified_ns FROM tracks WHERE id=1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(observation, (size, mtime), "Refusal must not invent a missing source observation");
    }
    db.c().execute("UPDATE tracks SET file_bytes=1,modified_ns=1 WHERE id=1", []).unwrap();
    db.runtime_transaction(|tx| crate::database::fields::replace_snapshot(tx, track, &replacement, &mapping)).unwrap();
    let after = crate::database::fields::stored::read(db.c(), track).unwrap();
    assert_eq!(after.fields.iter().find(|f| f.basis.field == FieldId::ARTIST).unwrap().selected.values.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(), vec!["Next Ω", "Keep 曲"]);
    db.validate_field_snapshots().unwrap();
    db.validate_field_groups().unwrap();
    db.close().unwrap();
    let reopened = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(crate::database::fields::stored::read(reopened.c(), track).unwrap(), after);
    reopened.validate_field_snapshots().unwrap();
    reopened.validate_field_groups().unwrap();
    reopened.close().unwrap();
}

#[test]
fn exact_decimal_keys_agree_with_pages_actions_and_last_good_classes() {
    let (sandbox, db, registry, _) = fixture(139, 14);
    let field = FieldId::TRACK_NUMBER;
    let spellings = [
        "-10000000000000000000000000000000000",
        "-10.0001", "-10", "-0.1000000000000000001", "-.1",
        "000", "-00.00", "+.00000000000000000001", ".09999999999999999999",
        ".1", "+000.10000", "2", "10", "10000000000000000000000000000000000",
    ];
    let tx = db.c().unchecked_transaction().unwrap();
    for (index, source) in spellings.iter().enumerate() {
        put(&tx, &registry, (index + 1) as i64, &[(field, vec![(*source).into()])]);
    }
    for id in 15..=137 {
        put(&tx, &registry, id, &[(field, vec!["2.00".into()])]);
    }
    tx.commit().unwrap();
    let mut draft = registry.clone();
    let definition = draft.fields.iter_mut().find(|f| f.id == field).unwrap();
    definition.value_kind = Some(FieldValueKind::Text);
    definition.selectors = Default::default();
    definition.selectors[0] = vec![NativeSelector::Text { key: "TRACKNUMBER".into() }];
    let changed = draft.saved_after(&registry).unwrap();
    let mut settings = Settings::default();
    settings.metadata = MetadataSettings::from_registry(changed.clone()).unwrap();
    crate::settings::save_settings_owned(&db.paths, &settings, db.installation.as_ref().unwrap()).unwrap();
    db.install_field_registry(&settings).unwrap();
    let tx = db.c().unchecked_transaction().unwrap();
    put(&tx, &changed, 138, &[(field, vec!["Side B".into()])]);
    put(&tx, &changed, 139, &[]);
    tx.commit().unwrap();
    db.close().unwrap();

    let mut db = Database::open(sandbox.paths.clone()).unwrap();
    db.finish_startup();
    db.set_cancellation(|| false);
    let ascending = [vec![138], (1..=12).collect(), (15..=137).collect(), vec![13, 14, 139]].concat();
    let descending = [vec![14, 13, 12], (15..=137).collect(), vec![10, 11, 9, 8, 6, 7, 5, 4, 3, 2, 1, 138, 139]].concat();
    for (direction, expected) in [(Direction::Ascending, ascending), (Direction::Descending, descending)] {
        let scope = prepare(&db, Query::for_field("", field, direction).unwrap());
        assert_eq!(ids(&db, &scope), expected);
        let stamp = projection_stamp(&db, &scope, &changed);
        let budget = PageBudget::new();
        let columns = FieldColumns::from_registry(&changed).unwrap();
        for start in [0, 127, 128] {
            let page = db.field_selection_page(&scope, stamp, start as u64, budget.reserve_fields(columns.clone()).unwrap()).unwrap();
            assert_eq!(page.rows().iter().map(|r| r.id().get()).collect::<Vec<_>>(), expected[start..(start + 128).min(expected.len())]);
        }
        for &id in &expected {
            db.set_selection_checked(&scope, TrackId::new(id).unwrap(), true, None).unwrap();
        }
        let capture = db.begin_selection_capture(&scope, None).unwrap();
        while !db.step_selection_capture(&scope, capture).unwrap().complete {}
        let mut after = None;
        let mut actual = Vec::new();
        loop {
            let page = db.selection_page(&scope, capture, after).unwrap();
            actual.extend(page.rows().map(|r| r.track().get()));
            after = page.next_after();
            if after.is_none() { break; }
        }
        assert_eq!(actual, expected);
        db.retire_selection_set(capture).unwrap();
        db.retire_selection_set(scope.id).unwrap();
        while db.cleanup_selection_chunk().unwrap().pending {}
    }
    db.close().unwrap();
}

#[test]
fn exact_decimal_admission_refuses_inconsistent_projection_origin_or_sort_key() {
    for mutation in [
        "UPDATE selected_values SET decimal=NULL WHERE field='track_number'",
        "UPDATE selected_values SET text='0.25',decimal='0.25' WHERE field='track_number'",
        "UPDATE field_projections SET sort_key=x'0201' WHERE field='track_number'",
    ] {
        let (sandbox, db, registry, _) = fixture(1, 14);
        let tx = db.c().unchecked_transaction().unwrap();
        put(&tx, &registry, 1, &[(FieldId::TRACK_NUMBER, vec!["-000.1250/2".into()])]);
        tx.commit().unwrap();
        db.validate_field_snapshots().unwrap();
        db.c().execute(mutation, []).unwrap();
        db.close().unwrap();
        let before = std::fs::read(sandbox.paths.database_path()).unwrap();
        assert!(Database::open(sandbox.paths.clone()).is_err(), "{mutation}");
        assert_eq!(std::fs::read(sandbox.paths.database_path()).unwrap(), before);
    }
}
