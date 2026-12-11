//! Generated SQL-owner controls; no media, worker timers or audio device.
use super::*;
use crate::test_support::Sandbox;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use std::sync::atomic::{AtomicUsize, Ordering};

fn counter(db: &Database, table: &'static str, column: Option<&'static str>) -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    let observed = count.clone();
    db.c().authorizer(Some(move |context: AuthContext<'_>| {
        let matched = match (context.action, column) {
            (AuthAction::Insert { table_name }, None) => table_name == table,
            (AuthAction::Read { table_name, column_name }, Some(column)) =>
                table_name == table && column_name == column,
            _ => false,
        };
        if matched { observed.fetch_add(1, Ordering::Relaxed); }
        Authorization::Allow
    }));
    count
}

#[test]
fn maintenance_statements_field_loops_compile_once_and_preserve_retry_scope() {
    let sandbox = Sandbox::new("maintenance-statements-loops");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let fields = crate::library_fields::FieldRegistry::default().fields.len();
    assert!(fields > 1);
    let desired = counter(&db, "maintenance_desired_fields", None);
    db.install_field_registry(&crate::settings::Settings::default()).unwrap();
    let desired_compiles = desired.load(Ordering::Relaxed);
    let cohort = counter(&db, "maintenance_cohort_fields", None);
    let first = db.maintenance_capture(LibraryReadIntent::ForceAll(db.maintenance_view().unwrap().saved_token)).unwrap();
    let cohort_compiles = cohort.load(Ordering::Relaxed);
    db.maintenance_finish(first.operation_id, true).unwrap();
    let saved = db.maintenance_view().unwrap().saved_token;
    let membership = counter(&db, "maintenance_cohort_fields", Some("field"));
    let retry = db.maintenance_capture(LibraryReadIntent::RetryRemaining(
        RetainedWorkToken(first.work_epoch), saved,
    )).unwrap();
    let membership_compiles = membership.load(Ordering::Relaxed);
    db.c().authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    assert_eq!(retry.fields, first.fields);
    assert_eq!(retry.registry, first.registry);
    assert_eq!(retry.work_epoch, first.work_epoch);
    assert!(retry.operation_id > first.operation_id);
    assert_eq!(db.c().query_row("SELECT count(*) FROM maintenance_desired_fields", [], |r| r.get::<_, usize>(0)).unwrap(), fields);
    db.maintenance_finish(retry.operation_id, true).unwrap();
    db.close().unwrap();
    let reopened = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(capture(reopened.c()).unwrap().fields, retry.fields);
    reopened.close().unwrap();
    println!("MAINTENANCE_STATEMENTS fields={fields} desired={desired_compiles} cohort={cohort_compiles} retry_membership={membership_compiles}");
    assert_eq!((desired_compiles, cohort_compiles, membership_compiles), (1, 1, 1));
}

#[test]
fn maintenance_statements_checks_reexecute_current_state_and_preserve_active_reader() {
    let sandbox = Sandbox::new("maintenance-statements-reader");
    let mut db = Database::open(sandbox.paths.clone()).unwrap();
    db.install_field_registry(&crate::settings::Settings::default()).unwrap();
    let first = db.maintenance_capture(LibraryReadIntent::ForceAll(db.maintenance_view().unwrap().saved_token)).unwrap();
    db.finish_startup();
    let compiles = counter(&db, "library_maintenance", Some("operation_id"));
    let image = std::fs::read(sandbox.paths.database_path()).unwrap();
    let mut statement = db.c().prepare("SELECT singleton FROM library_state UNION ALL SELECT singleton+1 FROM library_state UNION ALL SELECT singleton+2 FROM library_state").unwrap();
    let mut rows = statement.query([]).unwrap();
    assert_eq!(rows.next().unwrap().unwrap().get::<_, i64>(0).unwrap(), 1);
    for _ in 0..32 { db.maintenance_check(first.operation_id).unwrap(); }
    assert_eq!(rows.next().unwrap().unwrap().get::<_, i64>(0).unwrap(), 2);
    assert_eq!(rows.next().unwrap().unwrap().get::<_, i64>(0).unwrap(), 3);
    assert!(rows.next().unwrap().is_none());
    assert_eq!(std::fs::read(sandbox.paths.database_path()).unwrap(), image);
    drop(rows); drop(statement);
    let check_compiles = compiles.load(Ordering::Relaxed);
    db.c().authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    db.maintenance_finish(first.operation_id, true).unwrap();
    assert!(matches!(db.maintenance_check(first.operation_id), Err(LibraryError::InvalidImport)));
    let successor = db.maintenance_capture(LibraryReadIntent::ForceAll(db.maintenance_view().unwrap().saved_token)).unwrap();
    assert!(matches!(db.maintenance_check(first.operation_id), Err(LibraryError::InvalidImport)));
    db.maintenance_check(successor.operation_id).unwrap();
    db.maintenance_finish(successor.operation_id, true).unwrap();
    let metrics = db.vfs_metrics();
    db.close().unwrap();
    assert_eq!(metrics.open_files.load(Ordering::Relaxed), 0);
    assert_eq!(metrics.factory_names.load(Ordering::Relaxed), 0);
    println!("MAINTENANCE_STATEMENTS checks=32 compilations={check_compiles} active_reader_rows=3 unchanged_bytes=true");
    assert_eq!(check_compiles, 1);
}

#[test]
fn maintenance_statements_partial_loop_failure_rolls_back_original_document() {
    let sandbox = Sandbox::new("maintenance-statements-rollback");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.install_field_registry(&crate::settings::Settings::default()).unwrap();
    let generation = db.maintenance_view().unwrap().saved_token;
    let image = std::fs::read(sandbox.paths.database_path()).unwrap();
    db.c().execute_batch("CREATE TEMP TRIGGER refuse_desired BEFORE INSERT ON main.maintenance_desired_fields WHEN new.field='lyrics' BEGIN SELECT RAISE(ABORT,'generated mid-loop refusal'); END;").unwrap();
    let result = db.runtime_transaction(|tx| admit(tx, &FieldRegistry::default()));
    assert!(matches!(result, Err(LibraryError::Sql(_))));
    assert!(db.c().is_autocommit());
    assert_eq!(db.maintenance_view().unwrap().saved_token, generation);
    assert_eq!(std::fs::read(sandbox.paths.database_path()).unwrap(), image);
    db.c().execute_batch("DROP TRIGGER temp.refuse_desired").unwrap();
    db.runtime_transaction(|tx| admit(tx, &FieldRegistry::default())).unwrap();
    assert_eq!(db.maintenance_view().unwrap().saved_token.0, generation.0 + 1);
    db.close().unwrap();
    Database::open(sandbox.paths.clone()).unwrap().close().unwrap();
}
