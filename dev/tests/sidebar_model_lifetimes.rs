//! Synthetic production-adapter controls; no window, SQL, media or device.
use super::*;

fn stamp(request: u64) -> CatalogStamp {
    CatalogStamp {
        registry: RegistryStamp {
            incarnation: 1,
            presentation_revision: 1,
            extraction_revision: 1,
        },
        database_revision: 7,
        field: FieldId::ARTIST,
        request,
        display_generation: request,
    }
}

#[test]
fn empty_page_keeps_cursor_and_accepts_empty_checks_without_rich_admission() {
    let budget = FieldUiBudget::default();
    let held = budget.reserve(kouphonic::page::UI_FIELD_BYTES).unwrap();
    let mut browser = GroupBrowser::default();
    let first = stamp(1);
    let after = GroupId::new(128).unwrap();
    browser.expect(first).unwrap();
    assert!(
        browser
            .publish(first, &[], None, Some(after), &budget)
            .unwrap()
    );
    assert_eq!(browser.next_after, Some(after));
    assert_eq!(browser.rows.row_count(), 0);
    assert!(browser.model.is_none());
    assert_eq!(browser.ids.capacity(), 0);
    assert!(browser.checks(&[]).is_ok());
    assert!(
        browser
            .capture("128", &first.scope_key(), &first.display_key())
            .is_err()
    );
    assert!(!browser.publish(first, &[], None, None, &budget).unwrap());
    assert_eq!(browser.next_after, Some(after));
    browser.revoke_demand();
    assert!(
        browser.checks(&[]).is_ok(),
        "Original empty sidecar can finish after demand revocation"
    );
    browser.expect(stamp(2)).unwrap();
    assert!(!browser.publish(first, &[], None, None, &budget).unwrap());
    drop(held);
    let item = CatalogItem {
        id: GroupId::new(129).unwrap(),
        missing: false,
        label: "演奏",
        tracks: 2,
    };
    assert!(
        browser
            .publish(
                stamp(2),
                &[item],
                Some(GroupId::new(129).unwrap()),
                None,
                &budget
            )
            .unwrap()
    );
    assert!(browser.rows.row_data(0).unwrap().selected);
    assert_eq!(browser.rows.row_data(0).unwrap().label, "演奏");
    assert!(
        browser
            .capture("129", &stamp(2).scope_key(), &stamp(2).display_key())
            .is_ok()
    );
    drop(browser.retire());
    assert!(browser.checks(&[]).is_err());
    assert_eq!(budget.used_bytes(), 0);
}

#[test]
fn empty_successor_preserves_original_clone_charge_until_actual_release() {
    let budget = FieldUiBudget::default();
    let mut browser = GroupBrowser::default();
    browser.expect(stamp(1)).unwrap();
    let item = CatalogItem {
        id: GroupId::new(1).unwrap(),
        missing: false,
        label: "Original 音",
        tracks: 4,
    };
    browser
        .publish(stamp(1), &[item], None, None, &budget)
        .unwrap();
    let widget_clone = browser.rows.clone();
    let charge = budget.used_bytes();
    browser.expect(stamp(2)).unwrap();
    browser
        .publish(
            stamp(2),
            &[],
            None,
            Some(GroupId::new(128).unwrap()),
            &budget,
        )
        .unwrap();
    assert_eq!(budget.used_bytes(), charge);
    assert_eq!(browser.ids.capacity(), 0);
    assert_eq!(widget_clone.row_data(0).unwrap().label, "Original 音");
    drop(browser.take_retired_rows());
    assert_eq!(
        budget.used_bytes(),
        charge,
        "Widget still owns the original model"
    );
    drop(widget_clone);
    assert_eq!(budget.used_bytes(), 0);
    println!(
        "sidebar empty successor: rich_models=0 handle_capacity=0 admission_bytes=0 prior_admission_bytes={charge}"
    );
}

#[test]
fn normal_retirement_releases_full_page_handles_and_keeps_request_history() {
    let budget = FieldUiBudget::default();
    let mut browser = GroupBrowser::default();
    let items = (1..=128)
        .map(|id| CatalogItem {
            id: GroupId::new(id).unwrap(),
            missing: false,
            label: "Generated 音",
            tracks: 1,
        })
        .collect::<Vec<_>>();
    browser.expect(stamp(1)).unwrap();
    browser
        .publish(stamp(1), &items, None, None, &budget)
        .unwrap();
    let handle_bytes = browser.ids.capacity() * std::mem::size_of::<GroupId>();
    assert!(handle_bytes >= 128 * std::mem::size_of::<GroupId>());
    let retired = browser.retire();
    assert_eq!(browser.ids.capacity(), 0);
    assert!(budget.used_bytes() > 0);
    assert!(browser.expect(stamp(1)).is_err());
    browser.expect(stamp(2)).unwrap();
    assert!(browser.publish(stamp(2), &[], None, None, &budget).unwrap());
    drop(retired);
    assert_eq!(budget.used_bytes(), 0);
    println!(
        "sidebar normal retirement: prior_handle_bytes={handle_bytes} dormant_handle_capacity=0"
    );
}
