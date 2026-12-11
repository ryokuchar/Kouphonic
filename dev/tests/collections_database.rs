//! Isolated generated collection fixtures; no music, GUI, worker or audio runs.
#[path = "queue_navigation_store.rs"]
mod queue_navigation_store;
#[path = "collection_cleanup_store.rs"]
mod collection_cleanup_store;
use super::*;
use crate::{database, metadata::technical as tech, test_support::Sandbox};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

fn name(value: &str) -> CollectionName {
    CollectionName::new(value).unwrap()
}
fn track(value: i64) -> TrackId {
    TrackId::new(value).unwrap()
}
fn fresh(db: &Database, stamp: CollectionStamp) -> CollectionStamp {
    db.collection_summary(stamp.id).unwrap().stamp
}
fn ids(db: &Database, stamp: CollectionStamp) -> Vec<TrackId> {
    let mut after = None;
    let mut result = Vec::new();
    loop {
        let page = db.membership_page(stamp, after).unwrap();
        assert!(page.inspected <= 128);
        result.extend(page.rows.iter().map(|v| v.track));
        after = page.next_after;
        if after.is_none() {
            break;
        }
    }
    result
}
fn snapshot(
    db: &Database,
    destination: SnapshotDestination,
    tracks: &[TrackId],
) -> CollectionStamp {
    let draft = db.begin_membership_snapshot(destination).unwrap();
    for chunk in tracks.chunks(MAX_MEMBERSHIP_BATCH) {
        db.stage_membership_chunk(draft, chunk).unwrap();
    }
    db.seal_membership_snapshot(draft).unwrap();
    db.publish_membership_snapshot(draft).unwrap()
}
fn cursor(db: &Database, id: TrackId) -> QueueCursor {
    let key: Vec<u8> = db
        .c()
        .query_row("SELECT path_key FROM tracks WHERE id=?1", [id.get()], |r| {
            r.get(0)
        })
        .unwrap();
    let stream = tech::Stream {
        backend: tech::Backend::Symphonia,
        container: tech::Container::Wave,
        codec: tech::Codec::Pcm,
        profile: 0,
        stream_id: 0,
        stream_index: 0,
        stream_count: 1,
        default_audio_count: 0,
        sample_rate: 48_000,
        channel_mask: 3,
        native: tech::Native::Integer {
            signed: true,
            container_bits: 16,
            valid_bits: 16,
        },
        total_kind: tech::TotalKind::Declared,
        total_frames: Some(1_000_000_000),
        trim: tech::Trim::None,
        timebase_num: 1,
        timebase_den: 48_000,
        capability_revision: 5,
        spec_revision: 1,
    };
    let facts = tech::Facts {
        format_revision: tech::FORMAT_REVISION,
        object_key: key.clone(),
        file_bytes: 100,
        modified_ns: 7,
        stream,
    };
    let fingerprint = facts.stream.fingerprint().unwrap();
    db.runtime_transaction(|tx| {
        tx.execute("UPDATE tracks SET file_bytes=100,modified_ns=7,sample_rate=48000,channels=2,duration_frames=1000000000 WHERE id=?1",[id.get()])?;
        database::technical::replace(tx,id.get(),&facts)
    }).unwrap();
    QueueCursor {
        track: id,
        consumed_frames: 345_600_000,
        sample_rate: 48_000,
        channels: 2,
        total_frames: Some(1_000_000_000),
        object_key: key,
        file_bytes: 100,
        modified_ns: 7,
        stream_fingerprint: fingerprint,
    }
}
fn prune_track(db: &Database, id: TrackId) {
    db.runtime_transaction(|tx| {
        tx.execute(
            "DELETE FROM source_memberships WHERE track_id=?1",
            [id.get()],
        )?;
        database::sources::prune_unreferenced(tx)?;
        database::import::bump_revision(tx)?;
        Ok(())
    })
    .unwrap();
}
fn live_count(db: &Database, stamp: CollectionStamp) -> u64 {
    let mut scan = db.begin_membership_count(stamp).unwrap();
    loop {
        let step = db.step_membership_scan(&mut scan).unwrap();
        assert!(step.inspected <= 128);
        if step.complete {
            return step.count;
        }
    }
}

