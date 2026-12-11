//! Native-order and scalar-occurrence admission, independent of sort-key text.
use super::*;

fn snapshot(id: FieldId, positions: &[(u32, Option<u32>)]) -> FieldSnapshot {
    let mapping = FieldRegistry::default();
    let selector = mapping.field(id).unwrap().selectors[0][0].clone();
    FieldSnapshot {
        mapping,
        adapter: FIELD_ADAPTER_ID.into(),
        fields: vec![SelectedField {
            id,
            values: positions.iter().enumerate().map(|(index, &(occurrence, value_position))| FieldValue {
                text: format!("Value {index}"),
                origin: ValueOrigin {
                    family: NativeFamily::Vorbis,
                    selector: selector.clone(),
                    id3_version: None,
                    occurrence,
                    data_type: None,
                    original_text: None,
                    value_position,
                    original_code: None,
                },
                typed: None,
                warnings: vec![],
            }).collect(),
        }],
    }
}

#[test]
fn scalar_fragments_cannot_borrow_a_second_native_occurrence() {
    snapshot(FieldId::ALBUM, &[(0, None), (0, None)]).validate().unwrap();
    assert!(snapshot(FieldId::ALBUM, &[(0, None), (1, None)]).validate().is_err());
}

#[test]
fn list_values_cannot_reverse_native_occurrences() {
    snapshot(FieldId::ARTIST, &[(0, None), (2, None)]).validate().unwrap();
    assert!(snapshot(FieldId::ARTIST, &[(2, None), (0, None)]).validate().is_err());
}

#[test]
fn unsplit_list_values_cannot_duplicate_native_occurrences() {
    let mut snapshot = snapshot(FieldId::ARTIST, &[(0, None), (0, None)]);
    // Multiple delimiter fragments may legitimately share one native origin.
    snapshot.validate().unwrap();
    snapshot.mapping.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap().split_values = Some(false);
    assert!(snapshot.validate().is_err());
}

