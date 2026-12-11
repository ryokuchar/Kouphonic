//! Generated SQL-owner controls: no media, active worker or personal installation.
use super::*;
use crate::{database::tests::seed, settings::Settings, test_support::Sandbox};
use rusqlite::{
    ffi,
    hooks::{AuthAction, AuthContext, Authorization},
};
use std::sync::atomic::AtomicUsize;

fn fixture(values: usize) -> (Sandbox, Database) {
    let sandbox = Sandbox::new("group-writes");
    let mut db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, 1).unwrap();
    let mut settings = Settings::default();
    let old = settings.metadata.registry().unwrap();
    let mut registry = old.clone();
    for i in 0..20 {
        registry.add_custom(format!("Generated field {i}")).unwrap();
    }
    settings.metadata =
        crate::settings::MetadataSettings::from_registry(registry.saved_after(&old).unwrap())
            .unwrap();
    crate::settings::save_settings_owned(&db.paths, &settings, db.installation.as_ref().unwrap())
        .unwrap();
    db.install_field_registry(&settings).unwrap();
    db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) VALUES(1,1,1,2)", []).unwrap();
    for i in 0..values {
        let label = match i % 4 {
            0 => "Straße".to_string(),
            1 => "STRASSE".into(),
            2 => format!("音{i}"),
            _ => format!("Unknown{i}"),
        };
        db.c().execute("INSERT INTO selected_values(track_id,value_index,field,ordinal,text,family,selector_key,warnings) VALUES(1,?1,'artist',?1,?2,0,'ARTIST',x'')", params![i,label]).unwrap();
    }
    db.finish_startup();
    (sandbox, db)
}

fn replace(db: &Database, cancel: &AtomicBool) -> Result<(), LibraryError> {
    db.runtime_transaction(|tx| replace_track_groups(tx, TrackId::new(1)?, cancel))
}

fn snapshot(db: &Database) -> Vec<(i64, String, i64, Vec<u8>, String, i64, i64)> {
    db.c().prepare("SELECT g.id,g.field,g.missing,g.folded_key,g.label,g.track_count,m.ordinal FROM field_groups g JOIN field_group_members m ON m.group_id=g.id WHERE m.track_id=1 ORDER BY g.id").unwrap()
        .query_map([], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).unwrap().collect::<Result<_,_>>().unwrap()
}

fn native_statement_bytes(db: &Database) -> i32 {
    let mut used = 0;
    let mut high = 0;
    // Read-only observation on the owning thread; no native pointer escapes.
    unsafe {
        assert_eq!(
            ffi::sqlite3_db_status(
                db.c().handle(),
                ffi::SQLITE_DBSTATUS_STMT_USED,
                &mut used,
                &mut high,
                0
            ),
            ffi::SQLITE_OK
        );
    }
    used
}