#[test]
fn playlist_storage_stage_measurement_and_counter_rollback() {
    let root = Sandbox::new("playlist-storage-stage");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 260).unwrap();
    let base = db.create_playlist(name("測定 🎵")).unwrap();
    let draft = db.begin_membership_snapshot(SnapshotDestination::Replace(base)).unwrap();
    let tracks: Vec<_> = (1..=128).map(track).collect();
    let steps = Arc::new(AtomicUsize::new(0));
    let observed = steps.clone();
    db.c().progress_handler(1, Some(move || {
        observed.fetch_add(1, Ordering::Relaxed);
        false
    }));
    let (result, calls, bytes) = crate::performance_support::allocations(|| db.stage_membership_chunk(draft, &tracks));
    db.c().progress_handler(0, None::<fn() -> bool>);
    assert_eq!(result.unwrap(), 128);
    println!("playlist_storage stage cold rows=128 vm_steps={} rust_calls={calls} rust_requested_bytes={bytes}", steps.load(Ordering::Relaxed));
    // A warm duplicate chunk must preserve ordinals and counters.
    steps.store(0, Ordering::Relaxed);
    let observed = steps.clone();
    db.c().progress_handler(1, Some(move || {
        observed.fetch_add(1, Ordering::Relaxed);
        false
    }));
    let (result, calls, bytes) = crate::performance_support::allocations(|| db.stage_membership_chunk(draft, &tracks));
    db.c().progress_handler(0, None::<fn() -> bool>);
    assert_eq!(result.unwrap(), 128);
    println!("playlist_storage stage duplicate rows=128 vm_steps={} rust_calls={calls} rust_requested_bytes={bytes}", steps.load(Ordering::Relaxed));
    let receipt = || db.c().query_row("SELECT physical_count,next_ordinal,live_count,count_library_revision,count_content_revision FROM collection_generations WHERE id=?1", [draft.0.get()], |r| Ok((r.get::<_, i64>(0)?,r.get::<_, i64>(1)?,r.get::<_, i64>(2)?,r.get::<_, i64>(3)?,r.get::<_, i64>(4)?))).unwrap();
    let before = receipt();
    db.c().execute_batch("CREATE TEMP TRIGGER stage_counter_failure BEFORE UPDATE OF live_count ON collection_generations BEGIN SELECT RAISE(ABORT,'generated final counter failure'); END").unwrap();
    assert!(db.stage_membership_chunk(draft, &[track(129),track(130)]).is_err());
    assert_eq!(receipt(), before);
    assert_eq!(db.c().query_row("SELECT count(*) FROM collection_members WHERE generation=?1", [draft.0.get()], |r| r.get::<_,i64>(0)).unwrap(),128);
    db.c().execute_batch("DROP TRIGGER temp.stage_counter_failure").unwrap();
    // Availability is still checked for a duplicate; one missing tail must
    // roll back the earlier new member and all counters.
    assert!(db.stage_membership_chunk(draft, &[track(129),track(999)]).is_err());
    assert_eq!(receipt(),before);
    assert_eq!(db.stage_membership_chunk(draft, &[track(129),track(1),track(130),track(129)]).unwrap(),130);
    db.seal_membership_snapshot(draft).unwrap();
    let published = db.publish_membership_snapshot(draft).unwrap();
    assert_eq!(ids(&db,published),(1..=130).map(track).collect::<Vec<_>>());
    assert_eq!(db.membership_count(published).unwrap(),Some(130));
    db.close().unwrap();
    let db = Database::open(root.paths.clone()).unwrap();
    assert_eq!(ids(&db,published),(1..=130).map(track).collect::<Vec<_>>());
    db.close().unwrap();
}

#[test]
fn playlist_storage_stage_ordinal_boundary_duplicate_and_failure() {
    let root = Sandbox::new("playlist-storage-ordinal");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 3).unwrap();
    let draft = db.begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Boundary"))).unwrap();
    db.stage_membership_chunk(draft, &[track(1)]).unwrap();
    db.c().execute("UPDATE collection_generations SET next_ordinal=?2 WHERE id=?1",params![draft.0.get(),i64::MAX-1]).unwrap();
    assert_eq!(db.stage_membership_chunk(draft, &[track(1),track(2),track(2)]).unwrap(),2);
    assert_eq!(db.c().query_row("SELECT ordinal FROM collection_members WHERE generation=?1 AND track_id=2",[draft.0.get()],|r|r.get::<_,i64>(0)).unwrap(),i64::MAX-1);
    assert_eq!(db.stage_membership_chunk(draft, &[track(2)]).unwrap(),2);
    assert!(db.stage_membership_chunk(draft, &[track(1),track(3)]).is_err());
    assert_eq!(db.c().query_row("SELECT physical_count,next_ordinal FROM collection_generations WHERE id=?1",[draft.0.get()],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).unwrap(),(2,i64::MAX));
    db.discard_membership_snapshot(draft).unwrap();
    db.close().unwrap();
}

#[test]
fn playlist_storage_shared_group_order_roundtrip_and_ties() {
    use database::collection_order::{self, OrderStore};
    // Exercise the other caller of the shared indexed helper without the
    // broader group's unrelated selected-metadata fixture prerequisites.
    for shuffled in [false,true] {
        let root = Sandbox::new("playlist-storage-shared-group");
        let db = Database::open(root.paths.clone()).unwrap();
        database::tests::seed(&db,260).unwrap();
        db.group_scratch_init().unwrap();
        db.runtime_transaction(|tx| {
            tx.execute("INSERT INTO temp.bulk_group_sets(kind,state) VALUES(1,2)",[])?;
            for ordinal in 0..260 {
                assert_eq!(collection_order::insert_first(tx,OrderStore::Group,1,ordinal+1,ordinal as u64)?,1);
            }
            assert_eq!(collection_order::insert_first(tx,OrderStore::Group,1,1,260)?,0);
            Ok(())
        }).unwrap();
        if shuffled {
            let mut after = -1;
            let mut rng = 123;
            loop {
                let (next,state,inspected) = db.runtime_transaction(|tx| collection_order::shuffle(tx,OrderStore::Group,1,after,rng)).unwrap();
                assert!(inspected<=128);
                after=next;
                rng=state;
                if inspected<128 {break;}
            }
            // Stable ordinal ties must traverse the exact 128-row boundaries.
            db.c().execute("UPDATE temp.bulk_group_order SET random_key=zeroblob(16)",[]).unwrap();
        }
        let draft = db.begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Shared helper"))).unwrap();
        let mut cursor = Database::group_order_cursor();
        for expected in [128,128,4,0] {
            let (next,inspected) = db.runtime_transaction(|tx| collection_order::feed(tx,OrderStore::Group,1,draft,shuffled,&cursor)).unwrap();
            assert_eq!(inspected,expected);
            if inspected==0 {assert_eq!((next.after,&next.key),(cursor.after,&cursor.key));}
            cursor=next;
        }
        db.seal_membership_snapshot(draft).unwrap();
        let published=db.publish_membership_snapshot(draft).unwrap();
        assert_eq!(ids(&db,published),(1..=260).map(track).collect::<Vec<_>>());
        db.close().unwrap();
    }
}

