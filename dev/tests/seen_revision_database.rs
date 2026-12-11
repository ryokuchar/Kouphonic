//! Staged, uncompiled controls for the accepted narrow Seen revision contract.
use super::{
    tests::{path, row, state},
    *,
};
use crate::test_support::Sandbox;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
use std::sync::{Arc, atomic::AtomicUsize};

fn seeded(label: &str, count: usize) -> (Sandbox, Database, RootScan, Vec<Vec<u8>>) {
    let sandbox = Sandbox::new(label);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let first = db.begin_root(b"root-a", &path("D:\\SeenA")).unwrap();
    let rows: Vec<_> = (0..count).map(row).collect();
    for batch in rows.chunks(MAX_IMPORT_ROWS) {
        db.apply_batch(batch, Some(first), &AtomicBool::new(false))
            .unwrap();
    }
    db.complete_root(first).unwrap();
    let keys = rows.into_iter().map(|r| r.path_key).collect();
    (sandbox, db, first, keys)
}

#[test]
fn seen_generation_only_batches_keep_revision_and_begin_complete_still_advance() {
    let (_sandbox, db, first, keys) = seeded("seen-revision-generation", 65);
    let before = db.revision().unwrap();
    let next = db.begin_root(b"root-a", &path("D:\\SeenA")).unwrap();
    assert!(next.generation > first.generation);
    assert_eq!(db.revision().unwrap(), before + 1);
    for batch in keys.chunks(MAX_IMPORT_ROWS) {
        assert_eq!(
            db.touch_seen_batch(batch, Some(next), &AtomicBool::new(false))
                .unwrap(),
            batch.len()
        );
        assert_eq!(db.revision().unwrap(), before + 1);
    }
    for index in 0..65 {
        let (_, root, generation, missing, title) = state(&db, index);
        assert_eq!(
            (root, generation, missing),
            (Some(first.id), next.generation, 0)
        );
        assert_eq!(title, format!("Title {index}"));
    }
    assert_eq!(
        db.touch_seen_batch(&keys[..32], Some(next), &AtomicBool::new(false))
            .unwrap(),
        0
    );
    db.complete_root(next).unwrap();
    assert_eq!(db.revision().unwrap(), before + 2);
    assert!(db.missing_candidates(next).unwrap().is_empty());
    db.close().unwrap();
}

#[test]
fn seen_mixed_restorations_duplicates_other_owner_and_direct_selection_keep_semantics() {
    let (_sandbox, db, first, keys) = seeded("seen-revision-restoration", 3);
    let other = db.begin_root(b"root-b", &path("D:\\SeenB")).unwrap();
    db.apply_batch(&[row(3)], Some(other), &AtomicBool::new(false))
        .unwrap();
    db.complete_root(other).unwrap();
    db.c()
        .execute(
            "UPDATE tracks SET missing=1 WHERE path_key IN (?1,?2)",
            params![keys[1], row(3).path_key],
        )
        .unwrap();
    let before_other = state(&db, 3);
    let next = db.begin_root(b"root-a", &path("D:\\SeenA")).unwrap();
    let before = db.revision().unwrap();
    let mixed = vec![
        keys[0].clone(),
        keys[1].clone(),
        row(3).path_key,
        keys[1].clone(),
        b"unknown-key".to_vec(),
    ];
    assert_eq!(
        db.touch_seen_batch(&mixed, Some(next), &AtomicBool::new(false))
            .unwrap(),
        3
    );
    assert_eq!(db.revision().unwrap(), before + 1);
    let after_other = state(&db, 3);
    assert_eq!(
        (
            after_other.0,
            after_other.1,
            after_other.2,
            after_other.3,
            after_other.4
        ),
        (
            before_other.0,
            Some(first.id),
            next.generation,
            0,
            before_other.4
        )
    );
    assert_eq!(state(&db, 1).2, next.generation);
    assert_eq!(state(&db, 1).4, "Title 1");
    assert_eq!(
        db.touch_seen_batch(&mixed, Some(next), &AtomicBool::new(false))
            .unwrap(),
        0
    );
    assert_eq!(db.revision().unwrap(), before + 1);
    // No root: a visible hit is already a no-op; a missing hit restores once.
    assert_eq!(
        db.touch_seen_batch(&keys[2..], None, &AtomicBool::new(false))
            .unwrap(),
        0
    );
    db.c()
        .execute("UPDATE tracks SET missing=1 WHERE path_key=?1", [&keys[2]])
        .unwrap();
    assert_eq!(
        db.touch_seen_batch(&keys[2..], None, &AtomicBool::new(false))
            .unwrap(),
        1
    );
    assert_eq!(db.revision().unwrap(), before + 2);
    assert_eq!(state(&db, 2).2, first.generation);
    db.complete_root(next).unwrap();
    let before_mark = db.revision().unwrap();
    assert_eq!(
        db.mark_missing_ids(next, &[state(&db, 2).0], &AtomicBool::new(false))
            .unwrap(),
        1
    );
    assert_eq!(db.revision().unwrap(), before_mark + 1);
    let mut renamed = row(0);
    renamed.original_path = path("D:\\SeenA\\renamed.wav");
    let id = state(&db, 0).0;
    db.apply_batch(&[renamed], None, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(state(&db, 0).0, id);
    assert_eq!(db.revision().unwrap(), before_mark + 2);
    db.close().unwrap();
}

#[test]
fn seen_probe_update_commit_cancel_and_cleanup_failures_preserve_atomicity() {
    for fault in 0..5 {
        let (_sandbox, db, _first, keys) = seeded("seen-revision-fault", 2);
        let next = db.begin_root(b"root-a", &path("D:\\SeenA")).unwrap();
        let old = state(&db, 0);
        let revision = db.revision().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let rollbacks = Arc::new(AtomicUsize::new(0));
        let observed = rollbacks.clone();
        db.c()
            .authorizer(Some(move |context: AuthContext<'_>| match context.action {
                AuthAction::Read {
                    table_name: "tracks",
                    column_name: "missing",
                } => {
                    if fault == 3 {
                        flag.store(true, Ordering::Release);
                    }
                    if fault == 0 || fault == 4 {
                        Authorization::Deny
                    } else {
                        Authorization::Allow
                    }
                }
                AuthAction::Update {
                    table_name: "tracks",
                    ..
                } if fault == 1 => Authorization::Deny,
                // Pinned rusqlite 0.37 maps SQLite COMMIT to Unknown.
                AuthAction::Transaction {
                    operation: TransactionOperation::Unknown,
                } if fault == 2 => Authorization::Deny,
                AuthAction::Transaction {
                    operation: TransactionOperation::Rollback,
                } => {
                    observed.fetch_add(1, Ordering::Relaxed);
                    if fault == 4 {
                        Authorization::Deny
                    } else {
                        Authorization::Allow
                    }
                }
                _ => Authorization::Allow,
            }));
        let error = db.touch_seen_batch(&keys, Some(next), &cancel).unwrap_err();
        assert_eq!(
            rollbacks.load(Ordering::Relaxed),
            1,
            "exactly one explicit rollback"
        );
        if fault == 4 {
            assert!(matches!(
                error,
                LibraryError::RuntimeCleanup {
                    primary: Some(_),
                    cleanup: Some(_)
                }
            ));
            assert!(!db.c().is_autocommit());
        } else {
            assert!(db.c().is_autocommit());
            assert!(if fault == 3 {
                matches!(error, LibraryError::ImportCancelled)
            } else {
                matches!(error, LibraryError::Sql(_))
            });
        }
        db.c()
            .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        if !db.c().is_autocommit() {
            db.c().execute_batch("ROLLBACK").unwrap();
        }
        assert_eq!(state(&db, 0), old);
        assert_eq!(db.revision().unwrap(), revision);
        db.close().unwrap();
    }
}

