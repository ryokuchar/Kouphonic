// GPL-3.0-only. Original native constructor sites and exact ownership controls.
use super::*;
use crate::{format_packets as fp, format_root::FormatRoot, md5_root_tests as md};
struct Reset;
impl Drop for Reset {fn drop(&mut self){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024);}}}
fn hook(site:u32,h:&'static std::thread::LocalKey<fp::Hook>,f:impl FnOnce()+'static){h.with(|v|*v.borrow_mut()=Some((site,Box::new(f))));}
fn call(o:backing::Owner,g:u64,n:u64,parent:usize,site:u32,action:u32,p:usize,b:usize)->u32{unsafe{fp::event((o.ledger as *const backing::Ledger).cast_mut().cast(),g,n,parent,site,action,p,b)}}
fn fake()->(backing::Owner,u64){
 let o=backing::Owner::fresh_test();
 {let mut c=o.ledger.0.lock().unwrap();c.format=format_root::FormatCounts{bytes:632,count:1,pending:1,peak_bytes:632,peak_count:1};}
 let input=fp::issue(o).unwrap();assert_eq!(call(o,o.generation,input.nonce,0x1000,0,1,0,632),OK);(o,input.nonce)
}
#[test]fn format_packets_actual_constructor_before_binding_and_separate_objects(){
 fp::sizes().unwrap();assert_eq!(size_of::<fp::Family>(),264);assert_eq!(size_of::<slot::Slot>(),106584+size_of::<crate::format_default::Family>()+size_of::<crate::format_url::Family>());let o=backing::Owner::fresh_test();
 for site in 1..=2{hook(site,&fp::BEFORE_ALLOC,move||{
  let c=o.ledger.counts();assert_eq!((c.format.bytes,c.format.pending),(632,1));
  let f=c.format_packets;assert_eq!(f.phase,2);assert_ne!(f.parent,0);
  assert_eq!(f.rows[(site-1)as usize].counts.pending,1);
 }); // Hook slots are single-site, so each constructor below observes one site.
 let mut root=FormatRoot::new(o).unwrap();let f=o.ledger.counts().format_packets;
 assert_eq!(f.counts(),(208,2,0));assert_ne!(f.rows[0].pointer,f.rows[1].pointer);
 assert!(f.rows.iter().all(|r|r.pointer!=0));assert_eq!(f.phase,3);
 let before=f;unsafe{let unowned=ffmpeg_sys_next::avformat_alloc_context();assert!(!unowned.is_null());ffmpeg_sys_next::avformat_free_context(unowned);}
 assert_eq!(o.ledger.counts().format_packets,before);
 root.retire().unwrap();assert!(o.ledger.counts().format_packets.retired());
 }
 let f=o.ledger.counts().format_packets;assert_eq!(f.creates,[2,2]);assert_eq!(f.frees,[2,2]);assert_eq!(f.parents,2);
 println!("FORMAT_PACKETS_LAYOUT Row={} Family={} Slot={} State={} Io={} native_registry={} object_request104_grant208=true original_format632_unchanged=true",size_of::<fp::Row>(),size_of::<fp::Family>(),size_of::<slot::Slot>(),size_of::<State>(),size_of::<decode::Io>(),fp::NATIVE_REGISTRY);
}
#[test]fn format_packets_actual_NULL_and_partial_constructor_cleanup(){
 for site in 0..=3{let reset=Reset;let o=backing::Owner::fresh_test();
  if site==0 {format_root::BEFORE_ALLOC.with(|v|*v.borrow_mut()=Some(Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(1)})));}
  else {let target=if site==3{1}else{site};hook(target,&fp::BEFORE_ALLOC,||unsafe{ffmpeg_sys_next::av_max_alloc(1)});
   if site!=3{hook(target,&fp::AFTER_NULL,||unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)});}}
  let e=FormatRoot::new(o).err().unwrap();drop(reset);assert_eq!((e.status,e.native),(LIMIT,-12));
  let c=o.ledger.counts();assert!(c.format.retired());assert!(c.format_packets.retired());
  assert_eq!(c.format_packets.creates,c.format_packets.frees);
  assert_eq!(c.format_packets.rollbacks,if site==0{0}else if site==3{2}else{1});
 }
}
#[test]fn format_packets_actual_reserve_refusal_is_bounded_and_cleans_sibling(){
 for site in 1..=2{let o=backing::Owner::fresh_test();fp::REFUSE_RESERVE.with(|v|v.set(site));
  assert_eq!(FormatRoot::new(o).err().unwrap(),decode::Fault::new(LIMIT,"Format Packet allocation grant"));
  let c=o.ledger.counts();assert!(c.format.retired()&&c.format_packets.retired());assert_eq!(c.format_packets.creates,c.format_packets.frees);
  assert_eq!(c.format_packets.creates,if site==1{[0,0]}else{[1,0]});assert!(!c.faulted);
 }
}
#[test]fn format_packets_actual_commit_refusal_and_callback_panics_retain_exact_object(){
 for site in 1..=2{for mode in 0..3{let o=backing::Owner::fresh_test();
  match mode{0=>fp::REFUSE_COMMIT.with(|v|v.set(site)),1=>hook(site,&fp::BEFORE_ALLOC,||panic!("Format Packet pending panic")),_=>hook(site,&fp::AFTER_COMMIT,||panic!("Format Packet allocated panic"))}
  let e=FormatRoot::new(o).err().unwrap();assert_eq!(e.status,POISONED);
  assert_eq!(e.message,if mode==0{"Format Packet commit invariant"}else{"Format Packet callback panic"});
  let c=o.ledger.counts();assert!(c.format.retired());assert_eq!(c.format_packets.counts(),(104,1,usize::from(mode!=2)));assert!(c.faulted);
  assert!(FormatRoot::new(o).is_err());assert!(o.ledger.begin(o.generation+1).is_err());
 }}
}
#[test]fn format_packets_actual_NULL_keeps_native_work_error_over_refused_or_panicked_cleanup(){
 for site in 1..=2{for panic in [false,true]{let reset=Reset;let o=backing::Owner::fresh_test();
  hook(site,&fp::BEFORE_ALLOC,||unsafe{ffmpeg_sys_next::av_max_alloc(1)});
  hook(site,&fp::AFTER_NULL,move||{unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)};if panic{panic!("Format Packet NULL cleanup panic");}});
  if !panic{fp::REFUSE_ROLLBACK.with(|v|v.set(site));}
  let e=FormatRoot::new(o).err().unwrap();drop(reset);assert_eq!((e.status,e.native),(LIMIT,-12));
  let c=o.ledger.counts();assert_eq!(c.format_packets.counts(),(104,1,1));assert!(c.format.retired());
  assert_eq!(c.format_packets.retirement.unwrap().message,if panic{"Format Packet callback panic"}else{"Format Packet rollback invariant"});
 }}
}
#[test]fn format_packets_actual_physical_free_before_credit_refusal_and_panic(){
 for site in 1..=2{for panic in [false,true]{let o=backing::Owner::fresh_test();let mut root=FormatRoot::new(o).unwrap();
  hook(site,&fp::AFTER_FREE,move||{let c=o.ledger.counts();assert_eq!(c.format.count,1);assert_eq!(c.format_packets.rows[(site-1)as usize].counts.bytes,104);if panic{panic!("Format Packet physical free cleanup panic");}});
  if !panic{fp::REFUSE_CREDIT.with(|v|v.set(site));}
  let e=root.retire().unwrap_err();assert_eq!(e,decode::Fault::new(POISONED,if panic{"Format Packet callback panic"}else{"Format Packet credit invariant"}));
  let f=o.ledger.counts().format_packets;assert_eq!(f.counts(),(104,1,0));assert_eq!(f.parents,1);
  assert!(o.ledger.counts().format.retired());root.retire().unwrap();drop(root);assert_eq!(o.ledger.counts().format_packets,f);
  assert!(FormatRoot::new(o).is_err());
 }}
}
#[test]fn format_packets_actual_consumed_open_null_acknowledges_original_free_once(){
 for refuse in [false,true]{let o=backing::Owner::fresh_test();let mut root=FormatRoot::new(o).unwrap();
  if refuse{fp::REFUSE_CREDIT.with(|v|v.set(2));}
  let mut options=ptr::null_mut();unsafe{assert_eq!(ffmpeg_sys_next::av_dict_set(&mut options,c"probesize".as_ptr(),c"invalid".as_ptr(),0),0);}
  assert!(unsafe{root.open(ffmpeg_sys_next::av_find_input_format(c"flac".as_ptr()),&mut options)}.unwrap()<0);
  unsafe{ffmpeg_sys_next::av_dict_free(&mut options);}
  assert!(root.as_ptr().is_null());assert_eq!(root.retire().is_err(),refuse);
  let f=o.ledger.counts().format_packets;assert_eq!(f.parents,1);assert_eq!(f.counts(),if refuse{(104,1,0)}else{(0,0,0)});
  root.retire().unwrap();drop(root);assert_eq!(o.ledger.counts().format_packets,f);
 }
}
#[test]fn format_packets_actual_registry_bound_rejects_third_without_affecting_live_owners(){
 let a=backing::Owner::fresh_test();let b=backing::Owner::fresh_test();let c=backing::Owner::fresh_test();
 let mut x=FormatRoot::new(a).unwrap();let mut y=FormatRoot::new(b).unwrap();
 let before_a=a.ledger.counts().format_packets;let before_b=b.ledger.counts().format_packets;
 // The new equally finite default registry refuses first, before the Packet registry.
 assert_eq!(FormatRoot::new(c).err().unwrap(),decode::Fault::new(LIMIT,"Format default native registry full"));assert!(c.ledger.counts().format_packets.retired());
 assert_eq!(a.ledger.counts().format_packets,before_a);assert_eq!(b.ledger.counts().format_packets,before_b);
 x.retire().unwrap();y.retire().unwrap();let mut z=FormatRoot::new(c).unwrap();z.retire().unwrap();
}
#[test]fn format_packets_logical_authority_replay_and_pending_bounds_are_read_only(){
 let(o,n)=fake();let key=call(o,o.generation,n,0x1000,1,2,0,104);assert!(key>=256);
 let before=o.ledger.counts().format_packets;
 assert_eq!(call(o,o.generation,n,0x1000,2,2,0,104),POISONED);assert_eq!(o.ledger.counts().format_packets,before);
 assert_eq!(call(o,o.generation,n,0x1000,1,key|3,0x2000,104),OK);
 for (g,nonce,parent,site,k,p,bytes) in [(o.generation+1,n,0x1000,1,key,0x2000,104),(o.generation,n+1,0x1000,1,key,0x2000,104),(o.generation,n,0x1008,1,key,0x2000,104),(o.generation,n,0x1000,2,key,0x2000,104),(o.generation,n,0x1000,1,key+256,0x2000,104),(o.generation,n,0x1000,1,key,0x2008,104),(o.generation,n,0x1000,1,key,0x2000,105)]{
  let before=Box::new(o.ledger.counts());assert_eq!(call(o,g,nonce,parent,site,k|6,p,bytes),POISONED);assert_eq!(*before,o.ledger.counts());
 }
 assert_eq!(call(o,o.generation,n,0x1000,1,key|6,0x2000,104),OK);
 let before=Box::new(o.ledger.counts());assert_eq!(call(o,o.generation,n,0x1000,1,key|6,0x2000,104),POISONED);assert_eq!(*before,o.ledger.counts());
}
#[test]fn format_packets_logical_changed_hold_and_panic_never_credit_successor(){
 for mode in 0..6{let(o,n)=fake();let key=call(o,o.generation,n,0x1000,1,2,0,104);assert_eq!(call(o,o.generation,n,0x1000,1,key|3,0x2000,104),OK);
  hook(1,&fp::AFTER_FREE,move||{let mut c=o.ledger.0.lock().unwrap();match mode{0=>c.generation+=1,1=>c.format_packets.nonce+=1,2=>c.format_packets.parent+=8,3=>c.format_packets.rows[0].key+=256,4=>c.format.peak_count+=1,_=>c.faulted=true};drop(c);panic!("Changed authority during actual-credit control hold");});
  assert_eq!(call(o,o.generation,n,0x1000,1,key|6,0x2000,104),POISONED);
  let c=o.ledger.counts();assert_eq!(c.format_packets.counts(),(104,1,0));assert!(c.format_packets.retirement.is_none());
  assert_eq!(c.format_packets.rows[0].status,2);assert_eq!(c.format_packets.frees,[0,0]);
 }
 let(o,n)=fake();o.ledger.0.lock().unwrap().format_packets.next_serial=0x00ff_ffff;
 assert_eq!(call(o,o.generation,n,0x1000,1,2,0,104),LIMIT);assert_eq!(o.ledger.counts().format_packets.counts(),(0,0,0));
}
#[test]fn format_packets_actual_source_decode_seek_and_close_retire_both_originals(){
 let raw=md::oracle();let mut m=md::Memory::original();let s=md::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();
 assert_eq!(md::construct(s,id),OK);assert_eq!(s.counts().format_packets.counts(),(208,2,0));
 assert_eq!(md::decode_suffix(s,id,0,&raw),Ok(8197));
 assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),OK);
 assert_eq!(md::decode_suffix(s,id,4097,&raw),Ok(8197));assert_eq!(s.close(id),OK);
 let f=s.counts().format_packets;assert!(f.retired());assert_eq!(f.creates,f.frees);assert_eq!(f.parents,2);
}
#[test]fn format_packets_actual_refused_old_retirement_fences_seek_and_source_reuse(){
 for site in 1..=2{let mut m=md::Memory::original();let s=md::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();assert_eq!(md::construct(s,id),OK);
  let before=s.test_publication(id).unwrap();fp::REFUSE_CREDIT.with(|v|v.set(site));
  assert_eq!(s.serial(id,|_,state|state.decoder.as_mut().unwrap().seek(4097)),POISONED);assert_eq!(s.test_publication(id).unwrap(),before);
  assert_eq!(s.diagnostic(id).unwrap().fault,Some(decode::Fault::new(POISONED,"Format Packet credit invariant")));
  assert_eq!(s.counts().format_packets.creates,[1,1]);assert_eq!(s.close(id),POISONED);
  let f=s.counts().format_packets;assert_eq!(f.counts(),(104,1,0));assert!(s.counts().format.retired());
  assert_eq!(s.close(id),POISONED);assert_eq!(s.counts().format_packets,f);assert!(s.begin_with_payload(m.source(),FLAC).is_err());
 }
}
#[test]fn format_packets_actual_owned_entry_refuses_invalid_inputs_before_constructor(){
 let o=backing::Owner::fresh_test();let before=Box::new(o.ledger.counts());
 for mode in 0..7{
  let input=packet_payload::Input{size:if mode==0{47}else{48},version:if mode==1{2}else{1},event:if mode==2{None}else{Some(fp::event)},ledger:if mode==3{ptr::null_mut()}else{(o.ledger as *const backing::Ledger).cast_mut().cast()},generation:if mode==4{0}else{o.generation},nonce:if mode==5{0}else{1},parent:if mode==6{0x1000}else{0}};
  let mut out=0x1000usize as *mut ffmpeg_sys_next::AVFormatContext;
  assert_eq!(unsafe{fp::kp_avformat_alloc_context_owned_v1(&input,&mut out)},-22);assert!(out.is_null());assert_eq!(o.ledger.counts(),*before);
 }
 let mut out=ptr::null_mut();assert_eq!(unsafe{fp::kp_avformat_alloc_context_owned_v1(ptr::null(),&mut out)},-22);
 assert_eq!(unsafe{fp::kp_avformat_alloc_context_owned_v1(ptr::null(),ptr::null_mut())},-22);
}
#[test]fn format_packets_actual_pending_free_cleanup_panic_preserves_work_fault(){
 for site in 1..=2{let o=backing::Owner::fresh_test();fp::REFUSE_COMMIT.with(|v|v.set(site));
  hook(site,&fp::AFTER_PENDING_FREE,||panic!("Pending Packet physical free cleanup panic"));
  let error=FormatRoot::new(o).err().unwrap();assert_eq!(error,decode::Fault::new(POISONED,"Format Packet commit invariant"));
  let c=o.ledger.counts();assert!(c.format.retired());assert_eq!(c.format_packets.counts(),(104,1,1));
  assert_eq!(c.format_packets.retirement,Some(decode::Fault::new(POISONED,"Format Packet callback panic")));
 }
}
#[test]fn format_packets_logical_nonce_exhaustion_cannot_reissue_constructor_authority(){
 let o=backing::Owner::fresh_test();{let mut c=o.ledger.0.lock().unwrap();c.format.bytes=632;c.format.count=1;c.format.pending=1;c.format_packets.next_nonce=u64::MAX;}
 let before=Box::new(o.ledger.counts());assert_eq!(fp::issue(o).err().unwrap(),decode::Fault::new(LIMIT,"Format Packet nonce exhausted"));assert_eq!(o.ledger.counts(),*before);
 for (bytes,count,pending) in [(631,1,1),(632,0,1),(632,1,0)] {
  let o=backing::Owner::fresh_test();{let mut c=o.ledger.0.lock().unwrap();c.format.bytes=632;c.format.count=1;c.format.pending=1;}
  let input=fp::issue(o).unwrap();{let mut c=o.ledger.0.lock().unwrap();c.format.bytes=bytes;c.format.count=count;c.format.pending=pending;}
  let before=Box::new(o.ledger.counts());assert_eq!(call(o,o.generation,input.nonce,0x1000,0,1,0,632),POISONED);assert_eq!(o.ledger.counts(),*before);
 }
}
#[test]fn format_packets_actual_source_IO_preserves_work_fault_over_later_object_credit_refusal(){
 for site in 1..=2{let mut m=md::Memory::original();let address=(&mut m as *mut md::Memory)as usize;
  let s=md::slot();let id=s.begin_with_payload(m.source(),FLAC).unwrap();let before=s.test_publication(id).unwrap();
  format_root::AFTER_ALLOC.with(|v|*v.borrow_mut()=Some(Box::new(move||{unsafe{(*(address as *mut md::Memory)).bytes.clear();}fp::REFUSE_CREDIT.with(|v|v.set(site));})));
  assert_eq!(md::construct(s,id),IO);assert_eq!(s.test_publication(id).unwrap(),before);
  assert_eq!(s.diagnostic(id).unwrap().fault.unwrap().status,IO);assert_eq!(s.close(id),POISONED);
  let diagnostic=s.diagnostic(id).unwrap();assert_eq!(diagnostic.fault.unwrap().status,IO);assert_eq!(diagnostic.cleanup,Some(decode::Fault::new(POISONED,"Format Packet credit invariant")));
  assert_eq!(s.counts().format_packets.counts(),(104,1,0));
 }
}
#[test]fn format_packets_actual_matched_native_origins(){
 use std::os::windows::ffi::OsStrExt;
 #[link(name="kernel32")]unsafe extern "system" {
  fn GetModuleHandleW(name:*const u16)->*mut std::ffi::c_void;
  fn GetModuleFileNameW(module:*mut std::ffi::c_void,name:*mut u16,size:u32)->u32;
 }
 fp::sizes().unwrap();let sdk=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_DURATION_EXPECT_SDK").unwrap());
 for name in ["avutil-60.dll","avcodec-62.dll","avformat-62.dll"] {
  let wide:Vec<u16>=std::ffi::OsStr::new(name).encode_wide().chain(Some(0)).collect();let module=unsafe{GetModuleHandleW(wide.as_ptr())};assert!(!module.is_null());
  let mut buffer=[0u16;32768];let count=unsafe{GetModuleFileNameW(module,buffer.as_mut_ptr(),buffer.len()as u32)}as usize;assert!(count>0&&count<buffer.len());
  let actual=std::path::PathBuf::from(String::from_utf16(&buffer[..count]).unwrap()).canonicalize().unwrap();assert_eq!(actual,sdk.join("bin").join(name).canonicalize().unwrap());
  println!("FORMAT_PACKETS_NATIVE_ORIGIN {name} {}",actual.display());
 }
}
#[test]fn format_packets_actual_saved_parent_authority_survives_new_constructor_during_old_ack(){
 let a=backing::Owner::fresh_test();let b=backing::Owner::fresh_test();let mut old=FormatRoot::new(a).unwrap();let parent=old.as_ptr()as usize;
 let retained=std::rc::Rc::new(std::cell::RefCell::new(None));let moved=retained.clone();
 hook(0,&fp::AFTER_PARENT_FREE,move||{
  let f=a.ledger.counts().format_packets;assert_eq!(f.counts(),(0,0,0));assert_eq!(f.phase,3);assert_eq!(a.ledger.counts().format.bytes,632);
  let replacement=FormatRoot::new(b).unwrap();let address=replacement.as_ptr()as usize;
  assert_eq!(b.ledger.counts().format_packets.counts(),(208,2,0));assert_eq!(b.ledger.counts().format_packets.parents,0);
  println!("FORMAT_PACKETS_PARENT_ACK actual_new_constructor_during_old_post_free_ack=true registry_lock_not_held=true reused_parent_address={} address_reuse_not_forced=true",address==parent);
  *moved.borrow_mut()=Some(replacement);
 });
 old.retire().unwrap();let saved=a.ledger.counts().format_packets;assert!(saved.retired());assert_eq!(saved.parents,1);
 assert_eq!(b.ledger.counts().format_packets.counts(),(208,2,0));assert_eq!(b.ledger.counts().format_packets.parents,0);
 let mut replacement=retained.borrow_mut().take().unwrap();replacement.retire().unwrap();assert!(b.ledger.counts().format_packets.retired());assert_eq!(a.ledger.counts().format_packets,saved);
}