#[test]
fn fresh_reopen_and_old_format_refusal_preserve_bytes() {
    let root = Sandbox::new("collections-reopen");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 3).unwrap();
    let queue = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("音楽")),
        &[track(2), track(1)],
    );
    let checkpoint = cursor(&db, track(2));
    db.checkpoint_queue(queue, Some(&checkpoint)).unwrap();
    db.select_queue(db.collection_state().unwrap(), queue, None)
        .unwrap();
    db.record_queue_playing(queue).unwrap();
    let state = db.collection_state().unwrap();
    db.close().unwrap();
    let db = Database::open(root.paths.clone()).unwrap();
    assert_eq!(db.collection_state().unwrap(), state);
    assert_eq!(db.queue_cursor(queue).unwrap(), Some(checkpoint));
    assert_eq!(ids(&db, queue), vec![track(2), track(1)]);
    db.c().pragma_update(None, "user_version", 8).unwrap();
    db.close().unwrap();
    let before = fs::read(root.paths.database_path()).unwrap();
    assert!(matches!(
        Database::open(root.paths.clone()),
        Err(LibraryError::InvalidSchema)
    ));
    assert_eq!(fs::read(root.paths.database_path()).unwrap(), before);
}

#[test]
fn queue_limit_temporary_name_and_nonappendable_invariants() {
    let root = Sandbox::new("collections-cap");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    for _ in 0..16 {
        db.create_user_queue(name("Same name")).unwrap();
    }
    assert_eq!(db.collection_state().unwrap().selected_queue, None);
    let generations: i64 = db
        .c()
        .query_row("SELECT count(*) FROM collection_generations", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(db.create_user_queue(name("Seventeenth")).is_err());
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM collection_generations", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        generations
    );
    let temporary = snapshot(&db, SnapshotDestination::ReplaceTemporary, &[track(1)]);
    assert_eq!(db.queue_catalog().unwrap().len(), 17);
    assert!(db.append_member(temporary, track(2)).is_err());
    assert!(db.rename_collection(temporary, name("Renamed")).is_err());
    assert!(
        db.begin_membership_snapshot(SnapshotDestination::Replace(temporary))
            .is_err()
    );
    assert_eq!(
        db.collection_summary(temporary.id).unwrap().name.as_str(),
        TEMPORARY_QUEUE_NAME
    );
    let replacement = snapshot(&db, SnapshotDestination::ReplaceTemporary, &[track(2)]);
    assert_ne!(temporary.id, replacement.id);
    assert!(db.collection_summary(temporary.id).is_err());
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM collections WHERE kind=0", [], |r| r
                .get::<_, i64>(
                0
            ))
            .unwrap(),
        1
    );
}

#[test]
fn first_occurrence_order_noop_revisions_and_high_water_survive_gaps() {
    let root = Sandbox::new("collections-order");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 5).unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Order")))
        .unwrap();
    db.stage_membership_chunk(draft, &[track(3), track(1), track(3)])
        .unwrap();
    db.stage_membership_chunk(draft, &[track(2), track(1)])
        .unwrap();
    db.seal_membership_snapshot(draft).unwrap();
    let stamp = db.publish_membership_snapshot(draft).unwrap();
    assert_eq!(ids(&db, stamp), vec![track(3), track(1), track(2)]);
    assert_eq!(db.append_member(stamp, track(1)).unwrap(), stamp);
    assert_eq!(db.remove_member(stamp, track(5)).unwrap(), stamp);
    let removed = db.remove_member(stamp, track(1)).unwrap();
    assert!(db.membership_page(stamp, None).is_err());
    let appended = db.append_member(removed, track(4)).unwrap();
    assert_eq!(db.membership_ordinal(appended, track(4)).unwrap(), Some(3));
    assert_eq!(db.membership_count(appended).unwrap(), Some(3));
    assert_eq!(db.revision().unwrap(), stamp.library_revision);
}

