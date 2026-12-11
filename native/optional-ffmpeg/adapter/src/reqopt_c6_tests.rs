// GPL-3.0-only. Exact generated source/native C6 controls; each body fresh process.
use crate::{slot::Slot,backing::Owner,reqopt_authority as a,reqopt_c6 as c6,reqopt_native as n};
use kouphonic_ffmpeg_abi::*;
use std::{ffi::c_void,mem::size_of,path::PathBuf,sync::{mpsc,atomic::{AtomicBool,Ordering}},time::Duration};
struct Memory{bytes:Vec<u8>,inspections:u32,change_second:bool}
impl Memory{fn source(&mut self)->Source{Source{size:size_of::<Source>()as u32,flags:0,context:(self as*mut Self).cast(),length:self.bytes.len()as u64,read_at:Some(read)}}}
unsafe extern "C" fn read(raw:*mut c_void,at:u64,out:*mut u8,cap:u32,actual:*mut u32,cause:*mut u64)->u32{
    let m=unsafe{&mut*raw.cast::<Memory>()};unsafe{*actual=0;*cause=0;}
    if at==0&&cap==7{m.inspections+=1;if m.inspections==2&&m.change_second{let p=m.bytes.windows(4).position(|w|w==b"elst").unwrap();m.bytes[p+12]^=1;}}
    let Some(left)=m.bytes.len().checked_sub(at as usize)else{return IO};if left==0{return EOF;}
    let count=left.min(cap as usize);unsafe{std::ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize),out,count);*actual=count as u32;}OK
}
fn setup(two:bool)->(&'static Slot,u64,Owner,&'static mut Memory){
    let root=PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let path=if two{"dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r77-alac-aac-remaining/origin-fixtures-r1/origin-c1-r8000-s10203-z0.m4a"}else{"dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/aac-mp4.m4a"};
    let m=Box::leak(Box::new(Memory{bytes:std::fs::read(root.join(path)).unwrap(),inspections:0,change_second:false}));
    let s=Box::leak(Box::new(Slot::new()));let id=s.begin_with_payload(m.source(),MP4).unwrap();(s,id,s.owner(id),m)
}
fn unpublished(s:&'static Slot,id:u64,o:Owner,status:u32){
    assert_eq!(s.test_publication(id).unwrap(),None);let c=o.ledger.counts();
    assert_ne!(c.reqopt.work,a::COMPLETE);assert_eq!(c.reqopt.Rc(),6);assert_eq!(c.reqopt.primary.unwrap().status,status);
}
#[test]fn c6_original_success_stages_before_State_and_retains_live_Format_Rc6(){
    let(s,id,o,m)=setup(true);
    c6::BEFORE_VALIDATE.with(|h|*h.borrow_mut()=Some(Box::new(move|_,l|{
        assert_eq!(s.test_publication(id),Err(BUSY));let c=l.counts();
        assert_eq!((c.reqopt.work,c.reqopt.block,c.reqopt.completed,c.reqopt.positive_ended),(a::ACTIVE,8,127,1));
        assert!(c.reqopt_native.retired()&&c.reqopt_payload.retired());assert_eq!(c.reqopt.Rc(),6);
        println!("C6_BOUNDARY pending={} faulted={} first={:?} control={:?} open={:?} default={:?} url={:?} payload={:?} dictionaries={:?} roots={:?} native={:?}",c.pending,c.faulted,c.first_codec_retirement,c.reqopt.control,c.reqopt_open,c.format_default,c.format_url,c.reqopt_payload,c.reqopt_payload.dictionaries.map(|d|(d.state,d.header,d.root_mask)),c.reqopt_payload.roots.map(|r|(r.state,r.pointer,r.request,r.temporary)),(c.reqopt_native.current.phase,c.reqopt_native.current.retirement_fault,c.reqopt_native.current.page.root.pointer,c.reqopt_native.current.page.registry_attached));
    })));
    c6::BEFORE_COMPLETE.with(|h|*h.borrow_mut()=Some(Box::new(move|_,l|{
        let c=l.counts();assert_eq!((c.reqopt.work,c.reqopt.block,c.reqopt.completed,c.reqopt.positive_ended),(a::PREPAID,0,255,3));
        assert_eq!(s.test_publication(id),Err(BUSY));
        let cap=a::cap(l,c.reqopt);assert_eq!(a::request(&cap,16,0,0,0,0,c.reqopt.sequence+1).0,POISONED);
        assert_eq!(l.counts(),c);
    })));
    assert_eq!(s.reqopt_prepare_c6(id),OK,"{:?}",s.diagnostic(id).unwrap().fault);
    let c=o.ledger.counts();assert_eq!((c.reqopt.work,c.reqopt.completed,c.reqopt.positive_ended,c.reqopt.Rc()),(a::COMPLETE,255,3,6));
    assert!(s.test_publication(id).unwrap().is_some());assert_eq!((c.format.count,c.codec.count,c.reqopt.adapter_closed),(1,1,0));
    assert!(m.inspections>=2);assert!(c.reqopt_native.retired()&&c.reqopt_payload.retired());
    println!("c6_success={{\"work\":{},\"sequence\":{},\"blocks\":{},\"constructors\":{},\"ends\":{},\"actual_ops\":{},\"actual_bytes\":{},\"page_request\":{},\"payload_bytes\":{},\"payload_allocations\":{},\"payload_frees\":{},\"live_Format\":{},\"live_codec\":{},\"Rc\":{},\"source_inspections\":{},\"ordinary_dispatch\":false}}",c.reqopt.work,c.reqopt.sequence,c.reqopt.completed,c.reqopt.constructors,c.reqopt.positive_ended,c.reqopt.actual_ops,c.reqopt.actual_bytes,c.reqopt_native.current.page.root.request,c.reqopt_payload.bytes,c.reqopt_payload.allocations,c.reqopt_payload.frees,c.format.count,c.codec.count,c.reqopt.Rc(),m.inspections);
    assert_eq!(s.close(id),OK);let c=o.ledger.counts();assert!(a::final_components(o.ledger,&c));
    assert_eq!((c.reqopt.work,c.reqopt.adapter_closed,c.reqopt.Rc()),(a::COMPLETE,1,6));
    assert_eq!(s.begin_with_payload(m.source(),MP4),Err(BUSY));assert_eq!(s.close(id),OK);
    println!("c6_close={{\"original_native_components_retired\":true,\"adapter_ack\":1,\"Rc\":6,\"successor_refused\":true,\"host_final_release\":false}}");
}
#[test]fn c6_completed_candidate_cannot_enable_ordinary_info_PCM_or_seek(){
    let(s,id,o,_)=setup(true);assert_eq!(s.reqopt_prepare_c6(id),OK);
    let entered=AtomicBool::new(false);
    for _ in 0..3{assert_eq!(s.serial(id,|_,_|{entered.store(true,Ordering::Release);Ok(OK)}),POISONED);}
    assert!(!entered.load(Ordering::Acquire));assert_eq!(o.ledger.counts().reqopt.work,a::COMPLETE);
    assert!(s.test_publication(id).unwrap().is_some());assert_eq!(s.close(id),OK);assert_eq!(o.ledger.counts().reqopt.Rc(),6);
}
fn late(mode:u32,before_complete:bool){
    let(s,id,o,_)=setup(true);let h:Box<dyn FnOnce(&mut crate::decode::Decoder,&crate::backing::Ledger)>=Box::new(move|d,_|d.reqopt_c6_inject(mode));
    if before_complete{c6::BEFORE_COMPLETE.with(|v|*v.borrow_mut()=Some(h));}else{c6::BEFORE_VALIDATE.with(|v|*v.borrow_mut()=Some(h));}
    let status=if mode==2{IO}else{INVALID};assert_eq!(s.reqopt_prepare_c6(id),status);
    unpublished(s,id,o,status);let c=o.ledger.counts();if mode==2{assert_eq!(c.reqopt.primary.unwrap().cause,606);}
    assert!(a::final_components(o.ledger,&c));assert_eq!(s.close(id),OK);assert_eq!(o.ledger.counts().reqopt.Rc(),6);
}
#[test]fn c6_late_selected_configuration_before_constructor_end(){late(1,false)}
#[test]fn c6_late_original_source_IO_before_constructor_end(){late(2,false)}
#[test]fn c6_late_actual_native_codec_before_constructor_end(){late(3,false)}
#[test]fn c6_recheck_selected_configuration_after_END8(){late(1,true)}
#[test]fn c6_recheck_original_source_IO_after_END8(){late(2,true)}
#[test]fn c6_recheck_actual_native_codec_after_END8(){late(3,true)}
#[test]fn c6_incomplete_blocks_after_END8_cannot_complete(){
    let(s,id,o,_)=setup(true);c6::BEFORE_COMPLETE.with(|h|*h.borrow_mut()=Some(Box::new(|_,l|l.0.lock().unwrap().reqopt.completed=127)));
    assert_eq!(s.reqopt_prepare_c6(id),POISONED);unpublished(s,id,o,POISONED);assert_eq!(s.close(id),OK);
}
#[test]fn c6_changed_saved_native_cap_after_END8_cannot_complete(){
    let(s,id,o,_)=setup(true);c6::BEFORE_COMPLETE.with(|h|*h.borrow_mut()=Some(Box::new(|_,l|l.0.lock().unwrap().reqopt_native.current.cap.work_epoch+=1)));
    assert_eq!(s.reqopt_prepare_c6(id),POISONED);unpublished(s,id,o,POISONED);assert_eq!(s.close(id),OK);
}
#[test]fn c6_changed_saved_payload_cap_after_END8_cannot_complete(){
    let(s,id,o,_)=setup(true);c6::BEFORE_COMPLETE.with(|h|*h.borrow_mut()=Some(Box::new(|_,l|l.0.lock().unwrap().reqopt_payload.cap.source_lease+=1)));
    assert_eq!(s.reqopt_prepare_c6(id),POISONED);unpublished(s,id,o,POISONED);assert_eq!(s.close(id),OK);
}
#[test]fn c6_exhausted_control_allowance_cannot_complete_or_refund(){
    let(s,id,o,_)=setup(true);c6::BEFORE_COMPLETE.with(|h|*h.borrow_mut()=Some(Box::new(|_,l|l.0.lock().unwrap().reqopt.control.exhausted=1)));
    assert_eq!(s.reqopt_prepare_c6(id),LIMIT);unpublished(s,id,o,LIMIT);assert_eq!(o.ledger.counts().reqopt.control.exhausted,1);assert_eq!(s.close(id),OK);
}
#[test]fn c6_sequence_exhaustion_cannot_wrap_or_publish(){
    let(s,id,o,_)=setup(true);c6::BEFORE_COMPLETE.with(|h|*h.borrow_mut()=Some(Box::new(|_,l|l.0.lock().unwrap().reqopt.sequence=u64::MAX)));
    assert_eq!(s.reqopt_prepare_c6(id),POISONED);assert_eq!(s.test_publication(id).unwrap(),None);
    assert_ne!(o.ledger.counts().reqopt.work,a::COMPLETE);assert_eq!(o.ledger.counts().reqopt.sequence,u64::MAX);
    assert_eq!(s.close(id),BUSY);assert_eq!(o.ledger.counts().reqopt.Rc(),6);
}
#[test]fn c6_changed_second_source_never_completes(){
    let(s,id,o,m)=setup(true);m.change_second=true;assert_eq!(s.reqopt_prepare_c6(id),INVALID);unpublished(s,id,o,INVALID);assert_eq!(s.close(id),OK);
}
#[test]fn c6_one_constructor_cannot_claim_two_constructor_success(){
    let(s,id,o,_)=setup(false);assert_eq!(s.reqopt_prepare_c6(id),UNSUPPORTED);unpublished(s,id,o,UNSUPPORTED);assert_eq!(s.close(id),OK);
}
#[test]fn c6_original_page_NULL_remains_native_failure_without_COMPLETE(){
    let(s,id,o,_)=setup(true);n::PAGE_NULL.with(|v|v.set(true));let status=s.reqopt_prepare_c6(id);n::PAGE_NULL.with(|v|v.set(false));
    assert_eq!(status,LIMIT);unpublished(s,id,o,LIMIT);assert_eq!(o.ledger.counts().reqopt.primary.unwrap().native,-12);assert_eq!(s.close(id),OK);
}
#[test]fn c6_page_physical_death_without_ACK_pins_Rc6_and_publication(){
    let(s,id,o,m)=setup(true);n::INJECT.with(|v|v.set(14));let status=s.reqopt_prepare_c6(id);n::INJECT.with(|v|v.set(0));
    assert_eq!(status,POISONED);unpublished(s,id,o,POISONED);let c=o.ledger.counts();
    assert_eq!((c.reqopt_native.current.page.root.request,c.reqopt_native.current.page.root.physical_dead),(4096,1));
    assert!(c.reqopt.retirement.is_some());assert_eq!(s.close(id),POISONED);assert_eq!(s.begin_with_payload(m.source(),MP4),Err(BUSY));
}
#[test]fn c6_actual_close_view_drain_precedes_ACK_but_never_releases_Rc6(){
    let(s,id,o,m)=setup(true);assert_eq!(s.reqopt_prepare_c6(id),OK);let view=s.reqopt_test_view(id).unwrap();
    let(tx,rx)=mpsc::channel();let closer=std::thread::spawn(move||tx.send(s.close(id)).unwrap());
    let deadline=std::time::Instant::now()+Duration::from_secs(5);
    while !matches!(s.diagnostic(id),Err(BUSY)){assert!(std::time::Instant::now()<deadline);std::thread::yield_now();}
    assert!(rx.try_recv().is_err());assert_eq!((o.ledger.counts().reqopt.adapter_closed,o.ledger.counts().reqopt.Rc()),(0,6));
    drop(view);assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(),OK);closer.join().unwrap();
    assert!(a::final_components(o.ledger,&o.ledger.counts()));assert_eq!((o.ledger.counts().reqopt.adapter_closed,o.ledger.counts().reqopt.Rc()),(1,6));
    assert_eq!(s.begin_with_payload(m.source(),MP4),Err(BUSY));
}
#[test]fn c6_completed_source_cannot_replay_wire_work_or_early_Rc_release(){
    let(s,id,o,m)=setup(true);assert_eq!(s.reqopt_prepare_c6(id),OK);let c=o.ledger.counts();let cap=a::cap(o.ledger,c.reqopt);
    for action in [15,16,17,18]{assert_eq!(a::request(&cap,action,0,0,0,0,c.reqopt.sequence+1).0,POISONED);assert_eq!(o.ledger.counts(),c);}
    assert_eq!(s.close(id),OK);let closed=o.ledger.counts();assert_eq!(a::request(&cap,16,0,0,0,0,closed.reqopt.sequence+1).0,POISONED);
    assert_eq!(o.ledger.counts(),closed);assert_eq!(s.begin_with_payload(m.source(),MP4),Err(BUSY));
}
#[test]fn c6_final_close_rejects_unreturned_original_native_open(){
    let(s,id,o,m)=setup(true);assert_eq!(s.reqopt_prepare_c6(id),OK);
    o.ledger.0.lock().unwrap().reqopt_open.running=1;
    assert_eq!(s.close(id),POISONED);let c=o.ledger.counts();
    assert_eq!((c.format.count,c.codec.count,c.reqopt.Rc()),(0,0,6));
    assert!(!a::final_components(o.ledger,&c));assert!(s.diagnostic(id).unwrap().cleanup.is_some());
    assert_eq!(s.close(id),POISONED);assert_eq!(s.begin_with_payload(m.source(),MP4),Err(BUSY));
}
