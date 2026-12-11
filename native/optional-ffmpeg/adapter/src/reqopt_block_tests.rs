// GPL-3.0-only. Included in existing real-source test module to reuse fixtures.
use crate::reqopt_work as w;
fn raw_advance(l:&crate::backing::Ledger,s:&n::Snapshot,next:u32)->u32{let mut out=unsafe{std::mem::zeroed()};unsafe{n::kpx_util_advance_v1(l.2.ptr(),s,next,&mut out)}}
fn late(f:impl FnOnce(&'static crate::backing::Ledger)+'static){n::BEFORE_LATE.with(|h|*h.borrow_mut()=Some(Box::new(f)));}
#[test]fn block_all_adjacent_transitions_keep_original_page_epoch_and_work(){let _reset=Reset;let(s,id,o,_)=setup(true);late(|l|{
 let first=n::snapshot_record(l);let account=l.counts().reqopt.control;let mut previous=first;
 for next in 2..=8{n::advance(l,next).unwrap();let now=n::snapshot_record(l);assert_eq!(now.block,next);assert_eq!(now.revision,previous.revision+1);assert_eq!(now.borrow_serial,first.borrow_serial);assert_eq!(now.work.actual_ops,first.work.actual_ops);assert_eq!(now.work.actual_bytes,first.work.actual_bytes);assert_eq!(now.work.prepaid_ops,first.work.prepaid_ops);assert_eq!(now.work.cleanup_steps,first.work.cleanup_steps);assert_eq!(now.page.root.pointer,first.page.root.pointer);assert_eq!(now.cap.work_epoch,first.cap.work_epoch);assert_eq!(l.counts().reqopt.completed,(1<<(next-1))-1);assert_eq!(raw_advance(l,&previous,next),n::POISONED);previous=now;}
 assert_eq!(l.counts().reqopt.control.used[w::EXTERNAL],account.used[w::EXTERNAL]+7);
 assert!(n::advance(l,9).is_err());
});assert_eq!(s.reqopt_prepare_open(id),UNSUPPORTED);let c=o.ledger.counts();assert_eq!((c.reqopt.failed_block,c.reqopt.completed,c.reqopt.positive_ended),(8,127,3));assert!(c.reqopt_native.retired());assert_eq!(s.test_publication(id).unwrap(),None);assert_eq!(s.close(id),OK);println!("block_trace={{\"completed_prefix\":127,\"failed_settlement_block\":8,\"control_ops\":{},\"control_bytes\":{},\"source_Rc\":6,\"published\":false}}",c.reqopt.control.operations,c.reqopt.control.byte_visits);}
#[test]fn block_full_snapshot_mutations_skip_replay_and_idle_callback_are_readonly(){let _reset=Reset;let(s,id,_,_)=setup(true);late(|l|{let original=n::snapshot_record(l);let before=l.counts();for mode in 0..16{let mut bad=original;match mode{0=>bad.size=0,1=>bad.version=2,2=>bad.block=2,3=>bad.cap.constructor_serial=0,4=>bad.cap.work_epoch+=1,5=>bad.page.root.pointer^=8,6=>bad.remaining_ops+=1,7=>bad.remaining_bytes+=1,8=>bad.work.actual_ops+=1,9=>bad.work.cleanup_steps+=1,10=>bad.borrow_serial+=1,11=>bad.revision+=1,12=>bad.pinned=1,13=>bad.borrow_active=1,14=>bad.work.prepaid_bytes+=1,_=>bad.reserved=1};assert_eq!(raw_advance(l,&bad,2),n::POISONED);assert_eq!(l.counts(),before);}for next in [0,1,3,8,9]{assert_eq!(raw_advance(l,&original,next),n::POISONED);assert_eq!(l.counts(),before);}
 let q=n::Request{size:160,version:1,action:4,flags:2,revision:original.revision,borrow_serial:original.borrow_serial,debit_ops:0,debit_bytes:0,expected_page:original.page,block:1,reserved:0};let mut out=unsafe{std::mem::zeroed()};assert_eq!(unsafe{n::snapshot(original.cap.ledger,&original.cap,&q,&mut out)},n::POISONED);assert_eq!(l.counts(),before);
});assert_eq!(s.reqopt_prepare_open(id),UNSUPPORTED);}
#[test]fn block_live_claim_prevents_advance_then_original_cancel_allows_it(){let _reset=Reset;let(s,id,_,_)=setup(true);late(|l|{use crate::reqopt_runtime as r;let snap=n::snapshot_record(l);let mut claim=r::zero();assert_eq!(unsafe{r::kpx_util_claim_v1(l.2.ptr(),(&snap as*const n::Snapshot).cast(),&mut claim)},n::OK);let before=l.counts();assert_eq!(raw_advance(l,&snap,2),4);assert_eq!(l.counts(),before);assert_eq!(unsafe{r::kpx_util_cancel_claim_v1(l.2.ptr(),&claim)},n::OK);n::advance(l,2).unwrap();});assert_eq!(s.reqopt_prepare_open(id),UNSUPPORTED);}
#[test]fn block_foreign_thread_advance_is_readonly(){let _reset=Reset;let(s,id,_,_)=setup(true);late(|l|{let before=l.counts();assert_eq!(std::thread::spawn(move||{let snap=n::snapshot_record(l);raw_advance(l,&snap,2)}).join().unwrap(),n::POISONED);assert_eq!(l.counts(),before);
 n::advance(l,2).unwrap();
});assert_eq!(s.reqopt_prepare_open(id),UNSUPPORTED);}
#[test]fn block_callback_reentry_cannot_create_another_frame(){let _reset=Reset;let(s,id,_,_)=setup(true);late(|l|{n::ADVANCE_HOOK.with(|h|*h.borrow_mut()=Some(Box::new(|l|{let snap=n::snapshot_record(l);assert_eq!(raw_advance(l,&snap,3),4);let mut report=unsafe{std::mem::zeroed()};assert_eq!(unsafe{n::kpx_format_probe_v1(l.2.ptr(),&snap,snap.page.root.pointer,&mut report)},4);})));n::advance(l,2).unwrap();});assert_eq!(s.reqopt_prepare_open(id),UNSUPPORTED);}
struct BlockReset;impl Drop for BlockReset{fn drop(&mut self){n::CORRUPT_ADVANCE.with(|v|v.set(0));n::ADVANCE_HOOK.with(|h|h.borrow_mut().take());}}
#[test]fn block_changed_success_replies_quarantine_original_without_refund(){let _reset=Reset;let _b=BlockReset;for mode in 1..=8{let(s,id,o,_)=setup(true);late(move|l|{let from=n::snapshot_record(l);n::CORRUPT_ADVANCE.with(|v|v.set(mode));assert!(n::advance(l,2).is_err());n::CORRUPT_ADVANCE.with(|v|v.set(0));let now=n::snapshot_record(l);assert_eq!(now.block,2);assert_eq!(now.work.actual_ops,from.work.actual_ops);assert_eq!(now.page.root.pointer,from.page.root.pointer);assert_eq!(raw_advance(l,&from,2),n::POISONED);});assert_eq!(s.reqopt_prepare_open(id),POISONED);let c=o.ledger.counts();assert!(!c.reqopt_native.retired());assert_eq!(c.reqopt_native.page_Rc,1);assert_eq!(c.reqopt_native.current.page.root.physical_dead,0);assert_eq!(s.close(id),POISONED);}}
#[test]fn block_failed_callback_prefix_keeps_advanced_host_and_original_native_debt(){let _reset=Reset;let(s,id,o,_)=setup(true);late(|l|{n::INJECT.with(|v|v.set(104));assert!(n::advance(l,2).is_err());n::INJECT.with(|v|v.set(0));assert_eq!(n::snapshot_record(l).block,2);});assert_eq!(s.reqopt_prepare_open(id),POISONED);let c=o.ledger.counts();assert_eq!((c.reqopt_native.current.pinned,c.reqopt_native.page_Rc),(1,1));assert_eq!(s.close(id),POISONED);}
#[test]fn block_control_exhaustion_preserves_cleanup_without_native_refill(){let _reset=Reset;let(s,id,o,_)=setup(true);late(|l|{while w::charge(l,w::EXTERNAL).is_ok(){}let before=n::snapshot_record(l);assert_eq!(n::advance(l,2).unwrap_err().status,LIMIT);let after=n::snapshot_record(l);assert_eq!((after.block,after.revision,after.work.actual_ops),(before.block,before.revision,before.work.actual_ops));});assert_eq!(s.reqopt_prepare_open(id),LIMIT);let c=o.ledger.counts();assert!(c.reqopt_native.retired());assert_eq!(c.reqopt.control.exhausted,1);assert!(c.reqopt.control.used[w::CLEANUP]>0);assert_eq!(s.close(id),OK);}
#[test]fn block_account_reserves_once_and_checks_each_category_and_geometry(){for kind in 0..6{let mut own=w::Account::ZERO;own.reserve().unwrap();for _ in 0..w::CALLS[kind]{own.debit(kind).unwrap();}let spent=own.operations;assert_eq!(own.debit(kind).unwrap_err().status,LIMIT);assert_eq!(own.operations,spent);}let mut a=w::Account::ZERO;a.reserve().unwrap();let before=a;assert!(a.reserve().is_err());assert_eq!(a,before);for _ in 0..w::CALLS[w::GUARD]{a.debit(w::GUARD).unwrap();}let spent=a.operations;assert_eq!(a.debit(w::GUARD).unwrap_err().status,LIMIT);assert_eq!(a.operations,spent);assert_eq!(a.debit(w::PAGE).unwrap_err().status,LIMIT);for _ in 0..w::CALLS[w::CLEANUP]{a.debit(w::CLEANUP).unwrap();}let spent=a;assert_eq!(a.debit(w::CLEANUP).unwrap_err().status,LIMIT);assert_eq!(a,spent);assert!(size_of::<crate::backing::Counts>()as u64<=w::MAX_COUNTS);}
#[test]fn block_host_only_allowance_change_is_not_native_authority(){let _reset=Reset;let(s,id,o,_)=setup(true);late(|l|{for next in 2..=8{n::advance(l,next).unwrap();}let mut c=l.0.lock().unwrap();c.reqopt.remaining_ops=0;c.reqopt.remaining_bytes=0;c.reqopt_native.current.remaining_ops=0;c.reqopt_native.current.remaining_bytes=0;
 // Host-only mutation is deliberately refused; it cannot synchronize native.
});assert_eq!(s.reqopt_prepare_open(id),POISONED);assert!(!o.ledger.counts().reqopt_native.retired());}