#[test]
fn playlist_removal_and_delete_leave_queue_snapshots_and_library_untouched() {
    let root = Sandbox::new("collections-snapshots");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 3).unwrap();
    let list = snapshot(
        &db,
        SnapshotDestination::CreatePlaylist(name("List")),
        &[track(3), track(2)],
    );
    let queue = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Snapshot")),
        &ids(&db, list),
    );
    let library = db.revision().unwrap();
    let list = db.remove_member(list, track(3)).unwrap();
    db.delete_collection(list, db.collection_state().unwrap())
        .unwrap();
    assert_eq!(ids(&db, queue), vec![track(3), track(2)]);
    assert!(available(db.c(), track(3)).unwrap());
    assert_eq!(db.revision().unwrap(), library);
}

#[test]
fn batch_failure_rolls_back_and_stale_base_invalidates_every_build_boundary() {
    let root = Sandbox::new("collections-rollback");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 3).unwrap();
    let base = db.create_playlist(name("Existing")).unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::Replace(base))
        .unwrap();
    assert!(
        db.stage_membership_chunk(draft, &[track(1), track(99)])
            .is_err()
    );
    assert_eq!(
        db.c()
            .query_row(
                "SELECT physical_count FROM collection_generations WHERE id=?1",
                [draft.0.get()],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    db.stage_membership_chunk(draft, &[track(1)]).unwrap();
    let newbase = db.append_member(base, track(2)).unwrap();
    assert!(db.stage_membership_chunk(draft, &[track(3)]).is_err());
    assert!(db.seal_membership_snapshot(draft).is_err());
    db.discard_membership_snapshot(draft).unwrap();
    assert_eq!(ids(&db, newbase), vec![track(2)]);
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::Replace(newbase))
        .unwrap();
    db.stage_membership_chunk(draft, &[track(1)]).unwrap();
    db.seal_membership_snapshot(draft).unwrap();
    db.append_member(newbase, track(3)).unwrap();
    assert!(db.publish_membership_snapshot(draft).is_err());
    assert!(matches!(
        db.membership_snapshot_outcome(draft).unwrap(),
        SnapshotOutcome::Sealed
    ));
}

#[test]
fn commit_refusal_rolls_back_head_and_create_without_visible_partial_objects() {
    let root = Sandbox::new("collections-commit-refusal");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Atomic")))
        .unwrap();
    db.stage_membership_chunk(draft, &[track(1), track(2)])
        .unwrap();
    db.seal_membership_snapshot(draft).unwrap();
    db.c()
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Transaction {
                operation: TransactionOperation::Unknown,
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }));
    assert!(db.publish_membership_snapshot(draft).is_err());
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    assert_eq!(db.playlist_count().unwrap(), 0);
    assert_eq!(
        db.membership_snapshot_outcome(draft).unwrap(),
        SnapshotOutcome::Sealed
    );
    assert_eq!(
        db.discard_membership_snapshot(draft).unwrap(),
        SnapshotOutcome::Retired(None)
    );
    assert_eq!(db.playlist_count().unwrap(), 0);
}

#[test]
fn cancellation_before_and_after_publication_has_indexed_distinct_outcomes() {
    let root = Sandbox::new("collections-cancel");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Cancelled")))
        .unwrap();
    db.stage_membership_chunk(draft, &[track(1)]).unwrap();
    assert_eq!(
        db.discard_membership_snapshot(draft).unwrap(),
        SnapshotOutcome::Retired(None)
    );
    assert!(db.publish_membership_snapshot(draft).is_err());
    assert_eq!(db.playlist_count().unwrap(), 0);
    let committed = db
        .begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Committed")))
        .unwrap();
    db.stage_membership_chunk(committed, &[track(2)]).unwrap();
    db.seal_membership_snapshot(committed).unwrap();
    let stamp = db.publish_membership_snapshot(committed).unwrap();
    assert_eq!(
        db.discard_membership_snapshot(committed).unwrap(),
        SnapshotOutcome::Published(stamp.id)
    );
    assert!(db.publish_membership_snapshot(committed).is_err());
    assert_eq!(db.playlist_count().unwrap(), 1);
}

#[test]
fn pinned_generations_allow_small_mutations_but_defer_reclamation_with_backpressure() {
    let root = Sandbox::new("collections-pins");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    let mut current = db.create_playlist(name("Pinned")).unwrap();
    let pin = db.pin_collection_generation(current).unwrap();
    current = db.append_member(current, track(1)).unwrap();
    let mut held = vec![pin];
    for _ in 0..8 {
        current = snapshot(&db, SnapshotDestination::Replace(current), &[track(2)]);
        held.push(db.pin_collection_generation(current).unwrap());
    }
    assert!(
        db.begin_membership_snapshot(SnapshotDestination::Replace(current))
            .is_err()
    );
    assert_eq!(db.cleanup_collection_chunk().unwrap().removed_members, 0);
    assert!(!db.cleanup_collection_chunk().unwrap().removed_generation);
    for pin in held {
        db.release_collection_generation(pin).unwrap();
    }
    let cleanup = db.cleanup_collection_chunk().unwrap();
    assert!(cleanup.removed_generation);
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::Replace(current))
        .unwrap();
    db.discard_membership_snapshot(draft).unwrap();
}

