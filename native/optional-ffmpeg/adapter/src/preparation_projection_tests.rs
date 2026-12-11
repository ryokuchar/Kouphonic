// GPL-3.0-only. Projected preparation observations retain values and lock boundaries.
#[test]fn preparation_projection_fields_poison_and_unlock(){
 let l=Box::new(Ledger::new());
 {let mut c=l.0.lock().unwrap();c.reqopt.constructors=2;c.reqopt.block=8;c.reqopt.positive_active=0;c.reqopt.sequence=731;c.reqopt_native.initialized=1;c.reqopt_native.current.phase=n::LIVE;}
 let before=l.counts();
 fn observations(l:&Ledger){
  assert_eq!(read(l,|c|c.reqopt.constructors),2);
  assert_eq!(read(l,|c|(c.reqopt_native.initialized,c.reqopt_native.current.phase)),(1,n::LIVE));
  assert_eq!(read(l,|c|c.reqopt.block),8);
  assert_eq!(read(l,|c|c.reqopt.positive_active),0);
  assert_eq!(read(l,|c|c.reqopt.sequence),731);
  let acquired=l.0.try_lock();assert!(!matches!(acquired,Err(std::sync::TryLockError::WouldBlock)),"Projection must release its guard before subsequent code");
 }
 observations(&l);assert_eq!(l.counts(),before);
 let poison=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{let _guard=l.0.lock().unwrap();panic!("Preparation projection poison control")}));assert!(poison.is_err()&&l.0.is_poisoned());
 observations(&l);assert!(!l.0.lock().unwrap_err().into_inner().faulted);
 let mut after=l.counts();assert!(after.faulted);after.faulted=before.faulted;assert_eq!(after,before);
 assert_eq!((std::mem::size_of::<u32>(),std::mem::size_of::<(u32,u32)>(),std::mem::size_of::<u64>()),(4,8,8));
 println!("preparation_projection Counts={} scalar_pair_bytes=28 observations=5 poison_retained=true no_mutation=true guards_released=true",std::mem::size_of::<crate::backing::Counts>());
}
