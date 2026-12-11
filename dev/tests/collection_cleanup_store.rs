//! Synthetic update/invalidation checks through the real SQL/VFS owner.
use super::*;

fn prune_all(db: &Database) {
    db.runtime_transaction(|tx| {
        tx.execute("DELETE FROM source_memberships", [])?;
        database::sources::prune_unreferenced(tx)?;
        database::import::bump_revision(tx)
    })
    .unwrap();
}

fn receipt(db: &Database, stamp: CollectionStamp) -> (u64, Option<u64>, Option<u64>, Option<u64>) {
    db.c().query_row("SELECT physical_count,live_count,count_library_revision,count_content_revision FROM collection_generations WHERE id=?1", [stamp.generation.get()], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap()
}

#[test]
fn collection_cleanup_current_count_survives_dead_reclamation_without_reviving_stale_receipt() {
    let root = Sandbox::new("cleanup-count-receipt");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 3).unwrap();
    let a = snapshot(
        &db,
        SnapshotDestination::CreatePlaylist(name("Current 音楽")),
        &[track(1), track(2), track(3)],
    );
    let b = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Stale")),
        &[track(1), track(2), track(3)],
    );
    prune_track(&db, track(1));
    let a_fresh = fresh(&db, a);
    let b_fresh = fresh(&db, b);
    assert_eq!(live_count(&db, a_fresh), 2);
    assert_eq!(db.membership_count(b_fresh).unwrap(), None);
    let before = receipt(&db, a_fresh);
    let state = db.collection_state().unwrap();
    let result = db.cleanup_stale_membership_chunk(None).unwrap();
    assert_eq!(
        (result.inspected, result.removed, result.next_after),
        (6, 2, None)
    );
    assert_eq!(receipt(&db, a_fresh), (2, before.1, before.2, before.3));
    assert_eq!(db.membership_count(a_fresh).unwrap(), Some(2));
    assert_eq!(receipt(&db, b_fresh), (2, None, None, None));
    assert_eq!(db.collection_state().unwrap(), state);
    assert_eq!(ids(&db, a_fresh), [track(2), track(3)]);
    assert!(db.membership_page(a, None).is_err());
    assert!(db.append_member(b, track(2)).is_err());
    db.close().unwrap();
    let db = Database::open(root.paths.clone()).unwrap();
    assert_eq!(db.membership_count(a_fresh).unwrap(), Some(2));
    assert_eq!(db.membership_count(b_fresh).unwrap(), None);
    db.close().unwrap();
}

#[test]
fn collection_cleanup_stale_physical_continuation_pins_and_rollback() {
    let root = Sandbox::new("cleanup-stale-bounds");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 130).unwrap();
    let tracks: Vec<_> = (1..=130).map(track).collect();
    let a = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Reclaim")),
        &tracks,
    );
    let b = snapshot(
        &db,
        SnapshotDestination::CreatePlaylist(name("Pinned")),
        &tracks,
    );
    let pin = db.pin_collection_generation(b).unwrap();
    prune_all(&db);
    let state = db.collection_state().unwrap();
    let before = receipt(&db, a);
    db.c().execute_batch("CREATE TEMP TRIGGER cleanup_counter_refusal BEFORE UPDATE OF physical_count ON collection_generations BEGIN SELECT RAISE(ABORT,'generated cleanup counter refusal'); END").unwrap();
    assert!(db.cleanup_stale_membership_chunk(None).is_err());
    assert_eq!(receipt(&db, a), before);
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM collection_members", [], |r| r
                .get::<_, u64>(0))
            .unwrap(),
        260
    );
    db.c()
        .execute_batch("DROP TRIGGER cleanup_counter_refusal")
        .unwrap();
    let first = db.cleanup_stale_membership_chunk(None).unwrap();
    assert_eq!((first.inspected, first.removed), (128, 64));
    assert_eq!(first.next_after, Some((track(64), b.generation)));
    let second = db.cleanup_stale_membership_chunk(first.next_after).unwrap();
    assert_eq!((second.inspected, second.removed), (128, 64));
    let last = db
        .cleanup_stale_membership_chunk(second.next_after)
        .unwrap();
    assert_eq!(
        (last.inspected, last.removed, last.next_after),
        (4, 2, None)
    );
    assert_eq!(receipt(&db, a).0, 0);
    assert_eq!(receipt(&db, b).0, 130);
    assert_eq!(db.cleanup_tombstone_chunk(None).unwrap().removed, 0);
    db.release_collection_generation(pin).unwrap();
    let first = db.cleanup_stale_membership_chunk(None).unwrap();
    assert_eq!((first.inspected, first.removed), (128, 128));
    let last = db.cleanup_stale_membership_chunk(first.next_after).unwrap();
    assert_eq!(
        (last.inspected, last.removed, last.next_after),
        (2, 2, None)
    );
    assert_eq!(db.collection_state().unwrap(), state);
    db.close().unwrap();
    Database::open(root.paths.clone()).unwrap().close().unwrap();
}

