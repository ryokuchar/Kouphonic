//! Generated membership controls and scoped allocation observations.
use super::*;

#[test]
fn queue_navigation_sparse_physical_pages_and_both_directions() {
    let root = Sandbox::new("queue-navigation-sparse");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 385).unwrap();
    let tracks: Vec<_> = (1..=385).map(track).collect();
    let original = snapshot(&db, SnapshotDestination::CreateQueue(name("音楽 🎵")), &tracks);
    // Keep distinct reasons for ineligibility: missing, no source and pruned.
    db.runtime_transaction(|tx| {
        tx.execute("UPDATE tracks SET missing=1 WHERE id BETWEEN 2 AND 128", [])?;
        tx.execute("DELETE FROM source_memberships WHERE track_id BETWEEN 130 AND 256", [])?;
        tx.execute("DELETE FROM source_memberships WHERE track_id BETWEEN 258 AND 384", [])?;
        database::sources::prune_unreferenced(tx)?;
        database::import::bump_revision(tx)?;
        Ok(())
    }).unwrap();
    let stamp = fresh(&db, original);
    assert!(db.membership_neighbor_step(original, None, Navigation::Next).is_err());
    assert!(db.membership_page(original, None).is_err());
    assert_eq!(ids(&db, stamp), [1, 129, 257, 385].map(track));
    for direction in [Navigation::Next, Navigation::Previous] {
        let mut after = None;
        let expected: Vec<_> = if direction == Navigation::Next {
            vec![1, 129, 257, 385]
        } else { vec![385, 257, 129, 1] };
        let mut found = Vec::new();
        for _ in 0..10 {
            let step = db.membership_neighbor_step(stamp, after, direction).unwrap();
            assert!(step.inspected <= 128);
            if let Some(member) = step.member {
                assert_eq!(step.next_after, None);
                found.push(member.track.get());
                after = Some(member.ordinal);
            } else if let Some(next) = step.next_after {
                assert_ne!(after, Some(next));
                after = Some(next);
            } else { break; }
        }
        assert_eq!(found, expected);
    }
    assert!(db.membership_neighbor_step(stamp, Some(u64::MAX), Navigation::Next).is_err());
    assert_eq!(live_count(&db, stamp), 4);
    // Reopening preserves snapshot order and the exact availability semantics.
    db.close().unwrap();
    let db = Database::open(root.paths.clone()).unwrap();
    assert_eq!(ids(&db, stamp), [1, 129, 257, 385].map(track));
    db.close().unwrap();
}

#[test]
fn queue_navigation_empty_exact_batch_and_warm_allocations() {
    let root = Sandbox::new("queue-navigation-measure");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 256).unwrap();
    let tracks: Vec<_> = (1..=256).map(track).collect();
    let stamp = snapshot(&db, SnapshotDestination::CreateQueue(name("Bounded")), &tracks);
    for missing in [false, true] {
        db.runtime_transaction(|tx| {
            tx.execute("UPDATE tracks SET missing=?1", [missing])?;
            Ok(())
        }).unwrap();
        // Warm both statement and connection-cache paths before observing.
        db.membership_page(stamp, None).unwrap();
        db.membership_neighbor_step(stamp, None, Navigation::Next).unwrap();
        for repeat in 0..5 {
            let (result, calls, bytes) = crate::performance_support::allocations(|| db.membership_page(stamp, None));
            let page = result.unwrap();
            assert_eq!(page.inspected, 128);
            assert_eq!(page.next_after, Some(127));
            assert_eq!(page.rows.len(), if missing { 0 } else { 128 });
            println!("queue_navigation page missing={missing} repeat={repeat} calls={calls} requested_bytes={bytes}");
            let (result, calls, bytes) = crate::performance_support::allocations(|| db.membership_neighbor_step(stamp, None, Navigation::Next));
            let step = result.unwrap();
            assert_eq!(step.inspected, 128);
            assert_eq!(step.member.map(|m| m.track), if missing { None } else { Some(track(1)) });
            assert_eq!(step.next_after, if missing { Some(127) } else { None });
            println!("queue_navigation neighbor missing={missing} repeat={repeat} calls={calls} requested_bytes={bytes}");
        }
        let last = db.membership_page(stamp, Some(127)).unwrap();
        assert_eq!(last.inspected, 128);
        assert_eq!(last.next_after, None);
        let empty = db.membership_page(stamp, Some(255)).unwrap();
        assert_eq!((empty.inspected, empty.next_after, empty.rows.len()), (0, None, 0));
    }
    db.close().unwrap();
}
