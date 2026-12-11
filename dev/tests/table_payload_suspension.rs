// GPL-3.0-only. Real nested models and leases; no desktop or media.
use super::*;

fn fixture(budget: &FieldUiBudget, start: u64) -> Rc<ProjectedPage> {
    let columns = FieldColumns::from_registry(&FieldRegistry::default()).unwrap();
    let mut builder = kouphonic::page::PageBudget::new()
        .reserve_fields(columns.clone())
        .unwrap();
    let values = vec!["Unicode 日本語\0Second value"; columns.len()];
    for n in 0..128 {
        builder
            .push(
                TrackId::new((start + n + 1) as i64).unwrap(),
                start + n,
                true,
                &values,
            )
            .unwrap();
    }
    let stamp = ProjectionStamp {
        registry: kouphonic::library_fields::projection::RegistryStamp {
            incarnation: 1,
            presentation_revision: 1,
            extraction_revision: 1,
        },
        database_revision: 1,
        scope_id: 1,
        scope_revision: 1,
        display_generation: 1,
    };
    ProjectedPage::new(&builder.finish(stamp, start, 128, None), start, budget).unwrap()
}

#[test]
fn table_hidden_payload_keeps_extent_revokes_handles_and_charges_nested_retirement() {
    let budget = FieldUiBudget::default();
    let page = fixture(&budget, 256);
    let stamp = page.stamp;
    let rows = Rc::new(FieldRowsModel::default());
    rows.replace_compatible(stamp, 1024, [Some(page), None])
        .unwrap();
    let original = rows.handle(270).unwrap();
    let nested = rows
        .row_data(270)
        .unwrap()
        .segments
        .row_data(0)
        .unwrap()
        .values;
    assert_eq!(budget.used_bytes(), UI_FIELD_PAGE_BYTES);
    rows.suspend_payload();
    assert_eq!(rows.row_count(), 1024);
    assert!(rows.handle(270).is_none());
    assert_eq!(rows.row_data(270).unwrap().accessible_name, "Loading song");
    assert_eq!(budget.used_bytes(), UI_FIELD_PAGE_BYTES);
    assert_eq!(nested.row_data(0).unwrap(), "Unicode 日本語");
    drop(nested);
    assert_eq!(budget.used_bytes(), 0);
    rows.suspend_payload(); // Repeated hidden service is a no-op.
    rows.replace_compatible(stamp, 1024, [Some(fixture(&budget, 256)), None])
        .unwrap();
    assert_eq!(rows.handle(270), Some(original));
    assert_eq!(
        rows.row_data(270).unwrap().values.row_data(0).unwrap(),
        "Unicode 日本語, Second value"
    );
    drop(rows);
    assert_eq!(budget.used_bytes(), 0);
}
