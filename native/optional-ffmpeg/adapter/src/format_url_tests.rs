// GPL-3.0-only. Actual fixed empty-URL operations; scalar authority models are labeled.
use super::*;
use crate::{format_url as d,md5_root_tests as md,backing::Owner};
const BASE:&str="dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/";
fn memory(kind:u32)->md::Memory{let path=match kind{FLAC=>"dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.flac".into(),MP4=>format!("{BASE}aac-mp4.m4a"),ADTS=>format!("{BASE}aac-adts.aac"),WAVPACK=>format!("{BASE}wavpack16.wv"),_=>"dev/target/playback-generalization-20261102-r1/decoder-d09-qualification-fixtures-r1/reference-r4/encoded-c3-n32777-q960-canonical.opus".into()};md::Memory{bytes:std::fs::read(std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap()).join(path)).unwrap(),calls:0}}
struct Close(&'static slot::Slot,u64);impl Drop for Close{fn drop(&mut self){let _=self.0.close(self.1);}}
struct Reset;impl Drop for Reset{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)};}}
fn begin(m:&mut md::Memory,k:u32)->(&'static slot::Slot,u64,Close){let s=md::slot();let id=s.begin_with_payload(m.source(),k).unwrap();(s,id,Close(s,id))}
fn hook(h:&'static std::thread::LocalKey<d::Hook>,f:impl FnOnce()+'static){h.with(|v|*v.borrow_mut()=Some(Box::new(f)));}
fn call(o:Owner,x:d::Input,a:u32,p:usize,b:usize)->u32{unsafe{d::event(x.ledger,o.generation,x.constructor,x.work,x.parent,a,p,b)}}
fn fake()->(Owner,d::Input){let o=Owner::fresh_test();{let mut c=o.ledger.0.lock().unwrap();c.format=format_root::FormatCounts{bytes:632,count:1,pending:0,peak_bytes:632,peak_count:1};c.format_default.parent=0x1000;c.format_default.phase=3;c.format_default.work_done=true;}let x=d::issue(o,0x1000).unwrap();assert_eq!(call(o,x,1,0,0),OK);(o,x)}
#[test]fn format_url_actual_five_carriers_fixed_byte_work_and_original_retirement(){
 d::sizes().unwrap();assert_eq!(size_of::<d::Family>(),200);
 for kind in[FLAC,MP4,ADTS,WAVPACK,OGG]{let mut m=memory(kind);let(s,id,_close)=begin(&mut m,kind);let o=s.owner(id);
  hook(&d::BEFORE_ALLOC,move||{let c=o.ledger.counts();assert_eq!((c.format.pending,c.format_url.counts.bytes,c.format_url.counts.pending),(0,1,1));assert_eq!(c.format_default.counts.bytes,3);assert!(!c.format_url.work_done);});
  assert_eq!(md::construct(s,id),OK);let f=s.counts().format_url;assert_eq!((f.counts.bytes,f.counts.pending,f.status),(1,0,2));assert!(f.work_done);assert_eq!(unsafe{std::slice::from_raw_parts(f.pointer as *const u8,1)},b"\0");assert_eq!(s.close(id),OK);let done=s.counts().format_url;assert!(done.retired());assert_eq!((done.creates,done.frees,done.parents),(1,1,1));
 }
 println!("FORMAT_URL_FIXED five_carriers=true request1=true Family200=true registry152=true separate_work_storage=true");
}
#[test]fn format_url_actual_genuine_NULL_is_fatal_and_consumes_original_parent(){
 let _reset=Reset;let mut m=memory(FLAC);let(s,id,_close)=begin(&mut m,FLAC);hook(&d::BEFORE_ALLOC,||unsafe{ffmpeg_sys_next::av_max_alloc(0)});hook(&d::AFTER_NULL,||unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)});
 assert_ne!(md::construct(s,id),OK);let f=s.counts().format_url;assert_eq!((f.nulls,f.attempts,f.counts.bytes,f.parents),(1,1,0,1));assert!(f.work_done&&f.primary.is_none()&&f.retirement.is_none());assert_eq!(s.counts().format.count,0);let _=s.close(id);
 println!("FORMAT_URL_NULL native_fatal_not_optional=true original_parent_consumed=true unallocated_ticket_only_rollback=true");
}
#[test]fn format_url_actual_reserve_refusal_precedes_materialization(){
 let mut m=memory(FLAC);let(s,id,_close)=begin(&mut m,FLAC);d::REFUSE_RESERVE.with(|v|v.set(true));assert_eq!(md::construct(s,id),LIMIT);let c=s.counts();assert_eq!((c.format_url.attempts,c.format_url.creates,c.format_url.counts.bytes,c.format_url.parents),(0,0,0,1));assert_eq!(c.format_url.primary.unwrap().message,"Format URL allocation grant");assert_eq!(c.format.count,0);let _=s.close(id);
}
#[test]fn format_url_actual_commit_and_credit_refusal_panic_pin_exact_debt(){
 for mode in 0..4{let mut m=memory(FLAC);let(s,id,_close)=begin(&mut m,FLAC);match mode{0=>d::REFUSE_COMMIT.with(|v|v.set(true)),1=>hook(&d::AFTER_COMMIT,||panic!("URL committed callback panic")),_=>{}}
  let rc=md::construct(s,id);if mode<2{assert_eq!(rc,POISONED);}else{assert_eq!(rc,OK);if mode==2{d::REFUSE_CREDIT.with(|v|v.set(true));}else{hook(&d::AFTER_FREE,||panic!("URL original-free callback panic"));}}
  let _=s.close(id);let c=s.counts();assert!(c.faulted);assert_eq!((c.format_url.counts.bytes,c.format_url.frees,c.format_url.parents),(1,1,1));assert!(c.format_url.dead);assert!(s.owner(id).ledger.begin(id+1).is_err());let again=s.close(id);assert_ne!(again,OK);assert_eq!(s.counts(),c);
 }
}
#[test]fn format_url_actual_preentry_refusal_keeps_unopened_owner_and_original_field(){
 let o=Owner::fresh_test();let mut r=format_root::FormatRoot::new(o).unwrap();let old=unsafe{ffmpeg_sys_next::av_strdup(c"".as_ptr())};assert!(!old.is_null());unsafe{(*r.as_ptr()).url=old;}
 assert_eq!(unsafe{r.open(std::ptr::null(),std::ptr::null_mut())}.unwrap(),-22);assert!(!r.test_opened());assert_eq!(unsafe{(*r.as_ptr()).url},old);let f=o.ledger.counts().format_url;assert!(f.retired());assert_eq!((f.attempts,f.parents),(0,0));r.retire().unwrap();
}
#[test]fn format_url_actual_changed_field_alias_contains_generic_cleanup(){
 let mut ma=memory(FLAC);let(a,aid,_ac)=begin(&mut ma,FLAC);assert_eq!(md::construct(a,aid),OK);let mut mb=memory(FLAC);let(b,bid,_bc)=begin(&mut mb,FLAC);assert_eq!(md::construct(b,bid),OK);let fa=a.counts().format_url;let before=b.counts();let fb=before.format_url;
 unsafe{(*(fa.parent as *mut ffmpeg_sys_next::AVFormatContext)).url=fb.pointer as *mut _;}
 assert_eq!(a.close(aid),POISONED);let debt=a.counts();assert_eq!((debt.format_url.pointer,debt.format_url.counts.bytes,debt.format_url.frees,debt.format_url.dead),(fa.pointer,1,0,false));assert_eq!(b.counts(),before);assert_eq!(unsafe{*(fb.pointer as *const u8)},0);assert_ne!(a.close(aid),OK);assert_eq!(a.counts(),debt);assert_eq!(b.close(bid),OK);assert_eq!(b.counts().format_url.frees,1);
}
#[test]fn format_url_logical_foreign_generation_malformed_returns_are_read_only(){
 let(a,x)=fake();let(_b,y)=fake();assert_eq!((x.constructor,x.work),(y.constructor,y.work));assert_eq!(call(a,x,9,0,0),OK);let before=a.ledger.counts();assert!(d::returned(a,y,-12,0).is_err());assert_eq!(a.ledger.counts(),before);
 for mode in 0..7{let mut bad=x;match mode{0=>bad.generation+=1,1=>bad.size=0,2=>bad.version=2,3=>bad.event=None,4=>bad.parent+=1,5=>bad.constructor=0,_=>bad.work=0};assert!(d::returned(a,bad,-12,0).is_err());assert_eq!(a.ledger.counts(),before);}
 assert!(!before.format_url.retired());d::returned(a,x,-12,0).unwrap();assert!(a.ledger.counts().format_url.retired());assert!(d::returned(a,x,-12,0).is_err());
}
#[test]fn format_url_logical_stale_pointer_and_pointer_bearing_NULL_are_read_only(){
 let(o,x)=fake();assert_eq!(call(o,x,3,0,1),256);assert_eq!(call(o,x,260,0x2000,1),OK);let current=o.ledger.counts();
 for mode in 0..6{let mut bad=x;let mut p=0x2000;let mut bytes=1;match mode{0=>bad.generation+=1,1=>bad.constructor+=1,2=>bad.work+=1,3=>bad.parent+=1,4=>p+=1,_=>bytes+=1};let result=unsafe{d::event(bad.ledger,bad.generation,bad.constructor,bad.work,bad.parent,262,p,bytes)};assert_eq!(result,POISONED);assert_eq!(o.ledger.counts(),current);}
 {let mut c=o.ledger.0.lock().unwrap();c.format_url.status=1;c.format_url.counts.pending=1;}let before=o.ledger.counts();assert_eq!(call(o,x,5,0,1),POISONED);assert_eq!(o.ledger.counts(),before);
}
#[test]fn format_url_logical_changed_hold_and_overflow_do_not_mutate_successor(){
 for panic in [false,true]{let(o,x)=fake();let saved=std::rc::Rc::new(std::cell::Cell::new(None));let out=saved.clone();hook(&d::BEFORE_ALLOC,move||{let mut c=o.ledger.0.lock().unwrap();c.format_url.nonce+=1;c.format_url.work+=9;out.set(Some(*c));drop(c);if panic{panic!("URL successor during held callback");}});assert_eq!(call(o,x,3,0,1),POISONED);assert_eq!(o.ledger.counts(),saved.get().unwrap());}
 for work in [false,true]{let(o,_)=fake();{let mut c=o.ledger.0.lock().unwrap();c.format_url=d::Family::ZERO;if work{c.format_url.next_work=u64::MAX;}else{c.format_url.next_nonce=u64::MAX;}}let before=o.ledger.counts();assert_eq!(d::issue(o,0x1000).err().unwrap().status,LIMIT);assert_eq!(o.ledger.counts(),before);}
}
#[test]fn format_url_logical_issue_requires_exact_live_original_default_parent(){
 let(o,_)=fake();{let mut c=o.ledger.0.lock().unwrap();c.format_url=d::Family::ZERO;}let before=o.ledger.counts();
 for p in [0,0x1001]{assert!(d::issue(o,p).is_err());assert_eq!(o.ledger.counts(),before);}
 {let mut c=o.ledger.0.lock().unwrap();c.format_default.work_done=false;}let before=o.ledger.counts();assert!(d::issue(o,0x1000).is_err());assert_eq!(o.ledger.counts(),before);
}
#[test]fn format_url_actual_original_source_error_precedes_later_URL_credit_refusal(){
 let mut m=md::Memory::original();let address=(&mut m as *mut md::Memory)as usize;let(s,id,_close)=begin(&mut m,FLAC);let before=s.test_publication(id).unwrap();
 format_root::AFTER_ALLOC.with(|v|*v.borrow_mut()=Some(Box::new(move||{unsafe{(*(address as *mut md::Memory)).bytes.clear();}d::REFUSE_CREDIT.with(|v|v.set(true));})));
 assert_eq!(md::construct(s,id),IO);assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().status,IO);assert_eq!(s.close(id),POISONED);let diag=s.diagnostic(id).unwrap();assert_eq!(diag.fault.unwrap().status,IO);assert_eq!(diag.cleanup,Some(decode::Fault::new(POISONED,"Format URL credit invariant")));assert_eq!((s.counts().format_url.counts.bytes,s.counts().format_url.frees),(1,1));
}
#[test]fn format_url_actual_later_native_NULL_preserves_primary_over_retirement_debt(){
 for refuse in [false,true]{let _reset=Reset;let mut m=memory(FLAC);let(s,id,_close)=begin(&mut m,FLAC);hook(&d::AFTER_COMMIT,||unsafe{ffmpeg_sys_next::av_max_alloc(0)});hook(&d::AFTER_FREE,||unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)});if refuse{d::REFUSE_CREDIT.with(|v|v.set(true));}
  assert_eq!(md::construct(s,id),LIMIT);assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::native(-12)));assert_eq!(s.close(id),if refuse{POISONED}else{OK});let f=s.counts().format_url;assert_eq!((f.counts.bytes,f.frees),(if refuse{1}else{0},1));assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::native(-12)));
 }
}
#[test]fn format_url_actual_refused_seek_preserves_publication_and_fences_reuse(){
 for kind in [FLAC,MP4,ADTS,WAVPACK,OGG]{let mut m=memory(kind);let(s,id,_close)=begin(&mut m,kind);assert_eq!(md::construct(s,id),OK);let before=s.test_publication(id).unwrap();d::REFUSE_CREDIT.with(|v|v.set(true));assert_eq!(s.serial(id,|_,st|st.decoder.as_mut().unwrap().seek(0)),POISONED);assert_eq!(s.test_publication(id).unwrap(),before);assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().format_url.counts.bytes,1);assert!(s.begin_with_payload(m.source(),kind).is_err());}
}