#[test]
fn group_writes_compilation_bounds_and_exact_unknown_collision_memberships() {
    let mut observations = Vec::new();
    for values in [0, 24, 128] {
        let (_sandbox, db) = fixture(values);
        db.c().flush_prepared_statement_cache();
        let groups = Arc::new(AtomicUsize::new(0));
        let members = Arc::new(AtomicUsize::new(0));
        let a = groups.clone();
        let b = members.clone();
        db.c().authorizer(Some(move |context: AuthContext<'_>| {
            match context.action {
                AuthAction::Insert {
                    table_name: "field_groups",
                } => {
                    a.fetch_add(1, Ordering::Relaxed);
                }
                AuthAction::Insert {
                    table_name: "field_group_members",
                } => {
                    b.fetch_add(1, Ordering::Relaxed);
                }
                _ => {}
            }
            Authorization::Allow
        }));
        replace(&db, &AtomicBool::new(false)).unwrap();
        let counts = (
            groups.load(Ordering::Relaxed),
            members.load(Ordering::Relaxed),
        );
        db.c()
            .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        let first = snapshot(&db);
        assert_eq!(
            first.iter().filter(|r| r.2 == 1).count(),
            if values == 0 { 33 } else { 32 }
        );
        assert!(first.iter().all(|r| r.5 == 1));
        if values > 0 {
            let folded = first.iter().find(|r| r.3 == b"strasse").unwrap();
            assert_eq!(
                (folded.1.as_str(), folded.4.as_str(), folded.6),
                ("artist", "STRASSE", 0)
            );
            assert_eq!(first.iter().filter(|r| r.2 == 0).count(), values / 2 + 1);
        }
        replace(&db, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            first,
            snapshot(&db),
            "Repeat retains IDs, first ordinal, labels and counts"
        );
        db.validate_field_groups().unwrap();
        println!(
            "GROUP_WRITES_COMPILE values={values} fields=33 group_insert_compiles={} member_insert_compiles={}",
            counts.0, counts.1
        );
        observations.push(counts);
        db.close().unwrap();
    }
    for counts in observations {
        assert!(
            counts.0 <= 2 && counts.1 <= 2,
            "At most known and Unknown statement preparations: {counts:?}"
        );
    }
}

#[test]
fn group_writes_failure_and_midstream_cancel_preserve_original_transaction() {
    let (_sandbox, db) = fixture(128);
    replace(&db, &AtomicBool::new(false)).unwrap();
    let original = snapshot(&db);
    let revision = db.revision().unwrap();
    db.c().execute_batch("CREATE TEMP TRIGGER fail_group_writes BEFORE INSERT ON field_group_members WHEN new.field='artist' AND new.ordinal=6 BEGIN SELECT RAISE(ABORT,'generated group write failure'); END").unwrap();
    assert!(replace(&db, &AtomicBool::new(false)).is_err());
    assert!(db.c().is_autocommit());
    assert_eq!(snapshot(&db), original);
    assert_eq!(db.revision().unwrap(), revision);
    db.c()
        .execute_batch("DROP TRIGGER fail_group_writes")
        .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let writes = Arc::new(AtomicUsize::new(0));
    let count = writes.clone();
    db.c().update_hook(Some(
        move |action: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
            if action == rusqlite::hooks::Action::SQLITE_INSERT
                && table == "field_group_members"
                && count.fetch_add(1, Ordering::Relaxed) >= 6
            {
                flag.store(true, Ordering::Release);
            }
        },
    ));
    assert!(matches!(
        replace(&db, &cancel),
        Err(LibraryError::ImportCancelled)
    ));
    assert!(writes.load(Ordering::Relaxed) >= 7);
    db.c()
        .update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>);
    assert!(db.c().is_autocommit());
    assert_eq!(snapshot(&db), original);
    assert_eq!(db.revision().unwrap(), revision);
    replace(&db, &AtomicBool::new(false)).unwrap();
    assert_eq!(snapshot(&db), original);
    db.validate_field_groups().unwrap();
    db.close().unwrap();
}

#[cfg(windows)]
#[test]
fn group_writes_scoped_allocations_and_statement_retention() {
    for values in [0, 24, 128] {
        let (_sandbox, db) = fixture(values);
        let live = AtomicBool::new(false);
        replace(&db, &live).unwrap();
        let original = snapshot(&db);
        let before = native_statement_bytes(&db);
        let (_, calls, bytes) =
            crate::performance_support::allocations(|| replace(&db, &live).unwrap());
        let after = native_statement_bytes(&db);
        assert_eq!(original, snapshot(&db));
        println!(
            "GROUP_WRITES_MEMORY values={values} rust_requests={calls} rust_requested_bytes={bytes} statement_bytes_before={before} statement_bytes_after={after}"
        );
        assert_eq!(before, after, "No per-call accumulation");
        db.c().flush_prepared_statement_cache();
        assert_eq!(native_statement_bytes(&db), 0);
        db.close().unwrap();
    }
}