#[test]
fn source_loss_repairs_all_cursors_but_retains_selected_queue_and_tombstone_evidence() {
    let root = Sandbox::new("collections-loss");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 3).unwrap();
    let saved = cursor(&db, track(1));
    let q1 = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Active")),
        &[track(1), track(2)],
    );
    let q2 = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Inactive")),
        &[track(1), track(3)],
    );
    db.checkpoint_queue(q1, Some(&saved)).unwrap();
    db.checkpoint_queue(q2, Some(&saved)).unwrap();
    db.select_queue(db.collection_state().unwrap(), q1, None)
        .unwrap();
    let pin = db.pin_collection_generation(q2).unwrap();
    prune_track(&db, track(1));
    let q1 = fresh(&db, q1);
    let q2 = fresh(&db, q2);
    assert_eq!(
        db.collection_state().unwrap().selected_queue,
        match q1.id {
            CollectionId::Queue(id) => Some(id),
            _ => unreachable!(),
        }
    );
    assert!(db.queue_cursor(q1).unwrap().is_none());
    assert!(db.queue_cursor(q2).unwrap().is_none());
    assert_eq!(ids(&db, q1), vec![track(2)]);
    assert_eq!(ids(&db, q2), vec![track(3)]);
    assert_eq!(db.membership_count(q1).unwrap(), None);
    assert_eq!(live_count(&db, q1), 1);
    assert_eq!(
        db.c()
            .query_row(
                "SELECT count(*) FROM retired_track_ids WHERE track_id=1",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    db.validate_collections().unwrap();
    let cleaned = db.cleanup_stale_membership_chunk(None).unwrap();
    assert_eq!(cleaned.removed, 1);
    assert_eq!(db.cleanup_tombstone_chunk(None).unwrap().removed, 0);
    db.release_collection_generation(pin).unwrap();
    assert_eq!(db.cleanup_stale_membership_chunk(None).unwrap().removed, 1);
    assert_eq!(db.cleanup_tombstone_chunk(None).unwrap().removed, 1);
    db.close().unwrap();
    Database::open(root.paths.clone()).unwrap().close().unwrap();
}

#[test]
fn dead_reference_without_tombstone_is_refused_unchanged_and_reimport_cannot_revive() {
    let root = Sandbox::new("collections-dead-admission");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    let list = snapshot(
        &db,
        SnapshotDestination::CreatePlaylist(name("Old ID")),
        &[track(1)],
    );
    prune_track(&db, track(1));
    db.c().execute("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key) VALUES(x'7265616464',x'7265616464','','','','','')",[]).unwrap();
    assert!(db.c().last_insert_rowid() > 2);
    assert!(ids(&db, fresh(&db, list)).is_empty());
    db.c().execute("DELETE FROM retired_track_ids", []).unwrap();
    db.close().unwrap();
    let before = fs::read(root.paths.database_path()).unwrap();
    assert!(matches!(
        Database::open(root.paths.clone()),
        Err(LibraryError::InvalidSchema)
    ));
    assert_eq!(fs::read(root.paths.database_path()).unwrap(), before);
}

#[test]
fn dead_prefix_pages_neighbors_counts_and_rank_yield_physical_continuations() {
    let root = Sandbox::new("collections-dead-prefix");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 300).unwrap();
    let tracks: Vec<_> = (1..=300).map(track).collect();
    let list = snapshot(
        &db,
        SnapshotDestination::CreatePlaylist(name("Sparse")),
        &tracks,
    );
    db.runtime_transaction(|tx| {
        tx.execute("DELETE FROM source_memberships WHERE track_id<=260", [])?;
        database::sources::prune_unreferenced(tx)?;
        database::import::bump_revision(tx)?;
        Ok(())
    })
    .unwrap();
    let list = fresh(&db, list);
    let first = db.membership_page(list, None).unwrap();
    assert_eq!(first.inspected, 128);
    assert!(first.rows.is_empty());
    assert_eq!(first.next_after, Some(127));
    let step = db
        .membership_neighbor_step(list, None, Navigation::Next)
        .unwrap();
    assert!(step.member.is_none());
    assert_eq!(step.next_after, Some(127));
    let step = db
        .membership_neighbor_step(list, step.next_after, Navigation::Next)
        .unwrap();
    assert!(step.member.is_none());
    assert_eq!(step.next_after, Some(255));
    let step = db
        .membership_neighbor_step(list, step.next_after, Navigation::Next)
        .unwrap();
    assert_eq!(step.member.unwrap().track, track(261));
    assert_eq!(live_count(&db, list), 40);
    assert_eq!(db.membership_count(list).unwrap(), Some(40));
    let mut rank = db.begin_membership_rank(list, track(290)).unwrap().unwrap();
    let mut steps = 0;
    loop {
        let p = db.step_membership_scan(&mut rank).unwrap();
        steps += 1;
        if p.complete {
            assert_eq!(p.count, 29);
            break;
        }
    }
    assert_eq!(steps, 3);
}

#[test]
fn source_loss_after_seal_invalidates_publication_and_stale_scan() {
    let root = Sandbox::new("collections-source-stale");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    let queue = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Base")),
        &[track(1), track(2)],
    );
    let mut count = db.begin_membership_count(queue).unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::Replace(queue))
        .unwrap();
    db.stage_membership_chunk(draft, &[track(1)]).unwrap();
    db.seal_membership_snapshot(draft).unwrap();
    prune_track(&db, track(1));
    assert!(db.publish_membership_snapshot(draft).is_err());
    assert!(db.step_membership_scan(&mut count).is_err());
    assert_eq!(ids(&db, fresh(&db, queue)), vec![track(2)]);
}

