use super::*;
use crate::library_fields::{
    FieldId, FieldRegistry,
    projection::{ProjectionStamp, RegistryStamp},
};
fn stamp() -> ProjectionStamp {
    ProjectionStamp {
        registry: RegistryStamp {
            incarnation: 1,
            presentation_revision: 1,
            extraction_revision: 1,
        },
        database_revision: 1,
        scope_id: 1,
        scope_revision: 1,
        display_generation: 1,
    }
}
fn columns(count: usize) -> FieldColumns {
    let mut registry = FieldRegistry::default();
    while registry.fields.len() < count {
        registry
            .add_custom(format!("Field {}", registry.fields.len()))
            .unwrap();
    }
    for (index, field) in registry.fields.iter_mut().enumerate() {
        field.songs = index < count;
    }
    FieldColumns::from_registry(&registry).unwrap()
}
#[test]
fn field_query_packed_33_columns_multibyte_actual_capacity_and_clones() {
    let budget = PageBudget::new();
    let mut builder = budget.reserve_fields(columns(33)).unwrap();
    assert!(builder.capacity_bytes() <= PAGE_RESERVED_BYTES);
    let text = "😀".repeat(1024);
    let values = [text.as_str(); 33];
    for rank in 0..128 {
        builder
            .push(
                TrackId::new(rank + 1).unwrap(),
                rank as u64,
                rank % 2 == 0,
                &values,
            )
            .unwrap();
    }
    assert!(
        builder
            .push(TrackId::new(129).unwrap(), 128, false, &values)
            .is_err()
    );
    let page = builder.finish(stamp(), 129, 128, Some(257));
    assert!(page.capacity_bytes() <= PAGE_RESERVED_BYTES);
    assert!(page.string_bytes() <= 128 * 1536);
    assert_eq!(page.rows().len(), 128);
    for row in 0..128 {
        for column in 0..33 {
            let text = page.cell(row, column).unwrap();
            assert!(text.ends_with('…'));
            assert!(text.len() <= if column == 0 { 384 } else { 36 });
        }
    }
    assert_eq!(page.rows()[0].rank(), 0);
    assert_eq!(page.start(), 129);
    let retained = page.clone();
    drop(page);
    assert_eq!(budget.metrics().used_slots, 1);
    drop(retained);
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(budget.metrics().actual_string_bytes, 0);
}
#[test]
fn field_query_fixed_utilities_title_and_dynamic_order() {
    let mut registry = FieldRegistry::default();
    registry.fields.swap(1, 3);
    registry.fields[2].songs = false;
    let columns = FieldColumns::from_registry(&registry).unwrap();
    let order = columns.table_columns().collect::<Vec<_>>();
    assert_eq!(
        &order[..3],
        &[
            TableColumn::Selection,
            TableColumn::Playing,
            TableColumn::Field(FieldId::TITLE)
        ]
    );
    assert_eq!(
        columns.fields().collect::<Vec<_>>(),
        vec![FieldId::TITLE, FieldId::DATE, FieldId::ARTIST]
    );
    for count in 1..=33 {
        let columns = super::field_query_page_tests::columns(count);
        assert!(
            columns
                .fields()
                .enumerate()
                .map(|(i, _)| columns.text_budget(i))
                .sum::<usize>()
                <= 1536
        );
    }
}

