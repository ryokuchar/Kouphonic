// GPL-3.0-only. Missing independent last-good-history and mixed-width UTF-8 edges.
use super::*;
fn summary_identity(reply:&MetadataDetailsResult)->(u64,u64,u8,u64,u64,u64,u64,u64,u64,String){
    let Ok(DetailsResponse::Summary(Some(s)))=&reply.result else {panic!("Expected genuine persisted Summary")};
    (s.job_id,s.mapping_revision,s.status,s.target,s.processed,s.committed,s.errors,s.offline,s.stale,s.adapter.clone())
}
#[test]
fn sf01_review_last_good_history_survives_read_failure_and_mixed_utf8_errors(){
    let s=Sandbox::new("sf01-independent-last-good");history(&s,42);let mut o=owner(&s);
    admit(&mut o,false);let first=response(&o);let persisted=summary_identity(&first);dispatch(&mut o,first);
    assert!(o.view.metadata.refresh_message.contains("Previous reread 42: complete"));
    let request=admit(&mut o,true);let denied=response(&o);assert!(matches!(denied.result,Err(LibraryError::Sql(_))));dispatch(&mut o,denied);
    let unavailable=o.view.metadata.refresh_message.clone();assert!(unavailable.contains("history unavailable"));assert!(unavailable.contains("metadata_job"));
    assert!(o.view.library_failure.is_none());assert_eq!(o.view.state,ApplicationState::Ready);
    let recovered=admit(&mut o,false);assert!(recovered>request);let next=response(&o);assert_eq!(summary_identity(&next),persisted);dispatch(&mut o,next);
    assert!(o.view.metadata.refresh_message.contains("Previous reread 42: complete"));assert!(!o.view.metadata.refresh_message.contains("unavailable"));
    println!("REVIEW_LAST_GOOD genuine_summary_unchanged_after_genuine_read_denial=true later_success_clears_error=true new_request={recovered}");
    let mut lengths=Vec::new();
    for pad in 0..4{
        admit(&mut o,false);let mut reply=response(&o);assert_eq!(summary_identity(&reply),persisted);
        reply.result=Err(LibraryError::Io(std::io::Error::other(format!("Mixed UTF-8 cause {}: {}","x".repeat(pad),"é雪😀".repeat(400)))));
        dispatch(&mut o,reply);let text=&o.view.metadata.refresh_message;
        assert!(text.starts_with("Metadata reread history unavailable:"));assert!(text.contains("Mixed UTF-8 cause"));assert!(!text.contains('\u{FFFD}'));
        assert!((2045..=2048).contains(&text.len()));lengths.push(text.len());
        assert!(o.metadata.pending.is_none());assert!(o.metadata.summary_requested);assert!(o.view.library_failure.is_none());
    }
    let final_request=admit(&mut o,false);let final_reply=response(&o);assert_eq!(summary_identity(&final_reply),persisted);dispatch(&mut o,final_reply);
    assert!(o.view.metadata.refresh_message.contains("Previous reread 42: complete"));assert!(!o.view.metadata.refresh_message.contains("unavailable"));
    println!("REVIEW_UTF8 mixed_two_three_four_byte_scalars=true bounded_message_lengths={lengths:?} final_persisted_summary_unchanged=true final_success_request={final_request}");
    // All re-admissions use existing test-only mailbox helpers. This does not
    // create or claim a product Summary Retry action.
    finish(o,false);
}
