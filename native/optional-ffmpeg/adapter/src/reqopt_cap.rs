// GPL-3.0-only. Explicit original native storage enters one borrowed C scope.
#![allow(dead_code)]
use crate::{backing::Ledger,reqopt_native as n,reqopt_payload as p,reqopt_authority::wire::{Cap,Ref,Outcome}};
use std::ffi::c_void;
#[link(name="avutil")]unsafe extern "C"{
 pub fn kpx_util_cap_layout_v1(out:*mut u64,n:u32)->u32;
 pub fn kpx_util_cap_invoke_v1(owner:*mut c_void,s:*const n::Snapshot,b:p::Bridge,op:u32,destination:u32,flags:u32,input:Ref,out:*mut Ref,result:*mut Outcome)->u32;
 pub fn kp_reqopt_set_literal_v1(cap:*const Cap,key:u32,value:u32,flags:u32,out:*mut Ref,result:*mut Outcome)->u32;
 pub fn kp_reqopt_copy_v1(cap:*const Cap,input:Ref,destination:u32,flags:u32,out:*mut Ref,result:*mut Outcome)->u32;
 pub fn kp_reqopt_free_v1(cap:*const Cap,inout:*mut Ref,result:*mut Outcome)->u32;
}
pub unsafe fn invoke(l:&Ledger,s:&n::Snapshot,op:u32,destination:u32,flags:u32,input:Ref,out:&mut Ref,result:&mut Outcome)->u32{
 // Source mutex and callback prepayment belong to the enclosing payload call.
 // All native authority is rechecked against its original stored Snapshot.
 unsafe{kpx_util_cap_invoke_v1(l.2.ptr(),s,p::Bridge{context:s.cap.ledger,callback:Some(p::rpc)},op,destination,flags,input,out,result)}
}

#[link(name="avutil")]unsafe extern "C"{
 pub fn kpx_util_owned_api_layout_v1(out:*mut u64,n:u32)->u32;
 pub fn kpx_util_guard_stats_v1(out:*mut u64,n:u32)->u32;
 pub fn kpx_util_owned_api_invoke_v1(owner:*mut c_void,s:*const n::Snapshot,b:p::Bridge,op:u32,destination:u32,flags:u32,input:Ref,out:*mut Ref,result:*mut Outcome)->u32;
 pub fn kp_reqopt_bootstrap_v1(cap:*const Cap,result:*mut Outcome)->u32;
 pub fn kp_reqopt_finish_v1(cap:*const Cap,result:*mut Outcome)->u32;
 pub fn kp_reqopt_move_residual_v1(cap:*const Cap,source:*mut Ref,destination:*mut Ref,result:*mut Outcome)->u32;
}
pub unsafe fn more(l:&Ledger,s:&n::Snapshot,op:u32,destination:u32,flags:u32,input:Ref,out:&mut Ref,result:&mut Outcome)->u32{
 unsafe{kpx_util_owned_api_invoke_v1(l.2.ptr(),s,p::Bridge{context:s.cap.ledger,callback:Some(p::rpc)},op,destination,flags,input,out,result)}
}
pub unsafe fn page(l:&Ledger,s:&n::Snapshot,op:u32,result:&mut Outcome)->u32{
 let mut ignored=p::empty();unsafe{more(l,s,op,0,0,p::empty(),&mut ignored,result)}
}
pub fn layout()->bool{let mut v=[0;8];unsafe{kpx_util_owned_api_layout_v1(v.as_mut_ptr(),8)==0&&v==[1,8,384,8,8,6,152,3]}}
