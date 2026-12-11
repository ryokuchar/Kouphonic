//! Generated field pages, real Slint models and original admission leases.
use super::*;

fn backend(columns: usize, split: bool) -> Arc<FieldPage> {
    let mut registry = FieldRegistry::default();
    for (index, field) in registry.fields.iter_mut().enumerate() {
        field.songs = index < columns;
    }
    let columns = FieldColumns::from_registry(&registry).unwrap();
    let text = if split { "First 音楽\0Second é\0…" } else { "Single 音楽" };
    let values = vec![text; columns.len()];
    let mut builder = kouphonic::page::PageBudget::new().reserve_fields(columns).unwrap();
    for rank in 0..128 {
        builder.push(TrackId::new(rank + 1).unwrap(), rank as u64, false, &values).unwrap();
    }
    builder.finish(ProjectionStamp {
        registry: kouphonic::library_fields::projection::RegistryStamp {
            incarnation: 1, presentation_revision: 1, extraction_revision: 1,
        }, database_revision: 1, scope_id: 1, scope_revision: 1, display_generation: 1,
    }, 0, 128, None)
}

library_fixture_tests! {
    #[test]
    fn render_models_construction_allocation_observations() {
        // The existing thread-local System allocator counter measures successful
        // ordinary requests (including realloc); backend construction is excluded.
        for columns in [1, 4, 13] {
            for split in [false, true] {
                let page = backend(columns, split);
                let budget = FieldUiBudget::default();
                for repetition in 0..5 {
                    let (projected, calls, bytes) = crate::performance_support::allocations(|| {
                        ProjectedPage::new(&page, 0, &budget).unwrap()
                    });
                    let expected = if split { "First 音楽, Second é, …" } else { "Single 音楽" };
                    let row = &projected.rows[0].data;
                    assert_eq!(row.accessible_name, vec![expected; columns].join(", "));
                    assert_eq!(row.values.row_count(), columns);
                    let nested = row.segments.row_data(0).unwrap().values;
                    assert_eq!(nested.row_count(), if split { 3 } else { 1 });
                    assert_eq!(nested.row_data(0).unwrap(), if split { "First 音楽" } else { "Single 音楽" });
                    assert!(nested.row_data(nested.row_count()).is_none());
                    println!("RENDER_MODEL_ALLOC columns={columns} split={split} repetition={repetition} calls={calls} requested_bytes={bytes}");
                    drop(projected);
                    assert_eq!(budget.used_bytes(), UI_FIELD_PAGE_BYTES);
                    drop(nested);
                    assert_eq!(budget.used_bytes(), 0);
                }
            }
        }
    }
}

#[test]
fn render_models_accessible_label_preserves_bounded_unicode_and_empty_cells() {
    for text in ["", "é", "音".repeat(190).as_str()] {
        let mut registry = FieldRegistry::default();
        for field in &mut registry.fields { field.songs = true; }
        let columns = FieldColumns::from_registry(&registry).unwrap();
        let values = vec![text; columns.len()];
        let mut builder = kouphonic::page::PageBudget::new().reserve_fields(columns).unwrap();
        builder.push(TrackId::new(1).unwrap(), 0, false, &values).unwrap();
        let page = builder.finish(backend(1, false).stamp(), 0, 1, None);
        let budget = FieldUiBudget::default();
        let projection = ProjectedPage::new(&page, 0, &budget).unwrap();
        let row = &projection.rows[0].data;
        let joined = row.values.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(", ");
        let mut expected = joined.clone();
        if expected.len() > 1536 {
            let mut end = 1533;
            while !expected.is_char_boundary(end) { end -= 1; }
            expected.truncate(end);
            expected.push('…');
        }
        assert_eq!(row.accessible_name, expected);
        assert!(row.accessible_name.len() <= 1536);
        let nested = row.segments.row_data(0).unwrap().values;
        assert_eq!(nested.row_count(), 1);
        assert_eq!(nested.row_data(0), row.values.row_data(0));
    }
}

#[test]
fn render_models_single_column_shares_accessible_text_and_retires_its_nested_owner() {
    for split in [false, true] {
        let page = backend(1, split);
        let budget = FieldUiBudget::default();
        let projection = ProjectedPage::new(&page, 0, &budget).unwrap();
        let row = &projection.rows[0].data;
        let flat = row.values.row_data(0).unwrap();
        assert_eq!(flat, row.accessible_name);
        assert_eq!(flat.as_str().as_ptr(), row.accessible_name.as_str().as_ptr());
        let held = row.segments.row_data(0).unwrap().values;
        drop(projection);
        assert_eq!(budget.used_bytes(), UI_FIELD_PAGE_BYTES);
        assert_eq!(held.row_count(), if split { 3 } else { 1 });
        drop(held);
        assert_eq!(budget.used_bytes(), 0);
    }
}