#[test]
fn field_query_column_shape_checks_do_not_admit_hidden_title_or_duplicate_ids() {
    let mut registry = FieldRegistry::default();
    registry.fields[0].songs = false;
    assert!(FieldColumns::from_registry(&registry).is_err());
    registry.fields[0].songs = true;
    registry.fields[1].id = FieldId::TITLE;
    assert!(FieldColumns::from_registry(&registry).is_err());
    registry.fields.clear();
    assert!(FieldColumns::from_registry(&registry).is_err());
}
#[test]
fn field_query_legacy_dynamic_and_retiring_owners_share_four_slots() {
    let budget = PageBudget::new();
    let legacy = budget.reserve().unwrap();
    let a = budget.reserve_fields(columns(33)).unwrap();
    let b = budget.reserve_fields(columns(1)).unwrap();
    let c = budget.reserve_fields(columns(12)).unwrap();
    assert!(matches!(
        budget.reserve_fields(columns(1)),
        Err(PageError::BudgetExhausted)
    ));
    assert!(matches!(budget.reserve(), Err(PageError::BudgetExhausted)));
    drop(legacy);
    drop(a);
    drop(b);
    drop(c);
    assert_eq!(budget.metrics().used_slots, 0);
}
#[test]
fn field_query_viewport_unaligned_reverse_jump_and_overheight_boundary() {
    for first in [0, 1, 8, 127, 128, 129, 255, 256, 10000] {
        let window = FieldWindow::for_viewport(first, 240, None).unwrap();
        assert_eq!(window.first, first.saturating_sub(8));
        assert!(window.first <= first);
        assert!(window.first + 256 >= first + 248);
        assert_eq!(window.second(), Some(window.first + 128));
    }
    let a = FieldWindow::for_viewport(100, 20, None).unwrap();
    assert_eq!(FieldWindow::for_viewport(101, 20, Some(a)).unwrap(), a);
    assert_eq!(
        FieldWindow::for_viewport(10000, 20, Some(a)).unwrap().first,
        9992
    );
    assert_eq!(FieldWindow::for_viewport(1, 20, Some(a)).unwrap().first, 0);
    assert!(FieldWindow::for_viewport(0, 241, None).is_err());
    assert!(FieldWindow::for_viewport(u64::MAX, 1, None).is_err());
    assert_eq!(FieldWindow::viewport_height(9000.0, 28.0).unwrap(), 6720.0);
    assert_eq!(FieldWindow::viewport_height(1000.0, 28.0).unwrap(), 1000.0);
    assert!(FieldWindow::viewport_height(f32::NAN, 28.0).is_err());
}

