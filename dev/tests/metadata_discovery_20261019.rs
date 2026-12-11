// GPL-3.0-only. Discovery-only child module compiled in a frozen source copy.
use super::*;
use crate::{metadata::text, test_support::Sandbox, worker::{SourceId, SourceKind}};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}};

fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = id.to_vec();
    v.extend((payload.len() as u32).to_le_bytes());
    v.extend(payload);
    if payload.len() % 2 != 0 { v.push(0); }
    v
}
fn wav(tags: &[u8]) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    body.extend(chunk(b"fmt ", &[1,0,1,0,0x44,0xac,0,0,0x88,0x58,1,0,2,0,16,0]));
    body.extend(tags);
    body.extend(chunk(b"data", &[0;32]));
    chunk(b"RIFF", &body)
}
fn id3_custom(payload: &[u8]) -> Vec<u8> {
    let mut frame = b"TXXX".to_vec();
    assert!(payload.len() < 128);
    frame.extend([0,0,0,payload.len() as u8,0,0]);
    frame.extend(payload);
    let mut tag = b"ID3\x04\0\0".to_vec();
    tag.extend([0,0,0,frame.len() as u8]);
    tag.extend(frame);
    chunk(b"id3 ", &tag)
}

#[test]
fn discovery_custom_utf16_odd_description_boundary() {
    let s = Sandbox::new("discovery-custom-boundary");
    let mapping = text::Mapping::new(1, vec![text::Selector::new(text::Family::Id3v2, "TXXX", Some("A")).unwrap()]).unwrap();
    // Encoding 1 needs a BOM. No terminator is present, and the final odd byte
    // follows a complete description. Check the original byte-consumption fence.
    for (label, payload) in [
        ("valid", vec![1,255,254,65,0,0,0,255,254,66,0]),
        ("odd-description", vec![1,255,254,65,0,255]),
        ("odd-content", vec![1,255,254,65,0,0,0,255,254,66,0,255]),
    ] {
        let bytes = wav(&id3_custom(&payload));
        let path = s.paths.root().join(format!("{label}.wav"));
        std::fs::write(&path, &bytes).unwrap();
        let source = crate::import_source::identify(&path).unwrap();
        let outcome = text::read_source(&source, &mapping, &AtomicBool::new(false));
        println!("CUSTOM {label}: {outcome:?}");
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        if label == "valid" { assert!(matches!(outcome, text::ReadOutcome::Complete { .. })); }
        // Observational control: retain surprising outcomes, do not assert a fix.
    }
}

#[test]
fn discovery_empty_source_prune_work_scales_with_unrelated_tracks() {
    for count in [32u64, 8192] {
        let s = Sandbox::new("discovery-prune-cost");
        let db = Database::open(s.paths.clone()).unwrap();
        db.c().execute("INSERT INTO sources(id,path_key,original_path,kind) VALUES(1,x'01',x'4100',0),(2,x'02',x'4200',0)", []).unwrap();
        db.runtime_transaction(|tx| {
            for id in 1..=count {
                let key = id.to_le_bytes().to_vec();
                tx.execute("INSERT INTO tracks(id,path_key,original_path,title,artist,album,sort_key,search_key) VALUES(?1,?2,x'4100','','','','','')", rusqlite::params![id,key])?;
                tx.execute("INSERT INTO source_memberships VALUES(1,?1,x'4100',1,0)", [id])?;
            }
            Ok(())
        }).unwrap();
        let calls = Arc::new(AtomicU64::new(0));
        let counter = calls.clone();
        db.c().progress_handler(1, Some(move || { counter.fetch_add(1, Ordering::Relaxed); false }));
        let result = db.remove_source(SourceId::new(2).unwrap(), None).unwrap();
        db.c().progress_handler(0, None::<fn()->bool>);
        let work = calls.load(Ordering::Relaxed);
        assert_eq!(result.deleted_tracks, 0);
        assert_eq!(db.c().query_row("SELECT count(*) FROM tracks", [], |r| r.get::<_,u64>(0)).unwrap(), count);
        println!("PRUNE tracks={count} removed_memberships=0 deleted_tracks=0 sqlite_progress_every_1={work}");
        assert!(work > count * 10);
        db.close().unwrap();
    }
}

