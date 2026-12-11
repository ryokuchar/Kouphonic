// GPL-3.0-only. Actual selected common Frame/Packet roots only.
use super::*;
use common_children as ch;
use std::sync::{Arc,Mutex};
fn pcm(o:backing::Owner)->codec_root::CodecRoot<ffmpeg_next::codec::context::Context>{
 let codec=unsafe{ffmpeg_sys_next::avcodec_find_decoder(ffmpeg_sys_next::AVCodecID::AV_CODEC_ID_PCM_S16LE)};let mut p=unsafe{codec_root::CodecRoot::new(o,codec)}.unwrap();
 unsafe{(*p.as_mut_ptr()).thread_count=1;(*p.as_mut_ptr()).sample_rate=7350;ffmpeg_sys_next::av_channel_layout_default(&mut (*p.as_mut_ptr()).ch_layout,1);}p
}
struct ResetLimit;impl Drop for ResetLimit{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}}}
struct Close(&'static slot::Slot,u64);impl Drop for Close{fn drop(&mut self){let _=self.0.close(self.1);}}
fn arm_order(o:backing::Owner,sites:Vec<u32>,seen:Arc<Mutex<Vec<u32>>>){
 if let Some((&site,rest))=sites.split_first(){let rest=rest.to_vec();ch::AFTER_FREE.with(|h|*h.borrow_mut()=Some((site,Box::new(move||{
  let c=o.ledger.counts();let row=c.common.children.0[(site-2) as usize];assert_eq!((row.counts.bytes,row.counts.count,row.counts.pending),(ch::REQUESTS[(site-2) as usize],1,0));assert_eq!(c.common.counts.bytes,240);assert_eq!(c.codec.bytes,864);assert_eq!(row.frees,0);seen.lock().unwrap().push(site);arm_order(o,rest,seen);
 }))));}
}
#[test] fn common_children_layout(){println!("COMMON_CHILD_LAYOUT Slot={} State={} Io={} Common={} ChildRow={} Children={}",size_of::<slot::Slot>(),size_of::<State>(),size_of::<decode::Io>(),size_of::<common_root::Common>(),size_of::<common_children::Row>(),size_of::<common_children::Children>());}
#[test] fn common_children_actual_all_sites_and_original_free_order(){
 let o=backing::Owner::fresh_test();let mut root=pcm(o).open_audio().unwrap();let c=o.ledger.counts();
 for (i,row) in c.common.children.0.iter().enumerate(){assert_eq!((row.counts.bytes,row.counts.count,row.counts.pending,row.reserve_calls,row.creates),(ch::REQUESTS[i],1,0,1,1));}
 let seen=Arc::new(Mutex::new(Vec::new()));arm_order(o,vec![2,3,5,4],seen.clone());let final_seen=seen.clone();common_root::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||{let c=o.ledger.counts();assert!(c.common.children.retired());assert_eq!(c.common.counts.bytes,240);final_seen.lock().unwrap().push(1);})));
 root.retire().unwrap();assert_eq!(*seen.lock().unwrap(),vec![2,3,5,4,1]);assert!(o.ledger.counts().common.retired());for row in o.ledger.counts().common.children.0{assert_eq!((row.creates,row.frees,row.counts.peak_count),(1,1,1));}
 println!("COMMON_CHILD_ORDER actual_Frame416_Packet104x3=true free_order2_3_5_4_1=true original_parent864_live_at_child_hold=true peak1_each=true");
}
#[test] fn common_children_each_reserve_actual_null_rollback_and_commit_refusal(){
 for site in 2..=5 {for mode in 0..4{
  let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();let _close=Close(s,id);let publication=s.test_publication(id).unwrap();let reset=ResetLimit;
  if mode==0{ch::REFUSE_RESERVE.with(|v|v.set(site));}
  if mode==1||mode==2{
   ch::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some((site,Box::new(move||{let c=s.counts();let r=c.common.children.0[(site-2) as usize];assert_eq!((r.counts.bytes,r.counts.count,r.counts.pending),(ch::REQUESTS[(site-2) as usize],1,1));unsafe{ffmpeg_sys_next::av_max_alloc(if site==2{300}else{1})};}))));
   ch::AFTER_NULL.with(|h|*h.borrow_mut()=Some((site,Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}))));
   if mode==2{ch::REFUSE_ROLLBACK.with(|v|v.set(site));}
  }
  if mode==3{ch::REFUSE_COMMIT.with(|v|v.set(site));ch::AFTER_PENDING_FREE.with(|h|*h.borrow_mut()=Some((site,Box::new(move||{let c=s.counts();let row=c.common.children.0[(site-2) as usize];assert_eq!((row.counts.bytes,row.counts.count,row.counts.pending,row.refused_commit_frees),(ch::REQUESTS[(site-2) as usize],1,1,0));}))));}
  let status=md5_root_tests::construct(s,id);drop(reset);assert_ne!(status,OK);assert_eq!(s.test_publication(id).unwrap(),publication);let fault=s.diagnostic(id).unwrap().fault.unwrap();let c=s.counts();let target=c.common.children.0[(site-2) as usize];
  assert_eq!((target.reserve_calls,target.creates),(1,0));if mode==0{assert_eq!(status,LIMIT);}if mode==1||mode==2{assert_eq!(fault.native,-12);assert!(c.common.primary.is_none(),"cleanup-induced refusal at paired second site must not mask native ENOMEM");}if mode==3{assert_eq!(status,POISONED);assert!(fault.message.contains("commit invariant"));assert_eq!(target.refused_commit_frees,1);}
  assert_eq!((target.counts.bytes,target.counts.count,target.counts.pending),(if mode<2{0}else{ch::REQUESTS[(site-2) as usize]},usize::from(mode>=2),usize::from(mode>=2)));
  assert!(c.common.counts.retired()&&c.codec.retired()&&c.frames.retired()&&c.md5.retired()&&c.avio.retired()&&c.buffers.retired()&&c.format.retired());assert_eq!((c.bytes,c.count,c.pending),(0,0,0));
  for (i,row) in c.common.children.0.iter().enumerate(){if i!=(site-2) as usize{assert!(row.counts.retired());}}
  // The paired second original call site is visited even after first failure.
  if site==2||site==4{let second=c.common.children.0[(site-1) as usize];assert_eq!(second.reserve_calls,1);assert_eq!(second.creates,u64::from(mode<2));assert_eq!(second.frees,u64::from(mode<2));}
  assert_eq!(s.close(id),if mode>=2{POISONED}else{OK});let after=s.counts();let calls=m.calls;assert_eq!(s.close(id),if mode>=2{POISONED}else{OK});assert_eq!(s.counts(),after);assert_eq!(m.calls,calls);
 }}
 println!("COMMON_CHILD_FAILURE four_sites_reserve_refusal_actual_native_NULL_rollback_refusal_allocated_commit_refusal=true no_publication=true original_ENOMEM_preserved=true paired_second_sites_visited=true original_commit_free_once_pending_charge_retained=true");
}
#[test] fn common_children_each_actual_free_credit_and_sole_pinned_charge(){
 for site in 2..=5{for refuse in [false,true]{let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();let _close=Close(s,id);assert_eq!(md5_root_tests::construct(s,id),OK);
  if refuse{ch::REFUSE_CREDIT.with(|v|v.set(site));}ch::AFTER_FREE.with(|h|*h.borrow_mut()=Some((site,Box::new(move||{let x=s.counts();let row=x.common.children.0[(site-2) as usize];assert_eq!((row.counts.bytes,row.counts.pending,row.frees),(ch::REQUESTS[(site-2) as usize],0,0));assert_eq!((x.common.counts.bytes,x.codec.bytes),(240,864));assert!(x.frames.count>0&&x.bytes>0);}))));
  assert_eq!(s.close(id),if refuse{POISONED}else{OK});let c=s.counts();for (i,row) in c.common.children.0.iter().enumerate(){assert_eq!(row.frees,1);assert_eq!((row.counts.bytes,row.counts.count,row.counts.pending),(if refuse&&i==(site-2) as usize{ch::REQUESTS[i]}else{0},usize::from(refuse&&i==(site-2) as usize),0));}
  assert!(c.common.counts.retired()&&c.codec.retired()&&c.frames.retired()&&c.md5.retired()&&c.avio.retired()&&c.buffers.retired()&&c.format.retired());assert_eq!((c.bytes,c.count,c.pending),(0,0,0));if refuse{assert_eq!(s.diagnostic(id).unwrap().cleanup.unwrap(),c.first_codec_retirement.unwrap());}
  assert_eq!(s.close(id),if refuse{POISONED}else{OK});assert_eq!(s.counts(),c);
 }}
 println!("COMMON_CHILD_CREDIT each_original_free_before_credit=true per_site_sole416_or104_count1_pending0_after_refusal=true all_other_admitted_owners_retire=true no_second_free=true");
}
#[test] fn common_children_first_opus_cleanup_cause_survives_child_and_root_failures(){
 let mut m=md5_root_tests::Memory::original();let path=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap()).join("dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/opus-ogg.opus");m.bytes=std::fs::read(path).unwrap();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),OGG).unwrap();let _close=Close(s,id);assert_eq!(md5_root_tests::construct(s,id),OK);
 opus_state::REFUSE_CREDIT.with(|v|v.set(true));ch::REFUSE_CREDIT.with(|v|v.set(2));common_root::REFUSE_CREDIT.with(|v|v.set(true));assert_eq!(s.close(id),POISONED);let c=s.counts();assert_eq!((c.opus.counts.bytes,c.common.children.0[0].counts.bytes,c.common.counts.bytes),(27512,416,240));assert_eq!(c.first_codec_retirement.unwrap().message,"Opus state credit invariant");assert_eq!(s.diagnostic(id).unwrap().cleanup.unwrap().message,"Opus state credit invariant");assert!(c.common.children.0[1..].iter().all(|r|r.counts.retired()));assert!(c.codec.retired()&&c.opus_control.retired()&&c.frames.retired()&&c.format.retired()&&c.buffers.retired()&&c.avio.retired());assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);
}
#[test] fn common_children_reconstruction_count1_nonce_and_exact_suffix(){
 let raw=md5_root_tests::oracle();let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();let _close=Close(s,id);assert_eq!(md5_root_tests::construct(s,id),OK);let first=s.counts().common.nonce;
 codec_root::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(move||{let c=s.counts();assert!(c.common.children.retired());assert_eq!((c.common.counts.count,c.frames.count,c.count),(0,2,2));})));
 assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),OK);let c=s.counts();assert_ne!(first,c.common.nonce);for row in c.common.children.0{assert_eq!((row.creates,row.frees,row.counts.peak_count,row.counts.count),(2,1,1,1));}assert_eq!(md5_root_tests::decode_suffix(s,id,4097,&raw),Ok(8197));assert_eq!(s.close(id),OK);
 let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();let _close=Close(s,id);assert_eq!(md5_root_tests::construct(s,id),OK);let publication=s.test_publication(id).unwrap();let nonce=s.counts().common.nonce;ch::REFUSE_CREDIT.with(|v|v.set(3));assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),POISONED);assert_eq!(s.test_publication(id).unwrap(),publication);assert_eq!((s.counts().common.opens,s.counts().common.nonce),(1,nonce));let calls=m.calls;assert_eq!(s.serial(id,|_,_|Ok(OK)),POISONED);assert_eq!(m.calls,calls);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().common.children.0[1].counts.bytes,104);assert!(s.counts().common.children.0.iter().enumerate().all(|(i,r)|i==1||r.counts.retired()));
 println!("COMMON_CHILD_RECONSTRUCT old_children_retired_before_new_parent=true old_Frame_Io_overlap_preserved=true nonce_changes_source_generation_retained=true peaks1_each=true suffix4100_exact=true failed_old_credit_no_replacement_or_publication=true");
}
#[test] fn common_children_stale_all_sites_and_post_hook_panic_readonly(){
 let o=backing::Owner::fresh_test();let mut old=pcm(o).open_audio().unwrap();let nonce=o.ledger.counts().common.nonce;old.retire().unwrap();let mut next=pcm(o).open_audio().unwrap();let before=o.ledger.counts();let raw=(o.ledger as *const backing::Ledger).cast_mut().cast();
 for site in 2..=5{for action in [2,3,4,5,6,99]{for (g,n) in [(o.generation,nonce),(o.generation+1,before.common.nonce)]{assert_eq!(unsafe{common_root::event(raw,g,n,before.common.parent,site,action,before.common.children.0[(site-2) as usize].pointer,ch::REQUESTS[(site-2) as usize])},POISONED);assert_eq!(o.ledger.counts(),before);}}}next.retire().unwrap();assert!(o.ledger.counts().common.retired());
 for site in 2..=5{for panic in [false,true]{let o=backing::Owner::fresh_test();{let mut c=o.ledger.0.lock().unwrap();c.common.phase=3;c.common.nonce=1;c.common.parent=0x2000;let row=&mut c.common.children.0[(site-2) as usize];row.status=2;row.pointer=0x1000;row.counts=codec_root::CodecCounts{bytes:ch::REQUESTS[(site-2) as usize],count:1,pending:0,peak_bytes:ch::REQUESTS[(site-2) as usize],peak_count:1};}
  let expected=Arc::new(Mutex::new(None));let copy=expected.clone();ch::AFTER_FREE.with(|h|*h.borrow_mut()=Some((site,Box::new(move||{let mut c=o.ledger.0.lock().unwrap();c.common.nonce=2;*copy.lock().unwrap()=Some(*c);drop(c);if panic{panic!("synthetic stale child nonce panic");}}))));ch::REFUSE_CREDIT.with(|v|v.set(if panic{0}else{site}));let raw=(o.ledger as *const backing::Ledger).cast_mut().cast();assert_eq!(unsafe{common_root::event(raw,o.generation,1,0x2000,site,6,0x1000,ch::REQUESTS[(site-2) as usize])},POISONED);assert_eq!(o.ledger.counts(),expected.lock().unwrap().unwrap());assert!(!o.ledger.0.is_poisoned());ch::REFUSE_CREDIT.with(|v|v.set(0));
 }}
 println!("COMMON_CHILD_STALE all_four_sites_all_actions_generation_nonce_readonly=true complete_successor_ledger_unchanged=true actual_successor_open_close_OK=true synthetic_post_hook_and_panic_scope=true");
}
#[test] fn common_children_opening_and_post_free_panic_classification(){
 let mut m=md5_root_tests::Memory::original();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();let _close=Close(s,id);let publication=s.test_publication(id).unwrap();ch::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some((3,Box::new(||panic!("injected child reserve panic")))));assert_eq!(md5_root_tests::construct(s,id),POISONED);assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().message,"Common callback panic");assert_eq!(s.test_publication(id).unwrap(),publication);assert_eq!((s.counts().common.children.0[1].counts.bytes,s.counts().common.children.0[1].counts.pending),(104,1));assert_eq!(s.close(id),POISONED);
 let o=backing::Owner::fresh_test();let mut root=pcm(o).open_audio().unwrap();ch::AFTER_FREE.with(|h|*h.borrow_mut()=Some((5,Box::new(||panic!("injected child post-free cleanup panic")))));assert_eq!(root.retire().err().unwrap().message,"Common callback panic");let c=o.ledger.counts();assert!(c.common.primary.is_none());assert_eq!((c.common.children.0[3].counts.bytes,c.common.children.0[3].counts.pending),(104,0));assert!(c.common.counts.retired()&&c.codec.retired());
}