#[test]
fn literal_list_values_cannot_duplicate_native_occurrences() {
    let mut snapshot = snapshot(FieldId::ARTIST, &[(0, None), (0, None)]);
    let literal = NativeSelector::parse_line(r#"literal:"ARTIST""#, NativeFamily::Vorbis, FieldValueKind::TextList).unwrap();
    snapshot.mapping.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap().selectors[0] = vec![literal.clone()];
    for value in &mut snapshot.fields[0].values { value.origin.selector = literal.clone(); }
    assert!(snapshot.validate().is_err());
}

#[test]
fn native_list_positions_are_ordered_and_scalar_fragments_share_the_position() {
    for (id, valid) in [(FieldId::ARTIST, true), (FieldId::ALBUM, false)] {
        let mut snapshot = snapshot(id, &[(3, Some(0)), (3, Some(1))]);
        let selector = NativeSelector::Text { key: "CUSTOM".into() };
        snapshot.mapping.fields.iter_mut().find(|f| f.id == id).unwrap().selectors = Default::default();
        snapshot.mapping.fields.iter_mut().find(|f| f.id == id).unwrap().selectors[NativeFamily::Ape.index()] = vec![selector.clone()];
        for value in &mut snapshot.fields[0].values {
            value.origin.family = NativeFamily::Ape;
            value.origin.selector = selector.clone();
        }
        assert_eq!(snapshot.validate().is_ok(), valid);
        snapshot.fields[0].values.reverse();
        assert!(snapshot.validate().is_err());
    }
}

#[test]
fn deep_review_native_list_positions_obey_collected_value_limit() {
    for (family, key) in [(NativeFamily::Id3v2, "TPE1"), (NativeFamily::Ape, "CUSTOM")] {
        let mut snapshot = snapshot(FieldId::ARTIST, &[(0, Some(127))]);
        let selector = NativeSelector::Text { key: key.into() };
        let definition = snapshot.mapping.fields.iter_mut().find(|f| f.id == FieldId::ARTIST).unwrap();
        definition.selectors = Default::default();
        definition.selectors[family.index()] = vec![selector.clone()];
        let origin = &mut snapshot.fields[0].values[0].origin;
        origin.family = family;
        origin.selector = selector;
        origin.id3_version = (family == NativeFamily::Id3v2).then_some(4);
        snapshot.validate().unwrap();
        snapshot.fields[0].values[0].origin.value_position = Some(128);
        assert!(snapshot.validate().is_err(), "No admitted native list can expose value position 129: {family:?}");
        let mut diagnostic = NumberDiagnostic {
            field: FieldId::TRACK_NUMBER, mapping: 1, adapter: FIELD_ADAPTER_ID.into(),
            family, selector: NativeSelector::component(0, if family == NativeFamily::Id3v2 { "TRCK" } else { "CUSTOM" }),
            occurrence: 0, value_position: Some(127), reason: decimal::NumberError::Malformed,
        };
        diagnostic.validate().unwrap();
        diagnostic.value_position = Some(128);
        assert!(diagnostic.validate().is_err());
    }
}

#[test]
fn deep_review_id3_versions_agree_inside_one_read_but_scoped_receipts_remain_independent() {
    let mut snapshot = snapshot(FieldId::ARTIST, &[(0, None)]);
    let artist = &mut snapshot.fields[0].values[0];
    artist.origin.family = NativeFamily::Id3v2;
    artist.origin.selector = NativeSelector::Text { key: "TPE1".into() };
    artist.origin.id3_version = Some(3);
    let mut album = artist.clone();
    album.origin.selector = NativeSelector::Text { key: "TALB".into() };
    album.origin.occurrence = 1;
    album.origin.id3_version = Some(4);
    snapshot.fields.push(SelectedField { id: FieldId::ALBUM, values: vec![album] });
    let receipt = ReadReceipt {
        operation_id: 1, work_epoch: 0, adapter: FIELD_ADAPTER_ID.into(),
        object_key: vec![1], file_bytes: 1, modified_ns: 1,
    };
    let mut stored = StoredFieldSet { fields: snapshot.fields.iter().map(|selected| StoredField {
        basis: ExtractionBasis::capture(&snapshot.mapping, selected.id).unwrap(),
        state: FieldState::MediaComplete, receipt: Some(receipt.clone()), selected: selected.clone(),
    }).collect() };
    assert!(snapshot.validate().is_err(), "One admitted ID3 envelope cannot mix versions 3 and 4");
    assert!(stored.validate().is_err(), "One original receipt cannot claim two ID3 envelope versions");
    stored.fields[1].receipt.as_mut().unwrap().operation_id = 2;
    stored.validate().unwrap();
    snapshot.fields[1].values[0].origin.id3_version = Some(3);
    snapshot.validate().unwrap();
}

fn mp4_proof_snapshot(binary: bool) -> FieldSnapshot {
    let mut mapping = FieldRegistry::default();
    let mut fields = Vec::new();
    for raw in [false, true] {
        let id = mapping.add_custom(if raw { "Raw MP4 proof" } else { "Mapped MP4 proof" }.into()).unwrap();
        let identity = NativeSelector::Text { key: if binary { "gnre" } else { "©nam" }.into() };
        let selector = if raw { NativeSelector::Literal { identity: Box::new(identity) } }
            else if binary { NativeSelector::Genre { identity: Box::new(identity) } }
            else { identity };
        let definition = mapping.fields.last_mut().unwrap();
        definition.value_kind = Some(FieldValueKind::TextList);
        definition.selectors[NativeFamily::Mp4.index()] = vec![selector.clone()];
        let values = [(18, "Rock", "First 雪"), (193, "193", "Second α")].into_iter().enumerate()
            .map(|(index, (code, mapped, plain))| FieldValue {
                text: if binary { if raw { code.to_string() } else { mapped.into() } } else { plain.into() },
                typed: None, warnings: vec![],
                origin: ValueOrigin {
                    family: NativeFamily::Mp4, selector: selector.clone(), id3_version: None,
                    occurrence: index as u32 + 1, data_type: Some(if binary { 0 } else { 1 }),
                    original_text: None, value_position: None, original_code: binary.then_some(code),
                },
            }).collect();
        fields.push(SelectedField { id, values });
    }
    FieldSnapshot { mapping, fields, adapter: FIELD_ADAPTER_ID.into() }
}

fn check_mp4_proofs(binary: bool) {
    let mut snapshot = mp4_proof_snapshot(binary);
    snapshot.validate().unwrap();
    let value = &mut snapshot.fields[1].values[1];
    if binary { value.origin.original_code = Some(257); value.text = "257".into(); }
    else { value.origin.data_type = Some(2); }
    let receipt = ReadReceipt { operation_id: 1, work_epoch: 0, adapter: FIELD_ADAPTER_ID.into(),
        object_key: vec![1], file_bytes: 1, modified_ns: 1 };
    let mut stored = StoredFieldSet { fields: snapshot.fields.iter().map(|selected| StoredField {
        basis: ExtractionBasis::capture(&snapshot.mapping, selected.id).unwrap(),
        state: FieldState::MediaComplete, receipt: Some(receipt.clone()), selected: selected.clone(),
    }).collect() };
    assert!(snapshot.validate().is_err(), "One MP4 data child cannot have contradictory source proof");
    assert!(stored.validate().is_err());
    stored.fields[1].receipt.as_mut().unwrap().operation_id = 2;
    stored.validate().unwrap();
}

#[test]
fn deep_review_mp4_shared_genre_children_keep_one_original_code() { check_mp4_proofs(true); }

#[test]
fn deep_review_mp4_shared_text_children_keep_one_data_type() { check_mp4_proofs(false); }

#[test]
fn deep_review_numbers_from_one_identity_share_the_chosen_source() {
    let mut mapping = FieldRegistry::default();
    let mut fields = Vec::new();
    for (index, text) in ["5", "8"].into_iter().enumerate() {
        let id = mapping.add_custom(format!("Component {index}")).unwrap();
        let definition = mapping.fields.last_mut().unwrap();
        definition.value_kind = Some(FieldValueKind::Number);
        definition.split_values = Some(false);
        let selector = NativeSelector::component(index as u16, "NUMBER");
        definition.selectors[0] = vec![selector.clone()];
        fields.push(SelectedField { id, values: vec![FieldValue {
            text: text.into(),
            typed: Some(TypedValue::Decimal(text.into())),
            warnings: vec![],
            origin: ValueOrigin {
                family: NativeFamily::Vorbis, selector, id3_version: None,
                occurrence: 0, data_type: None, original_text: Some("5/8".into()),
                value_position: None, original_code: None,
            },
        }] });
    }
    let mut snapshot = FieldSnapshot { mapping, adapter: FIELD_ADAPTER_ID.into(), fields };
    snapshot.validate().unwrap();
    snapshot.fields[1].values[0].origin.original_text = Some("9/8".into());
    assert!(snapshot.validate().is_err(), "Individually valid decimals cannot contradict their one decoded native source");
    snapshot.fields[1].values[0].origin.original_text = Some("5/8".into());
    snapshot.fields[1].values[0].origin.occurrence = 1;
    assert!(snapshot.validate().is_err(), "Number selectors sharing an identity choose the same first nonblank occurrence");
}
