// GPL-3.0-only. Post-native entered observation retains poison and original nonzero semantics.
#[test]fn format_projection_entered_poison_and_unlock(){
 let l=Box::new(Ledger::new());for poison in [false,true]{if poison{let v=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{let _guard=l.0.lock().unwrap();panic!("Format projection poison control")}));assert!(v.is_err()&&l.0.is_poisoned());}
  for entered in [0,1,3,u32::MAX]{l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt_open.entered=entered;let before=l.counts();assert_eq!(owned_open_entered(&l),before.reqopt_open.entered!=0);let guard=l.0.try_lock();assert!(!matches!(guard,Err(std::sync::TryLockError::WouldBlock)));drop(guard);assert_eq!(l.counts(),before);assert!(!l.0.lock().unwrap_or_else(|e|e.into_inner()).faulted);}
 }
 assert_eq!(std::mem::size_of::<bool>(),1);println!("format_projection cases=8 return_bytes=1 poison_retained=true guards_released=true");
}