#[test]
fn group_writes_repeated_labels_skip_updates_and_keep_first_collision_ordinal() {
    let (_sandbox, db) = fixture(128);
    replace(&db, &AtomicBool::new(false)).unwrap();
    let original = snapshot(&db);
    let updates = Arc::new(AtomicUsize::new(0));
    let observed = updates.clone();
    db.c().update_hook(Some(
        move |action: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
            if action == rusqlite::hooks::Action::SQLITE_UPDATE && table == "field_groups" {
                observed.fetch_add(1, Ordering::Relaxed);
            }
        },
    ));
    replace(&db, &AtomicBool::new(false)).unwrap();
    db.c()
        .update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>);
    // Deleting and reinserting each membership still updates its count twice.
    // Existing minimum labels need no additional UPDATE, even for collisions.
    assert_eq!(updates.load(Ordering::Relaxed), 2 * original.len());
    assert_eq!(snapshot(&db), original);
    println!(
        "GROUP_LABEL_UPDATES values=128 memberships={} count_updates={} redundant_label_updates=0",
        original.len(), updates.load(Ordering::Relaxed)
    );
    db.validate_field_groups().unwrap();
    db.close().unwrap();
}

#[cfg(windows)]
#[test]
fn group_fold_scratch_preserves_exact_keys_without_per_value_allocations() {
    use crate::performance_support::allocations;
    let cases: &[(&str, &[u8])] = &[
        ("Straße", b"strasse"),
        ("STRASSE", b"strasse"),
        ("Σς", "σσ".as_bytes()),
        ("İ", "i\u{307}".as_bytes()),
        ("ı", "ı".as_bytes()),
        ("é", "é".as_bytes()),
        ("e\u{301}", "e\u{301}".as_bytes()),
        ("ﬃ", b"ffi"),
        ("  A;B / C, D…  ", "  a;b / c, d…  ".as_bytes()),
        ("音😀", "音😀".as_bytes()),
    ];
    let maximum = "ΐ".repeat(MAX_VALUE_BYTES / 2);
    let mut scratch = Vec::new();
    fold_key_into(&maximum, &mut scratch).unwrap();
    assert_eq!(scratch.len(), MAX_FOLD_BYTES);
    let capacity = scratch.capacity();
    let ((owned_sum, reused_sum), calls, bytes) = allocations(|| {
        let mut owned_sum = 0usize;
        let mut reused_sum = 0usize;
        for (text, expected) in cases {
            let owned = fold_key(text).unwrap();
            assert_eq!(&owned, expected);
            owned_sum += owned.len();
            fold_key_into(text, &mut scratch).unwrap();
            assert_eq!(&scratch, expected);
            reused_sum += scratch.len();
        }
        (owned_sum, reused_sum)
    });
    assert_eq!(owned_sum, reused_sum);
    assert_eq!(calls, cases.len() as u64, "Only the owned keys allocate");
    let (_, reused_calls, reused_bytes) = allocations(|| {
        for _ in 0..4096 {
            for (text, expected) in cases {
                fold_key_into(text, &mut scratch).unwrap();
                assert_eq!(&scratch, expected);
            }
        }
    });
    assert_eq!((reused_calls, reused_bytes), (0, 0));
    assert_eq!(scratch.capacity(), capacity);
    for invalid in ["", "bad\0key", &(maximum + "a")] {
        assert!(fold_key_into(invalid, &mut scratch).is_err());
        assert!(scratch.is_empty());
        fold_key_into("After", &mut scratch).unwrap();
        assert_eq!(scratch, b"after");
    }
    println!(
        "GROUP_FOLD_SCRATCH oracle_owned_calls={calls} oracle_owned_bytes={bytes} reused_values={} reused_calls={reused_calls} reused_bytes={reused_bytes} retained_capacity={capacity}",
        cases.len() * 4096
    );
}
