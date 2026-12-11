// GPL-3.0-only. Actual demux roots; synthetic authority controls are labeled.
use super::*;
use crate::{format_private as fp,md5_root_tests as md};

// Logical callbacks in the actual adapter target. These scalar pointers are never
// native allocations; the existing actual NULL/commit-refusal groups cover C cleanup.
#[test]
fn format_private_regression_allocated_pending_cannot_NULL_rollback_and_real_NULL_still_can(){
 for kind in [FLAC,MP4,WAVPACK]{
  let o=fake();o.ledger.0.lock().unwrap().format_private.arm(kind);let bytes=fp::base(kind)+48;
  let key=call(o,o.generation,1,0x1000,2,0,bytes);assert!(key>=256);
  fp::REFUSE_COMMIT.with(|v|v.set(true));
  assert_eq!(call(o,o.generation,1,0x1000,key|3,0x2000,bytes),POISONED);
  let before=Box::new(o.ledger.counts());
  assert_eq!(before.format_private.ticket.pointer,0x2000);
  assert_eq!(before.format_private.counts(),(bytes,1,1));
  let invoked=std::rc::Rc::new(std::cell::Cell::new(false));let observed=invoked.clone();
  hook(&fp::AFTER_NULL,move||observed.set(true));
  let result=call(o,o.generation,1,0x1000,key|4,0,bytes);
  fp::AFTER_NULL.with(|v|{v.borrow_mut().take();});
  assert_eq!(result,POISONED);assert!(!invoked.get());assert_eq!(o.ledger.counts(),*before);
  // The original saved pointer remains authoritative for later allocated cleanup.
  assert_eq!(call(o,o.generation,1,0x1000,key|5,0x2000,bytes),OK);
  let after=Box::new(o.ledger.counts());let mut expected=before;
  expected.format_private.ticket.status=3;expected.format_private.pending_frees+=1;expected.format_private.retirement_failed=true;
  assert_eq!(*after,*expected);assert_eq!(after.format_private.counts(),(bytes,1,1));
  assert_eq!(call(o,o.generation,1,0x1000,key|4,0,bytes),POISONED);assert_eq!(o.ledger.counts(),*after);
  let o=fake();o.ledger.0.lock().unwrap().format_private.arm(kind);
  let key=call(o,o.generation,1,0x1000,2,0,bytes);assert!(key>=256);
  assert_eq!(call(o,o.generation,1,0x1000,key|4,0,bytes),OK);
  let after=o.ledger.counts().format_private;assert_eq!(after.counts(),(0,0,0));assert_eq!(after.ticket.pointer,0);assert_eq!(after.rollbacks,1);assert_eq!(after.pending_frees,0);assert!(!o.ledger.counts().faulted);
 }
}

