use kouphonic::{
    library_fields::*,
    lyrics_contract::*,
    settings::{self, MetadataSettings, Settings},
};

#[test]
fn number_selector_edits_revise_only_the_changed_field() {
    use snapshot::ExtractionBasis;
    let baseline = FieldRegistry::default();
    let mut draft = baseline.clone();
    let total = draft.fields.iter_mut().find(|field| field.id == FieldId::TRACK_TOTAL).unwrap();
    total.selectors[NativeFamily::Vorbis.index()] = vec![NativeSelector::Text { key: "NEW_TOTAL".into() }];
    let saved = draft.saved_after(&baseline).unwrap();
    let changed: Vec<_> = FieldId::INITIAL_FIELDS.into_iter().filter(|&id| {
        ExtractionBasis::capture(&baseline, id).unwrap() != ExtractionBasis::capture(&saved, id).unwrap()
    }).collect();
    assert_eq!(changed, [FieldId::TRACK_TOTAL]);
    let bytes = serde_json::to_vec(&saved).unwrap();
    let reopened: FieldRegistry = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reopened.normalized().unwrap(), saved);
    assert_eq!(draft.saved_after(&baseline).unwrap(), saved.saved_after(&baseline).unwrap());
    assert_eq!(saved.saved_after(&saved).unwrap(), saved);
    let mut split_only = saved.clone();
    split_only.fields.iter_mut().find(|field| field.id == FieldId::TRACK_TOTAL).unwrap().split_values = Some(false);
    let split_only = split_only.saved_after(&saved).unwrap();
    assert_eq!(ExtractionBasis::capture(&saved, FieldId::TRACK_NUMBER).unwrap(),
        ExtractionBasis::capture(&split_only, FieldId::TRACK_NUMBER).unwrap());
}

#[test]
fn field_value_type_preserves_legacy_settings_and_changes_only_the_read_basis() {
    use snapshot::ExtractionBasis;
    let fresh = FieldRegistry::default();
    let mut legacy = fresh.clone();
    for field in &mut legacy.fields {
        field.value_kind = None;
        field.icon = FieldIcon::Default;
    }
    let bytes = serde_json::to_vec(&legacy).unwrap();
    let read: FieldRegistry = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(serde_json::to_vec(&read.normalized().unwrap()).unwrap(), bytes);
    for field in &fresh.fields {
        let old = read.field(field.id).unwrap();
        assert_eq!(old.effective_icon(), field.icon);
        assert_eq!(old.value_kind(), field.value_kind());
        assert_eq!(ExtractionBasis::capture(&read, field.id).unwrap(), ExtractionBasis::capture(&fresh, field.id).unwrap());
    }
    let mut legacy_without_total = read.clone();
    legacy_without_total.delete(FieldId::TRACK_TOTAL).unwrap();
    assert_eq!(ExtractionBasis::capture(&legacy_without_total, FieldId::TRACK_NUMBER).unwrap(),
        ExtractionBasis::capture(&read, FieldId::TRACK_NUMBER).unwrap());
    let saved_without_total = legacy_without_total.saved_after(&read).unwrap();
    assert_eq!(ExtractionBasis::capture(&saved_without_total, FieldId::TRACK_NUMBER).unwrap(),
        ExtractionBasis::capture(&read, FieldId::TRACK_NUMBER).unwrap());

    let mut settings = fresh.clone();
    let id = settings.add_custom("Recording date".into()).unwrap();
    let field = settings.fields.last_mut().unwrap();
    field.selectors[NativeFamily::Vorbis.index()] = vec![NativeSelector::Text { key: "DATE".into() }];
    let text = settings.clone();
    settings.fields.last_mut().unwrap().value_kind = Some(FieldValueKind::Date);
    let date = settings.saved_after(&text).unwrap();
    let basis = ExtractionBasis::capture(&date, id).unwrap();
    assert_ne!(basis, ExtractionBasis::capture(&text, id).unwrap());
    assert_eq!(date.extraction_revision, text.extraction_revision + 1);
    assert_eq!(basis.value_kind(), FieldValueKind::Date);
    let round_trip: ExtractionBasis = serde_json::from_slice(&serde_json::to_vec(&basis).unwrap()).unwrap();
    round_trip.validate().unwrap();
    assert_eq!(round_trip, basis);

    let mut role_only = date.clone();
    role_only.roles.artist = Some(id);
    assert_eq!(role_only.saved_after(&date).unwrap().extraction_revision, date.extraction_revision);
}

