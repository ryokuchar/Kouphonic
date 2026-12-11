//! GPL-3.0-only. Exact source-mutation classification on original SQLite owner.
use super::*;
use crate::{collections::*, test_support::Sandbox};
fn fixture() -> (Sandbox, Database, CollectionStamp) {
    let root = Sandbox::new("boundary-source-queries");
    let db = Database::open(root.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 3).unwrap();
    let mut q = db
        .create_user_queue(CollectionName::new("Query queue").unwrap())
        .unwrap();
    for id in 1..=3 {
        q = db.append_member(q, TrackId::new(id).unwrap()).unwrap();
    }
    (root, db, q)
}
#[test]
fn boundary_source_queries_include_raw_hidden_members_and_exclude_normal_seen() {
    let (_root, db, q) = fixture();
    let before = db.revision().unwrap();
    assert!(
        db.playback_collection_object_affects(q.generation, b"synthetic-2", false)
            .unwrap()
    );
    assert!(
        !db.playback_collection_object_affects(q.generation, b"synthetic-2", true)
            .unwrap()
    );
    db.c()
        .execute("UPDATE tracks SET missing=1 WHERE id=3", [])
        .unwrap();
    assert!(
        db.membership_ordinal(q, TrackId::new(3).unwrap())
            .unwrap()
            .is_none()
    );
    assert!(
        db.playback_collection_object_affects(q.generation, b"synthetic-2", true)
            .unwrap()
    );
    assert!(
        db.playback_collection_track_affects(q.generation, TrackId::new(3).unwrap())
            .unwrap()
    );
    assert!(
        !db.playback_collection_object_affects(q.generation, b"not-a-member", false)
            .unwrap()
    );
    assert_eq!(
        db.revision().unwrap(),
        before,
        "classification reads publish no new revision"
    );
    db.close().unwrap();
}
#[test]
fn boundary_source_finalize_matches_file_folder_pending_missing_and_exact_generation() {
    let (_root, db, q) = fixture();
    let scan = super::super::import::RootScan {
        id: 1,
        generation: 2,
    };
    assert!(
        db.playback_source_removal_affects(SourceId::new(1).unwrap(), q.generation)
            .unwrap()
    );
    assert!(
        !db.playback_source_removal_affects(SourceId::new(99).unwrap(), q.generation)
            .unwrap()
    );
    assert!(!db.playback_finalize_affects(scan, q.generation).unwrap());
    db.c()
        .execute(
            "UPDATE source_memberships SET pending_missing_generation=2 WHERE track_id=3",
            [],
        )
        .unwrap();
    assert!(db.playback_finalize_affects(scan, q.generation).unwrap());
    db.c()
        .execute(
            "UPDATE source_memberships SET pending_missing_generation=0",
            [],
        )
        .unwrap();
    db.c()
        .execute("UPDATE sources SET kind=1 WHERE id=1", [])
        .unwrap();
    assert!(db.playback_finalize_affects(scan, q.generation).unwrap());
    db.c()
        .execute("UPDATE source_memberships SET scan_generation=2", [])
        .unwrap();
    assert!(!db.playback_finalize_affects(scan, q.generation).unwrap());
    db.close().unwrap();
}
