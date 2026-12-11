// GPL-3.0-only. Compiler-owned sizing handshake and original lookup debit.
#![allow(dead_code)]
use crate::{backing::Ledger,decode::Fault,reqopt_native as n,reqopt_work as w};
use kouphonic_ffmpeg_abi::{POISONED,LIMIT};
#[link(name="avformat")]unsafe extern "C"{pub fn kp_reqopt_sizes_v1(out:*mut u64,n:u32)->u32;pub fn kp_reqopt_format_sizes_v1(out:*mut u64,n:u32)->u32;}
#[link(name="avutil")]unsafe extern "C"{pub fn kp_reqopt_dict_sizes_v1(out:*mut u64,n:u32)->u32;pub fn kpx_util_guard_cost_v1(o:*mut std::ffi::c_void,s:*const n::Snapshot,out:*mut n::Snapshot)->u32;}
pub const DICT:[u64;36]=[1,36,16,8,16,8,88,16,96,48,88,64,32,48,80,104,1848,160,1608,4096,80,272,1144,56,16,2,3,12,13,13,1880,0,640,256,128,1624];
pub const FORMAT:[u64;16]=[1,16,70,20,18,184,0,1,16,2,2,0,2,1,0,0];
pub const COMBINED:[u64;68]=[1,68,1,36,16,8,16,8,88,16,96,48,88,64,32,48,80,104,1848,160,1608,4096,80,272,1144,56,16,2,3,12,13,13,1880,0,640,256,128,1624,1,16,70,20,18,184,0,1,16,2,2,0,2,1,0,0,4096,150,4246,3,3,2,18,13,13,4096,1048576,134,0,0];
pub fn sizing()->Result<(),Fault>{let mut c=[0;68];
 // The combined query invokes each same-library component once. Avoid a second
 // redundant table scan in production; controls query all three independently.
 if unsafe{kp_reqopt_sizes_v1(c.as_mut_ptr(),68)}!=0{return Err(Fault::new(POISONED,"Required-option sizing query"));}
 #[cfg(test)]SIZE_FAULT.with(|v|{if v.get()!=0{c[30]^=1;}});
 if c[2..38]!=DICT||c[38..54]!=FORMAT||c!=COMBINED{return Err(Fault::new(POISONED,"Required-option compiled sizing drift"));}Ok(())
}
pub fn before_cost(_l:&Ledger){#[cfg(test)]BEFORE_COST.with(|h|{let f=h.borrow_mut().take();if let Some(f)=f{f(_l);}});}
pub fn guard_cost(l:&Ledger)->Result<(),Fault>{
 before_cost(l);
 let _paid=w::Callbacks::begin(l,1,0)?;let s=n::snapshot_record(l);let mut out:n::Snapshot=unsafe{std::mem::zeroed()};let code=unsafe{kpx_util_guard_cost_v1(l.2.ptr(),&s,&mut out)};
 if code!=0{return Err(Fault::new(if code==1{LIMIT}else{POISONED},"Fixed lookup native work debit"));}
 // Every own field/byte is initialized; compare the complete returned meter.
 let now=n::snapshot_record(l);let equal=unsafe{std::slice::from_raw_parts((&out as*const n::Snapshot).cast::<u8>(),336)==std::slice::from_raw_parts((&now as*const n::Snapshot).cast::<u8>(),336)};
 if !equal{return Err(Fault::new(POISONED,"Fixed lookup work return mismatch"));}Ok(())
}
#[cfg(test)]std::thread_local!{pub static SIZE_FAULT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static COST_REPLY_FAULT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static BEFORE_COST:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger)>>>=const{std::cell::RefCell::new(None)};}