#[test]
fn discovery_identical_text_refresh_date_trigger_updates_track() {
    let s = Sandbox::new("discovery-date-write");
    let path = s.paths.root().join("generated.wav");
    let mut info = b"INFO".to_vec();
    info.extend(chunk(b"IART", b"Artist\0"));
    info.extend(chunk(b"ICRD", b"2024\0"));
    let bytes = wav(&chunk(b"LIST", &info));
    std::fs::write(&path, &bytes).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    let db = Database::open(s.paths.clone()).unwrap();
    let scan = db.begin_source(SourceKind::File, &source.path_key, &source.path_bytes).unwrap();
    let mapping = text::Mapping::defaults(1).unwrap();
    let attempt = || metadata::TextAttempt::read(text::read_source(&source, &mapping, &AtomicBool::new(false)),1);
    let row = import::ImportRow { path_key: source.path_key.clone(), original_path: source.path_bytes.clone(), title:String::new(),artist:String::new(),album:String::new(),date:String::new(),sort_key:String::new(),search_key:String::new(),duration_frames:Some(16),sample_rate:Some(44100),channels:Some(1),file_bytes:Some(source.size as i64),modified_ns:Some(source.mtime_ns) };
    db.apply_text_batch(&[row], &[attempt()], Some(scan), &AtomicBool::new(false)).unwrap();
    let (ceiling,_) = db.begin_metadata_refresh(99,1).unwrap();
    let target = db.metadata_target(0,ceiling).unwrap().unwrap();
    let updates = Arc::new(Mutex::new(Vec::<String>::new()));
    let hook = updates.clone();
    db.c().update_hook(Some(move |action:rusqlite::hooks::Action, _: &str, table:&str, _:i64| { hook.lock().unwrap().push(format!("{action:?}:{table}")); }));
    assert!(db.commit_metadata_refresh(&target,99,None,&attempt(),&AtomicBool::new(false)).unwrap());
    db.c().update_hook(None::<fn(rusqlite::hooks::Action,&str,&str,i64)>);
    let events = updates.lock().unwrap();
    println!("IDENTICAL_REFRESH events={events:?}");
    assert!(events.iter().any(|s| s == "SQLITE_UPDATE:track_dates"));
    assert_eq!(events.iter().filter(|s| *s == "SQLITE_UPDATE:tracks").count(),2);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    drop(events);
    db.close().unwrap();
}

struct CountedProbe { calls: AtomicU64, busy: AtomicBool }
impl crate::metadata::technical::Probe for CountedProbe {
    fn probe(&self, source:&crate::import_source::IdentifiedSource, _: &AtomicBool) -> Result<crate::metadata::technical::Facts, crate::metadata::technical::ProbeError> {
        use crate::metadata::technical::*;
        self.calls.fetch_add(1,Ordering::Relaxed);
        if self.busy.load(Ordering::Acquire) { return Err(ProbeError::Busy); }
        Facts::new(source, Stream {backend:Backend::Symphonia,container:Container::Wave,codec:Codec::Pcm,profile:0,stream_id:0,stream_index:0,stream_count:1,default_audio_count:0,sample_rate:44100,channel_mask:4,native:Native::Integer{signed:true,container_bits:16,valid_bits:16},total_kind:TotalKind::Declared,total_frames:Some(16),trim:Trim::None,timebase_num:1,timebase_den:44100,capability_revision:5,spec_revision:1})
    }
}
fn wait(mut p:impl FnMut()->bool) {
    let deadline=std::time::Instant::now()+std::time::Duration::from_secs(10);
    while !p() { assert!(std::time::Instant::now()<deadline); std::thread::yield_now(); }
}
fn retired(w:&crate::worker::LibraryWorker,id:u64)->crate::import::ImportProgress {
    wait(|| { let p=w.import_progress(); p.request_id==id && p.retired });
    w.import_progress()
}
fn artist(w:&crate::worker::LibraryWorker)->Option<String> {
    w.try_metadata_details(crate::query::TrackId::new(1).unwrap(),0,None,7).unwrap();
    let mut reply=None;
    wait(|| {reply=w.poll_metadata_details();reply.is_some()});
    let crate::worker::DetailsResponse::Page(p)=reply.unwrap().result.unwrap() else {panic!("No current details")};
    p.values.into_iter().find(|v|v.field==text::FieldId::Artist).map(|v|v.value.text)
}
fn custom_mapping(revision:u64)->text::Mapping {
    text::Mapping::new(revision,vec![text::Selector::new(text::Family::Id3v2,"TXXX",Some("A")).unwrap()]).unwrap()
}
fn close(mut w:crate::worker::LibraryWorker) {
    w.request_shutdown();w.finish_shutdown().unwrap();
    assert_eq!(w.metrics().open_files,0);
}

#[test]
fn discovery_malformed_custom_refresh_clears_last_good() {
    let s=Sandbox::new("discovery-malformed-clear");
    let path=s.paths.root().join("source.wav");
    let original=wav(&id3_custom(&[1,255,254,65,0,0,0,255,254,66,0]));
    std::fs::write(&path,&original).unwrap();
    let w=crate::worker::LibraryWorker::start(s.paths.clone()).unwrap();
    let probe=Arc::new(CountedProbe{calls:AtomicU64::new(0),busy:AtomicBool::new(false)});
    w.install_technical_probe(probe.clone()).unwrap();
    let imported=retired(&w,w.try_import_with_mapping(&path,custom_mapping(1)).unwrap());
    assert_eq!(imported.errors,0);
    assert_eq!(artist(&w),Some("B".into()));
    let malformed=wav(&id3_custom(&[1,255,254,65,0,255]));
    // This is a newly generated task-owned media fixture, never user music.
    std::fs::write(&path,&malformed).unwrap();
    let refreshed=retired(&w,w.try_refresh_metadata(custom_mapping(1)).unwrap());
    let after=artist(&w);
    println!("MALFORMED_CLEAR before=Some(B) after={after:?} progress={refreshed:?} probe_calls={}",probe.calls.load(Ordering::Relaxed));
    assert_eq!(after,None,"Observational red-case confirmation; malformed read clears last-good artist");
    assert_eq!(refreshed.committed,1);
    assert_eq!(refreshed.errors,0);
    assert_eq!(std::fs::read(path).unwrap(),malformed);
    close(w);
}

