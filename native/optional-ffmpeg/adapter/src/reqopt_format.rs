// GPL-3.0-only. Actual module/source authority for the three format-facing APIs.
#![allow(dead_code)]
use crate::{backing::{Counts,Ledger},decode::Fault,reqopt_authority as a,reqopt_native as n,reqopt_payload as p,reqopt_open_native as o,reqopt_work as w,format_url as u};
use a::wire::{Cap,Ref,Outcome};use std::ffi::c_void;use kouphonic_ffmpeg_abi::{LIMIT,POISONED,UNSUPPORTED};
#[repr(C)]#[derive(Clone,Copy)]pub struct ApplyReply{pub outcome:Outcome,pub evidence:[u64;4]}
#[repr(C)]#[derive(Clone,Copy)]struct OpenAuth{step:usize,url:u::Input,serial:u64,avio:usize}
#[link(name="avutil")]unsafe extern "C"{
 pub fn kp_reqopt_apply_global_v1(cap:*const Cap,format:*mut c_void,inout:*mut Ref,out:*mut Outcome)->u32;
 pub fn kp_reqopt_apply_mov_bool_v1(cap:*const Cap,format:*mut c_void,private:*mut c_void,inout:*mut Ref,out:*mut Outcome)->u32;
 fn kpx_util_format_api_layout_v1(out:*mut u64,n:u32)->u32;
}
#[link(name="avformat")]unsafe extern "C"{
 pub fn kp_reqopt_open_empty_url_v1(cap:*const Cap,url:*const c_void,ps:*mut*mut c_void,fmt:*const c_void,caller:*mut Ref,out:*mut o::OpenResult)->u32;
 pub fn kpx_format_api_apply_v1(owner:*mut c_void,s:*const n::Snapshot,b:p::Bridge,mode:u32,format:*mut c_void,private:*mut c_void,inout:*mut Ref,out:*mut ApplyReply)->u32;
 pub fn kpx_format_api_open_v1(owner:*mut c_void,s:*const n::Snapshot,step:o::Step,url:*const u::Input,ps:*mut*mut c_void,fmt:*const c_void,caller:*mut Ref,ticket:*mut o::Ticket,out:*mut o::OpenResult)->u32;
 fn kpx_format_api_layout_v1(out:*mut u64,n:u32)->u32;
}
pub fn layout()->bool{let mut a=[0;8];let mut b=[0;8];unsafe{kpx_util_format_api_layout_v1(a.as_mut_ptr(),8)==0&&kpx_format_api_layout_v1(b.as_mut_ptr(),8)==0&&a==[1,8,480,8,64,80,0,0]&&b==[1,8,456,8,80,136,160,8]&&std::mem::size_of::<OpenAuth>()==80&&std::mem::size_of::<ApplyReply>()==80}}
fn base(c:&Counts,parent:usize)->bool{!c.faulted&&parent!=0&&c.reqopt.parent==parent&&c.reqopt_open.parent==parent&&c.reqopt_open.phase==2&&c.reqopt_open.running==1&&c.format.bytes==632&&c.format.count==1&&c.format.pending==0&&c.format_default.parent==parent&&c.format_default.phase==3&&c.format_default.nonce==c.reqopt.default_nonce&&c.format_url.parent==parent&&c.format_url.phase==3&&!c.format_url.work_done}
pub fn binding(c:&Counts,q:&n::Request)->bool{let parent=q.debit_ops as usize;let private=q.debit_bytes as usize;
 if q.flags>1||!base(c,parent){return false;}if q.flags==0{return private==0&&q.block==4&&c.reqopt_open.next==3;}
 let f=c.format_private;q.block==7&&c.reqopt_open.next==4&&private!=0&&c.stream_objects.parent==parent&&f.ticket.pointer==private&&f.counts()==(f.request,1,0)&&f.primary.or(f.retirement).is_none()
}
pub unsafe fn open_proof(l:&Ledger,c:&Counts,parent:usize,raw:usize)->Option<u64>{
 if raw==0||raw%8!=0{return None;}let v=unsafe{*(raw as*const OpenAuth)};let u=v.url;let f=c.format_url;
 if v.serial==0||v.avio==0||v.avio!=c.reqopt_open.avio||v.step!=o::callback_address()as usize||!o::proof(c,parent as u64,v.step as u64)||c.reqopt_open.serial!=0||c.reqopt.control.open_live!=1||c.reqopt.control.open_left!=1||u.size!=56||u.version!=1||u.ledger!=(l as*const Ledger).cast_mut().cast()||u.generation!=c.generation||u.constructor!=f.nonce||u.work!=f.work||u.parent!=parent||!u.event.is_some_and(|p|std::ptr::fn_addr_eq(p,u::event as u::Event))||f.status!=0||f.attempts!=0||f.pointer!=0||!f.counts.retired()||f.primary.or(f.retirement).is_some(){return None;}Some(v.serial)
}
fn fault(code:u32,native:i32,message:&'static str)->Fault{Fault{status:if native<0||code==1{LIMIT}else if code==5{UNSUPPORTED}else{POISONED},cause:0,native,message}}
pub fn apply(l:&Ledger,parent:usize,private:usize,input:Ref)->Result<Ref,Fault>{let mode=if private==0{7}else{8};
 // Preserve original enclosing entry credits, now prepaid before the compound call.
 for _ in 0..if mode==7{4}else{1}{w::charge(l,w::EXTERNAL)?;}w::charge(l,w::CLEANUP)?;
 crate::reqopt_api::before_cost(l);
 let _paid=if mode==7{w::Callbacks::global(l)?}else{w::Callbacks::begin(l,1,0)?};
 let s=n::snapshot_record(l);
 #[cfg(test)]BEFORE_APPLY.with(|h|{let f=h.borrow_mut().take();if let Some(f)=f{f(l,&s,mode,parent,private,input);}});
 let mut inout=input;let mut out:ApplyReply=unsafe{std::mem::zeroed()};
 #[cfg(test)]let class_before=if CLASS_FAULT.with(|v|v.get())==mode{let f=parent as*mut ffmpeg_sys_next::AVFormatContext;let old=unsafe{(*f).av_class};unsafe{(*f).av_class=std::ptr::null()};Some(old)}else{None};
 let code=unsafe{kpx_format_api_apply_v1(l.2.ptr(),&s,p::Bridge{context:s.cap.ledger,callback:Some(p::rpc)},mode,parent as*mut c_void,private as*mut c_void,&mut inout,&mut out)};
 #[cfg(test)]if let Some(old)=class_before{unsafe{(*(parent as*mut ffmpeg_sys_next::AVFormatContext)).av_class=old;}}
 if mode==8&&out.evidence==[20,18,184,1]{l.0.lock().map_err(|_|Fault::new(POISONED,"MOV effect report mutex"))?.reqopt_open.boolean=1;}
 if code!=0||out.outcome.status!=0||out.outcome.native_code<0{return Err(fault(if code!=0{code}else{out.outcome.status},out.outcome.native_code,"Format-facing owned operation"));}
 if out.outcome.size!=48||out.outcome.version!=1||out.outcome.reserved!=0||out.evidence!=if mode==7{[70,70,1,0]}else{[20,18,184,1]}{return Err(Fault::new(POISONED,"Format-facing owned evidence"));}Ok(inout)
}

pub unsafe fn open(l:&Ledger,s:&n::Snapshot,step:o::Step,input:&u::Input,ps:*mut*mut c_void,fmt:*const c_void,caller:&mut Ref,ticket:&mut o::Ticket,out:&mut o::OpenResult)->u32{
 #[cfg(test)]BEFORE_OPEN.with(|h|{let f=h.borrow_mut().take();if let Some(f)=f{f(l,s,input,ps,fmt);}});
 let mut url=*input;
 #[cfg(test)]if BAD_URL.with(|v|v.get()){url.work+=1;}
 unsafe{kpx_format_api_open_v1(l.2.ptr(),s,step,&url,ps,fmt,caller,ticket,out)}
}
#[cfg(test)]std::thread_local!{
 pub static BEFORE_APPLY:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger,&n::Snapshot,u32,usize,usize,Ref)>>> = const{std::cell::RefCell::new(None)};
 pub static BEFORE_OPEN:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger,&n::Snapshot,&u::Input,*mut*mut c_void,*const c_void)>>> = const{std::cell::RefCell::new(None)};
 pub static BEFORE_OPEN_CREDIT:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger)>>> = const{std::cell::RefCell::new(None)};
 pub static CLASS_FAULT:std::cell::Cell<u32> = const{std::cell::Cell::new(0)};
 pub static BAD_URL:std::cell::Cell<bool> = const{std::cell::Cell::new(false)};
}
