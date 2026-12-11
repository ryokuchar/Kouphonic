// GPL-3.0-only. Actual selected native libopus create/destroy and legal size query.
use super::*;
fn memory()->md5_root_tests::Memory {
 let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
 let mut m=md5_root_tests::Memory::original();m.bytes=std::fs::read(root.join("dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/opus-ogg.opus")).unwrap();m.calls=0;m
}
#[test] fn opus_state_real_sizing_all_legal_shapes_and_layout() {
 let mut maximum=0;let mut shapes=0;
 for streams in 1..=255 {for coupled in 0..=streams.min(255-streams){
 let real=unsafe{opus_state::kp_libopus_state_size(streams,coupled)};
 let model=272+27240*coupled+18472*(streams-coupled);assert_eq!(real,model);maximum=maximum.max(real);shapes+=1;
 }}
 assert_eq!(maximum as usize,opus_state::GRANT);assert_eq!(unsafe{opus_state::kp_libopus_control_size()},56);
 println!("OPUS_STATE_LAYOUT shapes={} mono18744_stereo27512_max4710632=true Slot={} State={} Io={} OpusLedger={}",shapes,size_of::<slot::Slot>(),size_of::<State>(),size_of::<decode::Io>(),size_of::<opus_state::OpusState>());
}
#[test] fn opus_state_actual_precharge_refusal_native_init_failure_and_commit_refusal() {
 for mode in 0..4 {
 let mut m=memory();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),OGG).unwrap();let publication=s.test_publication(id).unwrap();
 if mode==0{opus_state::REFUSE_RESERVE.with(|v|v.set(true));}
 if mode==1 || mode==2 {
 codec_root::BEFORE_OPEN.with(|h|*h.borrow_mut()=Some(Box::new(move|c|{assert_eq!(unsafe{opus_state::kp_libopus_test_fail_init(c.as_mut_ptr())},0);opus_state::REFUSE_ROLLBACK.with(|v|v.set(mode==2));})));
 opus_state::AFTER_NULL.with(|h|*h.borrow_mut()=Some(Box::new(move||{let c=s.counts();assert_eq!((c.opus.counts.bytes,c.opus.counts.count,c.opus.counts.pending),(27512,1,1));})));
 }
 if mode==3{opus_state::REFUSE_COMMIT.with(|v|v.set(true));}
 let status=md5_root_tests::construct(s,id);assert_eq!(status,match mode{0=>LIMIT,1|2=>IO,_=>POISONED});
 assert_eq!(s.test_publication(id).unwrap(),publication);let c=s.counts();
 assert!(c.codec.retired()&&c.opus_control.retired()&&c.format.retired()&&c.frames.retired()&&c.avio.retired()&&c.buffers.retired()&&c.md5.retired());assert_eq!((c.bytes,c.count,c.pending),(0,0,0));
 if mode<=1{assert!(c.opus.retired());}else{assert_eq!((c.opus.counts.bytes,c.opus.counts.count,c.opus.counts.pending),(27512,1,1));}
 if mode==1||mode==2{let e=s.diagnostic(id).unwrap().fault.unwrap();assert_eq!((e.status,e.native),(IO,-22));}
 if mode==3{assert_eq!(c.opus.refused_commit_frees,1);assert_eq!(c.opus.creates,0);}
 let poisoned=mode>=2;assert_eq!(s.close(id),if poisoned{POISONED}else{OK});
 if poisoned{assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().opus.counts.bytes,27512);assert_eq!(s.diagnostic(id).unwrap().cleanup.unwrap().status,POISONED);}
 }
}
#[test] fn opus_state_actual_free_before_credit_and_sole_pinned_charge() {
 for refuse in [false,true]{let mut m=memory();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),OGG).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);
 opus_state::REFUSE_CREDIT.with(|v|v.set(refuse));
 opus_state::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||{let c=s.counts();assert_eq!((c.opus.counts.bytes,c.opus.counts.count,c.opus.counts.pending),(27512,1,0));assert_eq!((c.codec.bytes,c.opus_control.bytes,c.count),(864,56,1));})));
 assert_eq!(s.close(id),if refuse{POISONED}else{OK});let c=s.counts();assert_eq!(c.opus.frees,1);assert!(c.codec.retired()&&c.opus_control.retired()&&c.format.retired()&&c.frames.retired()&&c.avio.retired()&&c.buffers.retired());assert_eq!((c.bytes,c.count,c.pending),(0,0,0));
 assert_eq!((c.opus.counts.bytes,c.opus.counts.count,c.opus.counts.pending),(if refuse{27512}else{0},usize::from(refuse),0));
 if refuse{assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().opus.frees,1);assert!(s.begin_with_payload(m.source(),OGG).is_err());}
 }
}
#[test] fn opus_state_reconstruction_singleton_and_retirement_failure_before_replacement() {
 std::thread::spawn(||{
 let mut m=memory();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),OGG).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);
 assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(0)),OK);let c=s.counts();assert_eq!((c.opus.creates,c.opus.frees,c.opus.counts.peak_count),(2,1,1));assert_eq!(s.close(id),OK);assert_eq!(s.counts().opus.frees,2);
 let mut m=memory();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),OGG).unwrap();assert_eq!(md5_root_tests::construct(s,id),OK);let publication=s.test_publication(id).unwrap();
 opus_state::REFUSE_CREDIT.with(|v|v.set(true));assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(0)),POISONED);assert_eq!(s.test_publication(id).unwrap(),publication);
 let c=s.counts();assert_eq!((c.opus.creates,c.opus.frees),(1,1));assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().message,"Opus state credit invariant");
 let calls=m.calls;assert_eq!(s.serial(id,|_,_|Ok(OK)),POISONED);assert_eq!(m.calls,calls);assert_eq!(s.close(id),POISONED);assert_eq!(s.close(id),POISONED);
 let c=s.counts();assert_eq!((c.opus.counts.bytes,c.opus.counts.count,c.opus.counts.pending),(27512,1,0));assert!(c.codec.retired()&&c.opus_control.retired()&&c.format.retired()&&c.frames.retired()&&c.avio.retired()&&c.buffers.retired());assert_eq!((c.bytes,c.count,c.pending),(0,0,0));assert_eq!(c.opus.frees,1);
 println!("OPUS_STATE_RECONSTRUCT count1=true original_POISONED_preserved=true no_replacement=true publication_unchanged=true sole27512_after_close=true");
 }).join().unwrap();
}