#[test]
fn collection_cleanup_tombstone_sparse_ranges_and_atomic_refusal() {
    let root = Sandbox::new("cleanup-tombstone-ranges");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 385).unwrap();
    let tracks: Vec<_> = (1..=385).map(track).collect();
    snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Reclaim")),
        &tracks,
    );
    let pinned = snapshot(
        &db,
        SnapshotDestination::CreatePlaylist(name("Retain")),
        &tracks[..128],
    );
    let pin = db.pin_collection_generation(pinned).unwrap();
    prune_all(&db);
    let mut after = None;
    loop {
        let step = db.cleanup_stale_membership_chunk(after).unwrap();
        after = step.next_after;
        if after.is_none() {
            break;
        }
    }
    let first = db.cleanup_tombstone_chunk(None).unwrap();
    assert_eq!(
        (first.inspected, first.removed, first.next_after),
        (128, 0, Some(track(128)))
    );
    db.c().execute_batch("CREATE TEMP TRIGGER cleanup_tombstone_refusal BEFORE DELETE ON retired_track_ids WHEN old.track_id=200 BEGIN SELECT RAISE(ABORT,'generated tombstone refusal'); END").unwrap();
    assert!(db.cleanup_tombstone_chunk(first.next_after).is_err());
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM retired_track_ids", [], |r| r
                .get::<_, u64>(0))
            .unwrap(),
        385
    );
    db.c()
        .execute_batch("DROP TRIGGER cleanup_tombstone_refusal")
        .unwrap();
    let second = db.cleanup_tombstone_chunk(first.next_after).unwrap();
    assert_eq!(
        (second.inspected, second.removed, second.next_after),
        (128, 128, Some(track(256)))
    );
    let third = db.cleanup_tombstone_chunk(second.next_after).unwrap();
    assert_eq!(
        (third.inspected, third.removed, third.next_after),
        (128, 128, Some(track(384)))
    );
    let last = db.cleanup_tombstone_chunk(third.next_after).unwrap();
    assert_eq!(
        (last.inspected, last.removed, last.next_after),
        (1, 1, None)
    );
    db.release_collection_generation(pin).unwrap();
    assert_eq!(
        db.cleanup_stale_membership_chunk(None).unwrap().removed,
        128
    );
    let last = db.cleanup_tombstone_chunk(None).unwrap();
    assert_eq!(
        (last.inspected, last.removed, last.next_after),
        (128, 128, None)
    );
    let empty = db.cleanup_tombstone_chunk(None).unwrap();
    assert_eq!(
        (empty.inspected, empty.removed, empty.next_after),
        (0, 0, None)
    );
    db.close().unwrap();
    Database::open(root.paths.clone()).unwrap().close().unwrap();
}

#[test]
fn collection_cleanup_scoped_work_and_allocation_measurement() {
    let root = Sandbox::new("cleanup-measurement");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 128).unwrap();
    let tracks: Vec<_> = (1..=128).map(track).collect();
    let stamp = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Measure")),
        &tracks,
    );
    prune_all(&db);
    let stamp = fresh(&db, stamp);
    assert_eq!(live_count(&db, stamp), 0);
    // Warm the same paths without mutating the fixture, then measure actual
    // successful reclamation. Counters cover the entire original transaction.
    let pin = db.pin_collection_generation(stamp).unwrap();
    db.cleanup_stale_membership_chunk(None).unwrap();
    db.cleanup_tombstone_chunk(None).unwrap();
    db.release_collection_generation(pin).unwrap();
    let steps = Arc::new(AtomicUsize::new(0));
    let observed = steps.clone();
    db.c().progress_handler(
        1,
        Some(move || {
            observed.fetch_add(1, Ordering::Relaxed);
            false
        }),
    );
    let (result, calls, bytes) =
        crate::performance_support::allocations(|| db.cleanup_stale_membership_chunk(None));
    db.c().progress_handler(0, None::<fn() -> bool>);
    let result = result.unwrap();
    assert_eq!(
        (result.inspected, result.removed, result.next_after),
        (128, 128, None)
    );
    println!(
        "collection_cleanup stale rows=128 vm_steps={} rust_calls={calls} rust_requested_bytes={bytes}",
        steps.load(Ordering::Relaxed)
    );
    steps.store(0, Ordering::Relaxed);
    let observed = steps.clone();
    db.c().progress_handler(
        1,
        Some(move || {
            observed.fetch_add(1, Ordering::Relaxed);
            false
        }),
    );
    let (result, calls, bytes) =
        crate::performance_support::allocations(|| db.cleanup_tombstone_chunk(None));
    db.c().progress_handler(0, None::<fn() -> bool>);
    let result = result.unwrap();
    assert_eq!(
        (result.inspected, result.removed, result.next_after),
        (128, 128, None)
    );
    println!(
        "collection_cleanup tombstone rows=128 vm_steps={} rust_calls={calls} rust_requested_bytes={bytes}",
        steps.load(Ordering::Relaxed)
    );
}

