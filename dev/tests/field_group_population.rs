use super::*;
use crate::{database::tests::seed, settings::Settings, test_support::Sandbox};
fn fixture(n: usize) -> (Sandbox, Database) {
    let sandbox = Sandbox::new("group-population");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, n).unwrap();
    // No media is read. Configuration-only snapshots still need finite
    // generated observation scalars; they do not grant a media-read receipt.
    db.c()
        .execute("UPDATE tracks SET file_bytes=0,modified_ns=0", [])
        .unwrap();
    db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) SELECT id,1,1,2 FROM tracks",[]).unwrap();
    db.install_field_registry(&Settings::default()).unwrap();
    (sandbox, db)
}
#[test]
fn improvement_population_presentation_preserves_partial_and_complete_receipts() {
    let (_sandbox, db) = fixture(300);
    // This fixture has no media read. Supply finite generated observation
    // scalars for the later ConfiguredEmpty mapping control.
    db.c()
        .execute("UPDATE tracks SET file_bytes=0,modified_ns=0", [])
        .unwrap();
    let live = AtomicBool::new(false);
    assert!(!db.group_population_step(&live).unwrap());
    let state = || {
        db.c()
            .query_row(
                "SELECT after_track,complete FROM field_group_population",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
            )
            .unwrap()
    };
    assert_eq!(state(), (128, false));
    let mut settings = Settings::default();
    let save = |settings: &Settings| {
        crate::settings::save_settings_owned(
            &db.paths,
            settings,
            db.installation.as_ref().unwrap(),
        )
        .unwrap();
        db.install_field_registry(settings).unwrap();
    };
    let mut draft = settings.metadata.registry().unwrap();
    let old = draft.clone();
    draft.fields[1].width = 125;
    settings.metadata =
        crate::settings::MetadataSettings::from_registry(draft.saved_after(&old).unwrap()).unwrap();
    save(&settings);
    assert_eq!(state(), (128, false));
    // The next physical batch continues at 129, rather than visiting 1 again.
    assert!(!db.group_population_step(&live).unwrap());
    assert_eq!(state(), (256, false));
    assert!(db.group_population_step(&live).unwrap());
    let membership_writes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let writes = membership_writes.clone();
    db.c().update_hook(Some(
        move |_: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
            if table == "field_group_members" {
                writes.fetch_add(1, Ordering::Relaxed);
            }
        },
    ));
    let mut draft = settings.metadata.registry().unwrap();
    let old = draft.clone();
    draft.fields[1].width = 126;
    settings.metadata =
        crate::settings::MetadataSettings::from_registry(draft.saved_after(&old).unwrap()).unwrap();
    save(&settings);
    assert_eq!(state(), (300, true));
    assert!(db.group_population_step(&live).unwrap());
    assert_eq!(membership_writes.load(Ordering::Relaxed), 0);
    db.validate_group_population().unwrap();
    // A genuine mapping change still reopens extraction/coverage work.
    let mut draft = settings.metadata.registry().unwrap();
    let old = draft.clone();
    draft.fields[1].selectors = std::array::from_fn(|_| Vec::new());
    settings.metadata =
        crate::settings::MetadataSettings::from_registry(draft.saved_after(&old).unwrap()).unwrap();
    save(&settings);
    assert_eq!(state(), (0, false));
    db.c()
        .update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>);
    while !db.group_population_step(&live).unwrap() {}
    db.validate_group_population().unwrap();
    db.close().unwrap();
}
#[test]
fn group_population_interrupted_commit_reopens_and_resumes_exact_receipt() {
    let (sandbox, db) = fixture(300);
    assert!(db.group_population_pending().unwrap());
    assert!(!db.group_population_step(&AtomicBool::new(false)).unwrap());
    let cursor: i64 = db
        .c()
        .query_row("SELECT after_track FROM field_group_population", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(cursor, 128);
    db.validate_group_population().unwrap();
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert!(db.group_population_pending().unwrap());
    assert!(!db.group_population_step(&AtomicBool::new(false)).unwrap());
    assert!(db.group_population_step(&AtomicBool::new(false)).unwrap());
    db.validate_group_population().unwrap();
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert!(!db.group_population_pending().unwrap());
    db.close().unwrap();
}
#[test]
fn group_population_cancel_rolls_back_cursor_members_and_counts() {
    let (_sandbox, db) = fixture(300);
    let cancel = AtomicBool::new(true);
    assert!(matches!(
        db.group_population_step(&cancel),
        Err(LibraryError::ImportCancelled)
    ));
    let state:(i64,i64)=db.c().query_row("SELECT after_track,(SELECT count(*) FROM field_group_members) FROM field_group_population",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(state, (0, 0));
    assert!(!db.group_population_step(&AtomicBool::new(false)).unwrap());
    db.validate_group_population().unwrap();
}
#[test]
fn group_population_pending_receipt_refuses_present_corruption_without_repair() {
    let (sandbox, db) = fixture(300);
    assert!(!db.group_population_step(&AtomicBool::new(false)).unwrap());
    db.c()
        .execute(
            "DELETE FROM field_group_members WHERE track_id=1 AND field='artist'",
            [],
        )
        .unwrap();
    assert!(db.validate_group_population().is_err());
    db.close().unwrap();
    assert!(Database::open(sandbox.paths.clone()).is_err());
}
#[test]
fn group_population_document_rebind_preserves_progress_and_missing_receipt_refuses() {
    let (_sandbox, db) = fixture(300);
    assert!(!db.group_population_step(&AtomicBool::new(false)).unwrap());
    let mut saved = Settings::default();
    saved.presentation.fonts.current_lyric += 1;
    crate::settings::save_settings_owned(&db.paths, &saved, db.installation.as_ref().unwrap())
        .unwrap();
    db.install_field_registry(&saved).unwrap();
    let cursor: i64 = db
        .c()
        .query_row("SELECT after_track FROM field_group_population", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(cursor, 128);
    db.validate_group_population().unwrap();
    db.c()
        .execute("DELETE FROM field_group_population", [])
        .unwrap();
    assert!(db.validate_group_population().is_err());
}

#[test]
fn group_population_sql_failure_rolls_back_progress_and_field_add_restarts_authorized_coverage() {
    let (_sandbox, db) = fixture(3);
    db.c().execute_batch("CREATE TEMP TRIGGER fail_group_second BEFORE INSERT ON field_group_members WHEN new.track_id=2 BEGIN SELECT RAISE(ABORT,'generated group transaction failure'); END").unwrap();
    assert!(db.group_population_step(&AtomicBool::new(false)).is_err());
    let state:(i64,i64,i64)=db.c().query_row("SELECT after_track,(SELECT count(*) FROM field_group_members),(SELECT count(*) FROM field_groups) FROM field_group_population",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
    assert_eq!(state, (0, 0, 0));
    db.c()
        .execute_batch("DROP TRIGGER fail_group_second")
        .unwrap();
    assert!(db.group_population_step(&AtomicBool::new(false)).unwrap());
    let mut saved = Settings::default();
    let old = saved.metadata.registry().unwrap();
    let mut draft = old.clone();
    let added = draft.add_custom("New empty field".into()).unwrap();
    saved.metadata =
        crate::settings::MetadataSettings::from_registry(draft.saved_after(&old).unwrap()).unwrap();
    crate::settings::save_settings_owned(&db.paths, &saved, db.installation.as_ref().unwrap())
        .unwrap();
    db.install_field_registry(&saved).unwrap();
    assert!(db.group_population_pending().unwrap());
    db.validate_group_population().unwrap();
    assert!(db.group_population_step(&AtomicBool::new(false)).unwrap());
    db.validate_group_population().unwrap();
    let count: i64 = db
        .c()
        .query_row(
            "SELECT track_count FROM field_groups WHERE field=?1 AND missing=1",
            [added.storage_key()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 3);
}

#[test]
fn final_integration_population_cancel_after_committed_progress_rolls_back_and_reopens() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let (sandbox, db) = fixture(300);
    let live = AtomicBool::new(false);
    assert!(!db.group_population_step(&live).unwrap());
    let before:(i64,i64,i64)=db.c().query_row("SELECT after_track,(SELECT count(*) FROM field_group_members),(SELECT sum(track_count) FROM field_groups) FROM field_group_population",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
    assert_eq!(before.0, 128);
    assert!(before.1 > 0);
    let cancel = Arc::new(AtomicBool::new(false));
    let inserts = Arc::new(AtomicUsize::new(0));
    let flag = cancel.clone();
    let observed = inserts.clone();
    db.c().update_hook(Some(
        move |_action: rusqlite::hooks::Action, _database: &str, table: &str, _row: i64| {
            if table == "field_group_members" && observed.fetch_add(1, Ordering::AcqRel) >= 8 {
                flag.store(true, Ordering::Release);
            }
        },
    ));
    assert!(matches!(
        db.group_population_step(&cancel),
        Err(LibraryError::ImportCancelled)
    ));
    assert!(inserts.load(Ordering::Acquire) >= 9);
    db.c()
        .update_hook(None::<fn(rusqlite::hooks::Action, &str, &str, i64)>);
    let after:(i64,i64,i64)=db.c().query_row("SELECT after_track,(SELECT count(*) FROM field_group_members),(SELECT sum(track_count) FROM field_groups) FROM field_group_population",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
    assert_eq!(before, after);
    db.validate_group_population().unwrap();
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert!(db.group_population_pending().unwrap());
    let cursor: i64 = db
        .c()
        .query_row("SELECT after_track FROM field_group_population", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(cursor, 128);
    for _ in 0..3 {
        if db.group_population_step(&AtomicBool::new(false)).unwrap() {
            break;
        }
    }
    assert!(!db.group_population_pending().unwrap());
    db.validate_group_population().unwrap();
    db.close().unwrap();
}
