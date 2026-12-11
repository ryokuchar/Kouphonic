// GPL-3.0-only. Actual metadata owner/SQLite mailbox, simulated output only.
use super::*;
use crate::test_support::Sandbox;
fn wait(mut predicate:impl FnMut()->bool) {
    let deadline=std::time::Instant::now()+Duration::from_secs(10);
    while !predicate(){assert!(std::time::Instant::now()<deadline);thread::yield_now();}
}
#[test]
fn pass02_unrelated_revision_churn_restarts_playing_before_selected_details_then_settles() {
    let s=Sandbox::new("pass02-mailbox-churn");
    let source=super::super::tests::wav(&s.paths.root().join("playing.wav"));let id=source.anchor.id();
    let format=DecoderFormat{sample_rate:48000,channels:2,bits_per_sample:16,total_frames:64};
    let output=Arc::new(super::super::correction_tests::Simulation::default());
    let mut owner=super::super::tests::owner(&s);
    let mut playback=super::super::correction_tests::create_playback(output.clone(),owner.audio_engine.handle(),OpenRequest{mode:OutputMode::Exclusive,endpoint:EndpointPolicy::Default,exclusive_format:Some(ExclusiveFormat::Pcm16.native(format))}).unwrap();
    super::super::correction_tests::play_test_source(&mut owner,&mut playback,&source.path,format);
    wait(||playback.snapshot().source_session!=0);
    owner.view.playing=Some(id);owner.view.selected=Some(id);
    let pin=std::fs::File::open(&source.path).unwrap();owner.selected_source=Some((source,format,pin));owner.playback=Some(playback);
    owner.metadata_visible(true);owner.view.playing_title="Retained old label".into();owner.metadata_tick();
    let before=owner.playback.as_ref().unwrap().snapshot();
    let mut playing_requests=0;
    for round in 0..8 {
        assert!(matches!(owner.metadata.pending,Some(PendingMetadata::Playing{..})));
        playing_requests+=1;
        wait(||crate::worker::metadata::pass02::ready(&owner.library));
        let folder=s.paths.root().join(format!("empty-{round}"));std::fs::create_dir(&folder).unwrap();
        let job=owner.library.try_import(&folder).unwrap();
        wait(||{let p=owner.library.import_progress();p.request_id==job&&p.retired});
        owner.metadata_tick();
        assert!(owner.view.metadata.details.is_none());assert!(owner.metadata.wanted.is_some());
        assert_eq!(&*owner.view.playing_title,"Retained old label");
    }
    println!("CHURN unrelated_empty_imports=8 discarded_playing_reads={playing_requests} selected_requests=0 details_available=false");
    let mut completion_ticks=0;
    while owner.view.metadata.details.is_none() {
        if owner.metadata.pending.is_some(){wait(||crate::worker::metadata::pass02::ready(&owner.library));}
        owner.metadata_tick();completion_ticks+=1;assert!(completion_ticks<=4);
    }
    let settled_request=owner.request;
    for _ in 0..32 {owner.metadata_tick();}
    assert_eq!(owner.request,settled_request,"Stationary labels/details must settle");
    let after=owner.playback.as_ref().unwrap().snapshot();
    assert_eq!((before.generation,before.source_session,before.played_position_frames),(after.generation,after.source_session,after.played_position_frames));
    println!("SETTLED completion_ticks={completion_ticks} stationary_ticks=32 new_stationary_requests=0 source_session_generation_position_unchanged=true");
    owner.close_output();owner.shared.closing.store(true,Ordering::Release);owner.run();assert!(owner.view.shutdown_error.is_none());
}
#[test]
fn pass02_label_prefix_preserves_four_byte_scalars_at_limits() {
    let mut title=LabelPrefix::new(96);let mut artist=LabelPrefix::new(48);
    title.value(&"😀".repeat(1024));artist.value(&"😀".repeat(1024));artist.value("unused");
    assert_eq!((title.text.len(),title.text.chars().count(),title.text.capacity()),(384,96,384));
    assert_eq!((artist.text.len(),artist.text.chars().count(),artist.text.capacity()),(192,48,192));
    println!("PREFIX title_bytes=384 title_scalars=96 artist_bytes=192 artist_scalars=48 no_capacity_growth=true");
}