#[test]
fn collection_cleanup_retired_capture_keeps_generation_until_actual_row_reclaim() {
    let root = Sandbox::new("cleanup-capture-lifetime");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    let stamp = snapshot(
        &db,
        SnapshotDestination::CreatePlaylist(name("Captured")),
        &[track(1), track(2)],
    );
    let scope = db
        .playlist_open_scope(db.collection_state().unwrap().catalog_revision, false)
        .unwrap();
    let capture = db
        .playlist_open_single_capture_expected(scope, stamp)
        .unwrap();
    prune_all(&db);
    assert!(db.playlist_check_source(capture).is_err());
    let step = db.cleanup_stale_membership_chunk(None).unwrap();
    assert_eq!(
        (step.inspected, step.removed, step.next_after),
        (2, 0, None)
    );
    db.playlist_retire(capture).unwrap();
    assert_eq!(db.cleanup_stale_membership_chunk(None).unwrap().removed, 0);
    assert_eq!(db.cleanup_tombstone_chunk(None).unwrap().removed, 0);
    let (removed, pending) = db.cleanup_playlist_chunk(None).unwrap();
    assert_eq!((removed, pending), (1, false));
    assert_eq!(db.cleanup_stale_membership_chunk(None).unwrap().removed, 2);
    assert_eq!(db.cleanup_tombstone_chunk(None).unwrap().removed, 2);
    db.playlist_retire(scope).unwrap();
    db.cleanup_playlist_chunk(None).unwrap();
    db.close().unwrap();
    Database::open(root.paths.clone()).unwrap().close().unwrap();
}

#[test]
fn collection_cleanup_commit_refusal_preserves_original_receipts_and_retry() {
    let root = Sandbox::new("cleanup-commit-refusal");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    let stamp = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Atomic")),
        &[track(1), track(2)],
    );
    prune_all(&db);
    let stamp = fresh(&db, stamp);
    assert_eq!(live_count(&db, stamp), 0);
    let original = receipt(&db, stamp);
    let deny_commit = || {
        db.c()
            .authorizer(Some(|context: AuthContext<'_>| match context.action {
                AuthAction::Transaction {
                    operation: TransactionOperation::Unknown,
                } => Authorization::Deny,
                _ => Authorization::Allow,
            }));
    };
    deny_commit();
    assert!(db.cleanup_stale_membership_chunk(None).is_err());
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    assert!(db.c().is_autocommit());
    assert_eq!(receipt(&db, stamp), original);
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM collection_members", [], |r| r
                .get::<_, u64>(0))
            .unwrap(),
        2
    );
    assert_eq!(db.cleanup_stale_membership_chunk(None).unwrap().removed, 2);
    deny_commit();
    assert!(db.cleanup_tombstone_chunk(None).is_err());
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    assert!(db.c().is_autocommit());
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM retired_track_ids", [], |r| r
                .get::<_, u64>(0))
            .unwrap(),
        2
    );
    assert_eq!(db.cleanup_tombstone_chunk(None).unwrap().removed, 2);
    assert_eq!(db.membership_count(stamp).unwrap(), Some(0));
    db.close().unwrap();
    Database::open(root.paths.clone()).unwrap().close().unwrap();
}

#[test]
fn collection_cleanup_interleaved_count_and_rank_keep_revision_authority() {
    let root = Sandbox::new("cleanup-scan-authority");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 260).unwrap();
    let tracks: Vec<_> = (1..=260).map(track).collect();
    let old = snapshot(
        &db,
        SnapshotDestination::CreatePlaylist(name("Scanned")),
        &tracks,
    );
    db.runtime_transaction(|tx| {
        tx.execute("DELETE FROM source_memberships WHERE track_id<=128", [])?;
        database::sources::prune_unreferenced(tx)?;
        database::import::bump_revision(tx)
    })
    .unwrap();
    let stamp = fresh(&db, old);
    let mut scan = db.begin_membership_count(stamp).unwrap();
    let mut rank = db
        .begin_membership_rank(stamp, track(260))
        .unwrap()
        .unwrap();
    let step = db.step_membership_scan(&mut scan).unwrap();
    assert_eq!((step.inspected, step.count, step.complete), (128, 0, false));
    let cleanup = db.cleanup_stale_membership_chunk(None).unwrap();
    assert_eq!((cleanup.inspected, cleanup.removed), (128, 128));
    assert_eq!(cleanup.next_after, Some((track(128), stamp.generation)));
    let step = db.step_membership_scan(&mut scan).unwrap();
    assert_eq!(
        (step.inspected, step.count, step.complete),
        (128, 128, false)
    );
    let step = db.step_membership_scan(&mut scan).unwrap();
    assert_eq!((step.inspected, step.count, step.complete), (4, 132, true));
    while !db.step_membership_scan(&mut rank).unwrap().complete {}
    assert_eq!(rank.count, 131);
    assert_eq!(db.membership_count(stamp).unwrap(), Some(132));
    assert!(db.begin_membership_count(old).is_err());
    let mut superseded = db.begin_membership_count(stamp).unwrap();
    let current = db.remove_member(stamp, track(260)).unwrap();
    assert!(db.step_membership_scan(&mut superseded).is_err());
    assert_eq!(superseded.count, 0);
    assert!(!superseded.complete);
    assert_eq!(db.membership_count(current).unwrap(), Some(131));
    db.close().unwrap();
    Database::open(root.paths.clone()).unwrap().close().unwrap();
}
