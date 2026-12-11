// GPL-3.0-only. Dormant closed literal/copy/role/free family; no AV layouts.
#![allow(dead_code)]
use crate::{backing::{Counts,Ledger},decode::Fault,reqopt_authority as a,reqopt_native as n,reqopt_work as w};
use a::wire::{Cap,Root,Dict,Outcome,Ref};
use std::{ffi::c_void,mem::size_of};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED,UNSUPPORTED};
#[repr(C)]#[derive(Clone,Copy)]pub struct Family{pub cap:Cap,pub roots:[Root;12],pub dictionaries:[Dict;3],pub sequence:u64,pub bytes:u64,pub peak:u64,pub allocations:u64,pub frees:u64,pub groups:u32,pub created:u32,pub enabled:u32,pub fault:u32}
unsafe impl Send for Family{}
impl Family{pub const ZERO:Self=unsafe{std::mem::zeroed()};pub fn retired(self)->bool{self.enabled==0||self.bytes==0&&self.groups==0&&self.roots.iter().all(|r|r.request==0)}}
impl Default for Family{fn default()->Self{Self::ZERO}}
impl PartialEq for Family{fn eq(&self,o:&Self)->bool{unsafe{std::slice::from_raw_parts(self as*const _ as*const u8,size_of::<Self>())==std::slice::from_raw_parts(o as*const _ as*const u8,size_of::<Self>())}}}impl Eq for Family{}
impl std::fmt::Debug for Family{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.debug_struct("OwnedPayload").field("bytes",&self.bytes).field("groups",&self.groups).field("allocations",&self.allocations).field("frees",&self.frees).field("fault",&self.fault).finish()}}
#[repr(C)]#[derive(Clone,Copy)]pub struct Request{pub size:u32,pub version:u32,pub action:u32,pub slot:u32,pub row:u32,pub flags:u32,pub input:Ref,pub pointer:usize,pub sequence:u64,pub request:u64,pub kind:u32,pub role:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct Reply{pub meter:n::Snapshot,pub payload:Family,pub outcome:Outcome}
#[repr(C)]pub struct Bridge{pub context:*mut c_void,pub callback:Option<unsafe extern "C" fn(*mut c_void,*const Cap,*const Request,u32,*mut Reply)->u32>}
#[link(name="avutil")]unsafe extern "C"{
 pub fn kpx_util_owned_sizes_v1(out:*mut u64,n:u32)->u32;
 pub fn kpx_util_owned_v1(owner:*mut c_void,s:*const n::Snapshot,bridge:Bridge,op:u32,destination:u32,flags:u32,input:Ref,out:*mut Ref,result:*mut Outcome)->u32;
}
#[link(name="avformat")]unsafe extern "C"{fn kpx_format_owned_absence_v1(format:*mut c_void,out:*mut u64)->u32;}
fn err(s:&'static str)->Fault{Fault::new(POISONED,s)}
pub fn empty()->Ref{Ref{dictionary_serial:0,slot:0,role:0}}
fn reference(s:&Family,slot:usize)->Ref{Ref{dictionary_serial:s.dictionaries[slot].serial,slot:slot as u32,role:s.dictionaries[slot].role}}
fn same(x:Ref,y:Ref)->bool{(x.dictionary_serial,x.slot,x.role)==(y.dictionary_serial,y.slot,y.role)}
pub fn activate(l:&Ledger)->Result<(),Fault>{
 let mut cap_sizes=[0;8];if unsafe{crate::reqopt_cap::kpx_util_cap_layout_v1(cap_sizes.as_mut_ptr(),8)}!=0||cap_sizes!=[1,8,384,8,8,3,1,0]{return Err(err("Cap scope geometry mismatch"));}
 let mut sizes=[0;8];if unsafe{kpx_util_owned_sizes_v1(sizes.as_mut_ptr(),8)}!=0||sizes!=[1,1392,72,1776,1880,16,16,50]||size_of::<Family>()!=1392||size_of::<Reply>()!=1776{return Err(err("Owned payload geometry mismatch"));}
 let mut c=l.0.lock().map_err(|_|err("Owned activation mutex"))?;
 if c.reqopt_payload.enabled!=0||c.reqopt.constructors!=2||c.reqopt.positive_active!=1||c.reqopt_native.current.phase!=n::LIVE||!n::positive(l,&c,&c.reqopt_native.current.cap){return Err(err("Owned activation source"));}
 c.reqopt_payload=Family{cap:c.reqopt_native.current.cap,enabled:1,..Family::ZERO};Ok(())
}
fn derive(s:&mut Family,m:&mut n::Snapshot,q:&Request,cleanup:u32,status:u32)->Result<(),u32>{
 let slot=q.slot as usize;if slot>=3||s.sequence.checked_add(1)!=Some(q.sequence)||status!=0&&!(status==3&&cleanup==1&&matches!(q.action,10|11)){return Err(2);}
 if q.action!=4&&!same(q.input,reference(s,slot)){return Err(2);}
 if cleanup==1{if !(10..=12).contains(&q.action)||m.work.cleanup_steps==0{return Err(2);}m.work.cleanup_steps-=1;}
 else{if !(4..=9).contains(&q.action)||!n::debit(m,1,128){return Err(1);}}
 m.revision=m.revision.checked_add(1).ok_or(2u32)?;let base=slot*4;
 match q.action{
  4=>{if s.dictionaries[slot].state!=0||s.created&(1<<slot)!=0||s.groups>=3||s.bytes>100||q.role!=q.slot||!same(q.input,empty())||s.dictionaries.iter().any(|d|d.state==1)||m.block!=[2,3,5][slot]{return Err(2);}
   let mut d:Dict=unsafe{std::mem::zeroed()};d.serial=slot as u64+1;d.entry_serial=d.serial;d.constructor_serial=s.cap.constructor_serial;d.slot=q.slot;d.role=q.slot;d.state=1;d.root_mask=15;s.dictionaries[slot]=d;
   for i in 0..4{let mut r:Root=unsafe{std::mem::zeroed()};r.allocation_serial=(base+i+1)as u64;r.dictionary_serial=d.serial;r.entry_serial=d.entry_serial;r.request=[2,16,16,16][i];r.constructor_serial=s.cap.constructor_serial;r.state=1;r.kind=i as u32+2;r.slot=q.slot;r.role=q.slot;r.temporary=u32::from(i<2);s.roots[base+i]=r;}
   s.created|=1<<slot;s.groups+=1;s.bytes+=50;s.peak=s.peak.max(s.bytes);
  },
  8=>{if s.dictionaries[slot].state!=1||s.roots[base..base+4].iter().any(|r|r.state!=3){return Err(2);}s.dictionaries[slot].state=3;for r in &mut s.roots[base..base+4]{r.temporary=0;}},
  9=>{if slot!=2||s.dictionaries[2].state!=3||s.dictionaries[2].role!=2||s.dictionaries[1].state!=7{return Err(2);}s.dictionaries[2].role=1;s.dictionaries[2].transfer_sequence=q.sequence;for r in &mut s.roots[8..12]{r.role=1;}},
  12=>{if !matches!(s.dictionaries[slot].state,1|3)||s.roots[base..base+4].iter().any(|r|r.request!=0){return Err(2);}s.dictionaries[slot].state=7;s.dictionaries[slot].header=0;s.dictionaries[slot].root_mask=0;s.groups-=1;},
  5|6|7|10|11=>{
   let row=q.row as usize;if row<base||row>=base+4{return Err(2);}let old=s.roots[row];
   if q.request!=old.request||q.kind!=old.kind||q.role!=s.dictionaries[slot].role||old.request==0{return Err(2);}
   if q.action==6&&s.roots.iter().any(|r|r.request!=0&&r.physical_dead==0&&r.pointer==q.pointer){return Err(2);}
   let r=&mut s.roots[row];match q.action{
    5=>{if r.state!=1||r.pointer!=0||r.event_sequence!=0||q.pointer!=0||q.flags!=0{return Err(2);}r.event_sequence=q.sequence;},
    6=>{if r.state!=1||r.event_sequence==0||r.pointer!=0||q.pointer==0||q.flags!=0{return Err(2);}r.pointer=q.pointer;r.state=2;s.allocations+=1;if row%4==2{s.dictionaries[slot].header=q.pointer;}},
    7=>{if r.state!=2||r.pointer!=q.pointer||q.flags!=0{return Err(2);}r.state=3;},
    10=>{if r.state!=1||r.pointer!=0||q.pointer!=0||!(q.flags==1&&r.event_sequence!=0||q.flags==2&&r.event_sequence==0){return Err(2);}if status!=0{r.state=6;}else{s.bytes-=r.request;r.request=0;r.state=7;r.temporary=0;}},
    11=>{if !matches!(r.state,2|3)||r.physical_dead!=0||r.pointer!=q.pointer||q.pointer==0||q.flags!=0{return Err(2);}r.physical_dead=1;s.frees+=1;if status!=0{r.state=4|if r.state==2{256}else{512};}else{s.bytes-=r.request;r.request=0;r.pointer=0;r.state=7;r.temporary=0;if row%4==2{s.dictionaries[slot].header=0;}}},
    _=>return Err(2),
   }
  },_=>return Err(2),
 }
 s.sequence=q.sequence;if status!=0{s.fault=1;m.pinned=1;m.retirement_fault=3;}Ok(())
}
pub(crate) unsafe extern "C" fn rpc(raw:*mut c_void,cap:*const Cap,q:*const Request,cleanup:u32,out:*mut Reply)->u32{
 if raw.is_null()||cap.is_null()||q.is_null()||out.is_null(){return 2;}let cap=unsafe{*cap};let q=unsafe{*q};if cap.ledger!=raw{return 2;}
 let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||->Result<u32,u32>{
  let l=unsafe{&*raw.cast::<Ledger>()};if !n::active_native(l,&cap){return Err(2);}
  let mut c=l.0.lock().map_err(|_|2u32)?;
  if !n::positive(l,&c,&cap)||c.reqopt.thread!=a::current_thread()||c.reqopt_payload.enabled!=1||c.reqopt_native.current.borrow_active!=1||q.size!=72||q.version!=1||cleanup>1{return Err(2);}
  let mut s=c.reqopt_payload;let mut m=c.reqopt_native.current;
  if q.action==0{if q.sequence!=s.sequence||q.slot!=0||q.row!=0||q.flags!=0||!same(q.input,empty())||q.pointer!=0||q.request!=0||q.kind!=0||q.role!=0{return Err(2);}}
  else{if q.slot>=3||q.action<4||q.action>12||q.action<=9&&cleanup!=0||q.action>=10&&cleanup!=1{return Err(2);}
   if matches!(q.action,4|8|9|12)&&(q.row!=q.slot*4||q.pointer!=0||q.flags!=0||q.request!=0||q.kind!=0){return Err(2);}
  }
  w::callback(&mut c,if cleanup==1{w::CLEANUP}else{w::OWNED})?;
  #[cfg(test)]if q.action==10&&q.flags==1{ROLLBACK_CALLS.with(|v|v.set(v.get()+1));}
  let mut status=0;
  #[cfg(test)]if matches!(q.action,10|11)&&REFUSE_ROW.with(|v|v.get()==q.row+1){status=3;}
  if q.action!=0{derive(&mut s,&mut m,&q,cleanup,status)?;c.reqopt_payload=s;n::publish(&mut c,m);}
  let outcome=Outcome{size:48,version:1,status,message:if status==0{0}else{11},native_code:0,primary_kind:if status==0{0}else{3},retirement_status:status,reserved:0,causal_serial:0,sequence:s.sequence};
  unsafe{*out=Reply{meter:m,payload:s,outcome};}
  #[cfg(test)]{
   if q.action==5&&NULL_ROW.with(|v|v.get()==q.row+1){unsafe{n::av_max_alloc(1);}}
   if q.action==6&&BAD_REPLY.with(|v|v.get()!=0){unsafe{(*out).payload.bytes+=1;}}
  }
  #[cfg(test)]{drop(c);CAP_CALLBACK.with(|h|{if let Some(f)=h.borrow_mut().take(){f(l,&cap);}});if q.action==6{GUARD_CALLBACK.with(|h|{if let Some(f)=h.borrow_mut().take(){f(l);}});}}
  Ok(status)
 }));match result{Ok(Ok(v))=>v,Ok(Err(v))=>v,Err(_)=>3}
}
pub fn call(l:&Ledger,op:u32,destination:u32,flags:u32,input:Ref)->Result<Ref,Fault>{
 let cleanup=op==3;
 if cleanup{w::charge(l,w::CLEANUP)?;}else{w::charge(l,w::EXTERNAL)?;}
 let _callbacks=if cleanup{None}else{Some(w::Callbacks::owned(l,if op==4{2}else{15})?)};
 let s=n::snapshot_record(l);if !cleanup&&(s.remaining_ops<if op==4{9}else{22}||s.remaining_bytes<16384+if op==4{128}else{1792}){return Err(Fault::new(LIMIT,"Owned material block allowance"));}
 let mut out=empty();let mut result:Outcome=unsafe{std::mem::zeroed()};let code=if (1..=3).contains(&op){unsafe{crate::reqopt_cap::invoke(l,&s,op,destination,flags,input,&mut out,&mut result)}}else if op==4{unsafe{crate::reqopt_cap::more(l,&s,op,destination,flags,input,&mut out,&mut result)}}else{unsafe{kpx_util_owned_v1(l.2.ptr(),&s,Bridge{context:s.cap.ledger,callback:Some(rpc)},op,destination,flags,input,&mut out,&mut result)}};
 #[cfg(test)]unsafe{n::av_max_alloc(8*1024*1024);}
 if code!=0||result.status!=0||result.native_code<0{return Err(Fault{status:if result.native_code<0||code==1||result.status==1{LIMIT}else{POISONED},cause:0,native:result.native_code,message:"Owned literal payload operation"});}Ok(out)
}
pub fn global_absence(l:&Ledger,parent:*mut c_void)->Result<(),Fault>{
 w::charge(l,w::EXTERNAL)?;{let c=l.0.lock().map_err(|_|err("Owned class guard mutex"))?;
  if parent.is_null()||c.reqopt.parent!=parent as usize||c.format.bytes!=632||c.format.count!=1||c.format.pending!=0||c.format_default.parent!=parent as usize||c.format_default.nonce!=c.reqopt.default_nonce||c.reqopt_native.current.block!=4{return Err(err("Actual owned Format authority"));}}
 crate::reqopt_api::guard_cost(l)?;
 let mut facts=[0;3];if unsafe{kpx_format_owned_absence_v1(parent,facts.as_mut_ptr())}!=0||facts!=[70,70,1]{return Err(Fault::new(UNSUPPORTED,"Owned fixed global class absence"));}Ok(())
}
// Only fields consumed by the caller are read; no whole Counts snapshot.
// counts() marks only its returned faulted field on poison. These projections
// never read that synthetic field and preserve the underlying dictionary fields.
pub(crate) fn read_reference(l:&Ledger,slot:usize)->(u32,Ref){
 // Keep an invalid index panic outside the mutex, as the prior snapshot did.
 assert!(slot<3,"Owned dictionary projection slot");
 let c=l.0.lock().unwrap_or_else(|e|e.into_inner());let d=&c.reqopt_payload.dictionaries[slot];
 (d.state,Ref{dictionary_serial:d.serial,slot:slot as u32,role:d.role})
}
pub fn cleanup(l:&Ledger)->Result<(),Fault>{
 let mut first=None;for slot in 0..3{let(state,input)=read_reference(l,slot);if matches!(state,1|3){if let Err(e)=call(l,3,slot as u32,0,input){first.get_or_insert(e);}}}
 if let Some(e)=first{Err(e)}else{Ok(())}
}
pub fn flow(l:&Ledger,parent:*mut c_void)->Result<(),Fault>{
 activate(l)?;
 let result=(||{n::advance(l,2)?;let caller=call(l,1,0,0,empty())?;
  n::advance(l,3)?;let working=call(l,2,1,0,caller)?;
  n::advance(l,4)?;global_absence(l,parent)?;
  n::advance(l,5)?;let residual=call(l,2,2,64,working)?;
  #[cfg(test)]AFTER_RESIDUAL.with(|h|{if let Some(f)=h.borrow_mut().take(){f(l);}});
  n::advance(l,6)?;call(l,3,1,0,working)?;call(l,4,2,0,residual)?;
  #[cfg(test)]AFTER_MOVE.with(|h|{if let Some(f)=h.borrow_mut().take(){f(l);}});Ok(())})();
 let retired=cleanup(l);result.and(retired)
}
#[cfg(test)]std::thread_local!{pub static NULL_ROW:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_ROW:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static BAD_REPLY:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};}

#[cfg(test)]std::thread_local!{pub static AFTER_RESIDUAL:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger)>>>=const{std::cell::RefCell::new(None)};pub static AFTER_MOVE:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger)>>>=const{std::cell::RefCell::new(None)};}
#[cfg(test)]#[link(name="avutil")]unsafe extern "C"{fn kpx_util_owned_inspect_v1(o:*mut c_void,s:*const n::Snapshot,out:*mut u64,count:u32)->u32;}
#[cfg(test)]pub fn inspect(l:&Ledger)->(u32,[u64;9]){let s=n::snapshot_record(l);let mut v=[0;9];let c=unsafe{kpx_util_owned_inspect_v1(l.2.ptr(),&s,v.as_mut_ptr(),9)};(c,v)}
#[cfg(test)]pub fn raw(l:&Ledger,s:n::Snapshot,op:u32,destination:u32,flags:u32,input:Ref)->u32{let mut out=empty();let mut result=unsafe{std::mem::zeroed()};unsafe{kpx_util_owned_v1(l.2.ptr(),&s,Bridge{context:s.cap.ledger,callback:Some(rpc)},op,destination,flags,input,&mut out,&mut result)}}

#[cfg(test)]std::thread_local!{pub static ROLLBACK_CALLS:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};}

pub(crate) fn callback_address()->u64{rpc as usize as u64}

#[cfg(test)]std::thread_local!{pub static CAP_CALLBACK:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger,&Cap)>>> = const{std::cell::RefCell::new(None)};}

#[cfg(test)]std::thread_local!{pub static GUARD_CALLBACK:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger)>>> = const{std::cell::RefCell::new(None)};}