#[test]
fn text_internals_display_name_comparison_matches_full_fold_keys() {
    // Full default folding expands scalars but deliberately does not normalize.
    let names = [
        "",
        " ",
        "Title",
        " TITLE ",
        "Straße",
        "STRASSE",
        "Σ",
        "σ",
        "ς",
        "İ",
        "i\u{307}",
        "I",
        "ı",
        "é",
        "e\u{301}",
        "ﬃ",
        "FFI",
        "Ꭰ",
        "ꭰ",
        "\u{2003}演奏者\u{a0}",
        "演奏者",
        "🎵",
        "\u{1c89}",
        "\u{1c8a}",
    ];
    let mut registry = FieldRegistry::default();
    for existing in names {
        registry.fields[1].name = existing.into();
        for candidate in names {
            let expected = registry.fields.iter().all(|f| {
                f.id == FieldId::TITLE || display_name_key(&f.name) != display_name_key(candidate)
            });
            assert_eq!(
                registry
                    .validate_display_name(FieldId::TITLE, candidate)
                    .is_ok(),
                expected,
                "existing={existing:?}; candidate={candidate:?}"
            );
        }
        // The row being edited is excluded, while other rows still conflict.
        let expected = registry.fields.iter().all(|f| {
            f.id == FieldId::ARTIST || display_name_key(&f.name) != display_name_key(existing)
        });
        assert_eq!(
            registry
                .validate_display_name(FieldId::ARTIST, existing)
                .is_ok(),
            expected
        );
    }
    registry.fields[1].name = "Straße".into();
    registry.fields[2].name = " STRASSE ".into();
    assert!(registry.normalized().is_err());
    registry.fields[1].name = "é".into();
    registry.fields[2].name = "e\u{301}".into();
    assert!(registry.normalized().is_ok());
}

#[test]
fn text_internals_draft_count_preserves_exact_escaped_admission_boundary() {
    let mut field = default_definition(FieldId::ARTIST);
    field.selectors = Default::default();
    field.selectors[NativeFamily::Mp4.index()] = (0..16)
        .map(|i| NativeSelector::Mp4Freeform {
            mean: format!("{i:02}{}", "\u{1}".repeat(80)),
            name: "\u{2}".repeat(80),
        })
        .collect();
    for family in [NativeFamily::Vorbis, NativeFamily::Ape] {
        field.selectors[family.index()] = (0..16)
            .map(|i| NativeSelector::Text { key: format!("{i:02}{}", "\\".repeat(126)) })
            .collect();
    }
    for controls in 1..=126 {
        field.selectors[NativeFamily::Id3v2.index()] = (0..16)
            .map(|i| NativeSelector::Id3UserText {
                description: format!("{i:02}{}", "\u{1}".repeat(controls + usize::from(i == 15))),
            })
            .collect();
        let selectors: usize = field
            .selectors
            .iter()
            .flatten()
            .map(|s| s.editor_line().len() + 1)
            .sum();
        if let Some(name_len) = MAX_DRAFT_BYTES
            .checked_sub(selectors)
            .filter(|n| (1..=80).contains(n))
        {
            field.name = "x".repeat(name_len);
            assert_eq!(field.normalized().unwrap(), field);
            // Change only escaping expansion: replacing one ASCII digit with a
            // control preserves native identity limits but adds five draft bytes.
            if let NativeSelector::Id3UserText { description } = &mut field.selectors[1][0] {
                description.replace_range(..1, "\u{3}");
            }
            assert_eq!(
                field.normalized().unwrap_err().to_string(),
                "Field draft exceeds 33792 UTF-8 bytes"
            );
            return;
        }
    }
    panic!("fixture must reach the exact draft byte boundary");
}

#[test]
fn text_internals_field_name_scalar_and_byte_limits_are_unchanged() {
    let mut field = default_definition(FieldId::ARTIST);
    for value in ["a".repeat(80), "🎵".repeat(80)] {
        field.name = value;
        assert!(field.normalized().is_ok());
    }
    for value in [
        "a".repeat(81),
        "🎵".repeat(81),
        "a".repeat(1_000_000),
        "\u{2003}".repeat(80),
        "name\n".into(),
    ] {
        field.name = value;
        assert!(field.normalized().is_err());
    }
}

#[test]
fn information_historical_snapshot_shape_is_not_settings_backward_admission() {
    let mut legacy=FieldRegistry::default();
    legacy.roles.information=None;
    let bytes=serde_json::to_vec(&legacy).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("information"));
    let admitted:FieldRegistry=serde_json::from_slice(&bytes).unwrap();
    assert_eq!(admitted.normalized().unwrap(),admitted);
    assert_eq!(serde_json::to_vec(&admitted).unwrap(),bytes);
    assert_eq!(admitted.information_roles(),InformationRoles::default());
    let mut current_settings=Settings::default();current_settings.metadata=MetadataSettings::from_registry(admitted.clone()).unwrap();
    assert!(current_settings.validate().is_err());assert!(settings::serialized_settings(&current_settings).is_err());
    let mut edited=admitted.clone();edited.materialize_information_roles();
    edited.roles.information.as_mut().unwrap().fields[7]=None;
    let saved=edited.saved_after(&admitted).unwrap();
    assert_eq!(saved.roles.revision,admitted.roles.revision+1);
    assert_eq!(saved.presentation_revision,admitted.presentation_revision);
    assert_eq!(saved.extraction_revision,admitted.extraction_revision);
    assert_eq!(serde_json::to_vec(&admitted).unwrap(),bytes);
    let mut invalid=serde_json::to_value(&saved).unwrap();
    invalid["roles"]["information"]=serde_json::Value::Null;
    assert!(serde_json::from_value::<FieldRegistry>(invalid).is_err());
}

