// GPL-3.0-only. Pass-02 bounded Unicode/pagination control; included in snapshot only.
use super::*;
use crate::{metadata::text, test_support::Sandbox, worker::SourceKind};
use std::sync::atomic::AtomicBool;

fn flac(items:&[(String,String)])->Vec<u8> {
    let mut b=b"fLaC\0\0\0\x22".to_vec();
    let mut stream=[0;34];stream[..4].copy_from_slice(&[0,16,0,16]);
    stream[10..18].copy_from_slice(&((44100u64<<44)|(15<<36)|16).to_be_bytes());b.extend(stream);
    let mut comments=vec![0;4];comments.extend((items.len() as u32).to_le_bytes());
    for (key,value) in items {let v=format!("{key}={value}");comments.extend((v.len() as u32).to_le_bytes());comments.extend(v.as_bytes());}
    b.push(132);b.extend(&(comments.len() as u32).to_be_bytes()[1..]);b.extend(comments);b
}
#[test]
fn pass02_unicode_exact_snapshot_limit_row_and_byte_page_boundaries() {
    for wide in [false,true] {
        let s=Sandbox::new("pass02-unicode-pages");
        let items=if wide {
            (0..12).map(|_|("ARTIST".into(),"😀".repeat(1024))).collect::<Vec<_>>()
        } else {
            ["ARTIST","ALBUMARTIST","GENRE","COMPOSER"].into_iter().flat_map(|key|(0..32).map(move |_|(key.to_owned(),"😀".repeat(96)))).collect()
        };
        assert_eq!(items.iter().map(|(_,v)|v.len()).sum::<usize>(),text::MAX_SELECTED_BYTES);
        let path=s.paths.root().join("synthetic.flac");let bytes=flac(&items);std::fs::write(&path,&bytes).unwrap();
        let source=crate::import_source::identify(&path).unwrap();
        let outcome=text::read_source(&source,&text::Mapping::defaults(1).unwrap(),&AtomicBool::new(false));
        let text::ReadOutcome::Complete{snapshot,..}=outcome else {panic!("Valid bounded Unicode snapshot refused: {outcome:?}")};
        assert_eq!(snapshot.fields().iter().map(|f|f.values.len()).sum::<usize>(),items.len());
        let retained=snapshot.retained_capacity_bytes();
        let db=Database::open(s.paths.clone()).unwrap();let scan=db.begin_source(SourceKind::File,&source.path_key,&source.path_bytes).unwrap();
        let row=import::ImportRow{path_key:source.path_key.clone(),original_path:source.path_bytes.clone(),title:String::new(),artist:String::new(),album:String::new(),date:String::new(),sort_key:String::new(),search_key:String::new(),duration_frames:Some(16),sample_rate:Some(44100),channels:Some(1),file_bytes:Some(source.size as i64),modified_ns:Some(source.mtime_ns)};
        let attempt=metadata::TextAttempt{mapping:1,status:crate::worker::AttemptStatus::Complete,snapshot:Some(snapshot),source_guard:Some(crate::import_source::open_verified(&source).unwrap()),technical:None};
        db.apply_text_batch(&[row],&[attempt],Some(scan),&AtomicBool::new(false)).unwrap();
        let mut after=0;let mut expected=None;let mut seen=Vec::new();let mut pages=Vec::new();
        loop {
            let page=db.metadata_details(crate::query::TrackId::new(1).unwrap(),after,expected).unwrap().unwrap();assert!(!page.retired);
            expected=Some(page.metadata_revision);
            let charge=std::mem::size_of::<crate::worker::MetadataDetails>()+page.adapter.as_ref().map_or(0,String::capacity)+16*std::mem::size_of::<crate::worker::MetadataDetailValue>()+page.values.iter().map(|v|v.value.text.capacity()+v.value.selector.key().len()+v.value.selector.description().map_or(0,str::len)+v.value.warnings.capacity()*std::mem::size_of::<text::ValueWarning>()).sum::<usize>();
            assert!(charge<=32768);assert!(page.values.len()<=16);assert!(!page.values.is_empty());
            for value in &page.values {assert_eq!(value.value.text,if wide {"😀".repeat(1024)}else{"😀".repeat(96)});seen.push(value.index);}
            pages.push((page.values.len(),charge));
            match page.next_after_value {Some(next)=>{assert!(next>after);after=next;}None=>break}
            assert!(pages.len()<=16);
        }
        assert_eq!(seen,(0..items.len() as u32).collect::<Vec<_>>());
        let first=db.metadata_details(crate::query::TrackId::new(1).unwrap(),0,None).unwrap().unwrap();
        assert_eq!(first.metadata_revision,expected.unwrap());
        let stale=db.metadata_details(crate::query::TrackId::new(1).unwrap(),0,Some(expected.unwrap()+1)).unwrap().unwrap();assert!(stale.retired&&stale.values.is_empty());
        println!("UNICODE wide={wide} values={} selected_bytes=49152 snapshot_retained_capacity={retained} pages={pages:?}",items.len());
        assert_eq!(std::fs::read(path).unwrap(),bytes);db.close().unwrap();
    }
}
