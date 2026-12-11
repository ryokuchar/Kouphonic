//! Retained SQL reply admission and bounded large membership continuations.
use super::*;

#[test]
fn queue_sql_owners_external_reservation_has_no_display_allocation_and_keeps_budget() {
    let budget = PageBudget::new();
    let (legacy, legacy_calls, legacy_bytes) =
        crate::performance_support::allocations(|| budget.reserve().unwrap());
    let legacy_capacity = budget.metrics().row_capacity_bytes;
    drop(legacy);
    let (mut external, calls, bytes) =
        crate::performance_support::allocations(|| budget.reserve_external().unwrap());
    eprintln!(
        "QUEUE_SQL_OWNERS legacy_reservation_calls={legacy_calls} legacy_reservation_bytes={legacy_bytes} legacy_row_capacity={legacy_capacity} external_calls={calls} external_bytes={bytes}"
    );
    assert_eq!((calls, bytes), (0, 0));
    assert_eq!(legacy_calls, 1);
    assert_eq!(legacy_bytes as usize, legacy_capacity);
    assert_eq!(budget.metrics().row_capacity_bytes, 0);
    external
        .charge_external(512, 129 * std::mem::size_of::<CollectionSummary>())
        .unwrap();
    let held = budget.metrics();
    assert_eq!(external.charge_external(1, 0), Err(PageError::RowLimit));
    assert_eq!(budget.metrics(), held);
    let other: Vec<_> = (0..3).map(|_| budget.reserve_external().unwrap()).collect();
    assert_eq!(budget.metrics().used_slots, 4);
    assert_eq!(
        budget.metrics().reserved_bytes,
        crate::page::TOTAL_RESERVED_BYTES
    );
    assert!(matches!(budget.reserve(), Err(PageError::BudgetExhausted)));
    assert!(matches!(
        budget.reserve_external(),
        Err(PageError::BudgetExhausted)
    ));
    assert!(matches!(
        budget.reserve_fields(
            crate::page::FieldColumns::from_registry(
                &crate::library_fields::FieldRegistry::default()
            )
            .unwrap()
        ),
        Err(PageError::BudgetExhausted)
    ));
    drop(other);
    assert_eq!(budget.metrics().used_slots, 1);
    drop(external);
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(budget.metrics().external_payload_bytes, 0);
    assert_eq!(budget.metrics().reserved_bytes, 0);
}

#[test]
fn queue_sql_owners_large_queue_repeated_replies_keep_order_and_original_release() {
    let (_sandbox, worker) = fixture("queue-sql-retained-owner", 2049);
    let stamp = rich_members_queue(&worker, 2049);
    let mut after = None;
    let mut expected = 1;
    let mut pages = 0;
    loop {
        let reply = call(&worker, Request::Members { stamp, after });
        assert_eq!(worker.page_metrics().used_slots, 1);
        assert_eq!(worker.page_metrics().row_capacity_bytes, 0);
        assert!(worker.page_metrics().external_payload_bytes > 0);
        let Response::Members(page) = reply.result().unwrap() else {
            panic!()
        };
        assert_eq!(page.stamp(), stamp);
        assert!(page.rows().len() <= 128);
        for row in page.rows() {
            assert_eq!(row.track(), track(expected));
            assert_eq!(row.ordinal(), (expected - 1) as u64);
            expected += 1;
        }
        after = page.next_after();
        // Polling never releases either the original reply lane or its slot.
        assert!(worker.poll_collection().is_none());
        assert_eq!(
            worker.try_collection(8, Request::State, Default::default()),
            Err(Admission::QueueFull)
        );
        let competing: Vec<_> = (0..3).map(|_| worker.budget.reserve().unwrap()).collect();
        assert!(matches!(
            worker.budget.reserve_external(),
            Err(PageError::BudgetExhausted)
        ));
        drop(competing);
        drop(reply);
        assert_eq!(worker.page_metrics().used_slots, 0);
        assert_eq!(worker.page_metrics().external_payload_bytes, 0);
        pages += 1;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(expected, 2050);
    assert_eq!(pages, 17);
    for _ in 0..3 {
        for request in [
            Request::Queues,
            Request::Playlists { after: None },
            Request::Summary(stamp.id),
        ] {
            let reply = call(&worker, request);
            assert!(reply.result().is_ok());
            assert_eq!(worker.page_metrics().used_slots, 1);
            assert_eq!(worker.page_metrics().row_capacity_bytes, 0);
            drop(reply);
            assert_eq!(worker.page_metrics().used_slots, 0);
        }
    }
    // An invalid stamp preserves the original failure and holds admission until
    // that failed result is actually released, exactly like a successful reply.
    let reply = call(
        &worker,
        Request::Members {
            stamp: CollectionStamp {
                revision: stamp.revision + 1,
                ..stamp
            },
            after: None,
        },
    );
    assert!(reply.result().is_err());
    assert_eq!(worker.page_metrics().used_slots, 1);
    assert_eq!(worker.page_metrics().row_capacity_bytes, 0);
    drop(reply);
    assert_eq!(worker.page_metrics().used_slots, 0);
    eprintln!(
        "QUEUE_SQL_OWNERS members=2049 pages={pages} repeated_catalog_replies=9 failed_stamp_replies=1 all_slots_released=true"
    );
    worker.shutdown().unwrap();
}