#[test]
fn seen_cancelled_attempt_does_not_reuse_scan_token_after_reopen() {
    let (sandbox, db, first, keys) = seeded("seen-revision-token", 2);
    let next = db.begin_root(b"root-a", &path("D:\\SeenA")).unwrap();
    let revision = db.revision().unwrap();
    assert!(matches!(
        db.touch_seen_batch(&keys, Some(next), &AtomicBool::new(true)),
        Err(LibraryError::ImportCancelled)
    ));
    assert_eq!(state(&db, 0).2, first.generation);
    assert_eq!(db.revision().unwrap(), revision);
    db.close().unwrap();
    let reopened = Database::open(sandbox.paths.clone()).unwrap();
    let retry = reopened.begin_root(b"root-a", &path("D:\\SeenA")).unwrap();
    assert!(retry.generation > next.generation);
    reopened.close().unwrap();
}

#[test]
fn seen_projection_changes_only_supplied_memberships_with_bounded_input() {
    let (_sandbox, db, _first, keys) = seeded("seen-bounded-current", 1000);
    let next = db.begin_root(b"root-a", &path(r"D:\SeenA")).unwrap();
    let revision = db.revision().unwrap();
    assert_eq!(
        db.touch_seen_batch(&keys[..32], Some(next), &AtomicBool::new(false))
            .unwrap(),
        32
    );
    assert_eq!(db.revision().unwrap(), revision);
    let touched: i64 = db
        .c()
        .query_row(
            "SELECT count(*) FROM source_memberships WHERE source_id=?1 AND scan_generation=?2",
            params![next.id, next.generation],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(touched, 32);
    assert!(
        db.touch_seen_batch(&keys[..33], Some(next), &AtomicBool::new(false))
            .is_err()
    );
    assert_eq!(
        db.touch_seen_batch(&[], Some(next), &AtomicBool::new(false))
            .unwrap(),
        0
    );
    assert_eq!(db.revision().unwrap(), revision);
}
#[test]
fn seen_exact_path_membership_update_is_atomic_and_does_not_replace_other_aliases() {
    let (_sandbox, db, first, keys) = seeded("seen-alias-current", 2);
    let other = db.begin_root(b"root-b", &path(r"D:\SeenB")).unwrap();
    let alias = path(r"D:\SeenB\alias.wav");
    db.touch_seen_paths(
        &[(keys[0].clone(), alias.clone())],
        Some(other),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        db.c()
            .query_row(
                "SELECT original_path FROM source_memberships WHERE source_id=?1 AND track_id=1",
                [other.id],
                |r| r.get::<_, Vec<u8>>(0)
            )
            .unwrap(),
        alias
    );
    assert_eq!(
        db.c()
            .query_row(
                "SELECT original_path FROM source_memberships WHERE source_id=?1 AND track_id=1",
                [first.id],
                |r| r.get::<_, Vec<u8>>(0)
            )
            .unwrap(),
        row(0).original_path
    );
}