#[test]
fn mru_selection_active_deletion_and_temp_switch_are_atomic_metadata() {
    let root = Sandbox::new("collections-mru");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    let first = db.create_user_queue(name("First empty")).unwrap();
    let second = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Second")),
        &[track(1)],
    );
    db.select_queue(db.collection_state().unwrap(), second, None)
        .unwrap();
    db.record_queue_playing(second).unwrap();
    db.select_queue(db.collection_state().unwrap(), first, None)
        .unwrap();
    db.record_queue_playing(first).unwrap();
    assert_eq!(db.queue_catalog().unwrap()[0].stamp.id, first.id);
    db.select_queue(db.collection_state().unwrap(), second, None)
        .unwrap();
    let fallback = db
        .delete_collection(second, db.collection_state().unwrap())
        .unwrap();
    assert_eq!(
        fallback,
        match first.id {
            CollectionId::Queue(id) => Some(id),
            _ => unreachable!(),
        }
    );
    assert_eq!(db.membership_count(first).unwrap(), Some(0));
    let temp = snapshot(&db, SnapshotDestination::ReplaceTemporary, &[track(2)]);
    let pin = db.pin_collection_generation(temp).unwrap();
    db.select_queue(db.collection_state().unwrap(), first, None)
        .unwrap();
    assert!(db.collection_summary(temp.id).is_err());
    assert_eq!(
        db.c()
            .query_row(
                "SELECT physical_count FROM collection_generations WHERE id=?1",
                [temp.generation.get()],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    db.release_collection_generation(pin).unwrap();
}

#[test]
fn interrupted_draft_reopen_abandons_metadata_then_reclaims_in_chunks() {
    let root = Sandbox::new("collections-abandon");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 300).unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Unpublished")))
        .unwrap();
    let tracks: Vec<_> = (1..=300).map(track).collect();
    for chunk in tracks.chunks(128) {
        db.stage_membership_chunk(draft, chunk).unwrap();
    }
    db.close().unwrap();
    let db = Database::open(root.paths.clone()).unwrap();
    assert_eq!(db.playlist_count().unwrap(), 0);
    assert_eq!(db.abandon_membership_draft().unwrap(), 1);
    let a = db.cleanup_collection_chunk().unwrap();
    assert_eq!(a.removed_members, 128);
    assert!(!a.removed_generation);
    let b = db.cleanup_collection_chunk().unwrap();
    assert_eq!(b.removed_members, 128);
    assert!(!b.removed_generation);
    let c = db.cleanup_collection_chunk().unwrap();
    assert_eq!(c.removed_members, 44);
    assert!(c.removed_generation);
    assert_eq!(
        db.membership_snapshot_outcome(draft).unwrap(),
        SnapshotOutcome::NotRetained
    );
}

fn publication_steps(size: i64) -> usize {
    let root = Sandbox::new("collections-publication-vm");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, size as usize).unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Bounded publish")))
        .unwrap();
    let tracks: Vec<_> = (1..=size).map(track).collect();
    for chunk in tracks.chunks(128) {
        db.stage_membership_chunk(draft, chunk).unwrap();
    }
    db.seal_membership_snapshot(draft).unwrap();
    let steps = Arc::new(AtomicUsize::new(0));
    let counter = steps.clone();
    db.c().progress_handler(
        1,
        Some(move || {
            counter.fetch_add(1, Ordering::Relaxed);
            false
        }),
    );
    db.c()
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Read {
                table_name: "collection_members",
                ..
            }
            | AuthAction::Insert {
                table_name: "collection_members",
            }
            | AuthAction::Delete {
                table_name: "collection_members",
            }
            | AuthAction::Update {
                table_name: "collection_members",
                ..
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }));
    db.publish_membership_snapshot(draft).unwrap();
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    db.c().progress_handler(0, None::<fn() -> bool>);
    steps.load(Ordering::Relaxed)
}
#[test]
fn final_publication_never_reads_or_merges_members_and_vm_work_is_size_independent() {
    let small = publication_steps(1);
    let large = publication_steps(4096);
    eprintln!("Collection publication VM steps: one={small}, 4096={large}");
    assert!(large <= small + 100, "small={small}, large={large}");
    assert!(large < 2000, "publication VM steps={large}");
}

#[test]
fn queue_snapshot_append_rebinds_cursor_and_small_checkpoint_keeps_content_stamps() {
    let root = Sandbox::new("collections-cursor-rebind");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 3).unwrap();
    let saved = cursor(&db, track(1));
    let queue = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Append")),
        &[track(1)],
    );
    let library = db.revision().unwrap();
    let catalog = db.collection_state().unwrap().catalog_revision;
    db.checkpoint_queue(queue, Some(&saved)).unwrap();
    assert_eq!(db.collection_state().unwrap().catalog_revision, catalog);
    assert_eq!(db.revision().unwrap(), library);
    assert_eq!(fresh(&db, queue), queue);
    let appended = db.append_member(queue, track(2)).unwrap();
    assert_eq!(db.queue_cursor(appended).unwrap(), Some(saved.clone()));
    let rebuilt = snapshot(
        &db,
        SnapshotDestination::Replace(appended),
        &[track(1), track(2), track(3)],
    );
    assert_ne!(rebuilt.generation, appended.generation);
    assert_eq!(db.queue_cursor(rebuilt).unwrap(), Some(saved));
    db.close().unwrap();
    Database::open(root.paths.clone()).unwrap().close().unwrap();
}

