// GPL-3.0-only. Packet/pool observations preserve independent errors, poison and no mutation.
#[test]fn io_projection_precedence_poison_and_unlock(){
 let l=Box::new(crate::backing::Ledger::new());let primary=Fault::new(kouphonic_ffmpeg_abi::INVALID,"Projection primary");let retirement=Fault::new(kouphonic_ffmpeg_abi::POISONED,"Projection retirement");
 for poison in [false,true]{
  if poison{let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{let _guard=l.0.lock().unwrap();panic!("I/O projection poison control")}));assert!(result.is_err()&&l.0.is_poisoned());}
  for bits in 0..16{let mut guard=l.0.lock().unwrap_or_else(|e|e.into_inner());guard.packet.primary=(bits&1!=0).then_some(primary);guard.packet.retirement=(bits&2!=0).then_some(retirement);guard.opus_pools.primary=(bits&4!=0).then_some(primary);guard.opus_pools.retirement=(bits&8!=0).then_some(retirement);drop(guard);
   let before=l.counts();for include in [false,true]{assert_eq!(packet_error_observation(&l,include),before.packet.primary.or(if include{before.packet.retirement}else{None}));assert_eq!(pool_error_observation(&l),crate::opus_pool::fault(&before));}
   let acquired=l.0.try_lock();assert!(!matches!(acquired,Err(std::sync::TryLockError::WouldBlock)));drop(acquired);assert_eq!(l.counts(),before);assert!(!l.0.lock().unwrap_or_else(|e|e.into_inner()).faulted,"Read must not mutate source fault bit");
  }
 }
 assert_eq!(std::mem::size_of::<Option<Fault>>(),32);println!("io_projection combinations=64 observations=2 return_subtotal=64 Counts={} poison_retained=true guards_released=true",std::mem::size_of::<crate::backing::Counts>());
}
