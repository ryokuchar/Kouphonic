use super::*;
use crate::library_fields::{FieldRegistry, projection::RegistryStamp};

fn columns() -> FieldColumns {
    FieldColumns::from_registry(&FieldRegistry::default()).unwrap()
}
fn stamp() -> ProjectionStamp {
    ProjectionStamp {
        registry: RegistryStamp {
            incarnation: 17,
            presentation_revision: 3,
            extraction_revision: 2,
        },
        database_revision: 9,
        scope_id: 6,
        scope_revision: 4,
        display_generation: 8,
    }
}

#[test]
fn field_page_memory_empty_short_and_retained_alias_keep_original_reservation() {
    let budget = PageBudget::new();
    let empty = budget.reserve_fields(columns()).unwrap();
    assert_eq!(empty.arena.capacity(), 0);
    drop(empty);
    let mut builder = budget.reserve_fields(columns()).unwrap();
    let text = ["Title 日本 😀", "Artist", "Album", "2026"];
    assert_eq!(builder.columns.len(), text.len());
    for rank in 0..128 {
        builder
            .push(
                TrackId::new(rank + 1).unwrap(),
                rank as u64,
                rank == 7,
                &text,
            )
            .unwrap();
    }
    assert_eq!(builder.arena.capacity(), FIELD_INITIAL_ARENA_BYTES);
    let page = builder.finish(stamp(), 129, 128, Some(257));
    let held = page.clone();
    drop(page);
    assert_eq!(budget.metrics().reserved_bytes, PAGE_RESERVED_BYTES);
    assert_eq!(held.start(), 129);
    assert_eq!(held.next_start(), Some(257));
    assert_eq!(held.stamp(), stamp());
    for row in 0..128 {
        assert_eq!(held.rows()[row].id(), TrackId::new(row as i64 + 1).unwrap());
        assert_eq!(held.rows()[row].checked(), row == 7);
        for (column, text) in text.iter().enumerate() {
            assert_eq!(held.cell(row, column), Some(*text));
            assert_eq!(held.cell_marker(row, column), None);
        }
    }
    drop(held);
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(budget.metrics().actual_string_bytes, 0);
    assert_eq!(budget.metrics().row_capacity_bytes, 0);
}

#[test]
fn field_page_memory_promotion_preserves_unicode_markers_order_and_full_capacity() {
    let budget = PageBudget::new();
    let mut builder = budget.reserve_fields(columns()).unwrap();
    let title = "😀".repeat(300);
    let album = "日本".repeat(200);
    let values = [title.as_str(), "literal…", album.as_str(), "2026"];
    for rank in 0..128 {
        builder
            .push(TrackId::new(rank + 1).unwrap(), rank as u64, true, &values)
            .unwrap();
    }
    assert_eq!(builder.arena.capacity(), FIELD_ARENA_BYTES);
    assert!(builder.capacity_bytes() <= PAGE_RESERVED_BYTES);
    let page = builder.finish(stamp(), 0, 128, None);
    for row in 0..128 {
        assert_eq!(page.rows()[row].rank(), row as u64);
        assert_eq!(
            page.cell(row, 0),
            Some(format!("{}…", "😀".repeat(95)).as_str())
        );
        assert_eq!(page.cell_marker(row, 0), Some(380));
        assert_eq!(page.cell(row, 1), Some("literal…"));
        assert_eq!(page.cell_marker(row, 1), None);
        assert_eq!(
            page.cell(row, 2),
            Some(format!("{}…", "日本".repeat(31) + "日").as_str())
        );
        assert_eq!(page.cell_marker(row, 2), Some(189));
    }
}

#[test]
fn field_page_memory_invalid_row_does_not_allocate_or_mutate_payload() {
    let budget = PageBudget::new();
    let mut builder = budget.reserve_fields(columns()).unwrap();
    let id = TrackId::new(1).unwrap();
    assert_eq!(
        builder.push(id, 0, false, &["invalid shape"]),
        Err(PageError::RowLimit)
    );
    assert_eq!(builder.arena.capacity(), 0);
    assert_eq!(builder.len(), 0);
    assert_eq!(budget.metrics().actual_string_bytes, 0);
}

#[cfg(windows)]
fn refuse(bytes: usize, operation: impl FnOnce() -> Result<(), PageError>) {
    use crate::owner_oom_support as oom;
    oom::arm_current();
    let audit = oom::transport_scope();
    let result = {
        let _owner = oom::owner_scope(std::alloc::Layout::array::<u8>(bytes).unwrap());
        operation()
    };
    drop(audit);
    let (_, report) = oom::take_report();
    assert_eq!(result, Err(PageError::AllocationFailed));
    assert_eq!(report.refused, 1, "{report:?}");
    assert_eq!(report.live_bytes, 0, "{report:?}");
    assert_eq!(report.foreign_frees, 0, "{report:?}");
    assert!(!report.overflow && !report.unexpected_null, "{report:?}");
}

#[cfg(windows)]
#[test]
fn field_page_memory_initial_allocation_refusal_keeps_builder_reusable() {
    let budget = PageBudget::new();
    let mut builder = budget.reserve_fields(columns()).unwrap();
    let values = ["Title", "Artist", "Album", "2026"];
    let id = TrackId::new(1).unwrap();
    refuse(FIELD_INITIAL_ARENA_BYTES, || {
        builder.push(id, 0, false, &values)
    });
    assert_eq!(builder.len(), 0);
    assert_eq!(builder.arena.capacity(), 0);
    assert_eq!(budget.metrics().actual_string_bytes, 0);
    builder.push(id, 0, false, &values).unwrap();
    assert_eq!(
        builder.finish(stamp(), 0, 1, None).cell(0, 0),
        Some("Title")
    );
}

#[cfg(windows)]
#[test]
fn field_page_memory_promotion_refusal_preserves_original_rows_and_retry() {
    let budget = PageBudget::new();
    let mut builder = budget.reserve_fields(columns()).unwrap();
    let text = "x".repeat(384);
    let values = [text.as_str(); 4];
    for rank in 0..17 {
        builder
            .push(TrackId::new(rank + 1).unwrap(), rank as u64, true, &values)
            .unwrap();
    }
    let original = builder.arena.clone();
    let metrics = budget.metrics();
    assert_eq!(builder.arena.capacity(), FIELD_INITIAL_ARENA_BYTES);
    refuse(FIELD_ARENA_BYTES, || {
        builder.push(TrackId::new(18).unwrap(), 17, false, &values)
    });
    assert_eq!(builder.len(), 17);
    assert_eq!(builder.arena, original);
    assert_eq!(builder.arena.capacity(), FIELD_INITIAL_ARENA_BYTES);
    assert_eq!(budget.metrics(), metrics);
    builder
        .push(TrackId::new(18).unwrap(), 17, false, &values)
        .unwrap();
    let page = builder.finish(stamp(), 0, 18, None);
    assert_eq!(page.cell(0, 0), Some(text.as_str()));
    assert_eq!(page.cell(17, 0), page.cell(0, 0));
    assert_eq!(page.cell_marker(17, 1), Some(189));
    assert_eq!(page.rows()[17].rank(), 17);
    assert!(!page.rows()[17].checked());
}
