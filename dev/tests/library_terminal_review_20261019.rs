// GPL-3.0-only. Independent missing edges; reuse author fixtures, not assertions.
use super::*;

#[test]
fn lt01_review_actual_buffered_details_terminal_wins_and_unicode_cause_survives() {
    let s=Sandbox::new("lt01-review-buffered-details");let mut o=owner(&s);let track=selected(&mut o,&s);
    o.metadata_tick();let request=o.metadata.pending.as_ref().unwrap().request();
    wait(||crate::worker::metadata::terminal_repair::ready(&o.library));
    let reply=o.library.poll_metadata_details().unwrap();assert!(matches!(&reply.result,Ok(DetailsResponse::Page(page))if page.track==track));
    let key=current(&o);let(control,_)=o.library.import_test_owners();
    control.terminate(&LibraryError::Io(std::io::Error::other(format!("Generated terminal cause: {}","😀".repeat(1024)))));
    o.metadata_reply(reply,key);
    assert_eq!(o.view.state,ApplicationState::Error);assert!(o.metadata.pending.is_none());assert!(!o.view.metadata.details_pending);assert!(o.view.metadata.details.is_none());
    let original=o.view.library_failure.clone().unwrap();assert!(original.contains("Generated terminal cause:"));assert_eq!(o.view.error.as_ref(),Some(&original));
    let message=o.view.metadata.details_message.clone();assert!(message.contains("unavailable"));assert!(message.contains("Generated terminal cause:"));assert!(message.len()<=2048);assert!(!message.contains('\u{FFFD}'));
    o.metadata_reply(MetadataDetailsResult{request_id:request,track:Some(track),db_generation:key.database,result:Err(LibraryError::Io(std::io::Error::other("Later unrelated error")))},key);
    o.library_terminated("Second terminal must not replace the first".into());
    for _ in 0..8{o.metadata_tick();}
    assert_eq!(o.view.metadata.details_message,message);assert_eq!(o.view.library_failure.as_ref(),Some(&original));assert_eq!(o.view.error.as_ref(),Some(&original));
    println!("REVIEW_BUFFERED_DETAILS actual_page_rejected_after_terminal=true unicode_message_bytes={} first_error_sticky=true late_error_cannot_overwrite=true",message.len());finish(o,true);
}

#[test]
fn lt01_review_unrelated_application_error_does_not_block_current_metadata() {
    for details in [true,false]{
        let s=Sandbox::new("lt01-review-generic-error");if !details{history(&s,42);}let mut o=owner(&s);let track=details.then(||selected(&mut o,&s));
        o.metadata_tick();wait(||crate::worker::metadata::terminal_repair::ready(&o.library));
        o.view.state=ApplicationState::Error;o.view.error=Some("Generated non-library presentation error".into());let original=o.view.error.clone();
        o.metadata_tick();assert!(o.view.library_failure.is_none());assert_eq!(o.view.state,ApplicationState::Error);assert_eq!(o.view.error,original);assert!(o.metadata.pending.is_none());
        if let Some(track)=track{assert_eq!(o.view.metadata.details.as_ref().unwrap().track,track);assert!(!o.view.metadata.details_pending);}else{assert!(o.view.metadata.refresh_message.contains("Previous reread 42: complete"));}
        println!("REVIEW_GENERIC_ERROR details={details} current_reply_accepted=true unrelated_error_retained=true library_failure=false");finish(o,false);
    }
}

#[test]
fn sf01_nonfatal_summary_sql_denial_is_visible_and_one_shot() {
    let s=Sandbox::new("lt01-review-summary-denial");history(&s,42);let mut o=owner(&s);
    crate::worker::metadata::terminal_repair::independent_review::arm_summary_denial();
    let before=o.view.metadata.refresh_message.clone();o.metadata_tick();let request=o.metadata.pending.as_ref().unwrap().request();
    wait(||crate::worker::metadata::terminal_repair::ready(&o.library));let reply=o.library.poll_metadata_details().unwrap();
    assert!(matches!(reply.result,Err(LibraryError::Sql(_))));let observed=format!("{:?}",reply.result);let key=current(&o);o.metadata_reply(reply,key);
    assert!(crate::worker::metadata::terminal_repair::independent_review::denial_seen());assert!(o.view.library_failure.is_none());assert_eq!(o.view.state,ApplicationState::Ready);
    assert!(o.metadata.pending.is_none());assert!(o.metadata.summary_requested);assert_ne!(o.view.metadata.refresh_message,before);
    assert!(o.view.metadata.refresh_message.starts_with("Metadata reread history unavailable:"));assert!(o.view.metadata.refresh_message.contains("metadata_job"));assert!(o.view.metadata.refresh_message.len()<=2048);
    let failure=o.view.metadata.refresh_message.clone();for _ in 0..16{o.metadata_tick();}assert_eq!(o.request,request);assert_eq!(o.view.metadata.refresh_message,failure);
    println!("SF01_SUMMARY_DENIAL actual_error={observed} visible_message={:?} pending=false summary_requested=true stationary_ticks=16 new_requests=0",o.view.metadata.refresh_message);
    // Test-only explicit mailbox re-admission; production keeps its one-shot
    // latch and exposes no Summary Retry UI/API.
    let retry=o.next_request();assert!(retry>request);o.library.try_metadata_refresh_summary(retry).unwrap();o.metadata.pending=Some(PendingMetadata::Summary{request:retry});
    wait(||crate::worker::metadata::terminal_repair::ready(&o.library));o.metadata_tick();assert!(o.metadata.pending.is_none());assert!(o.view.metadata.refresh_message.contains("Previous reread 42: complete"));assert!(!o.view.metadata.refresh_message.contains("unavailable"));
    assert!(o.view.library_failure.is_none());assert_eq!(o.view.state,ApplicationState::Ready);
    println!("SF01_SQL_RECOVERY new_request={retry} actual_success_clears_actual_sql_failure=true");finish(o,false);
}
