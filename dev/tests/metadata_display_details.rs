//! Synthetic text, original payload reservations, thread-local constructor counts.
use super::*;
use kouphonic::{
    library_fields::{FieldId as StableId, FieldValue, NativeFamily, NativeSelector, ValueOrigin},
    metadata::text::{SelectedValue, Selector},
    worker::{
        MetadataDetailValue,
        metadata::{FieldDetailValue, budget::DetailsBudget},
    },
};

fn page() -> MetadataDetails {
    MetadataDetails {
        admission: Some(DetailsBudget::default().reserve().unwrap()),
        field_values: None,
        field_states: vec![],
        mixed_provenance: false,
        technical_observation: None,
        track: kouphonic::query::TrackId::new(1).unwrap(),
        db_generation: 1,
        metadata_revision: 1,
        snapshot_revision: None,
        applied_file_bytes: None,
        applied_modified_ns: None,
        applied_mapping_revision: None,
        adapter: None,
        attempted_mapping_revision: None,
        diagnostic: None,
        attempt_status: None,
        values: vec![],
        next_after_value: None,
        retired: false,
    }
}
fn field(text: String) -> FieldDetailValue {
    FieldDetailValue {
        index: 0,
        field: StableId::COMPOSER,
        ordinal: 1,
        value: FieldValue {
            text,
            typed: Some(TypedValue::Number(3)),
            warnings: vec![ValueWarning::ScalarConflict],
            origin: ValueOrigin {
                family: NativeFamily::Id3v2,
                selector: NativeSelector::Id3UserText {
                    description: "作曲: \"name\"".into(),
                },
                id3_version: Some(4),
                occurrence: 2,
                data_type: Some(1),
                original_text: Some("03/12".into()), value_position: None, original_code: None,
            },
        },
    }
}

