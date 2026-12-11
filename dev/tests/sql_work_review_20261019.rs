// GPL-3.0-only. Independent SQL review controls; included only in a frozen graph.
// Parent module is the author's unchanged fixture/control module.
use super::*;

#[test]
fn sql_review_exact_date_text_changes_and_unchanged_commit_ack() {
    let s=Sandbox::new("sql-review-exact-date");let db=Database::open(s.paths.clone()).unwrap();
    let (row,initial)=generated(&s,"initial","Artist","2024",1);
    let scan=db.begin_source(SourceKind::File,&row.path_key,&row.original_path).unwrap();
    db.apply_text_batch(&[row],&[initial],Some(scan),&AtomicBool::new(false)).unwrap();
    for (offset,date,changed) in [(0," 2024 ",true),(1,"２０２４",true),(2,"２０２４",false),(3,"",true),(4,"",false)] {
        let job=400+offset;let (_,attempt)=generated(&s,&format!("exact-{job}"),"Artist",date,2);
        let (ceiling,_)=db.begin_metadata_refresh(job,2).unwrap();let target=db.metadata_target(0,ceiling).unwrap().unwrap();
        let before=db.revision().unwrap();let events=Arc::new(Mutex::new(Vec::<String>::new()));let record=events.clone();
        db.c().update_hook(Some(move |action:rusqlite::hooks::Action,_:&str,table:&str,_:i64|{record.lock().unwrap().push(format!("{action:?}:{table}"));}));
        assert!(db.commit_metadata_refresh(&target,job,None,&attempt,&AtomicBool::new(false)).unwrap());
        db.c().update_hook(None::<fn(rusqlite::hooks::Action,&str,&str,i64)>);
        let events=events.lock().unwrap();
        assert_eq!(events.iter().filter(|s|*s=="SQLITE_UPDATE:track_dates").count(),usize::from(changed));
        assert_eq!(events.iter().filter(|s|*s=="SQLITE_UPDATE:tracks").count(),1+usize::from(changed));
        let actual:(String,bool)=db.c().query_row("SELECT date,date_sort_key=kouphonic_key(date) FROM tracks JOIN track_dates ON track_id=id",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(actual,(date.into(),true));assert_eq!(db.revision().unwrap(),before+1);
        let page=db.metadata_details(target.id,0,None).unwrap().unwrap();
        assert_eq!(page.applied_mapping_revision,Some(2));assert_eq!(page.snapshot_revision,Some(before+1));
        let summary=db.metadata_summary().unwrap().unwrap();assert_eq!((summary.processed,summary.committed,summary.errors),(1,1,0));
        println!("EXACT_DATE job={job} changed={changed} date={date:?} revision_ack=true summary_ack=true");
    }
    db.close().unwrap();
}

fn legacy_path(p:&str)->Vec<u8>{p.encode_utf16().flat_map(u16::to_le_bytes).collect()}
fn legacy_row()->import::ImportRow {
    import::ImportRow{path_key:b"same-file-id".to_vec(),original_path:legacy_path(r"D:\one\original.wav"),title:"Title".into(),artist:"Artist".into(),album:"Album".into(),date:"2026".into(),sort_key:"title".into(),search_key:"title artist album".into(),duration_frames:Some(10),sample_rate:Some(48000),channels:Some(2),file_bytes:Some(100),modified_ns:Some(7)}
}
fn fixture_facts()->crate::metadata::technical::Facts {
    use crate::metadata::technical::*;
    // Explicit synthetic Facts matching every original fixture projection.
    // This SQL projection control does not claim filesystem/codec qualification.
    let source=crate::import_source::IdentifiedSource{path:r"D:\one\original.wav".into(),path_bytes:legacy_path(r"D:\one\original.wav"),path_key:b"same-file-id".to_vec(),size:100,mtime_ns:7};
    Facts::new(&source,Stream{backend:Backend::Symphonia,container:Container::Wave,codec:Codec::Pcm,profile:0,stream_id:0,stream_index:0,stream_count:1,default_audio_count:0,sample_rate:48000,channel_mask:3,native:Native::Integer{signed:true,container_bits:16,valid_bits:16},total_kind:TotalKind::Declared,total_frames:Some(10),trim:Trim::None,timebase_num:1,timebase_den:48000,capability_revision:5,spec_revision:1}).unwrap()
}
#[test]
fn sql_review_legacy_alias_missing_facts_cause_with_same_path_assertion() {
    for supply_facts in [false,true] {
        let s=Sandbox::new("sql-review-legacy-alias");let db=Database::open(s.paths.clone()).unwrap();
        let a=db.begin_source(SourceKind::Folder,b"D:\\one",&legacy_path(r"D:\one")).unwrap();
        db.apply_batch(&[legacy_row()],Some(a),&AtomicBool::new(false)).unwrap();
        let id=TrackId::new(1).unwrap();
        assert!(db.technical_facts(id).unwrap().is_none());
        assert!(matches!(db.source(id),Err(LibraryError::InvalidSource)),"The old fixture already refuses Source before any removal");
        if supply_facts {db.runtime_transaction(|tx|crate::database::technical::replace(tx,id.get(),&fixture_facts())).unwrap();}
        db.complete_root(a).unwrap();db.finalize_source(a,&AtomicBool::new(false)).unwrap();
        let b=db.begin_source(SourceKind::Folder,b"D:\\two",&legacy_path(r"D:\two")).unwrap();
        let mut alias=legacy_row();alias.original_path=legacy_path(r"D:\two\link.wav");
        db.apply_batch(&[alias],Some(b),&AtomicBool::new(false)).unwrap();
        db.complete_root(b).unwrap();db.finalize_source(b,&AtomicBool::new(false)).unwrap();
        let result=db.remove_source(SourceId::new(b.id).unwrap(),Some(id)).unwrap();assert!(result.watched_track_available);assert_eq!(result.deleted_tracks,0);
        let stored:Vec<u8>=db.c().query_row("SELECT original_path FROM tracks WHERE id=1",[],|r|r.get(0)).unwrap();assert_eq!(stored,legacy_path(r"D:\one\original.wav"));
        if supply_facts {
            // Identical assertion to the failing legacy test; no assertion removed.
            assert_eq!(db.source(id).unwrap().unwrap().path.to_string_lossy(),r"D:\one\original.wav");
        }else{assert!(matches!(db.source(id),Err(LibraryError::InvalidSource)));}
        println!("LEGACY_ALIAS facts_supplied={supply_facts} stored_path_preserved=true original_source_path_assertion_passes={supply_facts}");
        db.close().unwrap();
    }
}