// GPL-3.0-only. Review F1/F2 regressions in the actual adapter target.
fn review_null_rollback(mode:u32){
 let _reset=Reset;let mut m=memory(FLAC);let(s,id,_close)=begin(&mut m,FLAC);let before=s.test_publication(id).unwrap();
 hook(&d::BEFORE_ALLOC,||unsafe{ffmpeg_sys_next::av_max_alloc(0)});
 hook(&d::AFTER_NULL,move||{unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)};if mode==2{panic!("URL review genuine NULL rollback panic");}});
 if mode==1{d::REFUSE_ROLLBACK.with(|v|v.set(true));}
 let rc=md::construct(s,id);assert_eq!(rc,LIMIT,"Genuine ENOMEM must remain primary after failed rollback");assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::native(-12)));assert_eq!(s.test_publication(id).unwrap(),before);
 let f=s.counts().format_url;assert_eq!((f.counts.bytes,f.counts.count,f.counts.pending,f.pointer,f.frees,f.nulls,f.parents),(1,1,1,0,0,1,1));assert!(!f.dead&&f.work_done&&f.primary.is_none());
 let expected=decode::Fault::new(POISONED,if mode==1{"Format URL rollback invariant"}else{"Format URL callback panic"});assert_eq!(f.retirement,Some(expected));assert_eq!(s.close(id),POISONED);let final_counts=s.counts();let diag=s.diagnostic(id).unwrap();assert_eq!(diag.fault,Some(decode::native(-12)));assert_eq!(diag.cleanup,Some(expected));assert!(s.begin_with_payload(m.source(),FLAC).is_err());assert_eq!(s.close(id),POISONED);assert_eq!(s.counts(),final_counts);
 println!("URL_REVIEW_F1 mode={mode} native_ENOMEM_primary=true pending1_pointer0_no_original_free=true original_parent_and_work_completed=true cleanup_separate=true reuse_fenced=true");
}
#[test]fn url_review_f1_NULL_refused_rollback_keeps_ENOMEM(){review_null_rollback(1)}
#[test]fn url_review_f1_NULL_panicked_rollback_keeps_ENOMEM(){review_null_rollback(2)}
fn review_watch_avio(s:&'static slot::Slot,context:*mut ffmpeg_sys_next::AVFormatContext,seen:std::rc::Rc<std::cell::Cell<bool>>){
 assert!(!context.is_null());let io=unsafe{(*context).pb};assert!(!io.is_null());let buffer=unsafe{(*io).buffer};assert!(!buffer.is_null());let io_address=io as usize;let buffer_address=buffer as usize;
 format_root::AFTER_FREE.with(|h|*h.borrow_mut()=Some(Box::new(move||{
  assert_eq!(s.counts().avio.count,1,"Caller still owns AVIO after original Format cleanup");let io=io_address as *mut ffmpeg_sys_next::AVIOContext;assert_eq!(unsafe{(*io).buffer}as usize,buffer_address);assert!(unsafe{(*io).buffer_size}>0);seen.set(true);
 })));
}
fn review_issue(mode:u32){
 let mut m=memory(FLAC);let reads=(&m as *const md::Memory)as usize;let(s,id,_close)=begin(&mut m,FLAC);let before=s.test_publication(id).unwrap();let seen=std::rc::Rc::new(std::cell::Cell::new(false));let observed=seen.clone();let count=std::rc::Rc::new(std::cell::Cell::new(0usize));let observed_count=count.clone();let entered=std::rc::Rc::new(std::cell::Cell::new(false));let called=entered.clone();
 format_root::BEFORE_URL_RETURN.with(|h|*h.borrow_mut()=Some(Box::new(move|_,_|called.set(true))));
 format_root::BEFORE_URL_ISSUE.with(|h|*h.borrow_mut()=Some(Box::new(move|context|{
  review_watch_avio(s,context,observed);observed_count.set(unsafe{(*(reads as *const md::Memory)).calls});let o=s.owner(id);let mut c=o.ledger.0.lock().unwrap();match mode{0=>c.format_url.next_nonce=u64::MAX,1=>c.format_url.next_work=u64::MAX,_=>c.format_url.phase=1};
 })));
 let rc=md::construct(s,id);format_root::BEFORE_URL_RETURN.with(|h|{h.borrow_mut().take();});
 let expected=decode::Fault::new(if mode==2{POISONED}else{LIMIT},match mode{0=>"Format URL constructor exhausted",1=>"Format URL work exhausted",_=>"Format URL constructor ownership"});
 assert_eq!(rc,expected.status);assert_eq!(s.diagnostic(id).unwrap().fault,Some(expected),"Typed issuance Fault must cross the open/caller boundary intact");assert_eq!(s.test_publication(id).unwrap(),before);assert!(!entered.get());assert!(seen.get());assert_eq!(m.calls,count.get());let f=s.counts().format_url;assert_eq!((f.attempts,f.creates,f.frees,f.parents,f.pointer),(0,0,0,0,0));assert!(f.primary.is_none()&&f.retirement.is_none());assert_eq!(s.counts().avio.count,0);assert_eq!(s.close(id),if mode==2{POISONED}else{OK});
 println!("URL_REVIEW_F2 issue_mode={mode} original_typed_fault=true no_C_entry_or_URL_reservation=true publication_unchanged=true original_caller_AVIO_survives_Format_cleanup=true");
}
#[test]fn url_review_f2_issue_nonce_exhaustion_is_typed_limit(){review_issue(0)}
#[test]fn url_review_f2_issue_work_exhaustion_is_typed_limit(){review_issue(1)}
#[test]fn url_review_f2_read_only_authority_is_typed_poisoned(){review_issue(2)}
fn review_return(mode:u32){
 let _reset=Reset;let mut m=memory(FLAC);let memory_address=(&mut m as *mut md::Memory)as usize;let(s,id,_close)=begin(&mut m,FLAC);let before=s.test_publication(id).unwrap();let seen=std::rc::Rc::new(std::cell::Cell::new(false));let observed=seen.clone();let native_code=std::rc::Rc::new(std::cell::Cell::new(i32::MIN));let code_out=native_code.clone();
 format_root::BEFORE_URL_ISSUE.with(|h|*h.borrow_mut()=Some(Box::new(move|context|review_watch_avio(s,context,observed))));
 if mode==1{hook(&d::BEFORE_ALLOC,||unsafe{ffmpeg_sys_next::av_max_alloc(0)});hook(&d::AFTER_NULL,||unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)});}
 if mode==2{format_root::AFTER_ALLOC.with(|h|*h.borrow_mut()=Some(Box::new(move||unsafe{(*(memory_address as *mut md::Memory)).bytes.clear()})));}
 format_root::BEFORE_URL_RETURN.with(|h|*h.borrow_mut()=Some(Box::new(move|input,code|{code_out.set(code);input.generation+=1;})));
 let rc=md::construct(s,id);let expected=match mode{0=>decode::Fault::new(POISONED,"Format URL return capability"),1=>decode::native(-12),_=>s.diagnostic(id).unwrap().fault.unwrap()};assert_eq!(rc,if mode==2{IO}else{expected.status});assert_eq!(s.diagnostic(id).unwrap().fault,Some(expected));if mode==2{assert_eq!(expected.status,IO);}assert_eq!(native_code.get(),if mode==1{-12}else{0});assert!(seen.get());assert_eq!(s.test_publication(id).unwrap(),before);let f=s.counts().format_url;assert!(!f.work_done,"Invalid return cannot fabricate original work completion");assert_eq!((f.counts.bytes,f.pointer,f.parents),(0,0,1));assert!(f.primary.is_none()&&f.retirement.is_none());assert_eq!(f.frees,if mode==1{0}else{1});assert_eq!(s.close(id),POISONED);assert_eq!(s.diagnostic(id).unwrap().fault,Some(expected));assert!(s.begin_with_payload(m.source(),FLAC).is_err());
 println!("URL_REVIEW_F2 return_mode={mode} actual_native_code={} original_primary_retained=true publication_unchanged=true caller_AVIO_preserved=true invalid_work_return_not_credited=true",native_code.get());
}
#[test]fn url_review_f2_return_mismatch_is_typed_poisoned_success(){review_return(0)}
#[test]fn url_review_f2_native_error_precedes_return_mismatch(){review_return(1)}
#[test]fn url_review_f2_source_error_precedes_return_mismatch(){review_return(2)}