#[test] fn opus_state_control_native_null_and_effective_header_drift_refused() {
 let o=backing::Owner::fresh_test();
 codec_root::BEFORE_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(move||{let c=o.ledger.counts();assert_eq!((c.codec.bytes,c.codec.pending,c.opus_control.bytes,c.opus_control.pending),(864,1,56,1));unsafe{ffmpeg_sys_next::av_max_alloc(1)};})));
 struct Reset;impl Drop for Reset{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}}}
 let reset=Reset;let codec=unsafe{ffmpeg_sys_next::avcodec_find_decoder(ffmpeg_sys_next::AVCodecID::AV_CODEC_ID_OPUS)};
 assert_eq!(unsafe{codec_root::CodecRoot::new(o,codec)}.err().unwrap().status,LIMIT);drop(reset);let c=o.ledger.counts();assert!(c.codec.retired()&&c.opus_control.retired()&&c.opus.retired());
 let mut m=memory();let s=md5_root_tests::slot();let id=s.begin_with_payload(m.source(),OGG).unwrap();
 codec_root::BEFORE_OPEN.with(|h|*h.borrow_mut()=Some(Box::new(|c|unsafe{*(*c.as_mut_ptr()).extradata.add(9)=1;})));
 assert_eq!(md5_root_tests::construct(s,id),LIMIT);let c=s.counts();assert_eq!(c.opus.creates,0);assert!(c.opus.retired()&&c.opus_control.retired()&&c.codec.retired());assert_eq!(s.close(id),OK);
}

struct StaleControlClose(&'static slot::Slot,u64);
impl Drop for StaleControlClose {fn drop(&mut self){let _=self.0.close(self.1);}}
#[test] fn opus_state_stale_callbacks_leave_live_successor_unchanged_and_usable() {
 let mut first=memory();let s=md5_root_tests::slot();let old=s.begin_with_payload(first.source(),OGG).unwrap();assert_eq!(md5_root_tests::construct(s,old),OK);assert_eq!(s.close(old),OK);
 let mut next=memory();let current=s.begin_with_payload(next.source(),OGG).unwrap();let _close=StaleControlClose(s,current);assert_ne!(old,current);assert_eq!(md5_root_tests::construct(s,current),OK);
 let mut owner=None;assert_eq!(s.serial(current,|o,_|{owner=Some(o);Ok(OK)}),OK);let owner=owner.unwrap();let raw=(owner.ledger as *const backing::Ledger).cast_mut().cast();
 let before=s.counts();let publication=s.test_publication(current).unwrap();let calls=next.calls;let mapping=[0,1];
 for op in [1,2,3,4,8,99] {
  assert_eq!(unsafe{opus_state::event(raw,old,op,before.opus.pointer,27512,2,1,1,mapping.as_ptr())},POISONED);
  assert_eq!(s.counts(),before,"stale opcode {op} must not mutate successor");
  assert!(!owner.ledger.0.is_poisoned());assert_eq!(s.test_publication(current).unwrap(),publication);
 }
 assert_eq!(next.calls,calls);assert!(s.diagnostic(current).unwrap().fault.is_none());
 assert_eq!(s.serial(current,|_,state|state.decoder.as_mut().unwrap().seek(0)),OK);assert_eq!(s.close(current),OK);assert!(s.counts().opus.retired());assert!(!s.counts().faulted);
 // A retired control's stale commit must also be read-only to its successor.
 let old=backing::Owner::fresh_test();let mut control=opus_state::Control::reserve(old).unwrap();control.commit().unwrap();control.retire().unwrap();old.ledger.begin(old.generation+1).unwrap();let before=old.ledger.counts();
 assert_eq!(control.commit().unwrap_err().status,POISONED);assert_eq!(old.ledger.counts(),before);assert!(!old.ledger.0.is_poisoned());
 println!("OPUS_STALE_CALLBACK all_six_opcodes_POISONED=true complete_live_successor_ledger_unchanged=true publication_and_IO_unchanged=true actual_successor_seek_close_OK=true stale_control_commit_readonly=true");
}