#[test]
fn information_roles_delete_and_reset_never_resurrect_null_or_reused_name() {
    let mut registry=FieldRegistry::default();registry.roles.information=None;
    registry.delete(FieldId::COMPOSER).unwrap();
    assert_eq!(registry.information_roles().fields[7],None);
    let id=registry.add_custom("Composer".into()).unwrap();
    assert_ne!(id,FieldId::COMPOSER);
    registry.roles.information.as_mut().unwrap().fields[0]=Some(id);
    let reset=registry.reset_fields().unwrap();
    assert_eq!(reset.information_roles().fields[0],None);
    assert_eq!(reset.information_roles().fields[7],None);
    assert_eq!(reset.next_custom_id,registry.next_custom_id);
    let mut dangling=reset.clone();dangling.roles.information.as_mut().unwrap().fields[0]=Some(id);
    assert!(dangling.normalized().is_err());
}

#[test]
fn information_reservation_lives_until_last_original_clone_and_refuses_fourth() {
    let budget=information::Budget::default();
    let first=budget.reserve().unwrap();let retained=first.clone();drop(first);
    let second=budget.reserve().unwrap();let third=budget.reserve().unwrap();
    assert!(budget.reserve().is_none());
    assert_eq!(budget.reserved_bytes(),3*512*1024);
    drop(retained);assert!(budget.reserve().is_some());drop(second);drop(third);
    assert_eq!(budget.reserved_bytes(),0);
}

#[test]
fn information_projection_admission_is_retained_by_last_ui_clone() {
    let budget=information::Budget::default();let reply=budget.reserve().unwrap();
    let first=reply.projection().unwrap();let held=first.clone();let second=reply.projection().unwrap();
    assert!(reply.projection().is_none());drop(first);assert!(reply.projection().is_none());
    drop(held);let next=reply.projection().unwrap();drop(reply);
    assert_eq!(budget.reserved_bytes(),512*1024);drop(second);drop(next);assert_eq!(budget.reserved_bytes(),0);
}