#[test]
fn table_scroll_window_reuses_adjacent_page_with_full_viewport_margins() {
    let initial = FieldWindow { first: 0 };
    let forward = FieldWindow::for_viewport(200, 64, Some(initial)).unwrap();
    assert_eq!(forward.first, 128);
    assert_eq!(forward.first, initial.second().unwrap());
    let backward = FieldWindow::for_viewport(130, 64, Some(forward)).unwrap();
    assert_eq!(backward, initial);
    assert_eq!(backward.second(), Some(forward.first));
    // Tall viewports cannot keep a half-page if it clips the eight-row margin.
    assert_eq!(
        FieldWindow::for_viewport(24, 240, Some(initial))
            .unwrap()
            .first,
        16
    );
    // Disjoint jumps keep their original unaligned leading margin.
    assert_eq!(
        FieldWindow::for_viewport(264, 64, Some(initial))
            .unwrap()
            .first,
        256
    );
    assert_eq!(
        FieldWindow::for_viewport(8, 64, Some(FieldWindow { first: 136 }))
            .unwrap()
            .first,
        0
    );
    // Unaligned windows can also share exactly one original page.
    let unaligned = FieldWindow { first: 92 };
    assert_eq!(
        FieldWindow::for_viewport(300, 64, Some(unaligned))
            .unwrap()
            .first,
        220
    );
    assert_eq!(
        FieldWindow::for_viewport(94, 64, Some(unaligned))
            .unwrap()
            .first,
        86
    );
    for first in 0..600 {
        for visible in [0, 1, 20, 64, 128, 239, 240] {
            for resident in [initial, forward, unaligned] {
                let window = FieldWindow::for_viewport(first, visible, Some(resident)).unwrap();
                assert!(window.first <= first.saturating_sub(8));
                assert!(window.first + 256 >= first + visible as u64 + 8);
            }
        }
    }
    assert!(
        FieldWindow::for_viewport(
            u64::MAX - 10,
            1,
            Some(FieldWindow {
                first: u64::MAX - 100
            })
        )
        .is_err()
    );
}
#[test]
fn field_query_ui_budget_retained_clone_and_terminal_failure_cache() {
    let budget = FieldUiBudget::default();
    let pages = (0..4)
        .map(|_| budget.reserve(UI_FIELD_PAGE_BYTES).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(budget.used_bytes(), 4 * UI_FIELD_PAGE_BYTES);
    let remaining = budget
        .reserve(UI_FIELD_BYTES - budget.used_bytes())
        .unwrap();
    assert!(budget.reserve(1).is_err());
    let clone = pages[0].clone();
    drop(pages);
    drop(remaining);
    assert_eq!(budget.used_bytes(), UI_FIELD_PAGE_BYTES);
    drop(clone);
    assert_eq!(budget.used_bytes(), 0);
    let mut failure = FieldPageFailure::default();
    failure.record(stamp(), 127);
    assert!(failure.blocks(stamp(), 127));
    let mut newer = stamp();
    newer.display_generation += 1;
    assert!(!failure.blocks(newer, 127));
    assert!(failure.blocks(stamp(), 128));
}
#[test]
fn field_query_full_key_framing_boundaries_never_shorten_authority() {
    use crate::library_fields::{MAX_SORT_KEY_BYTES, snapshot::full_text_sort_key};
    let fit = "a".repeat(383);
    let over = "a".repeat(384);
    assert_eq!(
        full_text_sort_key(&[fit.as_str(); 128]).unwrap().len(),
        49_154
    );
    assert!(full_text_sort_key(&[over.as_str(); 128]).is_err());
    let text = "a".repeat(MAX_SORT_KEY_BYTES - 3);
    assert_eq!(
        full_text_sort_key(&[&text]).unwrap().len(),
        MAX_SORT_KEY_BYTES
    );
    assert!(full_text_sort_key(&[&(text + "b")]).is_err());
    assert_ne!(
        full_text_sort_key(&["ab", "c"]).unwrap(),
        full_text_sort_key(&["a", "bc"]).unwrap()
    );
    let shared = "😀".repeat(95);
    assert_ne!(
        full_text_sort_key(&[&(shared.clone() + "a")]).unwrap(),
        full_text_sort_key(&[&(shared + "b")]).unwrap()
    );
}

#[test]
fn field_query_typed_key_boundary_charges_class_prefix_and_every_separator() {
    use crate::library_fields::{
        FieldValue, MAX_SORT_KEY_BYTES, NativeFamily, NativeSelector, SelectedField, ValueOrigin,
        snapshot::field_sort_key,
    };
    use crate::metadata::text::TypedValue;
    let value = |text: String, typed| FieldValue {
        text,
        typed,
        warnings: vec![],
        origin: ValueOrigin {
            family: NativeFamily::Vorbis,
            selector: NativeSelector::Text {
                key: "TRACKNUMBER".into(),
            },
            id3_version: None,
            occurrence: 0,
            data_type: None,
            original_text: None, value_position: None, original_code: None,
        },
    };
    // Exercise the standalone framing function's complete envelope. Snapshot
    // scalar cardinality admission is independent and is not claimed here.
    let mut values = vec![value("1".into(), Some(TypedValue::Number(1)))];
    values.extend((0..126).map(|_| value("a".repeat(383), None)));
    values.push(value("z".repeat(791), None));
    let mut field = SelectedField {
        id: FieldId::TRACK_NUMBER,
        values,
    };
    let exact = field_sort_key(&field).unwrap();
    assert_eq!(exact.len(), MAX_SORT_KEY_BYTES);
    assert_eq!(exact[0], 2);
    assert_eq!(&exact[1..5], &1u32.to_be_bytes());
    field.values.last_mut().unwrap().text.push('z');
    assert!(field_sort_key(&field).is_err());
}