#[test]fn block_authentic_eight_exhaustion_keeps_zero_work_cleanup(){let _reset=Reset;let(s,id,o,_)=setup(true);late(|l|{for next in 2..=8{n::advance(l,next).unwrap();}for _ in 0..6{n::probe(l).unwrap();}let state=n::snapshot_record(l);assert_eq!(state.remaining_bytes,0);assert_eq!(n::probe(l).unwrap_err().status,LIMIT);});assert_eq!(s.reqopt_prepare_open(id),LIMIT);let c=o.ledger.counts();assert!(c.reqopt_native.retired());assert_eq!(c.reqopt.failed_block,8);assert_eq!(c.reqopt.remaining_bytes,0);assert_eq!(s.close(id),OK);}

#[test]fn block_held_transition_keeps_original_slot_and_native_owner_BUSY(){let(s,id,o,_)=setup(true);let(tx,rx)=mpsc::channel();let(go,wait)=mpsc::channel();let worker=std::thread::spawn(move||{late(move|l|{n::ADVANCE_HOOK.with(|h|*h.borrow_mut()=Some(Box::new(move|_|{tx.send(()).unwrap();wait.recv_timeout(Duration::from_secs(5)).unwrap();})));n::advance(l,2).unwrap();});s.reqopt_prepare_open(id)});rx.recv_timeout(Duration::from_secs(5)).unwrap();let snap=n::snapshot_record(o.ledger);assert_eq!((snap.block,snap.borrow_active),(2,0));assert_eq!(raw_advance(o.ledger,&snap,3),4);assert_eq!(s.close(id),BUSY);go.send(()).unwrap();assert_eq!(worker.join().unwrap(),UNSUPPORTED);assert_eq!(s.close(id),OK);}

