// GPL-3.0-only. Explicit backend-verification startup aperture; no ordinary ABI caller.
use crate::{slot::Slot,backing::Owner};
use kouphonic_ffmpeg_abi::*;
use std::ffi::c_void;
pub type Sample=unsafe extern "C" fn(*mut c_void,u32);
std::thread_local!{static SAMPLER:std::cell::Cell<Option<(Sample,usize)>>=const{std::cell::Cell::new(None)};}
struct Clear;impl Drop for Clear{fn drop(&mut self){SAMPLER.with(|s|s.set(None));}}
#[inline(never)]pub(crate) fn sample_boundary(tag:u32){SAMPLER.with(|s|{if let Some((f,p))=s.get(){unsafe{f(p as*mut c_void,tag)}}});}
struct Memory{bytes:Vec<u8>,sample:Sample,context:usize,calls:u32}
impl Memory{fn source(&mut self)->Source{Source{size:std::mem::size_of::<Source>()as u32,flags:0,context:(self as*mut Self).cast(),length:self.bytes.len()as u64,read_at:Some(read)}}}
unsafe extern "C" fn read(p:*mut c_void,at:u64,out:*mut u8,cap:u32,actual:*mut u32,cause:*mut u64)->u32{
 let m=unsafe{&mut*p.cast::<Memory>()};m.calls+=1;unsafe{(m.sample)(m.context as*mut c_void,100+m.calls);*actual=0;*cause=0;}
 let Ok(offset)=usize::try_from(at)else{return IO};let Some(left)=m.bytes.len().checked_sub(offset)else{return IO};if left==0{return EOF;}let n=left.min(cap as usize);unsafe{std::ptr::copy_nonoverlapping(m.bytes.as_ptr().add(offset),out,n);*actual=n as u32;}OK
}
#[derive(Debug)]pub struct Result{pub status:u32,pub close:u32,pub calls:u32,pub constructors:u32,pub ended:u32,pub source_rc:u32,pub native_closed:u32,pub page_rc:u32,pub block:u32,pub completed:u32,pub slot_bytes:usize,pub ledger_bytes:usize}
/// Caller supplies redistributable bytes and a synchronous non-reentrant sampler.
/// Original diagnostic Slot/source are retained for process lifetime: Rc6 final release is not implemented.
pub unsafe fn run(bytes:Vec<u8>,sample:Sample,context:*mut c_void)->Result{
 SAMPLER.with(|s|{assert!(s.get().is_none());s.set(Some((sample,context as usize)))});let _clear=Clear;
 let m=Box::leak(Box::new(Memory{bytes,sample,context:context as usize,calls:0}));let s=Box::leak(Box::new(Slot::new()));
 unsafe{sample(context,1)};let id=s.begin_with_payload(m.source(),MP4).unwrap();let o:Owner=s.owner(id);unsafe{sample(context,2)};
 let status=s.reqopt_prepare_native_open(id);unsafe{sample(context,3)};let close=s.close(id);
 let c=o.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
 Result{status,close,calls:m.calls,constructors:c.reqopt.constructors,ended:c.reqopt.positive_ended,source_rc:c.reqopt.Rc(),native_closed:c.reqopt_native.native_closed,page_rc:c.reqopt_native.page_Rc,block:c.reqopt.block,completed:c.reqopt.completed,slot_bytes:std::mem::size_of::<Slot>(),ledger_bytes:std::mem::size_of::<crate::backing::Ledger>()}
}
