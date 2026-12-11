// GPL-3.0-only. Dormant actual original native frame and sequential owned stages.
#![allow(dead_code)]
use crate::{backing::{Counts,Ledger,Owner},decode::Fault,reqopt_authority as a,reqopt_native as n,reqopt_payload as p,reqopt_work as w};
use a::wire::{Cap,Outcome,Ref};
use std::ffi::c_void;
use kouphonic_ffmpeg_abi::{LIMIT,POISONED,UNSUPPORTED};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Family{
 pub parent:usize,pub avio:usize,pub generation:u64,pub serial:u64,pub frame:usize,
 pub phase:u32,pub next:u32,pub credits:u32,pub entered:u32,pub seen:u32,pub boolean:u32,pub header:u32,pub running:u32,pub native_code:i32,pub consumed:u32,
 pub primary:Option<Fault>,pub retirement:Option<Fault>,
}
impl Family{pub const ZERO:Self=Self{parent:0,avio:0,generation:0,serial:0,frame:0,phase:0,next:0,credits:0,entered:0,seen:0,boolean:0,header:0,running:0,native_code:0,consumed:0,primary:None,retirement:None};pub fn retired(self)->bool{self.phase==0||self.phase==3&&self.running==0}}
impl Default for Family{fn default()->Self{Self::ZERO}}
#[repr(C)]#[derive(Clone,Copy)]pub struct Ticket{pub size:u32,pub version:u32,pub owner_serial:u64,pub serial:u64,pub parent:usize,pub frame:usize,pub thread:u32,pub reserved:u32,pub cap:Cap}
#[repr(C)]#[derive(Clone,Copy)]pub struct StepReply{pub size:u32,pub version:u32,pub status:u32,pub native_code:i32,pub flags:u32,pub reserved:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct OpenResult{pub size:u32,pub version:u32,pub entered:u32,pub format_consumed:u32,pub outcome:Outcome,pub returned:Ref}
pub type Step=unsafe extern "C" fn(*mut c_void,*const Cap,u32,usize,usize,usize,*mut StepReply)->u32;
#[link(name="avutil")]unsafe extern "C"{
 pub fn kpx_util_open_authorize_v1(owner:*mut c_void,s:*const n::Snapshot,parent:usize,step:Step,t:*mut Ticket)->u32;
 pub fn kpx_util_open_cancel_v1(owner:*mut c_void,t:*const Ticket)->u32;
 pub fn kpx_util_open_stats_v1(owner:*mut c_void,cap:*const Cap,stage:u32,frame:usize,out:*mut u64,n:u32)->u32;
}
#[link(name="avformat")]unsafe extern "C"{
 fn kpx_format_owned_open_v1(owner:*mut c_void,t:*const Ticket,url:*const crate::format_url::Input,ps:*mut *mut ffmpeg_sys_next::AVFormatContext,fmt:*const ffmpeg_sys_next::AVInputFormat,out:*mut OpenResult)->u32;
 fn kpx_format_mov_bool_one_v1(parent:*mut c_void,private:*mut c_void,out:*mut u64)->u32;
}
fn err(s:&'static str)->Fault{Fault::new(POISONED,s)}
pub(crate) fn callback_address()->u64{step as usize as u64}
pub(crate) fn proof(c:&Counts,parent:u64,callback:u64)->bool{let f=c.reqopt_open;f.phase==1&&f.parent==parent as usize&&f.generation==c.generation&&callback==callback_address()&&c.reqopt_native.current.block==2&&c.reqopt_payload.enabled==1&&c.reqopt.constructors==2&&c.reqopt.positive_active==1&&c.reqopt.parent==f.parent&&c.format_default.parent==f.parent&&c.format_default.phase==3&&c.format_url.parent==f.parent&&c.format_url.phase==1&&c.format_url.attempts==0&&!c.format_url.work_done}
// Each caller keeps its original observation point; no guard spans foreign code.
fn read<T:Copy>(l:&Ledger,project:impl FnOnce(&Counts)->T)->T{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());project(&c)}
fn reference(l:&Ledger,slot:usize)->Ref{p::read_reference(l,slot).1}
fn free(l:&Ledger,slot:usize)->Result<(),Fault>{if matches!(p::read_reference(l,slot).0,1|3){p::call(l,3,slot as u32,0,reference(l,slot))?;}Ok(())}
fn private_one(l:&Ledger,parent:usize,private:usize)->Result<(),Fault>{
 w::charge(l,w::EXTERNAL)?;
 {let c=l.0.lock().map_err(|_|err("Owned MOV guard mutex"))?;let f=c.format_private;
  if c.stream_objects.parent!=parent||private==0||f.ticket.pointer!=private||f.counts()!=(f.request,1,0)||c.reqopt_native.current.block!=7||f.primary.or(f.retirement).is_some(){return Err(err("Actual MOV private ownership"));}}
 crate::reqopt_api::guard_cost(l)?;
 let mut facts=[0;4];if unsafe{kpx_format_mov_bool_one_v1(parent as*mut c_void,private as*mut c_void,facts.as_mut_ptr())}!=0||facts!=[20,18,184,1]{return Err(Fault::new(UNSUPPORTED,"Actual MOV closed Boolean descriptor/effect"));}
 l.0.lock().map_err(|_|err("Owned MOV effect mutex"))?.reqopt_open.boolean=1;Ok(())
}
fn perform(l:&Ledger,stage:u32,parent:usize,private:usize)->Result<(),Fault>{
 match stage{
  0=>{let c=l.0.lock().map_err(|_|err("Open stage0 mutex"))?;let f=c.reqopt_open;
   if c.faulted||c.reqopt.parent!=parent||c.format.bytes!=632||c.format.count!=1||c.format.pending!=0||c.format_default.parent!=parent||c.format_default.phase!=3||c.format_url.phase!=1||c.reqopt_payload.dictionaries[0].state!=3||f.avio==0{return Err(err("Actual owned open preflight"));}Ok(())},
  1=>{n::advance(l,3)?;p::call(l,2,1,0,reference(l,0))?;Ok(())},
  2=>{n::advance(l,4)?;let residual=crate::reqopt_format::apply(l,parent,0,reference(l,1))?;p::call(l,4,2,0,residual)?;Ok(())},
  3=>{n::advance(l,7)?;crate::reqopt_format::apply(l,parent,private,reference(l,2))?;n::advance(l,8)?;Ok(())},
  4=>{l.0.lock().map_err(|_|err("Header return mutex"))?.reqopt_open.header=1;free(l,0)},
  5=>{let first=free(l,1);let second=free(l,2);first.and(second)},
  _=>Err(err("Owned stage ordinal")),
 }
}
pub unsafe extern "C" fn step(raw:*mut c_void,cap:*const Cap,stage:u32,parent:usize,private:usize,frame:usize,out:*mut StepReply)->u32{
 if raw.is_null()||cap.is_null()||out.is_null()||stage>5{return POISONED;}let cap=unsafe{*cap};if cap.ledger!=raw{return POISONED;}
 let admitted=std::cell::Cell::new(false);
 let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||->Result<(),Fault>{
  let l=unsafe{&*raw.cast::<Ledger>()};let mut facts=[0;8];
  if unsafe{kpx_util_open_stats_v1(l.2.ptr(),&cap,stage,frame,facts.as_mut_ptr(),8)}!=0||facts[2]!=parent as u64||facts[3]!=frame as u64||facts[4]!=stage as u64||facts[5..8]!=[2,1,a::current_thread()as u64]{return Err(err("Original native open frame lease"));}
  {let mut c=l.0.lock().map_err(|_|err("Open callback mutex"))?;let f=c.reqopt_open;
   if !n::positive(l,&c,&cap)||c.reqopt.thread!=a::current_thread()||f.phase!=2||f.running!=0||f.parent!=parent||f.generation!=c.generation||f.serial!=facts[1]||f.credits==0||stage!=5&&stage!=f.next||stage==5&&f.next>5||f.frame!=0&&f.frame!=frame{return Err(err("Original owned stage source"));}
   c.reqopt_open.credits-=1;c.reqopt_open.next=stage+1;c.reqopt_open.seen|=1<<stage;c.reqopt_open.frame=frame;c.reqopt_open.running=1;
   admitted.set(true);
  }
  #[cfg(test)]HOOK.with(|h|{let f=h.borrow_mut().take();if let Some(f)=f{f(l,stage);}});
  #[cfg(test)]if FAIL_STAGE.with(|v|v.get()==stage+1){return Err(Fault::new(LIMIT,"Owned stage test refusal"));}
  let result=perform(l,stage,parent,private);
  #[cfg(test)]AFTER.with(|h|{let f=h.borrow_mut().take();if let Some(f)=f{f(l,stage);}});
  result
 }));
 let l=unsafe{&*raw.cast::<Ledger>()};let fault=match result{Ok(Ok(()))=>None,Ok(Err(e))=>Some(e),Err(_)=>Some(err("Owned stage callback panic"))};
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
 // Only an admitted original callback can record completion/failure.
 if admitted.get()&&c.reqopt_open.running==1&&c.reqopt_open.frame==frame&&c.reqopt_open.serial!=0{
  c.reqopt_open.running=0;if let Some(e)=fault{if stage==5{c.reqopt_open.retirement.get_or_insert(e);}else{c.reqopt_open.primary.get_or_insert(e);}}
 }
 let status=fault.map_or(0,|e|e.status);let flags=u32::from(c.reqopt_payload.dictionaries[0].state==7);
 unsafe{*out=StepReply{size:24,version:1,status,native_code:fault.map_or(0,|e|e.native),flags,reserved:0};}
 status
}
pub unsafe fn open(o:Owner,ps:&mut *mut ffmpeg_sys_next::AVFormatContext,fmt:*const ffmpeg_sys_next::AVInputFormat)->Result<(i32,u32),Fault>{
 let l=o.ledger;let parent=*ps as usize;
 let input=crate::format_url::issue(o,parent)?;
 let result=(||->Result<(i32,u32),Fault>{
  w::charge(l,w::EXTERNAL)?;
  {let mut c=l.0.lock().map_err(|_|err("Open stage reserve mutex"))?;if c.reqopt_open.phase!=0||c.reqopt.control.exhausted!=0{return Err(err("Open stage reserve authority"));}c.reqopt.control.debit(w::STAGE)?;
   // The complete finite stage loan is charged before foreign entry.
   for _ in 1..8{c.reqopt.control.debit(w::STAGE)?;}
   c.reqopt_open=Family{parent,avio:unsafe{(**ps).pb as usize},generation:o.generation,phase:1,credits:8,..Family::ZERO};}
  let s=n::snapshot_record(l);let mut ticket:Ticket=unsafe{std::mem::zeroed()};
  let mut out:OpenResult=unsafe{std::mem::zeroed()};let mut caller=reference(l,0);
  #[cfg(test)]crate::reqopt_format::BEFORE_OPEN_CREDIT.with(|h|{let f=h.borrow_mut().take();if let Some(f)=f{f(l);}});
  let code={let _paid=w::OpenCallbacks::begin(l)?;unsafe{crate::reqopt_format::open(l,&s,step,&input,(ps as*mut*mut ffmpeg_sys_next::AVFormatContext).cast(),fmt.cast(),&mut caller,&mut ticket,&mut out)}};
  // Cancel is original pending cleanup only; a returned frame is already closed.
  let cancel=if ticket.size==136{unsafe{kpx_util_open_cancel_v1(l.2.ptr(),&ticket)}}else if l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt_open.phase==1{0}else{2};
  {let mut c=l.0.lock().map_err(|_|err("Open return mutex"))?;c.reqopt_open.entered=out.entered;c.reqopt_open.native_code=out.outcome.native_code;c.reqopt_open.consumed=out.format_consumed;if cancel==0{c.reqopt_open.phase=3;}else{c.reqopt_open.retirement.get_or_insert(err("Native open frame return uncertain"));}}
  let completed=if out.entered==0{crate::format_url::returned_unentered(o,input,*ps as usize)}else{crate::format_url::returned_operation(o,input,out.outcome.native_code,*ps as usize)};
  let(empty,primary)=read(l,|c|(c.reqopt_payload.dictionaries[0].state==7,c.reqopt_open.primary));
  let expected_kind=if code!=0{if primary.is_some_and(|e|e.native<0){1}else if code==LIMIT{2}else if code==UNSUPPORTED{4}else{3}}else if out.outcome.native_code<0{1}else{0};
  if out.size!=80||out.version!=1||![0,1,3].contains(&out.entered)||out.outcome.size!=48||out.outcome.version!=1||out.outcome.status!=code||out.outcome.primary_kind!=expected_kind||out.outcome.message!=0||out.outcome.causal_serial!=0||out.outcome.sequence!=0||out.outcome.reserved!=0||out.entered==0&&out.outcome.native_code!=0||out.entered!=0&&code!=0&&out.outcome.native_code>=0||out.format_consumed!=u32::from(*ps as usize!=parent)||(out.returned.dictionary_serial,out.returned.slot,out.returned.role)!=(if empty{0}else{1},0,0){return Err(err("Native owned open result"));}
  if out.outcome.retirement_status!=0{l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt_open.retirement.get_or_insert(err("Native open retirement"));}
  if let Some(e)=read(l,|c|c.reqopt_open.primary){return Err(e);}completed?;
  if code!=0{return Err(Fault::new(code,"Native owned open rejected"));}
  // The actual failed native operation precedes later cleanup. Its C propagation
  // must reach decode::native while retirement remains an independent debt.
  if out.outcome.native_code<0{return Ok((out.outcome.native_code,out.entered));}
  if let Some(e)=read(l,|c|c.reqopt_open.retirement){return Err(e);}
  Ok((out.outcome.native_code,out.entered))
 })();
 // Authorization failure has no native result and cannot fabricate URL success.
 if read(l,|c|c.format_url.phase)==1&&!read(l,|c|c.format_url.work_done){let _=crate::format_url::returned_unentered(o,input,*ps as usize);}
 if read(l,|c|c.reqopt_open.phase)==1{l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt_open.phase=3;}
 let cleanup=p::cleanup(l);if let Err(e)=cleanup{l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt_open.retirement.get_or_insert(e);}
 result
}
#[cfg(test)]std::thread_local!{pub static FAIL_STAGE:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static HOOK:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger,u32)>>>=const{std::cell::RefCell::new(None)};pub static AFTER:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger,u32)>>>=const{std::cell::RefCell::new(None)};}
