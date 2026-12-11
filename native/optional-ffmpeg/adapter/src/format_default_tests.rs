// GPL-3.0-only. Actual constructors/frees plus separately labeled callback models.
use super::*;
use std::cell::Cell;
use crate::{backing::{Owner,Counts},format_default as d,format_root::FormatRoot,format_packets as fp};
fn hook(h:&'static std::thread::LocalKey<d::Hook>,f:impl FnOnce()+'static){h.with(|v|*v.borrow_mut()=Some(Box::new(f)));}
struct Reset;
impl Drop for Reset{fn drop(&mut self){unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}}}
fn call(o:Owner,n:u64,w:u64,parent:usize,a:u32,p:usize,b:usize)->u32{unsafe{d::event((o.ledger as *const backing::Ledger).cast_mut().cast(),o.generation,n,w,parent,a,p,b)}}
fn fake()->(Owner,d::Input){let o=Owner::fresh_test();{let mut c=o.ledger.0.lock().unwrap();c.format=format_root::FormatCounts{bytes:632,count:1,pending:1,peak_bytes:632,peak_count:1};}let x=d::issue(o).unwrap();assert_eq!(call(o,x.constructor,x.work,0,1,0,0),OK);assert_eq!(call(o,x.constructor,x.work,0x1000,2,0,632),OK);(o,x)}
#[test]fn format_default_actual_constructor_authority_work_and_unowned_isolation(){
 d::sizes().unwrap();let o=Owner::fresh_test();o.ledger.0.lock().unwrap().format_default.next_work=7;
 hook(&d::BEFORE_ALLOC,move||{let c=o.ledger.counts();assert_eq!((c.format.pending,c.format_packets.phase,c.format_packets.parent),(1,1,0));let f=c.format_default;assert_eq!((f.counts.bytes,f.counts.pending,f.attempts),(3,1,1));assert!(!f.work_done);assert_ne!(f.work,f.nonce);});
 let mut root=FormatRoot::new(o).unwrap();let f=o.ledger.counts().format_default;assert_eq!((f.counts.bytes,f.counts.pending,f.status),(3,0,2));assert!(f.work_done);assert_eq!(unsafe{std::slice::from_raw_parts((*root.as_ptr()).dump_separator,3)},b", \0");
 unsafe{let p=ffmpeg_sys_next::avformat_alloc_context();assert!(!p.is_null());assert_eq!(std::slice::from_raw_parts((*p).dump_separator,3),b", \0");ffmpeg_sys_next::avformat_free_context(p);}
 assert_eq!(o.ledger.counts().format_default,f);root.retire().unwrap();let f=o.ledger.counts().format_default;assert!(f.retired());assert_eq!((f.creates,f.frees,f.parents),(1,1,1));
 println!("FORMAT_DEFAULT_LAYOUT Family={} Input={} Slot={} State={} Io={} registry152=true request3=true work_ends_before_storage=true",size_of::<d::Family>(),size_of::<d::Input>(),size_of::<slot::Slot>(),size_of::<State>(),size_of::<decode::Io>());
}
#[test]fn format_default_actual_parent_NULL_rollback_releases_native_registry(){
 for _ in 0..4{let _reset=Reset;let o=Owner::fresh_test();format_root::BEFORE_ALLOC.with(|v|*v.borrow_mut()=Some(Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(1)})));
 let e=FormatRoot::new(o).err().unwrap();assert_eq!((e.status,e.native),(LIMIT,-12));let c=o.ledger.counts();assert!(c.format_default.retired()&&c.format_packets.retired()&&c.format.retired());assert_eq!((c.format_default.attempts,c.format_default.parents),(0,1));}
 let o=Owner::fresh_test();FormatRoot::new(o).unwrap().retire().unwrap();
}
#[test]fn format_default_actual_optional_NULL_is_distinct_from_accounting_refusal(){
 let _reset=Reset;let o=Owner::fresh_test();hook(&d::BEFORE_ALLOC,||unsafe{ffmpeg_sys_next::av_max_alloc(2)});hook(&d::AFTER_NULL,||unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)});
 let mut r=FormatRoot::new(o).unwrap();assert!(unsafe{(*r.as_ptr()).dump_separator.is_null()});let f=o.ledger.counts().format_default;assert_eq!((f.nulls,f.attempts,f.counts.bytes),(1,1,0));assert!(f.work_done&&f.primary.is_none()&&f.retirement.is_none());r.retire().unwrap();assert!(o.ledger.counts().format_default.retired());
}
#[test]fn format_default_actual_reserve_refusal_has_no_child_and_original_cleanup(){
 let o=Owner::fresh_test();d::REFUSE_RESERVE.with(|v|v.set(true));let e=FormatRoot::new(o).err().unwrap();assert_eq!(e,decode::Fault::new(LIMIT,"Format default allocation grant"));let c=o.ledger.counts();assert!(c.format_default.retired()&&c.format.retired()&&c.format_packets.retired());assert_eq!((c.format_default.attempts,c.format_default.creates),(0,0));assert!(!c.faulted);
 FormatRoot::new(o).unwrap().retire().unwrap();
}
#[test]fn format_default_actual_commit_refusal_and_panic_pin_exact_original(){
 for mode in 0..3{let o=Owner::fresh_test();match mode{0=>d::REFUSE_COMMIT.with(|v|v.set(true)),1=>hook(&d::BEFORE_ALLOC,||panic!("default pending panic")),_=>hook(&d::AFTER_COMMIT,||panic!("default committed panic"))}
 let e=FormatRoot::new(o).err().unwrap();assert_eq!(e.status,POISONED);let c=o.ledger.counts();assert!(c.format.retired()&&c.faulted);assert_eq!(c.format_default.counts.bytes,3);assert_eq!(c.format_default.dead,mode!=1);assert_eq!(c.format_default.frees,u64::from(mode!=1));assert!(FormatRoot::new(o).is_err());assert!(o.ledger.begin(o.generation+1).is_err());}
}
#[test]fn format_default_actual_later_Packet_NULL_preserves_native_error_and_retirement(){
 for refuse in [false,true]{let _reset=Reset;let o=Owner::fresh_test();fp::BEFORE_ALLOC.with(|v|*v.borrow_mut()=Some((1,Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(1)}))));fp::AFTER_NULL.with(|v|*v.borrow_mut()=Some((1,Box::new(||unsafe{ffmpeg_sys_next::av_max_alloc(8*1024*1024)}))));if refuse{d::REFUSE_CREDIT.with(|v|v.set(true));}
 let e=FormatRoot::new(o).err().unwrap();assert_eq!((e.status,e.native),(LIMIT,-12));let c=o.ledger.counts();assert!(c.format.retired());assert_eq!(c.format_default.frees,1);assert_eq!(c.format_default.counts.bytes,if refuse{3}else{0});assert_eq!(c.format_default.retirement.is_some(),refuse);}
}
#[test]fn format_default_actual_free_before_credit_refusal_and_panic_are_not_replayed(){
 for panic in [false,true]{let o=Owner::fresh_test();let mut r=FormatRoot::new(o).unwrap();hook(&d::AFTER_FREE,move||{let c=o.ledger.counts();assert_eq!((c.format.count,c.format_default.counts.bytes,c.format_default.frees),(1,3,1));assert!(c.format_default.dead);if panic{panic!("default physical-free panic");}});if !panic{d::REFUSE_CREDIT.with(|v|v.set(true));}
 assert_eq!(r.retire().unwrap_err().status,POISONED);let c=o.ledger.counts();assert!(c.format.retired()&&c.faulted);assert_eq!(c.format_default.counts.bytes,3);assert!(c.format_default.dead);r.retire().unwrap();assert_eq!(o.ledger.counts(),c);assert!(o.ledger.begin(o.generation+1).is_err());}
}
#[test]fn format_default_actual_registry_full_is_bounded_and_does_not_mutate_live_owners(){
 let a=Owner::fresh_test();let b=Owner::fresh_test();let mut ra=FormatRoot::new(a).unwrap();let mut rb=FormatRoot::new(b).unwrap();let ca=a.ledger.counts();let cb=b.ledger.counts();let o=Owner::fresh_test();let e=FormatRoot::new(o).err().unwrap();assert_eq!(e,decode::Fault::new(LIMIT,"Format default native registry full"));assert_eq!(a.ledger.counts(),ca);assert_eq!(b.ledger.counts(),cb);assert!(o.ledger.counts().format_default.retired());ra.retire().unwrap();rb.retire().unwrap();FormatRoot::new(o).unwrap().retire().unwrap();
}
#[test]fn format_default_logical_stale_identity_and_pointer_rejections_are_read_only(){
 let(o,x)=fake();assert_eq!(call(o,x.constructor,x.work,0x1000,3,0,3),256);assert_eq!(call(o,x.constructor,x.work,0x1000,260,0x2000,3),OK);
 let current=o.ledger.counts();for (g,n,w,parent,a,p,b) in [(o.generation+1,x.constructor,x.work,0x1000,262,0x2000,3),(o.generation,x.constructor+1,x.work,0x1000,262,0x2000,3),(o.generation,x.constructor,x.work+1,0x1000,262,0x2000,3),(o.generation,x.constructor,x.work,0x1001,262,0x2000,3),(o.generation,x.constructor,x.work,0x1000,262,0x2001,3),(o.generation,x.constructor,x.work,0x1000,262,0x2000,4),(o.generation,x.constructor,x.work,0x1000,5,0,3)]{
 assert_eq!(unsafe{d::event((o.ledger as *const backing::Ledger).cast_mut().cast(),g,n,w,parent,a,p,b)},POISONED);assert_eq!(o.ledger.counts(),current);}
 println!("FORMAT_DEFAULT_LOGICAL stale_same_address_wrong_ctor_work_and_generation_read_only=true no_native_address_reuse_claim=true");
}
#[test]fn format_default_logical_changed_held_successor_and_panic_do_not_latch_faults(){
 for panic in [false,true]{let(o,x)=fake();let saved=std::rc::Rc::new(Cell::new(None::<Counts>));let out=saved.clone();hook(&d::BEFORE_ALLOC,move||{let mut c=o.ledger.0.lock().unwrap();c.format_default.nonce+=1;c.format_default.work+=7;out.set(Some(*c));drop(c);if panic{panic!("changed default owner during hold");}});
 assert_eq!(call(o,x.constructor,x.work,0x1000,3,0,3),POISONED);assert_eq!(o.ledger.counts(),saved.get().unwrap());}
}
#[test]fn format_default_logical_work_completion_and_pointer_bearing_NULL_are_separate(){
 let(o,x)=fake();assert_eq!(call(o,x.constructor,x.work,0x1000,3,0,3),256);assert_eq!(call(o,x.constructor,x.work,0x1000,260,0x2000,3),OK);
 {let mut c=o.ledger.0.lock().unwrap();c.format_default.status=1;c.format_default.counts.pending=1;}let before=o.ledger.counts();assert_eq!(call(o,x.constructor,x.work,0x1000,5,0,3),POISONED);assert_eq!(o.ledger.counts(),before);
 {let mut c=o.ledger.0.lock().unwrap();c.format_default.status=2;c.format_default.counts.pending=0;}
 d::returned(o,x,0,0x1000).unwrap();assert!(o.ledger.counts().format_default.work_done);assert_eq!(o.ledger.counts().format_default.counts.bytes,3);let before=o.ledger.counts();assert_eq!(call(o,x.constructor,x.work,0x1000,3,0,3),POISONED);assert_eq!(o.ledger.counts(),before);assert_eq!(call(o,x.constructor,x.work,0x1000,262,0x2000,3),OK);assert_eq!(call(o,x.constructor,x.work,0x1000,263,0x2000,3),OK);assert_eq!(call(o,x.constructor,x.work,0x1000,9,0,0),OK);assert!(o.ledger.counts().format_default.retired());
}
#[test]fn format_default_actual_recycled_parent_addresses_reject_old_callbacks(){
 let o=Owner::fresh_test();let mut seen=std::collections::BTreeMap::new();let mut reused=0;
 for _ in 0..256{let mut r=FormatRoot::new(o).unwrap();let f=o.ledger.counts().format_default;if let Some((n,w,p))=seen.insert(f.parent,(f.nonce,f.work,f.pointer)){let c=o.ledger.counts();assert_eq!(call(o,n,w,f.parent,262,p,3),POISONED);assert_eq!(o.ledger.counts(),c);reused+=1;}r.retire().unwrap();}
 assert!(reused>0,"Actual allocator recycling must be observed for this check");let f=o.ledger.counts().format_default;assert!(f.retired());assert_eq!((f.creates,f.frees,f.parents),(256,256,256));println!("FORMAT_DEFAULT_ACTUAL parent_reuse_observations={reused} constructors256=true old_callbacks_read_only=true");
}
#[test]fn format_default_logical_checked_identity_exhaustion_is_atomic(){
 for work in [false,true]{let o=Owner::fresh_test();{let mut c=o.ledger.0.lock().unwrap();c.format=format_root::FormatCounts{bytes:632,count:1,pending:1,peak_bytes:632,peak_count:1};if work{c.format_default.next_work=u64::MAX;}else{c.format_default.next_nonce=u64::MAX;}}
 let before=o.ledger.counts();assert_eq!(d::issue(o).err().unwrap().status,LIMIT);assert_eq!(o.ledger.counts(),before);}
}
#[test]fn format_default_logical_parent_retirement_cannot_reissue_unfinished_work(){
 let(o,x)=fake();assert_eq!(call(o,x.constructor,x.work,0x1000,9,0,0),OK);let before=o.ledger.counts();
 assert!(!before.format_default.retired(),"Native parent death does not complete the still-running constructor work");
 assert!(d::issue(o).is_err());assert_eq!(o.ledger.counts(),before);
 d::returned(o,x,-12,0).unwrap();assert!(o.ledger.counts().format_default.retired());let next=d::issue(o).unwrap();assert!(next.constructor>x.constructor&&next.work>x.work);
}
fn return_window()->(Owner,d::Input){let(o,x)=fake();assert_eq!(call(o,x.constructor,x.work,0x1000,9,0,0),OK);assert!(!o.ledger.counts().format_default.retired());(o,x)}
#[test]fn format_default_return_foreign_ledger_alias_is_read_only(){
 let(a,x)=return_window();let(_b,y)=return_window();assert_eq!((x.constructor,x.work),(y.constructor,y.work));assert_ne!(x.ledger,y.ledger);let before=a.ledger.counts();assert!(d::returned(a,y,-12,0).is_err(),"Foreign equal-number capability must be refused");assert_eq!(a.ledger.counts(),before);
}
#[test]fn format_default_return_wrong_input_generation_is_read_only(){
 let(o,mut x)=return_window();x.generation=x.generation.checked_add(1).unwrap();let before=o.ledger.counts();assert!(d::returned(o,x,-12,0).is_err(),"Input generation is part of return authority");assert_eq!(o.ledger.counts(),before);
}
unsafe extern "C" fn foreign_return_event(_: *mut std::ffi::c_void,_:u64,_:u64,_:u64,_:usize,_:u32,_:usize,_:usize)->u32{POISONED}
#[test]fn format_default_return_malformed_envelope_is_read_only(){
 for mode in 0..8{let(o,mut x)=return_window();match mode{0=>x.size=0,1=>x.version=2,2=>x.event=None,3=>x.event=Some(foreign_return_event),4=>x.ledger=std::ptr::null_mut(),5=>x.parent=0x1000,6=>x.constructor=0,_=>x.work=0};let before=o.ledger.counts();assert!(d::returned(o,x,-12,0).is_err(),"Malformed return envelope mode{mode}");assert_eq!(o.ledger.counts(),before);}
}
#[test]fn format_default_return_original_capability_finishes_only_original_work(){
 let(o,x)=return_window();d::returned(o,x,-12,0).unwrap();assert!(o.ledger.counts().format_default.retired());let before=o.ledger.counts();assert!(d::returned(o,x,-12,0).is_err());assert_eq!(o.ledger.counts(),before);
}
#[test]fn format_default_changed_field_alias_contains_generic_free_and_preserves_original_debt(){
 use std::os::windows::ffi::OsStrExt;
 unsafe extern "system"{fn GetModuleHandleW(name:*const u16)->*mut std::ffi::c_void;fn GetModuleFileNameW(module:*mut std::ffi::c_void,name:*mut u16,size:u32)->u32;}
 let sdk=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_DURATION_EXPECT_SDK").unwrap());
 for dll in ["avformat-62.dll","avutil-60.dll"]{let wide:Vec<u16>=std::ffi::OsStr::new(dll).encode_wide().chain(Some(0)).collect();let module=unsafe{GetModuleHandleW(wide.as_ptr())};assert!(!module.is_null());let mut out=[0u16;32768];let n=unsafe{GetModuleFileNameW(module,out.as_mut_ptr(),out.len() as u32)}as usize;assert!(n>0&&n<out.len());let actual=std::path::PathBuf::from(String::from_utf16(&out[..n]).unwrap());assert_eq!(actual.canonicalize().unwrap(),sdk.join("bin").join(dll).canonicalize().unwrap());println!("FORMAT_DEFAULT_F2_NATIVE_ORIGIN_AFTER_INITIALIZATION {dll} {}",actual.display());}
 let a=Owner::fresh_test();let b=Owner::fresh_test();let mut ra=FormatRoot::new(a).unwrap();let mut rb=FormatRoot::new(b).unwrap();let original=a.ledger.counts().format_default;let untouched=b.ledger.counts();let alias=unsafe{(*rb.as_ptr()).dump_separator};assert_ne!(original.pointer,alias as usize);unsafe{(*ra.as_ptr()).dump_separator=alias;}
 assert_eq!(ra.retire().unwrap_err().status,POISONED);let debt=a.ledger.counts();assert!(debt.format.retired()&&debt.faulted);assert_eq!((debt.format_default.pointer,debt.format_default.counts.bytes,debt.format_default.frees),(original.pointer,3,0));assert!(!debt.format_default.dead);assert_eq!(b.ledger.counts(),untouched);assert_eq!(unsafe{std::slice::from_raw_parts((*rb.as_ptr()).dump_separator,3)},b", \0");ra.retire().unwrap();assert_eq!(a.ledger.counts(),debt);assert!(a.ledger.begin(a.generation+1).is_err());rb.retire().unwrap();assert!(b.ledger.counts().format_default.retired());assert_eq!(b.ledger.counts().format_default.frees,1);
 println!("FORMAT_DEFAULT_F2_ACTUAL alias_root_survives_original_parent_cleanup=true original_live_debt3_retained=true other_root_freed_once=true poisoned_owner_not_reused=true");
}