#[test]
fn field_foundation_defaults_cover_every_family_and_explicit_typed_total() {
    let r = FieldRegistry::default().normalized().unwrap();
    let expected = [
        ["TITLE", "TIT2", "TITLE", "©nam", "INAM"],
        ["ARTIST", "TPE1", "ARTIST", "©ART", "IART"],
        ["ALBUM", "TALB", "ALBUM", "©alb", "IPRD"],
        ["DATE", "TDRC", "DATE", "©day", "ICRD"],
        ["ALBUMARTIST", "TPE2", "ALBUMARTIST", "aART", ""],
        ["TRACKNUMBER", "TRCK", "TRACK", "trkn", "IPRT"],
        ["TRACKTOTAL", "TRCK", "TRACKTOTAL", "trkn", "IFRM"],
        ["DISCNUMBER", "TPOS", "DISCNUMBER", "disk", ""],
        ["DISCTOTAL", "TPOS", "DISCTOTAL", "disk", ""],
        ["GENRE", "TCON", "GENRE", "©gen", "IGNR"],
        ["COMPOSER", "TCOM", "COMPOSER", "©wrt", "IMUS"],
        ["ORIGINALARTIST", "TOPE", "ORIGINALARTIST", "----", ""],
    ];
    for (field, expected) in r.fields.iter().zip(expected) {
        for (selectors, key) in field.selectors.iter().zip(expected) {
            assert_eq!(selectors.first().map_or("", NativeSelector::key), key);
        }
    }
    let totals = &r.field(FieldId::TRACK_TOTAL).unwrap().selectors;
    assert_eq!(totals[0][2], NativeSelector::component(1, "TRACKNUMBER"));
    assert_eq!(totals[3][0], NativeSelector::component(1, "trkn"));
    assert_eq!(r.reset_fields().unwrap(), r);
    assert_eq!(r.fields.iter().filter(|f| f.songs).count(), 4);
    assert_eq!(r.fields.iter().filter(|f| f.sidebar).count(), 5);
}
#[test]
fn field_foundation_stable_ids_title_reset_and_revision_split() {
    let r = FieldRegistry::default();
    let mut draft = r.clone();
    draft.fields[1].songs = false;
    draft.fields[1].name = "Ensemble".into();
    draft.fields.swap(1, 2);
    let saved = draft.saved_after(&r).unwrap();
    assert_eq!(saved.extraction_revision, 1);
    assert_eq!(saved.presentation_revision, 2);
    let mut draft = saved.clone();
    draft.delete(FieldId::ARTIST).unwrap();
    let custom = draft.add_custom("Artist".into()).unwrap();
    assert_ne!(custom, FieldId::ARTIST);
    draft = draft.reset_fields().unwrap();
    let saved = draft.saved_after(&saved).unwrap();
    assert_eq!(saved.fields[1].id, FieldId::ARTIST);
    let mut draft = saved.clone();
    assert!(draft.field(custom).is_none());
    let next = draft.add_custom("Next".into()).unwrap();
    assert!(next > custom);
    let mut wrong = draft.clone();
    wrong.fields.last_mut().unwrap().id = custom;
    assert!(wrong.saved_after(&draft).is_err());
    assert!(draft.delete(FieldId::TITLE).is_err());
    draft.fields[0].songs = false;
    assert!(draft.normalized().is_err());
}
#[test]
fn field_foundation_popup_merge_preserves_disjoint_rows_and_rejects_mapping_conflict() {
    let baseline = FieldRegistry::default();
    let mut live = baseline.clone();
    live.fields.swap(1, 2);
    live.fields[2].songs = false;
    let live = live.saved_after(&baseline).unwrap();
    let mut edit = baseline.field(FieldId::ARTIST).unwrap().clone();
    edit.name = "Performers".into();
    let merged = live.merge_editor(&baseline, &edit).unwrap();
    assert_eq!(merged.fields[2].name, "Performers");
    assert!(!merged.fields[2].songs);
    let mut conflict = live.clone();
    conflict.fields[2].selectors[0].clear();
    assert!(conflict.merge_editor(&baseline, &edit).is_err());
    let mut deleted = live;
    deleted.delete(FieldId::ARTIST).unwrap();
    assert!(deleted.merge_editor(&baseline, &edit).is_err());
}
#[test]
fn field_foundation_selector_syntax_is_lossless_aliases_and_binary_are_rejected() {
    use NativeFamily::*;
    let exact = NativeSelector::Id3UserText {
        description: " : \"演奏者\" ".into(),
    };
    assert_eq!(
        NativeSelector::parse_line(&exact.editor_line(), Id3v2, FieldValueKind::TextList).unwrap(),
        exact
    );
    let free = NativeSelector::Mp4Freeform {
        mean: " x:y ".into(),
        name: " a:\"b\" ".into(),
    };
    assert_eq!(
        NativeSelector::parse_line(&free.editor_line(), Mp4, FieldValueKind::TextList).unwrap(),
        free
    );
    assert_eq!(
        NativeSelector::parse_line("TP1", Id3v2, FieldValueKind::TextList).unwrap(),
        NativeSelector::parse_line("TPE1", Id3v2, FieldValueKind::TextList).unwrap()
    );
    for (family, key) in [
        (Id3v2, "artist"),
        (Id3v2, "TXXX"),
        (Id3v2, "TIPL"),
        (Mp4, "covr"),
        (Mp4, "trkn"),
        (Ape, "COVER ART (FRONT)"),
    ] {
        assert!(
            NativeSelector::parse_line(key, family, FieldValueKind::TextList).is_err(),
            "{key}"
        );
    }
    assert!(NativeSelector::parse_line("pair-total:\"TRCK\"", Id3v2, FieldValueKind::TextList).is_err());
    let mut r = FieldRegistry::default();
    r.fields[1].selectors[1].extend([NativeSelector::Text { key: "TP1".into() }]);
    assert!(r.normalized().is_err());
    r = FieldRegistry::default();
    r.fields[6].selectors.iter_mut().for_each(Vec::clear);
    let saved = r.saved_after(&FieldRegistry::default()).unwrap();
    assert!(saved.fields[6].selectors.iter().all(Vec::is_empty));
}
#[test]
fn field_foundation_full_sort_key_charges_every_separator_at_maximum_value_count() {
    use snapshot::full_text_sort_key;
    let long = "a".repeat(4096);
    let values = vec![long.as_str(); 12];
    assert_eq!(full_text_sort_key(&values).unwrap().len(), 49166);
    // 128 repeated components fit the raw 48 KiB policy but fail full framing.
    let piece = "a".repeat(384);
    assert_eq!(piece.len() * 128, MAX_SNAPSHOT_TEXT_BYTES);
    assert!(full_text_sort_key(&vec![piece.as_str(); 128]).is_err());
    let piece = "a".repeat(383);
    assert_eq!(
        full_text_sort_key(&vec![piece.as_str(); 128])
            .unwrap()
            .len(),
        49154
    );
    let mut right = long.clone();
    right.push('z');
    assert_ne!(
        full_text_sort_key(&[&long]).unwrap(),
        full_text_sort_key(&[&right]).unwrap()
    );
    assert!(full_text_sort_key(&["a", "b"]).unwrap() < full_text_sort_key(&["aa"]).unwrap());
    assert_ne!(
        full_text_sort_key(&["a", "b"]).unwrap(),
        full_text_sort_key(&["a; b"]).unwrap()
    );
    let field = SelectedField {
        id: FieldId::TRACK_NUMBER,
        values: vec![FieldValue {
            text: "3".into(),
            origin: ValueOrigin {
                family: NativeFamily::Id3v2,
                selector: NativeSelector::component(0, "TRCK"),
                id3_version: Some(4),
                occurrence: 0,
                data_type: None,
                original_text: Some("03/12".into()), value_position: Some(0), original_code: None,
            },
            typed: Some(kouphonic::metadata::text::TypedValue::Decimal("3".into())),
            warnings: vec![],
        }],
    };
    let key = snapshot::field_sort_key(&field).unwrap();
    assert_eq!(key, [3, 2, 0, 1, b'3', 0]);
}
#[test]
fn field_foundation_realistic_33_fields_and_complete_escaped_settings_admission() {
    let mut r = FieldRegistry::default();
    for i in 0..(MAX_FIELDS - r.fields.len()) {
        let id = r.add_custom(format!("Custom {i} 演奏者")).unwrap();
        let f = r.fields.iter_mut().find(|f| f.id == id).unwrap();
        for family in [NativeFamily::Vorbis, NativeFamily::Ape] {
            f.selectors[family.index()] = vec![NativeSelector::Text {
                key: format!("CUSTOM_{i}"),
            }];
        }
    }
    let mut settings = Settings::default();
    settings.metadata = MetadataSettings::from_registry(r.clone()).unwrap();
    let bytes = settings::serialized_settings(&settings).unwrap();
    assert!(bytes.len() <= settings::MAX_SETTINGS_BYTES);
    assert_eq!(
        serde_json::from_slice::<Settings>(&bytes).unwrap(),
        settings
    );
    // Per-list maximum does not promise the Cartesian product fits a document.
    for (index,f) in r.fields.iter_mut().enumerate().skip(1) {
        f.name = format!("{}{:02}", "名".repeat(78),index);
        f.selectors[0] = (0..16)
            .map(|i| NativeSelector::Text {
                key: format!("{i:03}{}", "K".repeat(120)),
            })
            .collect();
    }
    settings.metadata = MetadataSettings::from_registry(r).unwrap();
    assert!(
        settings::serialized_settings(&settings)
            .unwrap_err()
            .to_string()
            .contains("byte limit")
    );
}
#[test]
fn field_foundation_projection_envelope_and_multibyte_prefix_are_explicit() {
    use projection::*;
    assert_eq!(other_cell_budget(33).unwrap(), 36);
    assert_eq!(other_cell_budget(2).unwrap(), 192);
    assert_eq!(PAGE_ROWS * 2, MAX_VISIBLE_ROWS + OVERSCAN_ROWS);
    let text = "演奏者🎵".repeat(300);
    let cell = cell_text(&text, 36);
    assert!(cell.len() <= 36 && cell.ends_with('…'));
    assert_eq!(cell_text("x", 1), "x");
    assert!(other_cell_budget(34).is_err());
    assert_eq!(
        PAGE_ROWS * (ROW_TEXT_BYTES + ROW_DESCRIPTOR_BYTES) + PAGE_OVERHEAD_BYTES,
        253952
    );
}
#[test]
fn field_foundation_lyric_effective_time_and_held_action_authority() {
    assert_eq!(effective_time_ms(10000, 1000), Some(9000));
    assert_eq!(effective_time_ms(10000, -1000), Some(11000));
    assert_eq!(effective_time_ms(100, 1000), Some(0));
    assert_eq!(effective_time_ms(u64::MAX, 0), None);
    assert_eq!(effective_time_ms(i64::MAX as u64, -1), None);
    assert_eq!(effective_time_ms(10, 600001), None);
    let id = DocumentIdentity {
        track: kouphonic::query::TrackId::new(1).unwrap(),
        source_session: 1,
        incarnation: 1,
    };
    let action = CueAction {
        document: id,
        generation: 1,
        cue_id: 0,
        effective_ms: 9000,
    };
    assert!(action.current(id, 1));
    assert!(!action.current(id, 2));
    assert!(!action.current(
        DocumentIdentity {
            incarnation: 2,
            ..id
        },
        1
    ));
    let mut settings = Settings::default();
    settings.presentation.fonts.current_lyric = settings.presentation.fonts.other_lyrics;
    assert!(settings.validate().is_err());
}

