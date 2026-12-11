// GPL-3.0-only. Actual diagnostic DLL pair and synchronized ownership controls.
use crate::reqopt_runtime::*;
use std::{mem::{size_of,offset_of},sync::mpsc};
fn ample(id:u64)->Fixture{Fixture::new(id,160,131072)}
struct Scope<'a>{f:&'a Fixture,x:Box<Exec>,ticket:Ticket,done:bool}
impl<'a>Scope<'a>{
 fn new(f:&'a Fixture)->Self {Self::with_frame(f,Box::new(zero()))}
 fn with_frame(f:&'a Fixture,mut x:Box<Exec>)->Self{
  let s=f.snapshot().0;let mut c=zero();let mut t=zero();unsafe{
   assert_eq!(kpx_util_claim_v1(f.ptr(),&s,&mut c),OK);
   assert_eq!(kpx_util_attach_v1(f.ptr(),&c,&mut *x,&mut t),OK);
  }Self{f,x,ticket:t,done:false}
 }
 fn lookup(&mut self,q:usize)->(u32,Report){let mut r=zero();let code=unsafe{kpx_util_lookup_v1(self.f.ptr(),&self.ticket,&mut *self.x,q,&mut r)};(code,r)}
 fn close(&mut self)->u32{let code=unsafe{kpx_util_end_v1(self.f.ptr(),&self.ticket,&mut *self.x)};self.done=true;code}
 fn take_frame(mut self)->Box<Exec>{assert_eq!(self.close(),OK);std::mem::replace(&mut self.x,Box::new(zero()))}
}
impl Drop for Scope<'_>{fn drop(&mut self){if!self.done{let _=self.close();}}}
struct ForeignProbe {owner:usize,snapshot:Snapshot}
unsafe impl Send for ForeignProbe {}
impl ForeignProbe{fn run(self)->(u32,Report){let mut r=zero();let code=unsafe{kpx_format_probe_v1(self.owner as *mut _,&self.snapshot,0,&mut r)};(code,r)}}
struct ForeignTicket {owner:usize,ticket:Ticket,frame:usize}
unsafe impl Send for ForeignTicket {}
impl ForeignTicket{fn run(self)->(u32,u32){let mut r=zero();unsafe{(kpx_util_lookup_v1(self.owner as *mut _,&self.ticket,self.frame as *mut _,0,&mut r),kpx_util_end_v1(self.owner as *mut _,&self.ticket,self.frame as *mut _))}}}
#[test]fn compiled_versioned_layout_and_lock_geometry(){
 let mut v=[0u64;16];assert_eq!(unsafe{kpx_util_layout_v1(v.as_mut_ptr(),16)},OK);
 assert_eq!(&v[..2],&[1,16]);assert_eq!(v[4],size_of::<Claim>()as u64);assert_eq!(v[5],size_of::<Ticket>()as u64);
 assert_eq!(v[6],size_of::<Report>()as u64);assert_eq!(v[7],size_of::<Diag>()as u64);assert_eq!(v[8],1880);
 assert_eq!(v[9],size_of::<Snapshot>()as u64);assert_eq!(v[10],size_of::<Request>()as u64);assert_eq!(v[11],8);assert_eq!(v[12],16);assert_eq!(v[15],offset_of!(Ticket,frame)as u64);
 assert_eq!(unsafe{kpx_util_layout_v1(v.as_mut_ptr(),15)},POISONED);
 println!("bridge_layout={v:?}");println!("host_ledger_box_request={}",size_of::<Ledger>());
}
#[test]fn actual_loaded_three_module_origins(){
 unsafe extern "system"{fn GetModuleHandleW(s:*const u16)->*mut std::ffi::c_void;fn GetModuleFileNameW(m:*mut std::ffi::c_void,o:*mut u16,n:u32)->u32;}
 let runtime=std::path::PathBuf::from(std::env::var("KP_EXEC_RUNTIME").unwrap());
 for name in ["avutil-60.dll","avformat-62.dll"]{
  let wide:Vec<_>=name.encode_utf16().chain([0]).collect();let mut b=[0u16;32768];let n=unsafe{let m=GetModuleHandleW(wide.as_ptr());assert!(!m.is_null());GetModuleFileNameW(m,b.as_mut_ptr(),b.len()as u32)}as usize;
  assert!(n>0&&n<b.len());let actual=std::path::PathBuf::from(String::from_utf16(&b[..n]).unwrap());assert_eq!(actual.canonicalize().unwrap(),runtime.join(name).canonicalize().unwrap());println!("module_origin={}",actual.display());
 }
}
#[test]fn caller_and_utility_borrow_the_same_single_frame_over_live_page(){
 let mut f=ample(1);assert_eq!(f.bootstrap().status,OK);let(s,_)=f.snapshot();let r=f.probe(s.page.root.pointer);
 assert_eq!(r.status,OK);assert_eq!(r.end_status,OK);assert_ne!(r.caller_frame,0);assert_eq!(r.caller_frame,r.utility_frame);assert_eq!(r.found,1);assert_eq!(r.leaf_calls,1);assert_eq!(f.diag().frames_created,1);
 let(after,_)=f.snapshot();assert_eq!(after.borrow_active,0);assert_eq!(after.work.actual_ops,40);assert_eq!(after.work.actual_bytes,57344);assert_eq!(after.remaining_ops,120);
 assert_eq!(f.data().observed_busy,BUSY);assert_eq!(f.finish().status,OK);assert_eq!(f.snapshot().1.free_count,1);
 println!("one_frame={{\"caller\":{},\"utility\":{},\"borrow_serial\":{},\"remaining_ops\":{}}}",r.caller_frame,r.utility_frame,r.borrow_serial,r.remaining_ops);
}
#[test]fn empty_page_lookup_is_bounded_and_no_new_materialization(){let mut f=ample(2);let r=f.probe(0);assert_eq!(r.status,OK);assert_eq!(r.found,0);assert_eq!(f.snapshot().0.work.actual_ops,8);assert_eq!(f.snapshot().1.original_pointer,0);}
#[test]fn later_scopes_only_consume_the_original_remaining_allowance(){let mut f=ample(3);for n in 1..=3 {assert_eq!(f.probe(0).status,OK);let s=f.snapshot().0;assert_eq!(s.work.actual_ops,n*8);assert_eq!(s.remaining_ops,160-n*8);assert_eq!(s.borrow_serial,n);assert_eq!(s.borrow_active,0);}}
#[test]fn changed_source_snapshot_cannot_claim_or_mint_frame(){let f=ample(4);let before=f.snapshot().0;for n in 0..6{let mut s=before;match n{0=>s.cap.source_lease+=1,1=>s.cap.constructor_serial+=1,2=>s.cap.owner_nonce+=1,3=>s.remaining_ops+=1,4=>s.revision+=1,_=>s.cap.work_epoch+=1};let mut c=zero();assert_eq!(unsafe{kpx_util_claim_v1(f.ptr(),&s,&mut c)},POISONED);}assert_eq!(f.diag().frames_created,0);assert_eq!(f.snapshot().0.revision,before.revision);}
#[test]fn changed_claim_fields_are_read_only_and_original_claim_cancels(){let f=ample(5);let s=f.snapshot().0;let mut c:Claim=zero();assert_eq!(unsafe{kpx_util_claim_v1(f.ptr(),&s,&mut c)},OK);for n in 0..7{let mut bad=c;match n{0=>bad.owner_serial+=1,1=>bad.scope_serial+=1,2=>bad.thread_id+=1,3=>bad.cap.source_lease+=1,4=>bad.cap.constructor_serial+=1,5=>bad.version+=1,_=>bad.reserved=1};let mut x:Box<Exec>=Box::new(zero());let mut t=zero();assert_eq!(unsafe{kpx_util_attach_v1(f.ptr(),&bad,&mut*x,&mut t)},POISONED);}assert_eq!(unsafe{kpx_util_cancel_claim_v1(f.ptr(),&c)},OK);assert_eq!(f.diag().frames_created,0);assert_eq!(f.snapshot().0.borrow_serial,0);}
#[test]fn wrong_ticket_fields_never_mutate_the_live_scope(){let f=ample(6);let mut s=Scope::new(&f);let original=s.ticket;for n in 0..8{let mut t=original;match n{0=>t.claim.owner_serial+=1,1=>t.claim.scope_serial+=1,2=>t.borrow_serial+=1,3=>t.frame+=8,4=>t.claim.cap.source_lease+=1,5=>t.claim.cap.constructor_serial+=1,6=>t.reserved=1,_=>t.state=0};let mut r=zero();assert_eq!(unsafe{kpx_util_lookup_v1(f.ptr(),&t,&mut*s.x,0,&mut r)},POISONED);}assert_eq!(s.lookup(0).0,OK);assert_eq!(s.close(),OK);assert_eq!(f.diag().local_fault,0);}
#[test]fn equal_content_frame_alias_is_not_the_attached_frame(){let f=ample(7);let mut s=Scope::new(&f);let mut alias:Box<Exec>=Box::new(zero());unsafe{std::ptr::copy_nonoverlapping(&*s.x,&mut*alias,1)};let mut r=zero();assert_eq!(unsafe{kpx_util_lookup_v1(f.ptr(),&s.ticket,&mut*alias,0,&mut r)},POISONED);assert_eq!(s.lookup(0).0,OK);assert_eq!(s.close(),OK);}
#[test]fn frame_inside_opaque_owner_is_rejected_before_any_host_borrow(){let f=ample(8);let snapshot=f.snapshot().0;let mut c=zero();let mut t=zero();assert_eq!(unsafe{kpx_util_claim_v1(f.ptr(),&snapshot,&mut c)},OK);assert_eq!(unsafe{kpx_util_attach_v1(f.ptr(),&c,f.ptr()as*mut Exec,&mut t)},POISONED);assert_eq!(unsafe{kpx_util_cancel_claim_v1(f.ptr(),&c)},OK);assert_eq!(f.snapshot().0.borrow_serial,0);}
#[test]fn changed_frame_authority_cannot_publish_success_but_original_work_returns(){let mut f=ample(9);assert_eq!(f.bootstrap().status,OK);{let mut s=Scope::new(&f);s.x.cap.source_lease+=1;assert_eq!(s.lookup(0).0,POISONED);assert_eq!(s.close(),POISONED);}assert_eq!(f.snapshot().0.borrow_active,0);assert_eq!(f.diag().local_fault,POISONED);assert_eq!(f.finish().status,OK);assert_eq!(f.snapshot().1.free_count,1);assert_eq!(f.probe(0).status,POISONED);}
#[test]fn changed_frame_remaining_meter_is_rejected_without_refund(){let f=ample(10);{let mut s=Scope::new(&f);s.x.local_ops+=1;assert_eq!(s.lookup(0).0,POISONED);s.x.local_ops-=1;assert_eq!(s.lookup(0).0,POISONED);assert_eq!(s.close(),POISONED);}let a=f.snapshot().0;assert_eq!(a.remaining_ops,152);assert_eq!(a.borrow_active,0);}
#[test]fn one_leaf_per_ticket_prevents_duplicate_lookup_work(){let f=ample(11);let mut s=Scope::new(&f);assert_eq!(s.lookup(0).0,OK);assert_eq!(s.lookup(0).0,POISONED);assert_eq!(s.close(),OK);assert_eq!(f.snapshot().0.work.actual_ops,8);}
#[test]fn stale_ticket_fails_when_exact_frame_storage_is_reused(){let f=ample(12);let s=Scope::new(&f);let stale=s.ticket;let frame=s.take_frame();let addr=&*frame as*const _ as usize;let mut next=Scope::with_frame(&f,frame);assert_eq!(&*next.x as*const _ as usize,addr);let mut r=zero();assert_eq!(unsafe{kpx_util_lookup_v1(f.ptr(),&stale,&mut*next.x,0,&mut r)},POISONED);assert_eq!(next.lookup(0).0,OK);assert_eq!(next.close(),OK);println!("reused_frame_address={addr}");}
#[test]fn wrong_thread_cannot_read_the_frame_or_end_another_scope(){let f=ample(13);let mut s=Scope::new(&f);let a=ForeignTicket{owner:f.ptr()as usize,ticket:s.ticket,frame:&mut*s.x as*mut _ as usize};let got=std::thread::spawn(move||a.run()).join().unwrap();assert_eq!(got,(BUSY,BUSY));assert_eq!(s.lookup(0).0,OK);assert_eq!(s.close(),OK);}
#[test]fn held_host_callback_allows_busy_admission_without_holding_native_lock(){
 let mut f=ample(14);let snapshot=f.snapshot().0;let(tx,rx)=mpsc::channel();let(release_tx,release_rx)=mpsc::channel();f.hold(101,Hold{entered:tx,release:release_rx});
 let a=ForeignProbe{owner:f.ptr()as usize,snapshot};let worker=std::thread::spawn(move||a.run());
 let(held,stats)=rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();assert_eq!(held.borrow_active,1);assert_eq!(stats.busy,1);
 let d=f.diag();assert_eq!(d.state,3);assert_eq!(d.frames_created,1);
 let mut second=zero();assert_eq!(unsafe{kpx_format_probe_v1(f.ptr(),&snapshot,0,&mut second)},BUSY);assert_eq!(second.caller_frame,0);
 assert_eq!(unsafe{kpx_util_retire_v1(f.ptr(),&f.cap)},BUSY);let mut sink=zero();let mut st=zero();assert_eq!(unsafe{kpx_util_readback_v1(f.ptr(),&f.cap,&mut sink,&mut st)},BUSY);
 release_tx.send(()).unwrap();let(code,r)=worker.join().unwrap();assert_eq!(code,OK);assert_eq!(r.caller_frame,r.utility_frame);assert_eq!(f.diag().frames_created,1);assert_eq!(f.snapshot().0.work.actual_ops,8);
}
#[test]fn an_unattached_claim_has_no_frame_or_work_and_only_owner_can_cancel(){let f=ample(15);let snap=f.snapshot().0;let mut c=zero();assert_eq!(unsafe{kpx_util_claim_v1(f.ptr(),&snap,&mut c)},OK);let mut second=zero();assert_eq!(unsafe{kpx_util_claim_v1(f.ptr(),&snap,&mut second)},BUSY);assert_eq!(f.diag().frames_created,0);assert_eq!(unsafe{kpx_util_cancel_claim_v1(f.ptr(),&c)},OK);assert_eq!(unsafe{kpx_util_cancel_claim_v1(f.ptr(),&c)},OK);assert_eq!(f.snapshot().0.work.actual_ops,0);}
#[test]fn stale_owner_ticket_fails_after_same_owner_memory_is_reinitialized(){
 let f=ample(16);let s=Scope::new(&f);let stale=s.ticket;let frame=s.take_frame();let snapshot=f.snapshot().0;let owner=f.ptr();
 assert_eq!(unsafe{kpx_util_retire_v1(owner,&f.cap)},OK);let storage=f.owner.as_ref().unwrap();unsafe{std::ptr::write_bytes(owner as*mut u8,0,storage.layout.size());assert_eq!(kpx_util_init_v1(owner,storage.layout.size()as u64,&snapshot,Bridge{context:f.cap.ledger,snapshot:original_snapshot_fn_for_reinit()}),OK);}
 let mut next=Scope::with_frame(&f,frame);assert_ne!(next.ticket.claim.owner_serial,stale.claim.owner_serial);let mut r=zero();assert_eq!(unsafe{kpx_util_lookup_v1(owner,&stale,&mut*next.x,0,&mut r)},POISONED);assert_eq!(next.lookup(0).0,OK);assert_eq!(next.close(),OK);assert_eq!(f.snapshot().0.work.actual_ops,16);
}
#[test]fn clean_attach_limit_has_no_unfinished_borrow_or_claim(){let mut f=Fixture::new(17,7,40960);let r=f.probe(0);assert_eq!(r.status,LIMIT);assert_eq!(r.end_status,OK);assert_eq!(f.diag().state,1);assert_eq!(f.snapshot().0.borrow_active,0);assert_eq!(f.snapshot().0.work.actual_ops,0);}
#[test]fn uncertain_attach_replies_pin_original_owner_and_do_not_create_leaf(){for injection in [Injection::Refuse,Injection::Panic]{let mut f=ample(18);f.fault(101,injection);let r=f.probe(0);assert_eq!(r.status,CALLBACK);assert_eq!(r.leaf_calls,0);assert_eq!(f.diag().state,1);assert_eq!(f.snapshot().1.quarantined,1);assert_eq!(f.probe(0).status,POISONED);}}
#[test]fn uncertain_end_replies_never_reissue_work_or_lookup(){for injection in [Injection::Refuse,Injection::Panic]{let mut f=ample(19);f.fault(103,injection);let r=f.probe(0);assert_eq!(r.status,CALLBACK);assert_eq!(r.leaf_calls,1);assert_eq!(f.diag().state,1);assert_eq!(f.snapshot().1.quarantined,1);assert_eq!(f.probe(0).status,POISONED);}}
struct Ceiling;impl Drop for Ceiling{fn drop(&mut self){unsafe{av_max_alloc(usize::MAX)}}}
#[test]fn original_page_null_and_cleanup_remain_separate_from_borrowed_lookup(){let mut f=ample(20);let o={unsafe{av_max_alloc(4095)};let _guard=Ceiling;f.bootstrap()};assert_eq!(o.native_code,-12);assert_eq!(f.snapshot().1.free_count,0);assert_eq!(f.probe(0).status,OK);assert_eq!(f.snapshot().1.original_pointer,0);}
#[test]fn original_allocated_debt_can_cleanup_but_cannot_claim_a_new_scope(){let mut f=ample(21);f.fault(COMMIT,Injection::Refuse);assert_eq!(f.bootstrap().status,CALLBACK);assert_eq!(f.probe(0).status,POISONED);f.fault(0,Injection::None);assert_eq!(f.finish().status,OK);assert_eq!(f.snapshot().1.free_count,1);}