#[test]fn review_block_snapshot_credit_LIMIT_keeps_known_original_cleanup_available(){
 let _reset=Reset;source_exec_actual_native_module_origins();let(s,id,o,_)=setup(true);
 late(|l|{
  while l.counts().reqopt.control.used[w::SNAPSHOT]<w::CALLS[w::SNAPSHOT]{w::charge(l,w::SNAPSHOT).unwrap();}
  let before=n::snapshot_record(l);assert_eq!(l.counts().reqopt.control.exhausted,0);
  assert_eq!(n::advance(l,2).unwrap_err().status,LIMIT);
  let after=n::snapshot_record(l);
  assert_eq!((after.block,after.revision,after.borrow_serial,after.page.root.pointer,after.page.root.request,after.work.actual_ops),(before.block,before.revision,before.borrow_serial,before.page.root.pointer,before.page.root.request,before.work.actual_ops));
 });
 let status=s.reqopt_prepare_open(id);assert_eq!(status,LIMIT);let c=o.ledger.counts();
 println!("snapshot_quota_cleanup={{\"status\":{status},\"block\":{},\"page_request\":{},\"physical_dead\":{},\"native_closed\":{},\"cleanup_used\":{},\"cleanup_limit\":{},\"snapshot_used\":{},\"normal_exhausted\":{}}}",c.reqopt.block,c.reqopt_native.current.page.root.request,c.reqopt_native.current.page.root.physical_dead,c.reqopt_native.native_closed,c.reqopt.control.used[w::CLEANUP],w::CALLS[w::CLEANUP],c.reqopt.control.used[w::SNAPSHOT],c.reqopt.control.exhausted);
 assert!(c.reqopt.control.used[w::CLEANUP]<w::CALLS[w::CLEANUP]);
 assert!(c.reqopt_native.retired(),"Clean pre-mutation normal Snapshot quota refusal must leave known original page cleanup usable");
}