#[test]
fn discovery_hardlink_alias_reprobes_and_reapplies_new_mapping() {
    let s=Sandbox::new("discovery-alias-reread");
    let path=s.paths.root().join("source.wav");
    let alias=s.paths.root().join("alias.wav");
    let bytes=wav(&id3_custom(&[1,255,254,65,0,0,0,255,254,66,0]));
    std::fs::write(&path,&bytes).unwrap();
    std::fs::hard_link(&path,&alias).unwrap();
    let a=crate::import_source::identify(&path).unwrap();
    let b=crate::import_source::identify(&alias).unwrap();
    assert_eq!((&a.path_key,a.size,a.mtime_ns),(&b.path_key,b.size,b.mtime_ns));
    assert_ne!(a.path_bytes,b.path_bytes);
    let w=crate::worker::LibraryWorker::start(s.paths.clone()).unwrap();
    let probe=Arc::new(CountedProbe{calls:AtomicU64::new(0),busy:AtomicBool::new(false)});
    w.install_technical_probe(probe.clone()).unwrap();
    retired(&w,w.try_import_with_mapping(&path,custom_mapping(1)).unwrap());
    assert_eq!(artist(&w),Some("B".into()));
    let alias_run=retired(&w,w.try_import_with_mapping(&alias,text::Mapping::new(2,vec![]).unwrap()).unwrap());
    let after=artist(&w);
    println!("ALIAS before=Some(B) after={after:?} probe_calls={} progress={alias_run:?}",probe.calls.load(Ordering::Relaxed));
    assert_eq!(after,None);
    assert_eq!(probe.calls.load(Ordering::Relaxed),2);
    assert_eq!(alias_run.unchanged,0);
    // Finalization picks source 1's retained original path. That path is a
    // negative control; the differing alias still pointlessly asks the decoder.
    probe.busy.store(true,Ordering::Release);
    let same_run=retired(&w,w.try_import_with_mapping(&path,custom_mapping(3)).unwrap());
    assert_eq!(same_run.unchanged,1);
    assert_eq!(probe.calls.load(Ordering::Relaxed),2);
    let busy_run=retired(&w,w.try_import_with_mapping(&alias,custom_mapping(3)).unwrap());
    println!("ALIAS_BUSY probe_calls={} progress={busy_run:?}",probe.calls.load(Ordering::Relaxed));
    assert_eq!(busy_run.last_issue,crate::import::ImportIssue::TechnicalBusy);
    assert_eq!(probe.calls.load(Ordering::Relaxed),3);
    assert_eq!(std::fs::read(path).unwrap(),bytes);
    close(w);
}

#[test]
fn discovery_real_symphonia_admits_malformed_custom_wave() {
    let s=Sandbox::new("discovery-real-technical");
    for (label,payload) in [
        ("valid",vec![1,255,254,65,0,0,0,255,254,66,0]),
        ("odd-description",vec![1,255,254,65,0,255]),
        ("odd-content",vec![1,255,254,65,0,0,0,255,254,66,0,255]),
    ] {
        let path=s.paths.root().join(format!("{label}.wav"));
        let bytes=wav(&id3_custom(&payload));
        std::fs::write(&path,&bytes).unwrap();
        let source=crate::import_source::identify(&path).unwrap();
        let inspection=crate::decoder_provider::inspect(source.clone(),crate::decoder_core::Cancellation::default()).unwrap();
        let facts=crate::metadata::technical::Facts::from_symphonia(&source,inspection.technical().unwrap()).unwrap();
        assert_eq!(facts.stream.text_coverage(),crate::metadata::technical::TextCoverage::Policy3);
        println!("REAL_TECH {label}: backend={:?} container={:?} native={:?} frames={:?}",facts.stream.backend,facts.stream.container,facts.stream.native,facts.stream.total_frames);
        drop(inspection);
        let result=text::read_source(&source,&custom_mapping(1),&AtomicBool::new(false));
        println!("REAL_TECH_TEXT {label}: {result:?}");
        assert!(matches!(result,text::ReadOutcome::Complete{..}));
        assert_eq!(std::fs::read(path).unwrap(),bytes);
    }
}
