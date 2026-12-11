// GPL-3.0-only. Independent actual-SQL ordering control, frozen snapshot only.
use super::*;

#[test]
fn shutdown_r2_review_sql_completion_after_retirement_fences_new_request() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    for newer_request in [false,true] {
        let sandbox=Sandbox::new("review-r2-late-sql-owner");
        let db=Database::open(sandbox.paths.clone()).unwrap();
        let control=Arc::new(ImportControl::new());
        let old=control.begin_metadata(2,true).unwrap();
        let acknowledged=ImportProgress { request_id:old,metadata_refresh:true,mapping_revision:2,
            status:ImportStatus::Scanning,processed:1,committed:1,..Default::default() };
        control.publish(acknowledged);
        let entered=Arc::new(std::sync::Barrier::new(2));
        let release=Arc::new(std::sync::Barrier::new(2));
        let entered_sql=entered.clone();
        let release_sql=release.clone();
        db.shutdown_repair_connection().authorizer(Some(move |context:AuthContext<'_>| {
            if matches!(context.action,AuthAction::Insert{table_name:"metadata_job"}) {
                entered_sql.wait();
                release_sql.wait();
                Authorization::Deny
            } else { Authorization::Allow }
        }));
        let steering=control.clone();
        let retire_thread=std::thread::spawn(move || {
            entered.wait();
            steering.publish(ImportProgress{status:ImportStatus::Cancelled,retired:true,..acknowledged});
            steering.abandon();
            let expected=if newer_request {steering.begin_metadata(3,true).unwrap()} else {old};
            release.wait();
            expected
        });
        let (reply,receiver)=mpsc::sync_channel(1);
        let response=execute(&db,ImportCommand{action:Action::RefreshBegin{job:old,mapping:2},reply},&control)
            .checked_cleanup().unwrap();
        let expected=retire_thread.join().unwrap();
        let Err(LibraryError::Sql(error))=&response.result else {panic!("Actual SQL failure required")};
        let original_code=error.sqlite_error_code();
        assert_eq!(original_code,Some(rusqlite::ErrorCode::AuthorizationForStatementDenied));
        assert!(db.shutdown_repair_connection().is_autocommit());
        let progress=control.progress();
        assert_eq!(progress.request_id,expected);
        if newer_request {
            assert!(expected>old);
            assert_eq!((progress.status,progress.errors,progress.processed,progress.committed,progress.retired),
                       (ImportStatus::Queued,0,0,0,false));
            assert!(control.busy_for_test());
        } else {
            assert_eq!((progress.status,progress.last_issue,progress.errors,progress.processed,progress.committed,progress.retired),
                       (ImportStatus::Failed,ImportIssue::Database,1,1,1,true));
            assert!(!control.busy_for_test(),"Late failure must not reopen retired admission");
        }
        let refresh=control.refresh_progress();
        assert_eq!((refresh.request_id,refresh.status,refresh.errors,refresh.processed,refresh.committed,refresh.retired),
                   (progress.request_id,progress.status,progress.errors,progress.processed,progress.committed,progress.retired));
        response.deliver(&AtomicU64::new(0),db.revision().unwrap());
        let Err(LibraryError::Sql(delivered))=receiver.recv().unwrap() else {panic!("Original reply required")};
        assert_eq!(delivered.sqlite_error_code(),original_code);
        control.abandon();
        db.shutdown_repair_connection().authorizer(None::<fn(AuthContext<'_>)->Authorization>);
        assert!(db.metadata_summary().unwrap().is_none());
        db.close().unwrap();
        println!("INDEPENDENT_R2_LATE_SQL newer_request={newer_request}: {progress:?}; actual captured request fenced, original error delivered, cleanup/autocommit and admission state preserved");
    }
}