#[test]
fn quota_failure_and_cleanup_refusal_preserve_visible_head_and_physical_receipts() {
    let root = Sandbox::new("collections-quota");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 3000).unwrap();
    let visible = snapshot(
        &db,
        SnapshotDestination::CreatePlaylist(name("Preserved")),
        &[track(1)],
    );
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::Replace(visible))
        .unwrap();
    let pages: i64 = db
        .c()
        .pragma_query_value(None, "page_count", |r| r.get(0))
        .unwrap();
    db.c().pragma_update(None, "max_page_count", pages).unwrap();
    let tracks: Vec<_> = (1..=3000).map(track).collect();
    let mut failed = false;
    for chunk in tracks.chunks(128) {
        let before: i64 = db
            .c()
            .query_row(
                "SELECT physical_count FROM collection_generations WHERE id=?1",
                [draft.0.get()],
                |r| r.get(0),
            )
            .unwrap();
        if let Err(error) = db.stage_membership_chunk(draft, chunk) {
            assert!(
                matches!(error,LibraryError::Sql(rusqlite::Error::SqliteFailure(code,_)) if code.code==rusqlite::ErrorCode::DiskFull)
            );
            assert_eq!(
                db.c()
                    .query_row(
                        "SELECT physical_count FROM collection_generations WHERE id=?1",
                        [draft.0.get()],
                        |r| r.get::<_, i64>(0)
                    )
                    .unwrap(),
                before
            );
            failed = true;
            break;
        }
    }
    assert!(failed);
    assert_eq!(ids(&db, visible), vec![track(1)]);
    db.c()
        .pragma_update(
            None,
            "max_page_count",
            super::super::MAX_STARTUP_DATABASE_PAGES,
        )
        .unwrap();
    db.discard_membership_snapshot(draft).unwrap();
    let before: i64 = db
        .c()
        .query_row(
            "SELECT physical_count FROM collection_generations WHERE id=?1",
            [draft.0.get()],
            |r| r.get(0),
        )
        .unwrap();
    assert!(before > 0);
    db.c()
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Delete {
                table_name: "collection_members",
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }));
    assert!(db.cleanup_collection_chunk().is_err());
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    assert_eq!(
        db.c()
            .query_row(
                "SELECT physical_count FROM collection_generations WHERE id=?1",
                [draft.0.get()],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        before
    );
    assert_eq!(ids(&db, visible), vec![track(1)]);
    assert!(db.cleanup_collection_chunk().unwrap().removed_members <= 128);
}

#[test]
fn pruning_failure_rolls_back_tombstone_cursor_and_source_membership_together() {
    let root = Sandbox::new("collections-prune-rollback");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    let saved = cursor(&db, track(1));
    let queue = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Safe")),
        &[track(1), track(2)],
    );
    db.checkpoint_queue(queue, Some(&saved)).unwrap();
    let state = db.collection_state().unwrap();
    db.c()
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Delete {
                table_name: "tracks",
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }));
    assert!(
        db.runtime_transaction(|tx| {
            tx.execute("DELETE FROM source_memberships WHERE track_id=1", [])?;
            database::sources::prune_unreferenced(tx)?;
            Ok(())
        })
        .is_err()
    );
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    assert_eq!(db.collection_state().unwrap(), state);
    assert_eq!(db.queue_cursor(queue).unwrap(), Some(saved));
    assert!(available(db.c(), track(1)).unwrap());
    assert_eq!(
        db.c()
            .query_row("SELECT count(*) FROM retired_track_ids", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn actual_source_removal_and_import_finalize_share_transactional_cursor_repair() {
    use crate::worker::{SourceId, SourceKind};
    use std::sync::atomic::AtomicBool;
    for import_finalize in [false, true] {
        let root = Sandbox::new("collections-prune-routes");
        let db = Database::open(root.paths.clone()).unwrap();
        database::tests::seed(&db, 2).unwrap();
        let saved = cursor(&db, track(1));
        let queue = snapshot(
            &db,
            SnapshotDestination::CreateQueue(name("Both routes")),
            &[track(1), track(2)],
        );
        db.checkpoint_queue(queue, Some(&saved)).unwrap();
        db.select_queue(db.collection_state().unwrap(), queue, None)
            .unwrap();
        if import_finalize {
            let path: Vec<u8> = r"D:\Synthetic"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            let scan = db.begin_source(SourceKind::Folder, b"seed", &path).unwrap();
            db.complete_root(scan).unwrap();
            db.mark_missing_ids(scan, &[1], &AtomicBool::new(false))
                .unwrap();
            db.finalize_source(scan, &AtomicBool::new(false)).unwrap();
        } else {
            db.remove_source(SourceId::new(1).unwrap(), Some(track(1)))
                .unwrap();
        }
        let queue = fresh(&db, queue);
        assert!(db.queue_cursor(queue).unwrap().is_none());
        assert_eq!(
            db.collection_state()
                .unwrap()
                .selected_queue
                .map(QueueId::get),
            Some(queue.id.get())
        );
        assert_eq!(
            ids(&db, queue),
            if import_finalize {
                vec![track(2)]
            } else {
                vec![]
            }
        );
        db.close().unwrap();
        Database::open(root.paths.clone()).unwrap().close().unwrap();
    }
}

#[test]
fn pin_limit_and_catalog_pages_are_bounded_without_a_playlist_product_cap() {
    let root = Sandbox::new("collections-catalog-bounds");
    let db = Database::open(root.paths.clone()).unwrap();
    let first = db.create_playlist(name("First")).unwrap();
    let pins: Vec<_> = (0..32)
        .map(|_| db.pin_collection_generation(first).unwrap())
        .collect();
    assert!(db.pin_collection_generation(first).is_err());
    for pin in pins {
        db.release_collection_generation(pin).unwrap();
    }
    for _ in 0..130 {
        db.create_playlist(name("Duplicate display names")).unwrap();
    }
    let a = db.playlist_catalog(None).unwrap();
    assert_eq!(a.rows.len(), 128);
    assert!(a.next_after.is_some());
    let b = db.playlist_catalog(a.next_after).unwrap();
    assert_eq!(b.rows.len(), 3);
    assert!(b.next_after.is_none());
    assert_eq!(db.playlist_count().unwrap(), 131);
    db.c()
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Read {
                table_name: "collections",
                ..
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }));
    assert_eq!(db.playlist_count().unwrap(), 131);
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
}

