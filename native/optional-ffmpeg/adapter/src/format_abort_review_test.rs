
// GPL-3.0-only. Exact native KPXOwner declares its SRW gate as its first field.
// This control schedules that original gate, without copying the native record.
#[link(name="kernel32")]unsafe extern "system"{fn AcquireSRWLockExclusive(lock:*mut c_void);fn ReleaseSRWLockExclusive(lock:*mut c_void);}
#[link(name="avutil")]unsafe extern "C"{
 fn kpx_util_format_prepare_v1(owner:*mut c_void,s:*const n::Snapshot,mode:u32,parent:usize,private:usize,input:*mut a::wire::Ref,out:*mut fa::ApplyReply,next:*mut n::Snapshot)->u32;
 fn kpx_util_format_abort_v1(owner:*mut c_void,s:*const n::Snapshot,mode:u32)->u32;
}
#[test]fn review_format_abort_waits_for_gate_and_retires_known_preparation(){
 let _reset=fr();source_exec_actual_native_module_origins();let(s,id,o,_)=setup(true);
 let result=std::sync::Arc::new(std::sync::atomic::AtomicU32::new(999));let saved=result.clone();
 fa::BEFORE_APPLY.with(|h|*h.borrow_mut()=Some(Box::new(move|l,snap,mode,parent,private,input|{
  assert_eq!(mode,7);let mut r=input;let mut out:fa::ApplyReply=unsafe{std::mem::zeroed()};let mut next:n::Snapshot=unsafe{std::mem::zeroed()};
  assert_eq!(unsafe{kpx_util_format_prepare_v1(l.2.ptr(),snap,mode,parent,private,&mut r,&mut out,&mut next)},0);
  let gate=l.2.ptr()as usize;let(tx,rx)=mpsc::channel();
  let released=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));let observed=released.clone();
  let holder=std::thread::spawn(move||{unsafe{AcquireSRWLockExclusive(gate as*mut c_void);}tx.send(()).unwrap();
   std::thread::sleep(Duration::from_millis(200));observed.store(true,std::sync::atomic::Ordering::SeqCst);unsafe{ReleaseSRWLockExclusive(gate as*mut c_void);}});
  rx.recv_timeout(Duration::from_secs(5)).unwrap();
  let code=unsafe{kpx_util_format_abort_v1(l.2.ptr(),&next,mode)};
  println!("prepared_abort={{\"abort_status\":{code},\"gate_released_at_return\":{}}}",released.load(std::sync::atomic::Ordering::SeqCst));
  holder.join().unwrap();saved.store(code,std::sync::atomic::Ordering::SeqCst);
 })));
 let code=s.reqopt_prepare_native_open(id);let f=fs(o.ledger);
 println!("prepared_abort_cleanup={{\"source_status\":{code},\"native_closed\":{},\"page_request\":{},\"page_dead\":{},\"payload_allocations\":{},\"payload_frees\":{},\"retirement_fault\":{}}}",f.1.native_closed,f.1.current.page.root.request,f.1.current.page.root.physical_dead,f.2.allocations,f.2.frees,f.0.retirement.is_some());
 assert_eq!(result.load(std::sync::atomic::Ordering::SeqCst),0,"Original prepared authority cleanup must retain its receipt and wait for the transient metadata gate");
 assert_eq!(f.1.native_closed,1,"Known physical cleanup must not strand the original native owner on a prepared bit");
}