// GPL-3.0-only. Added to the existing registered real-source unit-test target.
struct RepairReset{_old:Reset}
impl Drop for RepairReset{fn drop(&mut self){
 n::BEFORE_BOOTSTRAP.with(|h|h.borrow_mut().take());n::BEFORE_RETIRE.with(|h|h.borrow_mut().take());
 n::DRAIN_PAGE_ACTION.with(|v|v.set(0));n::DRAIN_SNAPSHOT_ACTION.with(|v|v.set(0));n::DRAIN_SNAPSHOT_PHASE.with(|v|v.set(0));
 n::CORRUPT_ADVANCE.with(|v|v.set(0));n::ADVANCE_HOOK.with(|h|h.borrow_mut().take());
}}
fn repair_reset()->RepairReset{RepairReset{_old:Reset}}
fn repair_deplete(l:&crate::backing::Ledger,kind:usize,left:u64){
 let cap=w::CALLS[kind]-left;while l.counts().reqopt.control.used[kind]<cap{w::charge(l,kind).unwrap();}
 assert_eq!(l.counts().reqopt.control.exhausted,0);
}
fn repair_observe_retirement(frees:u64)->std::sync::Arc<std::sync::atomic::AtomicU32>{
 let observed=std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));let counter=observed.clone();
 n::BEFORE_RETIRE.with(|h|*h.borrow_mut()=Some(Box::new(move|l|{
  let(code,values,flags)=n::test_native_stats(l);assert_eq!(code,n::OK);assert_eq!(values[1],frees);
  assert_eq!(flags[0],0);assert_eq!(flags[1],u32::from(frees!=0));assert_eq!(flags[2],0);
  assert_eq!(n::snapshot_record(l).page.root.request,0);
  if frees!=0{assert_ne!(values[0],0);}else{assert_eq!(values[0],0);}
  assert_eq!(counter.fetch_add(1,std::sync::atomic::Ordering::SeqCst),0);
  println!("repair_native_cleanup={{\"free_count\":{},\"physical_dead\":{},\"quarantined\":{},\"page_request\":0}}",values[1],flags[1],flags[2]);
 })));observed
}
fn repair_assert_clean(s:&'static Slot,id:u64,o:Owner,status:u32,observed:std::sync::Arc<std::sync::atomic::AtomicU32>){
 assert_eq!(status,LIMIT);let before=o.ledger.counts();assert_eq!(before.reqopt.primary.unwrap().status,LIMIT);
 assert_eq!(before.reqopt.control.callback_live,0);assert_eq!((before.reqopt.control.callback_snapshot,before.reqopt.control.callback_page),(0,0));
 assert!(before.reqopt.control.used[w::CLEANUP]<w::CALLS[w::CLEANUP]);assert!(before.reqopt_native.retired());
 assert_eq!((before.reqopt_native.page_Rc,before.reqopt_native.current.page.root.request),(0,0));
 assert_eq!(observed.load(std::sync::atomic::Ordering::SeqCst),1);
 assert!(n::finish(o.ledger).is_ok());assert_eq!(o.ledger.counts(),before,"Retired LIMIT cleanup must not free, credit or spend again");
 assert_eq!(s.test_publication(id).unwrap(),None);assert_eq!(s.close(id),OK);
}
#[test]fn repair_snapshot_LIMIT_keeps_original_native_idle_then_frees_once(){
 let _reset=repair_reset();let(s,id,o,_)=setup(true);let observed=repair_observe_retirement(1);
 late(|l|{repair_deplete(l,w::SNAPSHOT,0);let before=n::snapshot_record(l);let stats=n::test_native_stats(l);
  assert_eq!(stats.0,n::OK);assert_eq!(stats.1[1],0);assert_eq!(n::advance(l,2).unwrap_err().status,LIMIT);
  let after=n::snapshot_record(l);assert_eq!((after.block,after.revision,after.borrow_serial,after.page.root.pointer,after.work.actual_bytes),(before.block,before.revision,before.borrow_serial,before.page.root.pointer,before.work.actual_bytes));
  assert_eq!(n::test_native_stats(l),stats,"Clean LIMIT must not enter native or quarantine the original page");
 });let code=s.reqopt_prepare_open(id);repair_assert_clean(s,id,o,code,observed);
}
#[test]fn repair_bootstrap_reserves_whole_Snapshot_Page_bundle_before_native(){
 let _reset=repair_reset();for(kind,left)in [(w::SNAPSHOT,3),(w::PAGE,2)]{
  let(s,id,o,_)=setup(true);let observed=repair_observe_retirement(0);
  n::BEFORE_BOOTSTRAP.with(|h|*h.borrow_mut()=Some(Box::new(move|l|{repair_deplete(l,kind,left);
   let f=l.counts().reqopt;assert_eq!((f.control.callback_serial,f.control.callback_live),(0,0));
   assert_eq!(n::snapshot_record(l).phase,n::NONE);assert_eq!(n::test_native_stats(l).1[1],0);
  })));
  let code=s.reqopt_prepare_open(id);let c=o.ledger.counts();assert_eq!(c.reqopt_native.current.phase,n::NONE);
  assert_eq!((c.reqopt.control.callback_serial,c.reqopt.control.used[w::SNAPSHOT],c.reqopt.control.used[w::PAGE]),
   (0,if kind==w::SNAPSHOT{w::CALLS[kind]-left}else{0},if kind==w::PAGE{w::CALLS[kind]-left}else{0}));
  repair_assert_clean(s,id,o,code,observed);
 }
}
#[test]fn repair_Page_exhaustion_at_reserve_observe_commit_cannot_revoke_paid_reports(){
 let _reset=repair_reset();for action in 1..=3{let(s,id,o,_)=setup(true);let observed=repair_observe_retirement(1);
  n::DRAIN_PAGE_ACTION.with(|v|v.set(action));let code=s.reqopt_prepare_open(id);let c=o.ledger.counts();
  assert_eq!(c.reqopt.control.used[w::PAGE],w::CALLS[w::PAGE]);assert_eq!(c.reqopt.control.exhausted,1);
  assert_eq!(c.reqopt.primary.unwrap().native,0);repair_assert_clean(s,id,o,code,observed);
 }
}
#[test]fn repair_Snapshot_exhaustion_at_preallocation_observe_commit_readbacks_keeps_cleanup(){
 let _reset=repair_reset();for phase in [n::EMPTY,n::ALLOCATED,n::LIVE]{let(s,id,o,_)=setup(true);let observed=repair_observe_retirement(1);
  n::DRAIN_SNAPSHOT_PHASE.with(|v|v.set(phase));let code=s.reqopt_prepare_open(id);let c=o.ledger.counts();
  assert_eq!(c.reqopt.control.used[w::SNAPSHOT],w::CALLS[w::SNAPSHOT]);assert_eq!(c.reqopt.control.exhausted,1);
  repair_assert_clean(s,id,o,code,observed);
 }
}
#[test]fn repair_admitted_advance_uses_paid_Snapshot_after_normal_exhaustion(){
 let _reset=repair_reset();let(s,id,o,_)=setup(true);let observed=repair_observe_retirement(1);
 late(|l|{n::DRAIN_SNAPSHOT_ACTION.with(|v|v.set(4));n::advance(l,2).unwrap();
  assert_eq!(n::snapshot_record(l).block,2);assert_eq!(l.counts().reqopt.control.exhausted,1);
 });let code=s.reqopt_prepare_open(id);repair_assert_clean(s,id,o,code,observed);
}
#[test]fn repair_admitted_probe_uses_paid_BORROW_after_normal_exhaustion(){
 let _reset=repair_reset();let(s,id,o,_)=setup(true);let observed=repair_observe_retirement(1);
 late(|l|{n::DRAIN_SNAPSHOT_ACTION.with(|v|v.set(1));let report=n::probe(l).unwrap();
  assert_eq!(report.caller_frame,report.utility_frame);assert_eq!(l.counts().reqopt.control.exhausted,1);
 });let code=s.reqopt_prepare_open(id);repair_assert_clean(s,id,o,code,observed);
}
#[test]fn repair_reservation_refuses_nested_entry_and_never_refunds_unused_credits(){
 let _reset=repair_reset();let(s,id,_,_)=setup(true);late(|l|{
  let old=l.counts().reqopt.control;let receipt=w::Callbacks::begin(l,1,0).unwrap();let paid=l.counts().reqopt.control;
  assert_eq!(paid.used[w::SNAPSHOT],old.used[w::SNAPSHOT]+1);assert_eq!(paid.callback_snapshot,1);
  assert_eq!(w::Callbacks::begin(l,1,0).err().unwrap().status,POISONED);assert_eq!(l.counts().reqopt.control,paid);
  drop(receipt);let ended=l.counts().reqopt.control;assert_eq!((ended.callback_live,ended.callback_snapshot),(0,0));
  assert_eq!((ended.used,ended.operations,ended.byte_visits),(paid.used,paid.operations,paid.byte_visits));
 });assert_eq!(s.reqopt_prepare_open(id),UNSUPPORTED);
}
#[test]fn repair_NULL_after_Page_quota_exhaustion_preserves_native_minus12_and_empty_cleanup(){
 let _reset=repair_reset();let(s,id,o,_)=setup(true);let observed=repair_observe_retirement(0);
 n::PAGE_NULL.with(|v|v.set(true));n::DRAIN_PAGE_ACTION.with(|v|v.set(1));let code=s.reqopt_prepare_open(id);
 assert_eq!(o.ledger.counts().reqopt.primary.unwrap().native,-12);repair_assert_clean(s,id,o,code,observed);
}
#[test]fn repair_exhaustion_never_turns_altered_or_uncertain_replies_into_clean_refusal(){
 let _reset=repair_reset();for changed in [false,true]{let(s,id,o,_)=setup(true);
  late(move|l|{n::DRAIN_SNAPSHOT_ACTION.with(|v|v.set(4));
   if changed{n::CORRUPT_ADVANCE.with(|v|v.set(1));}else{n::INJECT.with(|v|v.set(104));}
   assert_eq!(n::advance(l,2).unwrap_err().status,POISONED);
   n::CORRUPT_ADVANCE.with(|v|v.set(0));n::INJECT.with(|v|v.set(0));
   assert_eq!(n::snapshot_record(l).block,2);assert_eq!(l.counts().reqopt.control.exhausted,1);
  });assert_eq!(s.reqopt_prepare_open(id),LIMIT);let before=o.ledger.counts();
  assert!(!before.reqopt_native.retired());assert_eq!((before.reqopt_native.page_Rc,before.reqopt_native.native_closed,before.reqopt_native.current.page.root.physical_dead),(1,0,0));
  assert_eq!(before.reqopt.retirement.unwrap().status,POISONED);assert!(n::finish(o.ledger).is_err());
  let after=o.ledger.counts();assert_eq!((after.reqopt_native.current.page.root.pointer,after.reqopt_native.current.page.root.request),(before.reqopt_native.current.page.root.pointer,4096));
  assert_eq!(s.close(id),POISONED);
 }
}
