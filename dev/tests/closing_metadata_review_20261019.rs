//! GPL-3.0-only. Independent request-domain and occupied-reply ownership control.
use super::*;

#[test]
fn review_observation_preserves_later_import_and_ready_details_or_summary_after_join() {
    use crate::worker::{Admission, DetailsResponse};
    for summary in [false, true] {
        let sandbox = Sandbox::new("closing-review-request-domains");
        let path = sandbox.paths.root().join("one.wav");
        wave(&path, "Original", 48000, 2, 64);
        let mut owner = super::super::super::tests::owner(&sandbox);
        let frontend = Application { shared: owner.shared.clone(), owner: None };
        owner.command(Command::Import(path.clone()));
        wait_for(|| owner.library.import_progress().request_id != 0 && owner.library.import_progress().retired);
        owner.refresh_metadata(1);
        wait_for(|| owner.library.metadata_refresh_progress().retired);
        let refresh = owner.library.metadata_refresh_progress();
        assert_eq!((refresh.processed, refresh.committed), (1,1));
        owner.command(Command::Import(path.clone()));
        wait_for(|| { let p=owner.library.import_progress(); p.request_id > refresh.request_id && p.retired });
        let import = owner.library.import_progress();
        assert!(!import.metadata_refresh && import.request_id > refresh.request_id);
        assert_eq!((import.unchanged,import.errors), (1,0));
        owner.view.selected=Some(TrackId::new(1).unwrap());
        owner.metadata_visible(true);
        let reply_id=if summary { 902 } else { 901 };
        if summary {
            owner.library.try_metadata_refresh_summary(reply_id).unwrap();
        } else {
            owner.library.try_metadata_details(TrackId::new(1).unwrap(),0,None,reply_id).unwrap();
        }
        wait_for(|| owner.library.closing_review_ready_request()==Some(reply_id));
        let sequence=owner.request;
        let details=owner.view.metadata.details_request;
        owner.view.metadata.cancel_requested=Some(import.request_id);
        owner.view.metadata.refresh_message="Another request owns this message.".into();
        owner.view.state=ApplicationState::Closing;
        for _ in 0..8 {
            owner.observe_closing_progress();
            assert_eq!(owner.library.closing_review_ready_request(),Some(reply_id));
            assert_eq!(format!("{:?}",owner.view.metadata.refresh),format!("{refresh:?}"));
            assert_eq!(format!("{:?}",owner.view.import),format!("{import:?}"));
            assert_eq!(owner.view.metadata.cancel_requested,Some(import.request_id));
            assert_eq!(owner.view.metadata.refresh_message.as_ref(),"Another request owns this message.");
            assert_eq!((owner.request,owner.view.metadata.details_request),(sequence,details));
            assert!(!owner.view.metadata.details_pending && !owner.view.metadata.save_pending);
        }
        frontend.request_close();
        owner.run();
        let closed=frontend.snapshot().unwrap();
        assert_eq!(closed.state,ApplicationState::Closed);
        assert!(closed.shutdown_error.is_none());
        assert_eq!(format!("{:?}",closed.import),format!("{import:?}"));
        assert_eq!(format!("{:?}",closed.metadata.refresh),format!("{refresh:?}"));
        assert_eq!(owner.library.closing_review_ready_request(),Some(reply_id));
        assert_eq!((owner.request,closed.metadata.details_request),(sequence,details));
        assert_eq!(owner.library.try_metadata_refresh_summary(reply_id+1),Err(Admission::Closed));
        assert!(matches!(owner.library.try_import(&path),Err(Admission::Closed)));
        let result=owner.library.poll_metadata_details().expect("Observation must not consume an already ready reply");
        assert_eq!(result.request_id,reply_id);
        match result.result.unwrap() {
            DetailsResponse::Summary(Some(value)) if summary => {
                assert_eq!((value.job_id,value.status,value.processed,value.committed),(refresh.request_id,1,1,1));
            }
            DetailsResponse::Page(value) if !summary => {
                assert_eq!(value.track,TrackId::new(1).unwrap());
                assert_eq!(value.applied_mapping_revision,Some(1));
            }
            other => panic!("Original reply was altered or revived: {other:?}"),
        }
        assert!(owner.library.poll_metadata_details().is_none());
        assert!(closed.metadata.details.is_none());
        assert_eq!(owner.library.metrics().open_files,0);
        assert_eq!(owner.library.metrics().factory_filenames,0);
        frontend.join().unwrap();
        println!("INDEPENDENT closing summary={summary}: metadata_request={} import_request={} retained_reply={reply_id}; no reply consumption, rescheduling, stale cancellation clearing or post-close admission",refresh.request_id,import.request_id);
    }
}

#[test]
fn review_cancel_then_late_sql_failure_keeps_final_retirement_message_truthful() {
    use crate::import::{ImportIssue,ImportStatus,integration_closing_hooks as hooks};
    let mut mismatches=Vec::new();
    for mode in [1,2] {
        let sandbox=Sandbox::new("closing-review-cancel-late-error");
        let path=sandbox.paths.root().join("one.wav");
        wave(&path,"Original",48000,2,64);
        let mut owner=super::super::super::tests::owner(&sandbox);
        let frontend=Application { shared:owner.shared.clone(),owner:None };
        owner.command(Command::Import(path));
        wait_for(|| owner.library.import_progress().request_id!=0 && owner.library.import_progress().retired);
        let gate=hooks::gate();let hold=gate.arm();hooks::configure(mode);
        owner.refresh_metadata(1);
        wait_for(|| gate.reached.load(Ordering::Acquire));
        owner.metadata_tick();
        let request=owner.view.metadata.refresh.request_id;
        owner.cancel_metadata(request);
        assert_eq!(owner.view.metadata.cancel_requested,Some(request));
        let shared=owner.shared.clone();
        let observer=thread::spawn(move || {
            wait_for(|| { let s=shared.snapshot.lock().unwrap();s.state==ApplicationState::Closing && s.metadata.refresh.retired && s.metadata.cancel_requested.is_none() });
            let message=shared.snapshot.lock().unwrap().metadata.refresh_message.clone();
            assert!(!hooks::error_seen());
            drop(hold);
            message
        });
        frontend.request_close();owner.run();let intermediate=observer.join().unwrap();
        let final_app=frontend.snapshot().unwrap();let worker=owner.library.metadata_refresh_progress();
        assert_eq!((worker.status,worker.last_issue,worker.errors,worker.retired),(ImportStatus::Failed,ImportIssue::Database,1,true));
        assert_eq!(format!("{:?}",final_app.metadata.refresh),format!("{worker:?}"));
        assert_eq!(final_app.state,ApplicationState::Closed);
        assert!(final_app.shutdown_error.is_none());
        assert!(final_app.metadata.cancel_requested.is_none());
        assert_eq!((worker.processed,worker.committed),if mode==1 {(0,0)} else {(1,1)});
        println!("INDEPENDENT CANCEL LATE ERROR mode={mode} request={request}: intermediate_message={intermediate:?}; final_message={:?}; final_worker={worker:?}",final_app.metadata.refresh_message);
        if !final_app.metadata.refresh_message.contains("retired: Failed") || !final_app.metadata.refresh_message.contains("1 errors") {
            mismatches.push((mode,final_app.metadata.refresh_message.to_string()));
        }
        assert_eq!(owner.library.metrics().open_files,0);
        assert_eq!(owner.library.metrics().factory_filenames,0);
        frontend.join().unwrap();
    }
    assert!(mismatches.is_empty(),"Final same-request retirement messages must reflect late real SQL failure: {mismatches:?}");
}