#[test]
fn format_private_regression_allocated_pending_commit_cannot_replace_original_pointer(){
 for kind in [FLAC,MP4,WAVPACK]{
  let o=fake();o.ledger.0.lock().unwrap().format_private.arm(kind);let bytes=fp::base(kind)+48;
  let key=call(o,o.generation,1,0x1000,2,0,bytes);assert!(key>=256);
  fp::REFUSE_COMMIT.with(|v|v.set(true));
  assert_eq!(call(o,o.generation,1,0x1000,key|3,0x2000,bytes),POISONED);
  let before=Box::new(o.ledger.counts());assert_eq!(before.format_private.ticket.pointer,0x2000);
  for pointer in [0x3000,0]{
   assert_eq!(call(o,o.generation,1,0x1000,key|3,pointer,bytes),POISONED);
   assert_eq!(o.ledger.counts(),*before);
  }
  // A same-pointer retry cannot revive a faulted pending ticket or erase its charge.
  assert_eq!(call(o,o.generation,1,0x1000,key|3,0x2000,bytes),POISONED);assert_eq!(o.ledger.counts(),*before);
  assert_eq!(call(o,o.generation,1,0x1000,key|5,0x3000,bytes),POISONED);assert_eq!(o.ledger.counts(),*before);
  assert_eq!(call(o,o.generation,1,0x1000,key|5,0x2000,bytes),OK);
  let after=Box::new(o.ledger.counts());let mut expected=before;
  expected.format_private.ticket.status=3;expected.format_private.pending_frees+=1;expected.format_private.retirement_failed=true;
  assert_eq!(*after,*expected);assert_eq!(after.format_private.counts(),(bytes,1,1));
  assert_eq!(call(o,o.generation,1,0x1000,key|5,0x2000,bytes),POISONED);assert_eq!(o.ledger.counts(),*after);
 }
}
const FLAC_FILE:&str="dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.flac";
const BASE:&str="dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/";
fn path(kind:u32)->String{match kind{FLAC=>FLAC_FILE.into(),MP4=>format!("{BASE}aac-mp4.m4a"),WAVPACK=>format!("{BASE}wavpack16.wv"),ADTS=>format!("{BASE}aac-adts.aac"),_=>"dev/target/playback-generalization-20261102-r1/decoder-d09-qualification-fixtures-r1/reference-r4/encoded-c3-n32777-q960-canonical.opus".into()}}
fn memory(kind:u32)->md::Memory{md::Memory{bytes:std::fs::read(std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap()).join(path(kind))).unwrap(),calls:0}}
struct Close(&'static slot::Slot,u64);impl Drop for Close{fn drop(&mut self){let _=self.0.close(self.1);}}
struct Reset;impl Drop for Reset{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}}}
fn begin(m:&mut md::Memory,kind:u32)->(&'static slot::Slot,u64,Close){let s=md::slot();let id=s.begin_with_payload(m.source(),kind).unwrap();(s,id,Close(s,id))}
fn opened(m:&mut md::Memory,kind:u32)->(&'static slot::Slot,u64,Close){let v=begin(m,kind);assert_eq!(md::construct(v.0,v.1),OK);v}
fn hook(h:&'static std::thread::LocalKey<fp::Hook>,f:impl FnOnce()+'static){h.with(|v|*v.borrow_mut()=Some(Box::new(f)));}
fn read(s:&'static slot::Slot,id:u64)->(u32,u32){let mut data=[0f64;64*18];let mut p=Pcm{size:size_of::<Pcm>()as u32,reserved:F64,data:data.as_mut_ptr().cast(),capacity_bytes:(data.len()*8)as u64,frames:0,representation:0,start_frame:0};let mut spec=Spec{size:size_of::<Spec>()as u32,..Default::default()};let rc=s.serial(id,|_,state|unsafe{state.decoder.as_mut().unwrap().read(&mut p,&mut spec)});if rc!=OK{assert_eq!(p.frames,0);}else{assert!(p.frames>0&&data.iter().all(|x|x.is_finite()));}(rc,p.frames)}
#[test]fn format_private_actual_natural_formats_read_seek_close_and_layout(){
 fp::sizes().unwrap();assert_eq!(size_of::<fp::Private>(),176);assert_eq!(size_of::<slot::Slot>(),106584+size_of::<crate::format_default::Family>()+size_of::<crate::format_url::Family>());assert_eq!((size_of::<State>(),size_of::<decode::Io>()),(1576,944));
 for kind in [FLAC,MP4,WAVPACK,ADTS,OGG]{let mut m=memory(kind);let(s,id,_close)=opened(&mut m,kind);let b=fp::base(kind);assert_eq!(s.counts().format_private.counts(),if b==0{(0,0,0)}else{(b+48,1,0)});assert_eq!(read(s,id).0,OK);assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().seek(0)),OK);assert_eq!(read(s,id).0,OK);assert_eq!(s.close(id),OK);let f=s.counts().format_private;assert!(f.retired());assert_eq!(f.creates,f.frees);assert_eq!(f.creates,if b==0{0}else{2});}
 println!("FORMAT_PRIVATE_LAYOUT family176_slot106584_static109800_suffix48=true native_registry_added0=true natural_five_formats_one_group=true");
}
#[test]fn format_private_actual_reserve_and_commit_refusal_pin_only_real_request(){for kind in[FLAC,MP4,WAVPACK]{for commit in[false,true]{let mut m=memory(kind);let(s,id,_close)=begin(&mut m,kind);let before=s.test_publication(id).unwrap();if commit{fp::REFUSE_COMMIT.with(|v|v.set(true));}else{fp::REFUSE_RESERVE.with(|v|v.set(true));}assert_eq!(md::construct(s,id),if commit{POISONED}else{LIMIT});assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.close(id),if commit{POISONED}else{OK});let c=s.counts();assert!(c.format.retired());assert_eq!(c.format_private.counts(),if commit{(fp::base(kind)+48,1,1)}else{(0,0,0)});assert_eq!(c.format_private.pending_frees,u64::from(commit));}}}
#[test]fn format_private_actual_NULL_rollback_and_refusal_keep_original_native_error(){for kind in[FLAC,MP4,WAVPACK]{for mode in 0..3{let _reset=Reset;let mut m=memory(kind);let(s,id,_close)=begin(&mut m,kind);let before=s.test_publication(id).unwrap();hook(&fp::BEFORE_ALLOC,move||unsafe{ffmpeg_sys_next::av_max_alloc(fp::base(kind)+47)});if mode==1{fp::REFUSE_ROLLBACK.with(|v|v.set(true));}if mode==2{hook(&fp::AFTER_NULL,||panic!("Format private NULL cleanup panic"));}assert_eq!(md::construct(s,id),LIMIT);assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::native(-12)));assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.close(id),if mode==0{OK}else{POISONED});let c=s.counts();assert!(c.format.retired());assert_eq!(c.format_private.counts(),if mode==0{(0,0,0)}else{(fp::base(kind)+48,1,1)});assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::native(-12)));}}}
#[test]fn format_private_actual_callback_panics_never_unwind_to_native_or_credit_freed_work(){for kind in[FLAC,MP4,WAVPACK]{for committed in[false,true]{let mut m=memory(kind);let(s,id,_close)=begin(&mut m,kind);hook(if committed{&fp::AFTER_COMMIT}else{&fp::BEFORE_ALLOC},||panic!("Format private allocation hook panic"));assert_eq!(md::construct(s,id),POISONED);assert_eq!(s.close(id),POISONED);let c=s.counts();assert!(c.format.retired());assert_eq!(c.format_private.counts(),(fp::base(kind)+48,1,usize::from(!committed)));assert_eq!(c.format_private.primary,Some(decode::Fault::new(POISONED,"Format private callback panic")));}}}
#[test]fn format_private_actual_physical_free_before_credit_refusal_panic_and_repeat_close(){for kind in[FLAC,MP4,WAVPACK]{for panic in[false,true]{let mut m=memory(kind);let(s,id,_close)=opened(&mut m,kind);hook(&fp::AFTER_FREE,move||{assert_eq!(s.counts().format_private.counts(),(fp::base(kind)+48,1,0));assert_eq!(s.counts().format.count,1);if panic{panic!("Format private after actual free");}});if !panic{fp::REFUSE_CREDIT.with(|v|v.set(true));}assert_eq!(s.close(id),POISONED);assert_eq!(s.diagnostic(id).unwrap().cleanup,Some(decode::Fault::new(POISONED,if panic{"Format private callback panic"}else{"Format private credit invariant"})));let c=s.counts();assert!(c.format.retired());assert_eq!(c.format_private.counts(),(fp::base(kind)+48,1,0));assert_eq!(c.format_private.frees,1);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),c);assert!(s.begin_with_payload(m.source(),kind).is_err());}}}
#[test]fn format_private_actual_refused_seek_preserves_publication_and_fences_reuse(){for kind in[FLAC,MP4,WAVPACK]{let mut m=memory(kind);let(s,id,_close)=opened(&mut m,kind);let before=s.test_publication(id).unwrap();fp::REFUSE_CREDIT.with(|v|v.set(true));assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().seek(0)),POISONED);assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::Fault::new(POISONED,"Format private credit invariant")));assert_eq!(read(s,id),(POISONED,0));assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().format_private.counts(),(fp::base(kind)+48,1,0));}}
fn fake()->backing::Owner{let o=backing::Owner::fresh_test();let mut c=o.ledger.0.lock().unwrap();c.format=crate::format_root::FormatCounts{bytes:632,count:1,pending:0,peak_bytes:632,peak_count:1};c.stream_objects.phase=1;c.stream_objects.nonce=1;c.stream_objects.parent=0x1000;c.format_private.arm(FLAC);drop(c);o}
fn call(o:backing::Owner,g:u64,n:u64,p:usize,a:u32,ptr:usize,b:usize)->u32{unsafe{crate::stream_objects::event((o.ledger as *const backing::Ledger).cast_mut().cast(),g,n,p,fp::SITE,a,ptr,b)}}
#[test]fn format_private_actual_original_source_error_precedes_later_root_credit_refusal(){
 let mut m=md::Memory::original();let address=(&mut m as *mut md::Memory)as usize;let(s,id,_close)=begin(&mut m,FLAC);let before=s.test_publication(id).unwrap();
 format_root::AFTER_ALLOC.with(|v|*v.borrow_mut()=Some(Box::new(move||{unsafe{(*(address as *mut md::Memory)).bytes.clear();}fp::REFUSE_CREDIT.with(|v|v.set(true));})));
 assert_eq!(md::construct(s,id),IO);assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().status,IO);assert_eq!(s.close(id),POISONED);
 let d=s.diagnostic(id).unwrap();assert_eq!(d.fault.unwrap().status,IO);assert_eq!(d.cleanup,Some(decode::Fault::new(POISONED,"Format private credit invariant")));assert_eq!(s.counts().format_private.counts(),(80,1,0));
}
#[test]fn format_private_logical_pending_serial_shape_and_one_root_bounds(){let o=fake();let k=call(o,o.generation,1,0x1000,2,0,80);assert!(k>=256);assert_eq!(call(o,o.generation,1,0x1000,2,0,80),LIMIT);assert_eq!(o.ledger.counts().format_private.counts(),(80,1,1));assert_eq!(call(o,o.generation,1,0x1000,k|3,0x2000,80),0);assert_eq!(call(o,o.generation,1,0x1000,k|6,0x2000,80),0);assert_eq!(call(o,o.generation,1,0x1000,2,0,80),LIMIT);let o=fake();o.ledger.0.lock().unwrap().format_private.next_serial=0x00ff_ffff;assert_eq!(call(o,o.generation,1,0x1000,2,0,80),LIMIT);assert_eq!(o.ledger.counts().format_private.counts(),(0,0,0));let o=fake();let before=o.ledger.counts();assert_eq!(call(o,o.generation,1,0x1000,2,0,568),POISONED);assert_eq!(o.ledger.counts(),before);}
#[test]fn format_private_logical_stale_replayed_authority_and_changed_hold_are_read_only(){
 let o=fake();let k=call(o,o.generation,1,0x1000,2,0,80);assert_eq!(call(o,o.generation,1,0x1000,k|3,0x2000,80),0);let before=Box::new(o.ledger.counts());
 for(g,n,parent,key,p,b)in[(o.generation+1,1,0x1000,k,0x2000,80),(o.generation,2,0x1000,k,0x2000,80),(o.generation,1,0x1008,k,0x2000,80),(o.generation,1,0x1000,k+256,0x2000,80),(o.generation,1,0x1000,k,0x2008,80),(o.generation,1,0x1000,k,0x2000,81)]{assert_eq!(call(o,g,n,parent,key|6,p,b),POISONED);assert_eq!(o.ledger.counts(),*before);}
 hook(&fp::AFTER_FREE,move||{o.ledger.0.lock().unwrap().format_private.serial+=256;panic!("Changed authority during physical-free hold");});assert_eq!(call(o,o.generation,1,0x1000,k|6,0x2000,80),POISONED);let mut expected=before;expected.format_private.serial+=256;assert_eq!(o.ledger.counts(),*expected);
 let o=fake();let k=call(o,o.generation,1,0x1000,2,0,80);assert_eq!(call(o,o.generation,1,0x1000,k|3,0x2000,80),0);assert_eq!(call(o,o.generation,1,0x1000,k|6,0x2000,80),0);let before=Box::new(o.ledger.counts());assert_eq!(call(o,o.generation,1,0x1000,k|6,0x2000,80),POISONED);assert_eq!(o.ledger.counts(),*before);
}
