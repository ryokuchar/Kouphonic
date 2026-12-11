//! Generated catalog ownership, exact snapshots and original SQL refresh.
use super::*;

#[test]
fn queue_sql_owners_repeated_snapshots_share_catalog_without_changing_authority() {
    let rows: Vec<_> = (1..=17)
        .map(|id| QueueRow {
            stamp: CollectionStamp {
                id: CollectionId::Queue(QueueId::new(id).unwrap()),
                generation: crate::collections::MembershipGeneration::new(id).unwrap(),
                revision: id as u64,
                library_revision: 23,
            },
            name: Arc::from(format!("Queue 日本 😀 {id}")),
            temporary: id == 17,
            count: Some(i64::MAX as u64 - id as u64),
            last_play_sequence: id as u64,
        })
        .collect();
    let member = CollectionMember {
        track: TrackId::new(99).unwrap(),
        ordinal: 1_000_000,
    };
    let mut original = QueuePresentation {
        selected: Some(QueueId::new(1).unwrap()),
        rows: rows.into(),
        current: Some(member),
        target: Some(TrackId::new(100).unwrap()),
        ..Default::default()
    };
    // Reference operation is the previous Vec<QueueRow> field's clone, using
    // identical rows. It is not a whole-application before/after measurement.
    let legacy = original.rows.to_vec();
    let (_, reference_calls, reference_bytes) = crate::performance_support::allocations(|| {
        for _ in 0..1000 {
            std::hint::black_box(legacy.clone());
        }
    });
    let (_, calls, bytes) = crate::performance_support::allocations(|| {
        for _ in 0..1000 {
            std::hint::black_box(original.clone());
        }
    });
    eprintln!(
        "QUEUE_SQL_OWNERS snapshots=1000 rows=17 reference_vec_calls={reference_calls} reference_vec_bytes={reference_bytes} shared_calls={calls} shared_bytes={bytes}"
    );
    assert_eq!((calls, bytes), (0, 0));
    assert_eq!(reference_calls, 1000);
    let old = original.clone();
    assert!(Arc::ptr_eq(&old.rows, &original.rows));
    Arc::make_mut(&mut original.rows)[0].count = Some(7);
    original.current = None;
    original.retained_current = Some(ConsumedQueueDisplay {
        stamp: original.rows[0].stamp,
        member,
    });
    assert!(!Arc::ptr_eq(&old.rows, &original.rows));
    assert_eq!(old.rows[0].count, Some(i64::MAX as u64 - 1));
    assert_eq!(original.rows[0].count, Some(7));
    assert_eq!(old.current, Some(member));
    assert_eq!(original.current, None);
    assert_eq!(original.display_current(), Some(member));
    assert_eq!(old.target, original.target);
    // A changed membership stamp cannot revive the retained consumed display.
    Arc::make_mut(&mut original.rows)[0].stamp.revision += 1;
    assert_eq!(original.display_current(), None);
    assert_eq!(old.display_current(), Some(member));
    assert_eq!(
        old.rows
            .iter()
            .map(|row| row.stamp.id.get())
            .collect::<Vec<_>>(),
        (1..=17).collect::<Vec<_>>()
    );
}

#[test]
fn queue_sql_owners_original_refresh_keeps_retained_snapshot_exact() {
    let mut h = Harness::new();
    let id = h.create("Original 日本 😀", Some(1));
    h.owner.publish();
    let old = h.app.snapshot().unwrap();
    let original_rows = old.queues.rows.clone();
    h.queue(QueueCommand::Rename {
        stamp: h.stamp(id),
        name: CollectionName::new("Replacement 日本 😀").unwrap(),
    });
    h.owner.publish();
    let new = h.app.snapshot().unwrap();
    assert_eq!(old.queues.rows[0].name.as_ref(), "Original 日本 😀");
    assert_eq!(new.queues.rows[0].name.as_ref(), "Replacement 日本 😀");
    assert!(Arc::ptr_eq(&original_rows, &old.queues.rows));
    assert!(!Arc::ptr_eq(&old.queues.rows, &new.queues.rows));
    assert_eq!(old.queues.rows[0].count, new.queues.rows[0].count);
    assert_eq!(old.queues.rows[0].stamp.id, new.queues.rows[0].stamp.id);
    // Rename changes catalog currency, preserving membership and its authority.
    assert_eq!(old.queues.rows[0].stamp, new.queues.rows[0].stamp);
    assert!(old.queues.catalog_revision < new.queues.catalog_revision);
    assert_eq!(old.queues.selected, new.queues.selected);
    assert_eq!(old.queues.current, new.queues.current);
    h.close();
}

#[test]
fn queue_sql_owners_real_count_completion_preserves_retained_unknown_snapshot() {
    let mut h = Harness::new();
    let id = h.create("Count completion 日本 😀", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    // A real independent library commit invalidates the cached membership count.
    let path = h._root.paths.root().join("count-currency.wav");
    wave(&path, 64);
    let request = h.owner.library.try_import(&path).unwrap();
    until(|| {
        while h.owner.library.try_result().is_some() {}
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.retired).then(|| {
            assert_eq!(p.committed, 1);
            assert_eq!(p.errors, 0);
        })
    });
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
    h.send(Command::Queue(QueueCommand::Select(id)));
    let waiting = until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, phase)| *phase == Phase::CatalogScan)
    });
    h.owner.publish();
    let old = h.app.snapshot().unwrap();
    let stamp = old.queues.rows[0].stamp;
    assert_eq!(old.queues.rows[0].count, None);
    assert_eq!(old.queues.selected, Some(id));
    assert!(Arc::ptr_eq(&old.queues.rows, &h.owner.view.queues.rows));
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), waiting.0);
    assert!(
        matches!(reply.result().unwrap(), S::ScanProgress { token, progress }
        if token.stamp() == stamp && token.rank_track().is_none() && progress.complete
            && progress.count == 2 && progress.inspected == 2)
    );
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    h.owner.publish();
    let new = h.app.snapshot().unwrap();
    assert_eq!(new.queues.rows[0].stamp, stamp);
    assert_eq!(new.queues.rows[0].count, Some(2));
    assert_eq!(old.queues.rows[0].count, None);
    assert!(!Arc::ptr_eq(&old.queues.rows, &new.queues.rows));
    assert!(Arc::ptr_eq(
        &old.queues.rows[0].name,
        &new.queues.rows[0].name
    ));
    assert_eq!(old.queues.selected, new.queues.selected);
    assert_eq!(old.queues.current, new.queues.current);
    assert_eq!(old.queues.target, new.queues.target);
    assert_eq!(
        old.queues.rows.iter().map(|r| r.stamp).collect::<Vec<_>>(),
        new.queues.rows.iter().map(|r| r.stamp).collect::<Vec<_>>()
    );
    h.settle();
    h.close();
}