fn callback_owner_pending()->backing::Owner {
 let owner=backing::Owner::fresh_test();
 let header=crate::opus_header::Header{version:1,channels:2,family:0,streams:1,coupled:1,mapping:[0,1,255,255,255,255,255,255],pre_skip:0,gain:0,packet_bytes:19};
 owner.ledger.0.lock().unwrap().opus.expected=Some(header);
 let raw=(owner.ledger as *const backing::Ledger).cast_mut().cast();let map=[0,1];
 assert_eq!(unsafe{opus_state::event(raw,owner.generation,1,0,27512,2,1,1,map.as_ptr())},OK);owner
}
#[test] fn opus_state_stale_post_hook_and_panic_leave_new_generation_unchanged() {
 use std::sync::{Arc,Mutex};
 for op in [3,4] {for panic_hook in [false,true] {
  let old=callback_owner_pending();let raw=(old.ledger as *const backing::Ledger).cast_mut().cast();let pointer=0x1000;
  if op==3 {assert_eq!(unsafe{opus_state::event(raw,old.generation,2,pointer,0,0,0,0,ptr::null())},OK);}
  let successor=old.generation+1;let expected=Arc::new(Mutex::new(None));let observed=expected.clone();
  let hook:Box<dyn FnOnce()>=Box::new(move||{
   // Callback-only epoch handoff: retire its synthetic metadata row, then use
   // the real ledger begin path to install a successor while the hook is out
   // of the lock. No native allocation/free or Slot lifetime race is claimed.
   {let mut c=old.ledger.0.lock().unwrap();assert_eq!(c.generation,old.generation);
    c.opus.counts.bytes=0;c.opus.counts.count=0;c.opus.counts.pending=0;c.opus.pointer=0;c.opus.status=0;}
   old.ledger.begin(successor).unwrap();*observed.lock().unwrap()=Some(old.ledger.counts());
   if panic_hook {panic!("injected old-generation callback hook panic");}
  });
  if op==3 {opus_state::AFTER_FREE.with(|h|*h.borrow_mut()=Some(hook));opus_state::REFUSE_CREDIT.with(|v|v.set(!panic_hook));}
  else {opus_state::AFTER_NULL.with(|h|*h.borrow_mut()=Some(hook));opus_state::REFUSE_ROLLBACK.with(|v|v.set(!panic_hook));}
  assert_eq!(unsafe{opus_state::event(raw,old.generation,op,pointer,0,0,0,0,ptr::null())},POISONED);
  assert_eq!(old.ledger.counts(),expected.lock().unwrap().unwrap(),"post-hook/panic must not mutate new generation");assert!(!old.ledger.0.is_poisoned());
  let next=backing::Owner{generation:successor,..old};let decoder=unsafe{ffmpeg_sys_next::avcodec_find_decoder(ffmpeg_sys_next::AVCodecID::AV_CODEC_ID_FLAC)};
  let mut current=unsafe{codec_root::CodecRoot::new(next,decoder)}.unwrap();current.retire().unwrap();assert!(!next.ledger.counts().faulted);assert!(next.ledger.counts().codec.retired());
 }}
 // A matching-generation panic still records its own failure and pins the
 // pending row; the isolation fix must not silence valid-owner diagnostics.
 let own=callback_owner_pending();let raw=(own.ledger as *const backing::Ledger).cast_mut().cast();
 opus_state::AFTER_NULL.with(|h|*h.borrow_mut()=Some(Box::new(||panic!("injected current-generation callback hook panic"))));
 assert_eq!(unsafe{opus_state::event(raw,own.generation,4,0,0,0,0,0,ptr::null())},POISONED);
 let c=own.ledger.counts();assert!(c.faulted);assert_eq!(c.opus.retirement.unwrap().message,"Opus callback panic");assert_eq!((c.opus.counts.bytes,c.opus.counts.count,c.opus.counts.pending),(27512,1,1));assert!(!own.ledger.0.is_poisoned());
 println!("OPUS_STALE_POST_HOOK rollback_and_free_refusal_revalidate=true panic_record_revalidates=true complete_successor_ledger_unchanged=true native_successor_allocate_retire_OK=true matching_panic_still_pins=true");
}