#[test]
fn metadata_display_details_exact_text_and_counted_length_for_both_representations() {
    let registry = FieldRegistry::default();
    let mut page = page();
    page.values.push(MetadataDetailValue {
        index: 0,
        field: FieldId::Composer,
        ordinal: 1,
        value: SelectedValue {
            text: "音楽, literal; value".into(),
            selector: Selector::new(Family::Id3v2, "TXXX", Some("作曲: \"name\"")).unwrap(),
            id3_version: Some(4),
            typed: Some(TypedValue::Number(3)),
            warnings: vec![ValueWarning::ScalarConflict],
        },
    });
    let text = DetailsTextRows::capture(&page, &registry).unwrap().unwrap();
    assert_eq!(text.text.as_str(), detail_text(&page.values));
    assert!(text.text.contains("Composer (ordered list)\n  [2] 音楽, literal; value\n  ID3v2:TXXX · description 作曲: \"name\" · ID3v2.4 · Number: 3 · Warning: additional scalar values differ\n"));
    let mut number = field("3".into());
    number.field = StableId::TRACK_NUMBER;
    number.value.typed = Some(TypedValue::Decimal("3".into()));
    number.value.warnings.clear();
    number.value.origin.selector = NativeSelector::component(0, "TRCK");
    number.value.origin.data_type = None;
    number.value.origin.value_position = Some(1);
    page.field_values = Some(vec![number]);
    let text = DetailsTextRows::capture(&page, &registry).unwrap().unwrap();
    assert!(text.text.contains("Track Number\n  [2] 3\n"), "{}", text.text);
    assert!(text.text.contains(r#"0:"TRCK" · Native occurrence 3 · ID3v2.4 · Value 2 · Original text: "03/12""#),
        "{}", text.text);
    let mut count = Count(0);
    write_page(&mut count, &page, &registry).unwrap();
    assert_eq!(text.text.len(), count.0);
    assert_eq!(text.row_data(0).unwrap(), text.text);
    assert!(text.row_data(1).is_none());
}

#[test]
fn metadata_display_details_count_refuses_oversize_without_materializing_value_text() {
    let registry = FieldRegistry::default();
    for legacy in [false, true] {
        let mut page = page();
        let huge = "音".repeat(DETAILS_TEXT_BYTES / 3 + 1);
        if legacy {
            page.values.push(MetadataDetailValue {
                index: 0,
                field: FieldId::Composer,
                ordinal: 0,
                value: SelectedValue {
                    text: huge,
                    selector: Selector::new(Family::Vorbis, "COMPOSER", None).unwrap(),
                    id3_version: None,
                    typed: None,
                    warnings: vec![],
                },
            });
        } else {
            page.field_values = Some(vec![field(huge)]);
        }
        let (result, calls, bytes) =
            crate::performance_support::allocations(|| write_page(&mut Count(0), &page, &registry));
        println!("DETAILS_COUNT legacy={legacy} calls={calls} bytes={bytes}");
        assert!(result.is_err());
        assert!(
            bytes < 4096,
            "Counting must reject before copying the oversized text: {bytes}"
        );
        assert!(DetailsTextRows::capture(&page, &registry).is_err());
        let lease = page.admission.as_ref().unwrap();
        let first = lease.projection().unwrap();
        let second = lease.projection().unwrap();
        assert!(lease.projection().is_none());
        drop((first, second));
    }
}

#[test]
fn metadata_display_details_mp4_genre_keeps_original_code() {
    let registry = FieldRegistry::default();
    let mut item = field("Rock".into());
    item.field = StableId::GENRE;
    item.value.origin = ValueOrigin {
        family: NativeFamily::Mp4,
        selector: NativeSelector::parse_line(r#"genre:"gnre""#, NativeFamily::Mp4,
            kouphonic::library_fields::FieldValueKind::TextList).unwrap(),
        id3_version: None,
        occurrence: 1,
        data_type: Some(0),
        original_text: None,
        value_position: None,
        original_code: Some(18),
    };
    item.value.typed = None;
    item.value.warnings.clear();
    let mut page = page();
    page.field_values = Some(vec![item]);
    let text = DetailsTextRows::capture(&page, &registry).unwrap().unwrap();
    assert!(text.text.contains(r#"genre:"gnre" · Native occurrence 2 · MP4 data type 0 · Original code: 18"#));
}

#[test]
fn metadata_display_details_separates_values_and_following_field_heading() {
    let registry = FieldRegistry::default();
    let mut first = field("First composer".into());
    first.ordinal = 0;
    first.value.typed = None;
    first.value.warnings.clear();
    first.value.origin = ValueOrigin {
        family: NativeFamily::Vorbis,
        selector: NativeSelector::Text { key: "COMPOSER".into() },
        id3_version: None,
        occurrence: 0,
        data_type: None,
        original_text: None,
        value_position: None,
        original_code: None,
    };
    let mut second = field("Second composer".into());
    second.value = first.value.clone();
    second.ordinal = 1;
    second.value.text = "Second composer".into();
    second.value.origin.occurrence = 1;
    let mut page = page();
    page.field_values = Some(vec![first, second]);
    let text = DetailsTextRows::capture(&page, &registry).unwrap().unwrap();
    assert!(text.text.contains("Native occurrence 1\n  [2] Second composer\n"), "{}", text.text);
    assert!(text.text.contains("Native occurrence 2\nOriginal Artist\n"), "{}", text.text);
}

#[test]
fn metadata_display_details_number_source_exposes_whitespace_and_controls() {
    let mut item = field("8".into());
    item.field = StableId::TRACK_NUMBER;
    item.value.typed = Some(TypedValue::Decimal("8".into()));
    item.value.warnings.clear();
    item.value.origin.selector = NativeSelector::component(1, "TRCK");
    item.value.origin.original_text = Some(" 5\t+08\r\n ".into());
    let mut page = page();
    page.field_values = Some(vec![item]);
    let text = DetailsTextRows::capture(&page, &FieldRegistry::default()).unwrap().unwrap();
    assert!(text.text.contains(r#"Original text: " 5\t+08\r\n ""#), "{}", text.text);
    assert!(!text.text.contains("\t"));
    assert!(!text.text.contains("\r"));
}

#[test]
fn metadata_display_details_uses_applied_type_while_current_definition_is_pending() {
    use kouphonic::library_fields::{FieldValueKind, snapshot::{ExtractionBasis, FieldState, ReadReceipt}};
    let applied = FieldRegistry::default();
    let basis = ExtractionBasis::capture(&applied, StableId::TRACK_NUMBER).unwrap();
    let mut current = applied.clone();
    let definition = current.fields.iter_mut().find(|f| f.id == StableId::TRACK_NUMBER).unwrap();
    definition.value_kind = Some(FieldValueKind::Text);
    definition.selectors = Default::default();
    definition.selectors[NativeFamily::Vorbis.index()] = vec![NativeSelector::Text { key: "TRACK_LABEL".into() }];
    let current = current.saved_after(&applied).unwrap();
    let mut page = page();
    page.field_values = Some(vec![]);
    page.field_states.push(kouphonic::worker::metadata::FieldProvenance {
        field: StableId::TRACK_NUMBER, state: FieldState::MediaComplete,
        basis: Some(basis), pending: true,
        receipt: Some(ReadReceipt { operation_id: 1, work_epoch: 0,
            adapter: kouphonic::library_fields::FIELD_ADAPTER_ID.into(),
            object_key: vec![1], file_bytes: 1, modified_ns: 1 }),
    });
    let text = DetailsTextRows::capture(&page, &current).unwrap().unwrap();
    assert!(text.text.contains("Track Number: MediaComplete; pending saved settings\n  Applied value type: Number\n"));
    assert!(!text.text.contains("Applied value type: Single text value"));
}
