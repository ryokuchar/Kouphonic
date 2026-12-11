// GPL-3.0-only. Original preparation receipts, metadata-gate completion and reentry.
#[repr(C)]struct AbortDescriptor{size:u32,version:u32,kind:u32,count:u32,format:usize,private:usize,klass:*const c_void,options:*const c_void,cell:*mut i32,private_bytes:u64}
#[link(name="avutil")]unsafe extern "C"{
 fn kpx_util_format_apply_v2(owner:*mut c_void,s:*const n::Snapshot,b:p::Bridge,d:*const AbortDescriptor,input:*mut a::wire::Ref,out:*mut fa::ApplyReply,consumed:*mut u32)->u32;
 fn kpx_util_format_apply_v1(owner:*mut c_void,s:*const n::Snapshot,b:p::Bridge,d:*const AbortDescriptor,input:*mut a::wire::Ref,out:*mut fa::ApplyReply)->u32;
}
fn abort_descriptor(mode:u32,parent:usize,private:usize)->AbortDescriptor{
 assert_eq!(std::mem::size_of::<AbortDescriptor>(),64);
 let klass=unsafe{if mode==7{(*(parent as*const gf::AVFormatContext)).av_class}else{*(private as*const*const gf::AVClass)}};
 assert!(!klass.is_null());let options=unsafe{(*klass).option};assert!(!options.is_null());
 AbortDescriptor{size:64,version:1,kind:mode,count:if mode==7{70}else{20},format:parent,private,klass:klass.cast(),options:options.cast(),cell:if mode==7{std::ptr::null_mut()}else{(private+184)as*mut i32},private_bytes:if mode==7{0}else{crate::format_private::base(kouphonic_ffmpeg_abi::MP4)as u64}}
}
fn abort_prepare(l:&crate::backing::Ledger,s:&n::Snapshot,mode:u32,parent:usize,private:usize,input:a::wire::Ref)->n::Snapshot{
 let mut r=input;let mut out:fa::ApplyReply=unsafe{std::mem::zeroed()};let mut next=unsafe{std::mem::zeroed()};
 assert_eq!(unsafe{kpx_util_format_prepare_v1(l.2.ptr(),s,mode,parent,private,&mut r,&mut out,&mut next)},0);next
}
fn abort_gate_holder(l:&crate::backing::Ledger)->(std::thread::JoinHandle<()>,mpsc::Sender<()>){
 let gate=l.2.ptr()as usize;let(tx,rx)=mpsc::channel();let(release,wait)=mpsc::channel();let holder=std::thread::spawn(move||{
  unsafe{AcquireSRWLockExclusive(gate as*mut c_void);}tx.send(()).unwrap();
  wait.recv_timeout(Duration::from_secs(5)).unwrap();std::thread::sleep(Duration::from_millis(50));unsafe{ReleaseSRWLockExclusive(gate as*mut c_void);}
 });rx.recv_timeout(Duration::from_secs(5)).unwrap();(holder,release)
}
fn abort_assert_retired(l:&crate::backing::Ledger,allocations:u64){let f=fs(l);assert_eq!(f.1.native_closed,1);assert_eq!((f.1.current.page.root.request,f.1.current.page.root.physical_dead),(0,1));assert_eq!((f.2.allocations,f.2.frees),(allocations,allocations));assert!(f.2.retired());}
fn abort_apply_busy(mode_wanted:u32){let _reset=fr();source_exec_actual_native_module_origins();let(s,id,o,_)=setup(true);
 fa::BEFORE_APPLY.with(|h|*h.borrow_mut()=Some(Box::new(move|l,snap,mode,parent,private,input|{
  if mode!=mode_wanted{abort_apply_busy_install(mode_wanted);return;}abort_apply_busy_probe(l,snap,mode,parent,private,input);
 })));
 let code=s.reqopt_prepare_native_open(id);abort_assert_retired(o.ledger,if mode_wanted==7{8}else{12});assert_eq!(s.test_publication(id).unwrap(),None);
 println!("format_abort_apply_busy mode={mode_wanted} source_status={code} native_closed=1");
}
fn abort_apply_busy_install(wanted:u32){fa::BEFORE_APPLY.with(|h|*h.borrow_mut()=Some(Box::new(move|l,snap,mode,parent,private,input|{assert_eq!(mode,wanted);abort_apply_busy_probe(l,snap,mode,parent,private,input);})))}
fn abort_apply_busy_probe(l:&crate::backing::Ledger,snap:&n::Snapshot,mode:u32,parent:usize,private:usize,input:a::wire::Ref){
 let next=abort_prepare(l,snap,mode,parent,private,input);let d=abort_descriptor(mode,parent,private);let mut r=input;let mut out:fa::ApplyReply=unsafe{std::mem::zeroed()};out.outcome.size=777;let mut consumed=0;
 let(holder,release)=abort_gate_holder(l);
 let code=unsafe{kpx_util_format_apply_v2(l.2.ptr(),&next,p::Bridge{context:next.cap.ledger,callback:Some(p::rpc)},&d,&mut r,&mut out,&mut consumed)};
 release.send(()).unwrap();
 // The original caller-local receipt survives BUSY, exactly as in the owning wrapper.
 let end=unsafe{kpx_util_format_abort_v1(l.2.ptr(),&next,mode)};holder.join().unwrap();assert_eq!(end,0);
 assert_eq!((code,consumed,out.outcome.size),(4,0,777));assert_eq!(r.dictionary_serial,input.dictionary_serial);
 assert_eq!(unsafe{kpx_util_format_abort_v1(l.2.ptr(),&next,mode)},2,"No second consumption of original preparation");
 println!("format_abort_preconsume mode={mode} apply_status={code} consumed={consumed} abort_status={end}");
}
#[test]fn format_abort_apply_BUSY_global_completes_original_cleanup(){abort_apply_busy(7)}
#[test]fn format_abort_apply_BUSY_MOV_completes_original_cleanup(){abort_apply_busy(8)}
#[test]fn format_abort_wrapper_preconsume_refusals_preserve_primary_and_retire(){let _reset=fr();
 for wanted in[7,8]{for wrong_context in[false,true]{let(s,id,o,_)=setup(true);
  fn install(wanted:u32,wrong_context:bool){fa::BEFORE_APPLY.with(|h|*h.borrow_mut()=Some(Box::new(move|l,snap,mode,parent,private,input|{
   if mode!=wanted{install(wanted,wrong_context);return;}
   let mut r=input;let mut out:fa::ApplyReply=unsafe{std::mem::zeroed()};
   let bridge=if wrong_context{p::Bridge{context:std::ptr::null_mut(),callback:Some(p::rpc)}}else{p::Bridge{context:snap.cap.ledger,callback:None}};
   let code=unsafe{fa::kpx_format_api_apply_v1(l.2.ptr(),snap,bridge,mode,parent as*mut c_void,private as*mut c_void,&mut r,&mut out)};
   assert_eq!((code,out.outcome.size,out.outcome.status,out.outcome.native_code,out.outcome.retirement_status),(2,48,2,0,0));assert_eq!(r.dictionary_serial,input.dictionary_serial);assert_eq!(out.evidence,[0;4]);
  })));}install(wanted,wrong_context);
  let code=s.reqopt_prepare_native_open(id);abort_assert_retired(o.ledger,if wanted==7{8}else{12});assert_eq!(s.test_publication(id).unwrap(),None);
  println!("format_abort_wrapper mode={wanted} wrong_context={wrong_context} source_status={code} native_closed=1");
 }}
}
#[test]fn format_abort_exact_receipt_rejects_stale_mode_Cap_and_foreign_thread(){let _reset=fr();let(s,id,o,_)=setup(true);let ledger=o.ledger;
 fa::BEFORE_APPLY.with(|h|*h.borrow_mut()=Some(Box::new(move|l,snap,mode,parent,private,input|{
  let next=abort_prepare(l,snap,mode,parent,private,input);let before=fs(l);
  for field in 0..4{let mut bad=next;match field{0=>bad.revision-=1,1=>bad.cap.owner_nonce+=1,2=>bad.block+=1,_=>bad.cap.source_generation+=1}assert_eq!(unsafe{kpx_util_format_abort_v1(l.2.ptr(),&bad,mode)},2);assert_eq!(fs(l),before);}
  assert_eq!(unsafe{kpx_util_format_abort_v1(l.2.ptr(),&next,8)},2);assert_eq!(fs(l),before);
  assert_eq!(std::thread::spawn(move||{let original=n::snapshot_record(ledger);unsafe{kpx_util_format_abort_v1(ledger.2.ptr(),&original,mode)}}).join().unwrap(),2);assert_eq!(fs(l),before);
  let d=abort_descriptor(mode,parent,private);let mut r=input;let mut out:fa::ApplyReply=unsafe{std::mem::zeroed()};out.outcome.size=777;
  for address in[l.2.ptr()as usize,(&next as*const n::Snapshot)as usize,(&d as*const AbortDescriptor)as usize,(&mut r as*mut a::wire::Ref)as usize,(&mut out as*mut fa::ApplyReply)as usize]{
   assert_eq!(unsafe{kpx_util_format_apply_v2(l.2.ptr(),&next,p::Bridge{context:next.cap.ledger,callback:Some(p::rpc)},&d,&mut r,&mut out,address as*mut u32)},2);assert_eq!(out.outcome.size,777);assert_eq!(r.dictionary_serial,input.dictionary_serial);assert_eq!(fs(l),before);
  }
  assert_eq!(unsafe{kpx_util_format_abort_v1(l.2.ptr(),&next,mode)},0);
 })));
 let _=s.reqopt_prepare_native_open(id);abort_assert_retired(o.ledger,8);
}
#[test]fn format_abort_callback_reentry_cannot_clear_or_consume_original_authority(){let _reset=fr();let(s,id,o,_)=setup(true);let seen=std::rc::Rc::new(std::cell::Cell::new(false));let observed=seen.clone();
 after_stage(1,Box::new(move|_,_|{p::GUARD_CALLBACK.with(|h|*h.borrow_mut()=Some(Box::new(move|l|{
  observed.set(true);let snap=n::snapshot_record(l);let before=fs(l);assert_eq!(unsafe{kpx_util_format_abort_v1(l.2.ptr(),&snap,7)},2);assert_eq!(fs(l),before);
  let parent={l.0.lock().unwrap().reqopt.parent};let d=abort_descriptor(7,parent,0);let mut r=a::wire::Ref{dictionary_serial:2,slot:1,role:1};let mut out:fa::ApplyReply=unsafe{std::mem::zeroed()};out.outcome.size=777;let mut consumed=0;
  assert_eq!(unsafe{kpx_util_format_apply_v2(l.2.ptr(),&snap,p::Bridge{context:snap.cap.ledger,callback:Some(p::rpc)},&d,&mut r,&mut out,&mut consumed)},2);assert_eq!((consumed,out.outcome.size),(0,777));assert_eq!(fs(l),before);
  assert_eq!(unsafe{kpx_util_format_apply_v1(l.2.ptr(),&snap,p::Bridge{context:snap.cap.ledger,callback:Some(p::rpc)},&d,&mut r,&mut out)},2);assert_eq!(out.outcome.size,777);assert_eq!(fs(l),before);
 })));}));
 assert_eq!(s.reqopt_prepare_native_open(id),UNSUPPORTED);assert!(seen.get());abort_assert_retired(o.ledger,12);assert_eq!(s.close(id),OK);
}