#[test]
fn final_queue_publication_checkpoints_old_cursor_and_selection_in_one_transaction() {
    let root = Sandbox::new("collections-atomic-session");
    let db = Database::open(root.paths.clone()).unwrap();
    database::tests::seed(&db, 2).unwrap();
    let mut saved = cursor(&db, track(1));
    let old = snapshot(
        &db,
        SnapshotDestination::CreateQueue(name("Old source")),
        &[track(1)],
    );
    db.select_queue(db.collection_state().unwrap(), old, None)
        .unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::ReplaceTemporary)
        .unwrap();
    db.stage_membership_chunk(draft, &[track(2)]).unwrap();
    db.seal_membership_snapshot(draft).unwrap();
    db.checkpoint_queue(old, Some(&saved)).unwrap();
    assert!(db.publish_membership_snapshot(draft).is_err());
    let expected = db.collection_state().unwrap();
    saved.consumed_frames += 123;
    db.c()
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Transaction {
                operation: TransactionOperation::Unknown,
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }));
    assert!(
        db.publish_queue_snapshot(draft, expected, Some(&saved))
            .is_err()
    );
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    assert_eq!(db.collection_state().unwrap(), expected);
    assert_eq!(
        db.queue_cursor(old).unwrap().unwrap().consumed_frames,
        saved.consumed_frames - 123
    );
    let temp = db
        .publish_queue_snapshot(draft, expected, Some(&saved))
        .unwrap();
    assert_eq!(
        db.collection_state()
            .unwrap()
            .selected_queue
            .map(QueueId::get),
        Some(temp.id.get())
    );
    assert_eq!(db.queue_cursor(old).unwrap(), Some(saved));
    assert!(db.queue_cursor(temp).unwrap().is_none());
}

#[test]
fn uncertain_cleanup_cannot_report_uncommitted_publication_as_durable_readback() {
    let root = Sandbox::new("collections-uncertain-readback");
    let db = Database::open(root.paths.clone()).unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Uncertain")))
        .unwrap();
    db.seal_membership_snapshot(draft).unwrap();
    db.refuse_runtime_cleanup(true);
    assert!(matches!(
        db.publish_membership_snapshot(draft),
        Err(LibraryError::RuntimeCleanup { .. })
    ));
    assert!(matches!(
        db.membership_snapshot_outcome(draft),
        Err(LibraryError::RuntimeCleanup { .. })
    ));
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    db.c().execute_batch("ROLLBACK").unwrap();
    db.close().unwrap();
    let db = Database::open(root.paths.clone()).unwrap();
    assert_eq!(
        db.membership_snapshot_outcome(draft).unwrap(),
        SnapshotOutcome::Sealed
    );
    assert_eq!(db.playlist_count().unwrap(), 0);
}

#[test]
fn operation_receipt_pin_survives_cancelled_builder_cleanup_until_owner_retirement() {
    let root = Sandbox::new("collections-receipt-pin");
    let db = Database::open(root.paths.clone()).unwrap();
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Receipt")))
        .unwrap();
    let pin = db.pin_membership_snapshot(draft).unwrap();
    db.discard_membership_snapshot(draft).unwrap();
    assert!(!db.cleanup_collection_chunk().unwrap().removed_generation);
    assert_eq!(
        db.membership_snapshot_outcome(draft).unwrap(),
        SnapshotOutcome::Retired(None)
    );
    db.release_collection_generation(pin).unwrap();
    assert!(db.cleanup_collection_chunk().unwrap().removed_generation);
    assert_eq!(
        db.membership_snapshot_outcome(draft).unwrap(),
        SnapshotOutcome::NotRetained
    );
}
