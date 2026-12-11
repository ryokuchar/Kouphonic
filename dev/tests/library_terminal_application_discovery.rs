// GPL-3.0-only. Isolated Application/SQL owners; no output device or refresh Closing scenario.
use super::*;
use crate::{test_support::Sandbox,worker::LibraryError};
fn wait(mut p:impl FnMut()->bool){let end=std::time::Instant::now()+Duration::from_secs(10);while !p(){assert!(std::time::Instant::now()<end);thread::yield_now();}}
fn history(s:&Sandbox,id:u64){
    let db=crate::database::Database::open(s.paths.clone()).unwrap();
    let (_,target)=db.begin_metadata_refresh(id,1).unwrap();assert_eq!(target,0);
    db.finish_metadata_refresh(&crate::import::ImportProgress{request_id:id,mapping_revision:1,status:crate::import::ImportStatus::Completed,..Default::default()}).unwrap();db.close().unwrap();
}
fn owner(s:&Sandbox)->Owner{super::super::tests::owner(s)}
fn finish(mut o:Owner,failed:bool){o.shared.closing.store(true,Ordering::Release);o.run();assert_eq!(o.view.shutdown_error.is_some(),failed);drop(o);}
fn terminal_tick(o:&mut Owner){wait(||{o.retries();o.view.library_failure.is_some()});o.metadata_tick();}
fn current(o:&Owner)->DetailsKey{DetailsKey{track:o.view.selected,query:o.view.query_generation,database:o.library.database_generation(),registry:o.view.fields.stamp,selection:o.metadata.selection}}
#[test]
fn terminal_discovery_unanswered_details_and_summary_do_not_retire_pending(){
    for details in [true,false]{
        let s=Sandbox::new("terminal-unanswered");history(&s,42);let mut o=owner(&s);
        if details{
            let path=s.paths.root().join("generated.wav");crate::import::tests::tagged_wav(&path,"Generated");
            let job=o.library.try_import(&path).unwrap();wait(||{let p=o.library.import_progress();p.request_id==job&&p.retired});
            o.view.selected=Some(TrackId::new(1).unwrap());o.metadata_visible(true);
        }
        crate::worker::metadata::terminal_discovery::arm_failure();o.metadata_tick();
        let request=o.metadata.pending.as_ref().unwrap().request();
        terminal_tick(&mut o);let total=o.request;
        for _ in 0..16{o.metadata_tick();}
        assert!(o.view.library_failure.as_ref().unwrap().contains("panicked"));assert!(o.view.selected.is_none());
        assert!(o.metadata.pending.is_some());assert_eq!(o.request,total);assert_eq!(o.view.metadata.details_pending,details);
        assert!(crate::worker::metadata::terminal_discovery::reserved(&o.library));
        assert!(!o.view.metadata.details_message.contains("Library unavailable"));
        println!("UNANSWERED details={details} state={:?} runtime_pending=true details_pending={} backend_reserved=true stationary_ticks=16 new_requests=0 details_message={:?} refresh_message={:?}",o.view.state,o.view.metadata.details_pending,o.view.metadata.details_message,o.view.metadata.refresh_message);
        // Request mismatch remains fenced even after failure.
        let key=current(&o);o.metadata_reply(MetadataDetailsResult{request_id:request+1,track:None,db_generation:key.database,result:Ok(DetailsResponse::Summary(None))},key);assert!(o.metadata.pending.is_some());
        if details{
            let page=MetadataDetails{track:TrackId::new(1).unwrap(),db_generation:key.database,metadata_revision:1,snapshot_revision:Some(1),applied_file_bytes:None,applied_modified_ns:None,applied_mapping_revision:Some(1),adapter:None,attempted_mapping_revision:Some(1),attempt_status:Some(AttemptStatus::Complete),values:vec![],next_after_value:None,retired:false};
            o.metadata_reply(MetadataDetailsResult{request_id:request,track:Some(page.track),db_generation:key.database,result:Ok(DetailsResponse::Page(page))},key);
            assert!(o.metadata.pending.is_none());assert!(o.view.metadata.details.is_none());assert!(!o.view.metadata.details_pending);
            println!("LATE_DETAILS old_track_page_rejected=true late_matching_reply_releases_pending=true");
        }
        finish(o,true);
    }
}
#[test]
fn terminal_discovery_buffered_summary_is_published_after_terminal_failure(){
    let s=Sandbox::new("terminal-buffered-summary");history(&s,42);let mut o=owner(&s);o.metadata_tick();
    assert!(matches!(o.metadata.pending,Some(PendingMetadata::Summary{..})));
    wait(||crate::worker::metadata::terminal_discovery::ready(&o.library));
    let before=o.view.metadata.refresh_message.clone();let (control,_)=o.library.import_test_owners();control.terminate(&LibraryError::InvalidSchema);
    terminal_tick(&mut o);
    assert!(o.view.library_failure.is_some());assert!(o.metadata.pending.is_none());assert_ne!(o.view.metadata.refresh_message,before);
    assert!(o.view.metadata.refresh_message.contains("Previous reread 42: complete"));
    println!("BUFFERED_SUMMARY state={:?} global_error_retained=true before={before:?} after={:?}",o.view.state,o.view.metadata.refresh_message);
    finish(o,true);
}
#[test]
fn terminal_discovery_closing_and_restart_do_not_transfer_old_mailbox_reply(){
    let s=Sandbox::new("terminal-owner-isolation");history(&s,42);let mut old=owner(&s);old.metadata_tick();
    let request=old.metadata.pending.as_ref().unwrap().request();wait(||crate::worker::metadata::terminal_discovery::ready(&old.library));
    old.shared.closing.store(true,Ordering::Release);old.run();
    assert!(old.view.shutdown_error.is_none());assert!(!old.view.metadata.refresh_message.contains("Previous reread 42"));
    assert_eq!(old.view.state,ApplicationState::Closed);drop(old);
    history(&s,43);let mut fresh=owner(&s);fresh.metadata_tick();let new_request=fresh.metadata.pending.as_ref().unwrap().request();assert_eq!(request,new_request);
    wait(||crate::worker::metadata::terminal_discovery::ready(&fresh.library));fresh.metadata_tick();
    assert!(fresh.view.metadata.refresh_message.contains("Previous reread 43: complete"));assert!(!fresh.view.metadata.refresh_message.contains("Previous reread 42"));
    println!("ISOLATION equal_numeric_request_ids={request} closing_did_not_poll_summary=true new_owner_observed_job=43 old_job_42_not_transferred=true");finish(fresh,false);
}