#[test]
fn settings_library_stage1_reset_is_only_canonical_return_and_preserves_high_water() {
    let defaults = FieldRegistry::default();
    let mut removed = defaults.clone();
    removed.delete(FieldId::ARTIST).unwrap();
    let custom = removed.add_custom("Artist".into()).unwrap();
    let removed = removed.saved_after(&defaults).unwrap();
    let mut individual = removed.clone();
    individual.fields.push(default_definition(FieldId::ARTIST));
    assert!(individual.saved_after(&removed).is_err());
    let reset = removed.reset_fields().unwrap();
    assert_eq!(reset.fields, defaults.fields);
    assert_eq!(reset.next_custom_id, removed.next_custom_id);
    assert!(reset.field(custom).is_none());
    assert_eq!(reset.reset_fields().unwrap(), reset);
    let mut next = reset;
    assert!(next.add_custom("Next".into()).unwrap() > custom);
}

#[test]
fn field_foundation_ape_native_keys_keep_product_bounds_and_preserve_refused_settings() {
    for key in [
        "AA".to_owned(),
        "user=credit".into(),
        "personnel~name".into(),
        "K".repeat(128),
    ] {
        let parsed = NativeSelector::parse_line(&key, NativeFamily::Ape, FieldValueKind::TextList).unwrap();
        assert_eq!(parsed.key(), key.to_ascii_uppercase());
        assert_eq!(
            NativeSelector::parse_line(&parsed.editor_line(), NativeFamily::Ape, FieldValueKind::TextList)
                .unwrap(),
            parsed
        );
    }
    for key in [
        "A".to_owned(),
        "id3".into(),
        "TAG".into(),
        "OgGs".into(),
        "MP+".into(),
        "K".repeat(129),
        "K\x1f".into(),
        "K\x7f".into(),
        "Ké".into(),
    ] {
        assert!(
            NativeSelector::parse_line(&key, NativeFamily::Ape, FieldValueKind::TextList).is_err(),
            "{key:?}"
        );
    }
    assert!(NativeSelector::parse_line("A", NativeFamily::Vorbis, FieldValueKind::TextList).is_ok());
    for key in ["USER=CREDIT", "PERSONNEL~NAME"] {
        assert!(NativeSelector::parse_line(key, NativeFamily::Vorbis, FieldValueKind::TextList).is_err());
    }
    let mut registry = FieldRegistry::default();
    let id = registry
        .add_custom("APE settings round trip".into())
        .unwrap();
    let position = registry.fields.iter().position(|f| f.id == id).unwrap();
    registry.fields[position].selectors[NativeFamily::Ape.index()] = vec![NativeSelector::Text {
        key: "USER=CREDIT".into(),
    }];
    let mut saved = Settings::default();
    saved.metadata = MetadataSettings::from_registry(registry).unwrap();
    let base = std::path::PathBuf::from(
        option_env!("KOUPHONIC_FIELD_TEST_PROJECT").unwrap_or(env!("CARGO_MANIFEST_DIR")),
    )
    .join("local-private/verification/tests/ape-settings-fixtures");
    std::fs::create_dir_all(&base).unwrap();
    let root = base.join(format!(
        "generated-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let exe = root.join("Kouphonic-test.exe");
    std::fs::write(&exe, b"generated path owner; never launched").unwrap();
    let paths = kouphonic::storage::AppPaths::from_executable(&exe).unwrap();
    paths.ensure_directories().unwrap();
    settings::save_settings(&paths, &saved).unwrap();
    assert_eq!(settings::load_settings(&paths).unwrap(), saved);
    // A formerly over-admitted key is refused in-place, without inferred reset.
    let mut document = serde_json::to_value(&saved).unwrap();
    document["metadata"]["fields"][position]["selectors"][NativeFamily::Ape.index()][0]["key"] =
        "A".into();
    let invalid = serde_json::to_vec_pretty(&document).unwrap();
    std::fs::write(paths.settings_path(), &invalid).unwrap();
    assert!(settings::load_settings(&paths).is_err());
    assert_eq!(std::fs::read(paths.settings_path()).unwrap(), invalid);
    assert!(settings::save_settings(&paths, &Settings::default()).is_err());
    assert_eq!(std::fs::read(paths.settings_path()).unwrap(), invalid);
}

#[test]
fn split_policy_defaults_title_lock_current_admission_and_effective_basis() {
    use kouphonic::library_fields::snapshot::ExtractionBasis;
    let r = FieldRegistry::default();
    assert_eq!(r.delimiters.as_deref().unwrap(), &[";".to_string(), ",".to_string(), "ft.".to_string()]);
    for f in &r.fields {
        assert_eq!(f.split_values, Some(f.value_kind() != FieldValueKind::Number && !matches!(f.id, FieldId::TITLE | FieldId::LYRICS)));
    }
    let mut draft = r.clone();
    draft.fields[0].split_values = Some(true);
    assert!(draft.normalized().is_err());
    let custom = draft.fields[0].split_values.replace(false);
    assert_eq!(custom, Some(true));
    let id = draft.add_custom("Extra".into()).unwrap();
    assert_eq!(draft.field(id).unwrap().split_values, Some(false));
    let mut changed = r.clone();
    changed.delimiters = Some(vec![";".into(), "🌸".into(), "abc".into(), "ab".into()]);
    let saved = changed.saved_after(&r).unwrap();
    assert_eq!(saved.extraction_revision, r.extraction_revision + 1);
    assert_eq!(ExtractionBasis::capture(&r, FieldId::TITLE).unwrap(), ExtractionBasis::capture(&saved, FieldId::TITLE).unwrap());
    assert_ne!(ExtractionBasis::capture(&r, FieldId::ARTIST).unwrap(), ExtractionBasis::capture(&saved, FieldId::ARTIST).unwrap());
    let mut reordered = saved.clone();
    reordered.delimiters.as_mut().unwrap().reverse();
    assert!(reordered.same_extraction(&saved));
    assert_eq!(ExtractionBasis::capture(&saved, FieldId::ARTIST).unwrap(), ExtractionBasis::capture(&reordered, FieldId::ARTIST).unwrap());
    let mut settings = Settings::default();
    settings.metadata.registry.fields[1].split_values = None;
    assert!(settings.validate().is_err());
    settings = Settings::default();
    settings.metadata.registry.delimiters = None;
    assert!(settings.validate().is_err());
    let mut reset_source = r.clone(); reset_source.delimiters = Some(vec![",".into()]);
    reset_source.fields[1].split_values = Some(false);
    let reset = reset_source.reset_fields().unwrap();
    assert_eq!(reset.delimiters, reset_source.delimiters);
    assert_eq!(reset.field(FieldId::ARTIST).unwrap().split_values, Some(true));
}
#[test]
fn split_policy_historical_registry_and_basis_keep_exact_omissions() {
    use kouphonic::library_fields::snapshot::ExtractionBasis;
    let mut legacy = FieldRegistry::default();
    legacy.delimiters = None;
    for f in &mut legacy.fields { if f.value_kind() != FieldValueKind::Number { f.split_values = None; } }
    let bytes = serde_json::to_vec(&legacy).unwrap();
    assert!(!serde_json::to_value(&legacy).unwrap()["fields"][1].as_object().unwrap().contains_key("split_values"));
    assert!(!String::from_utf8_lossy(&bytes).contains("delimiters"));
    let admitted: FieldRegistry = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(admitted.normalized().unwrap(), legacy);
    assert_eq!(serde_json::to_vec(&admitted).unwrap(), bytes);
    let basis = ExtractionBasis::capture(&admitted, FieldId::ARTIST).unwrap();
    assert!(basis.split_delimiters.is_none());
    basis.validate().unwrap();
    let raw = serde_json::to_vec(&basis).unwrap();
    let read: ExtractionBasis = serde_json::from_slice(&raw).unwrap();
    assert_eq!(serde_json::to_vec(&read).unwrap(), raw);
    assert!(!String::from_utf8_lossy(&raw).contains("split_delimiters"));
    let mut bad = serde_json::to_value(&basis).unwrap();
    bad["split_delimiters"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<ExtractionBasis>(bad).is_err());
    let mut bad = serde_json::to_value(&legacy).unwrap();
    bad["fields"][1]["split_values"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<FieldRegistry>(bad).is_err());
    let mut bad = serde_json::to_value(&legacy).unwrap();
    bad["delimiters"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<FieldRegistry>(bad).is_err());
}
#[test]
fn split_policy_delimiter_validation_retains_literal_spaces_and_unicode() {
    use kouphonic::library_fields::splitting::validate_delimiters;
    assert!(validate_delimiters(&[]).is_ok());
    assert!(validate_delimiters(&[" / ".into(), "雪".into()]).is_ok());
    for bad in [vec!["".into()], vec!["  ".into()], vec!["\n".into()], vec!["\0".into()], vec![";".into(), ";".into()], vec!["x".repeat(33)], vec![";".into();17]] {
        assert!(validate_delimiters(&bad).is_err());
    }
}

#[test]
fn number_selector_operations_round_trip_and_admit_only_supported_shapes() {
    use FieldValueKind::{Date, Number, TextList};
    use NativeFamily::{Id3v2, Mp4, Vorbis};
    let parse = NativeSelector::parse_line;
    let zero = parse("TRCK", Id3v2, Number).unwrap();
    for line in [r#""TRCK""#, r#"0:"TRCK""#, r#"00:"TRCK""#, r#"0:"TRK""#] {
        assert_eq!(parse(line, Id3v2, Number).unwrap(), zero);
    }
    for (line, family, kind) in [
        (r#"4096:"FIELD""#, Vorbis, Number),
        (r#"0:TXXX:" Exact \"quoted\" description ""#, Id3v2, Number),
        (r#"literal:freeform:"com.apple.iTunes":"Exact name""#, Mp4, TextList),
        (r#"literal:"gnre""#, Mp4, Number),
        (r#"genre:"gnre""#, Mp4, TextList),
        (r#""literal:FIELD""#, Vorbis, Number),
    ] {
        let selector = parse(line, family, kind).unwrap();
        assert_eq!(parse(&selector.editor_line(), family, kind).unwrap(), selector);
    }
    for (line, family, kind) in [
        (r#"4097:"FIELD""#, Vorbis, Number),
        (r#"18446744073709551616:"FIELD""#, Vorbis, Number),
        (r#"0:literal:"FIELD""#, Vorbis, Number),
        (r#"0:FIELD"#, Vorbis, Number),
        (r#"pair-total:"FIELD""#, Vorbis, Number),
        (r#"total:"trkn""#, Mp4, Number),
        (r#"number:"disk""#, Mp4, Number),
        (r#"2:"trkn""#, Mp4, Number),
        (r#""gnre""#, Mp4, Number),
        (r#"literal:"disk""#, Mp4, Number),
        (r#"genre:"gnre""#, Vorbis, TextList),
        (r#"genre:"gnre""#, Mp4, Number),
        (r#"literal:"FIELD""#, Vorbis, Date),
        (r#"1:"FIELD""#, Vorbis, TextList),
    ] {
        assert!(parse(line, family, kind).is_err(), "{line}");
    }
    let mut registry = FieldRegistry::default();
    let track = registry.fields.iter_mut().find(|field| field.id == FieldId::TRACK_NUMBER).unwrap();
    track.selectors[Id3v2.index()].push(NativeSelector::Text { key: "TRCK".into() });
    assert!(registry.normalized().is_err());
}

#[test]
fn extraction_basis_uses_enabled_family_order_and_ordinary_delimiters() {
    use snapshot::ExtractionBasis;
    let mut baseline = FieldRegistry::default();
    let id = baseline.add_custom("Whole artist".into()).unwrap();
    let field = baseline.fields.last_mut().unwrap();
    field.split_values = Some(true);
    field.selectors[0] = vec![NativeSelector::parse_line(
        r#"literal:"ARTIST""#, NativeFamily::Vorbis, FieldValueKind::TextList).unwrap()];
    let mut draft = baseline.clone();
    draft.family_order.swap(0, 1);
    draft.delimiters = Some(vec!["|".into()]);
    let saved = draft.saved_after(&baseline).unwrap();
    for (id, equal) in [(id, true), (FieldId::LYRICS, true), (FieldId::ARTIST, false)] {
        assert_eq!(ExtractionBasis::capture(&baseline, id).unwrap()
            == ExtractionBasis::capture(&saved, id).unwrap(), equal);
    }
    let mut mixed = baseline.clone();
    mixed.fields.last_mut().unwrap().selectors[0].push(NativeSelector::Text { key: "ARTIST".into() });
    let mut delimiters_changed = mixed.clone();
    delimiters_changed.delimiters = saved.delimiters;
    assert_ne!(ExtractionBasis::capture(&mixed, id).unwrap(),
        ExtractionBasis::capture(&delimiters_changed, id).unwrap());
}

#[test]
fn snapshot_refuses_mixed_candidates_and_multiple_scalar_literal_values() {
    let mut mapping = FieldRegistry::default();
    let definition = mapping.fields.iter_mut().find(|f| f.id == FieldId::ALBUM).unwrap();
    let family = NativeFamily::Mp4;
    let literal = NativeSelector::parse_line(r#"literal:"©alb""#, family, FieldValueKind::Text).unwrap();
    definition.selectors[family.index()].push(literal.clone());
    let origin = ValueOrigin {
        family,
        selector: literal,
        id3_version: None,
        occurrence: 1,
        data_type: Some(1),
        original_text: None,
        value_position: None,
        original_code: None,
    };
    let field = SelectedField {
        id: FieldId::ALBUM,
        values: vec![FieldValue { text: "First album".into(), origin, typed: None, warnings: vec![] }],
    };
    let mut snapshot = FieldSnapshot { mapping, adapter: FIELD_ADAPTER_ID.into(), fields: vec![field] };
    snapshot.validate().unwrap();
    let mut second = snapshot.fields[0].values[0].clone();
    second.text = "Second album".into();
    second.origin.occurrence += 1;
    snapshot.fields[0].values.push(second);
    assert!(snapshot.validate().unwrap_err().to_string().contains("Scalar candidate"));
    snapshot.mapping.fields.iter_mut().find(|f| f.id == FieldId::ALBUM).unwrap().value_kind =
        Some(FieldValueKind::TextList);
    snapshot.validate().unwrap();
    snapshot.fields[0].values[1].origin.selector = NativeSelector::Text { key: "©alb".into() };
    assert!(snapshot.validate().unwrap_err().to_string().contains("winning candidate"));
    snapshot.fields[0].values.pop();
    snapshot.fields[0].values[0].origin.data_type = Some(21);
    assert!(snapshot.validate().unwrap_err().to_string().contains("provenance"));
}
