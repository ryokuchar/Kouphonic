// GPL-3.0-only. Accepted real-DLL bridge, coupled to the original source meter.
#![allow(dead_code)]
use crate::{backing::{Counts,Ledger},decode::Fault,reqopt_authority as a};
use a::wire::{Cap,Event,Outcome,PageAnchor,Work};
use std::{cell::UnsafeCell,ffi::c_void,mem::size_of};
pub const OK:u32=0;pub const LIMIT:u32=1;pub const POISONED:u32=2;pub const CALLBACK:u32=3;
pub const NONE:u32=0;pub const EMPTY:u32=1;pub const ALLOCATED:u32=2;pub const LIVE:u32=3;pub const DEAD:u32=4;pub const PENDING:u32=6;pub const RETIRED:u32=7;
#[repr(C)]#[derive(Clone,Copy)]pub struct Snapshot{pub size:u32,pub version:u32,pub phase:u32,pub block:u32,pub cap:Cap,pub page:PageAnchor,pub work:Work,pub revision:u64,pub borrow_serial:u64,pub remaining_ops:u64,pub remaining_bytes:u64,pub borrow_active:u32,pub pinned:u32,pub retirement_fault:u32,pub reserved:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct Request{pub size:u32,pub version:u32,pub action:u32,pub flags:u32,pub revision:u64,pub borrow_serial:u64,pub debit_ops:u64,pub debit_bytes:u64,pub expected_page:PageAnchor,pub block:u32,pub reserved:u32}
#[repr(C)]pub struct Bridge{pub context:*mut c_void,pub snapshot:Option<unsafe extern "C" fn(*mut c_void,*const Cap,*const Request,*mut Snapshot)->u32>}
#[repr(C)]#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Report{pub size:u32,pub version:u32,pub status:u32,pub end_status:u32,pub owner_serial:u64,pub scope_serial:u64,pub caller_frame:u64,pub utility_frame:u64,pub borrow_serial:u64,pub remaining_ops:u64,pub remaining_bytes:u64,pub found:u32,pub leaf_calls:u32,pub ticket_valid:u32,pub reserved:u32}
#[repr(C)]struct Stats{values:[u64;4],flags:[u32;4]}
#[link(name="avutil")]unsafe extern "C"{
 pub fn av_max_alloc(n:usize);
 pub fn kpx_util_layout_v1(out:*mut u64,n:u32)->u32;
 pub fn kpx_util_init_v1(o:*mut c_void,n:u64,s:*const Snapshot,b:Bridge)->u32;
 pub fn kpx_util_bootstrap_v1(o:*mut c_void,s:*const Snapshot,out:*mut Outcome)->u32;
 pub fn kpx_util_finish_v1(o:*mut c_void,s:*const Snapshot,out:*mut Outcome)->u32;
 pub fn kpx_util_advance_v1(o:*mut c_void,s:*const Snapshot,next:u32,out:*mut Snapshot)->u32;
 pub fn kpx_util_retire_v1(o:*mut c_void,c:*const Cap)->u32;
 fn kpx_util_callback_stats_v1(o:*mut c_void,c:*const Cap,s:*mut Stats)->u32;
}
#[link(name="avformat")]unsafe extern "C"{pub fn kpx_format_probe_v1(o:*mut c_void,s:*const Snapshot,q:usize,r:*mut Report)->u32;}
// Opaque native bytes never enter Copy Counts, are never read/copied by Rust,
// and are mutated only under source serial ownership/native lease protection.
#[repr(C,align(8))]pub struct Storage(UnsafeCell<[u64;183]>);
unsafe impl Sync for Storage{}
impl Storage{pub const fn new()->Self{Self(UnsafeCell::new([0;183]))}pub fn ptr(&self)->*mut c_void{self.0.get().cast()}pub unsafe fn reset(&self){unsafe{self.0.get().write([0;183]);}}}
// Only fully initialized own records with valid all-zero values and no padding.
unsafe trait NativeRecord{}
unsafe impl NativeRecord for Snapshot{} unsafe impl NativeRecord for Request{} unsafe impl NativeRecord for Report{} unsafe impl NativeRecord for Stats{} unsafe impl NativeRecord for Cap{} unsafe impl NativeRecord for Outcome{} unsafe impl NativeRecord for PageAnchor{}
const fn zero<T:NativeRecord>()->T{unsafe{std::mem::zeroed()}}
#[derive(Clone,Copy)]pub struct Host{pub current:Snapshot,pub before:PageAnchor,pub initialized:u32,pub native_closed:u32,pub page_Rc:u32,pub reserved:u32,pub report:Report}
// Only own immutable identity/page records are copied. Raw ledger/function
// pointers are identities, never dereferenced by a copied Host or another thread.
unsafe impl Send for Host{}
impl Host{pub const ZERO:Self=Self{current:zero(),before:zero(),initialized:0,native_closed:0,page_Rc:0,reserved:0,report:zero()};pub fn retired(self)->bool{self.initialized==0||self.native_closed==1&&self.current.page.root.request==0&&self.current.borrow_active==0&&self.current.pinned==0&&self.page_Rc==0}}
impl Default for Host{fn default()->Self{Self::ZERO}}
fn equal<T:NativeRecord>(x:&T,y:&T)->bool{unsafe{std::slice::from_raw_parts(x as*const T as*const u8,size_of::<T>())==std::slice::from_raw_parts(y as*const T as*const u8,size_of::<T>())}}
// Snapshot336 and PageAnchor104 have no padding; all fields are initialized.
impl PartialEq for Host{fn eq(&self,o:&Self)->bool{equal(&self.current,&o.current)&&equal(&self.before,&o.before)&&(self.initialized,self.native_closed,self.page_Rc,self.reserved,self.report)==(o.initialized,o.native_closed,o.page_Rc,o.reserved,o.report)}}impl Eq for Host{}
impl std::fmt::Debug for Host{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.debug_struct("NativeHost").field("phase",&self.current.phase).field("request",&self.current.page.root.request).field("borrow",&self.current.borrow_active).field("pinned",&self.current.pinned).field("page_Rc",&self.page_Rc).field("closed",&self.native_closed).finish()}}
fn err(s:&'static str)->Fault{Fault::new(kouphonic_ffmpeg_abi::POISONED,s)}
fn field_match(c:&Counts)->bool{let f=c.reqopt;let s=c.reqopt_native.current;(f.borrow_serial,f.borrow_live,f.remaining_ops,f.remaining_bytes,f.actual_ops,f.actual_bytes,f.cleanup_steps)==(s.borrow_serial,s.borrow_active,s.remaining_ops,s.remaining_bytes,s.work.actual_ops,s.work.actual_bytes,s.work.cleanup_steps)&&s.block==f.block&&s.work.epoch==f.key.epoch&&s.cap.constructor_serial==f.positive_serial}
pub(crate) fn positive(l:&Ledger,c:&Counts,p:&Cap)->bool{a::base_matches(l,c.generation,c.reqopt,p)&&p.constructor_serial!=0&&p.constructor_serial==c.reqopt.positive_serial&&c.reqopt_native.initialized==1&&c.reqopt_native.native_closed==0&&equal(p,&c.reqopt_native.current.cap)&&field_match(c)}
pub(crate) fn publish(c:&mut Counts,s:Snapshot){c.reqopt.borrow_serial=s.borrow_serial;c.reqopt.borrow_live=s.borrow_active;c.reqopt.remaining_ops=s.remaining_ops;c.reqopt.remaining_bytes=s.remaining_bytes;c.reqopt.actual_ops=s.work.actual_ops;c.reqopt.actual_bytes=s.work.actual_bytes;c.reqopt.cleanup_steps=s.work.cleanup_steps;c.reqopt_native.current=s;c.reqopt_native.page_Rc=u32::from(s.page.root.request!=0);}
pub fn initialize(l:&Ledger,cap:Cap)->Result<(),Fault>{
 crate::reqopt_work::charge(l,crate::reqopt_work::EXTERNAL)?;
 crate::reqopt_api::sizing()?;
 if !crate::reqopt_format::layout(){return Err(err("Format API geometry mismatch"));}
 if !crate::reqopt_cap::layout(){return Err(err("Owned API/guard geometry mismatch"));}
 let mut sizes=[0u64;16];if unsafe{kpx_util_layout_v1(sizes.as_mut_ptr(),16)}!=0||sizes!=[1,16,1464,8,120,144,88,64,1880,336,160,8,16,8,1016,120]||size_of::<Snapshot>()!=336||size_of::<Request>()!=160{return Err(err("Native source geometry mismatch"));}
 let s={let mut c=l.0.lock().map_err(|_|err("Native source mutex"))?;let f=c.reqopt;if !a::base_matches(l,c.generation,f,&cap)||cap.constructor_serial!=f.positive_serial||cap.constructor_serial==0||f.work!=a::ACTIVE||f.borrow_live!=0||c.reqopt_native.initialized!=0{return Err(err("Native source initial authority"));}
  let mut s:Snapshot=zero();s.size=336;s.version=1;s.block=f.block;s.cap=cap;s.borrow_serial=f.borrow_serial;s.remaining_ops=f.remaining_ops;s.remaining_bytes=f.remaining_bytes;s.work.epoch=f.key.epoch;s.work.spent_ops=f.prepaid_ops;s.work.spent_bytes=f.prepaid_bytes;s.work.actual_ops=f.actual_ops;s.work.actual_bytes=f.actual_bytes;s.work.prepaid_ops=f.prepaid_ops;s.work.prepaid_bytes=f.prepaid_bytes;s.work.cleanup_steps=f.cleanup_steps;s.work.state=1;s.work.constructors=f.constructors;c.reqopt_native.current=s;c.reqopt_native.initialized=1;s};
 let status=unsafe{kpx_util_init_v1(l.2.ptr(),1464,&s,Bridge{context:cap.ledger,snapshot:Some(snapshot)})};if status!=OK{return Err(err("Native source owner initialization"));}Ok(())
}
pub fn snapshot_record(l:&Ledger)->Snapshot{l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt_native.current}
pub fn bootstrap(l:&Ledger)->Result<(),Fault>{crate::reqopt_work::charge(l,crate::reqopt_work::EXTERNAL)?;
 #[cfg(test)]BEFORE_BOOTSTRAP.with(|h|{if let Some(f)=h.borrow_mut().take(){f(l);}});
 let _callbacks=crate::reqopt_work::Callbacks::begin(l,4,3)?;let s=snapshot_record(l);let mut out:Outcome=zero();#[cfg(test)]if PAGE_NULL.with(|v|v.get()){unsafe{av_max_alloc(1)}}let status=unsafe{crate::reqopt_cap::page(l,&s,5,&mut out)};#[cfg(test)]if PAGE_NULL.with(|v|v.get()){unsafe{av_max_alloc(8*1024*1024)}}if status!=0||out.status!=0||out.native_code<0{return Err(Fault{status:if out.native_code<0||status==LIMIT||out.status==LIMIT{kouphonic_ffmpeg_abi::LIMIT}else{kouphonic_ffmpeg_abi::POISONED},cause:0,native:out.native_code,message:"Source page bootstrap"});}Ok(())}
pub fn probe(l:&Ledger)->Result<Report,Fault>{crate::reqopt_work::charge(l,crate::reqopt_work::EXTERNAL)?;let _callbacks=crate::reqopt_work::Callbacks::begin(l,1,0)?;let s=snapshot_record(l);let mut r:Report=zero();let code=unsafe{kpx_format_probe_v1(l.2.ptr(),&s,s.page.root.pointer,&mut r)};l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt_native.report=r;if code!=0||r.end_status!=0{return Err(Fault::new(if code==LIMIT{kouphonic_ffmpeg_abi::LIMIT}else{kouphonic_ffmpeg_abi::POISONED},"Source native borrowed frame"));}Ok(r)}
pub fn finish(l:&Ledger)->Result<(),Fault>{
 if !l.0.lock().map_err(|_|err("Owned page retirement mutex"))?.reqopt_payload.retired(){return Err(err("Owned payload debt blocks page retirement"));}
 let s=snapshot_record(l);let host=l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt_native;if host.retired(){return Ok(());}
 if s.page.root.request!=0&&!matches!(s.phase,LIVE|ALLOCATED){return Err(err("Source native page debt retained"));}
 crate::reqopt_work::charge(l,crate::reqopt_work::CLEANUP)?;
 if matches!(s.phase,LIVE|ALLOCATED){let mut out:Outcome=zero();let code=unsafe{crate::reqopt_cap::page(l,&s,6,&mut out)};if code!=0||out.status!=0{return Err(err("Source native page retirement retained"));}}
 let s=snapshot_record(l);if s.page.root.request!=0||s.borrow_active!=0||s.pinned!=0{return Err(err("Source native page debt retained"));}
 #[cfg(test)]BEFORE_RETIRE.with(|h|{if let Some(f)=h.borrow_mut().take(){f(l);}});
 if unsafe{kpx_util_retire_v1(l.2.ptr(),&s.cap)}!=OK{return Err(err("Original native owner not retired"));}l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt_native.native_closed=1;Ok(())
}
pub(crate) unsafe extern "C" fn snapshot(raw:*mut c_void,cap:*const Cap,q:*const Request,out:*mut Snapshot)->u32{
 if raw.is_null()||cap.is_null()||q.is_null()||out.is_null(){return POISONED;}let p=unsafe{*cap};let q=unsafe{*q};if p.ledger!=raw{return POISONED;}
 let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{let l=unsafe{&*raw.cast::<Ledger>()};if !active_native(l,&p){return Err(POISONED);}let reply={let Ok(mut c)=l.0.lock()else{return Err(POISONED)};
  if !positive(l,&c,&p)||c.reqopt.thread!=a::current_thread()||q.size!=160||q.version!=1||(q.action!=4&&q.flags>1)||q.reserved!=0{return Err(POISONED);}
  let mut s=c.reqopt_native.current;if q.block!=s.block||q.revision!=s.revision||q.borrow_serial!=s.borrow_serial{return Err(POISONED);}
  #[cfg(test)]{
   DRAIN_SNAPSHOT_ACTION.with(|v|{if v.get()!=0&&v.get()==q.action{v.set(0);test_drain(&mut c,crate::reqopt_work::SNAPSHOT);}});
   DRAIN_SNAPSHOT_PHASE.with(|v|{if v.get()!=0&&q.action==2&&v.get()==s.phase{v.set(0);test_drain(&mut c,crate::reqopt_work::SNAPSHOT);}});
  }
  if q.action==9&&(!equal(&q.expected_page,&s.page)||!crate::reqopt_format::binding(&c,&q)){unsafe{*out=s;}return Err(POISONED);}
  let open_serial=if q.action==10{let v=unsafe{crate::reqopt_format::open_proof(l,&c,q.debit_ops as usize,q.debit_bytes as usize)};if v.is_none(){unsafe{*out=s;}return Err(POISONED);}v}else{None};
  if q.action==10{crate::reqopt_work::open_callback(&mut c)?;}else{crate::reqopt_work::callback(&mut c,if q.flags==1&&!matches!(q.action,4|9)||q.action==3||q.action==2&&matches!(s.phase,DEAD|PENDING|RETIRED){crate::reqopt_work::CLEANUP}else{crate::reqopt_work::SNAPSHOT})?;}

  match q.action{
   1=>{if s.borrow_active!=0||!equal(&q.expected_page,&s.page){return Err(POISONED);}if q.flags==1{if q.debit_ops!=0||q.debit_bytes!=0||s.work.cleanup_steps<8{return Err(POISONED);}s.work.cleanup_steps-=8;}else{if c.faulted||s.pinned!=0||q.debit_ops!=8||q.debit_bytes!=16384{return Err(POISONED);}if !debit(&mut s,8,16384){return Err(LIMIT);}}
    s.borrow_serial=s.borrow_serial.checked_add(1).ok_or(POISONED)?;s.revision=s.revision.checked_add(1).ok_or(POISONED)?;s.borrow_active=1;
   },
   2=>{if q.flags!=0||q.debit_ops!=0||q.debit_bytes!=0||s.borrow_active!=1||!equal(&q.expected_page,&c.reqopt_native.before){return Err(POISONED);}},
   3=>{if q.flags!=1||q.debit_ops!=0||q.debit_bytes!=0||s.borrow_active!=1||!equal(&q.expected_page,&s.page){return Err(POISONED);}s.revision=s.revision.checked_add(1).ok_or(POISONED)?;s.borrow_active=0;},
   10=>{if q.flags!=0||s.borrow_active!=0||!equal(&q.expected_page,&s.page){return Err(POISONED);}c.reqopt_open.serial=open_serial.ok_or(POISONED)?;c.reqopt_open.phase=2;},
   9=>{let(ops,bytes)=match s.block{4=>(296,5504),7=>(96,2304),_=>return Err(POISONED)};if s.borrow_active!=0||!debit(&mut s,ops,bytes){return Err(LIMIT);}s.revision=s.revision.checked_add(1).ok_or(POISONED)?;},
   7=>{let (ops,bytes)=match s.block{4=>(296,5504),7=>(96,2304),_=>return Err(POISONED)};if q.flags!=0||s.borrow_active!=0||!equal(&q.expected_page,&s.page)||(q.debit_ops,q.debit_bytes)!=(ops,bytes){return Err(POISONED);}if !debit(&mut s,ops,bytes){return Err(LIMIT);}s.revision=s.revision.checked_add(1).ok_or(POISONED)?;},
   6=>{if q.flags!=0||s.borrow_active!=0||!equal(&q.expected_page,&s.page)||!crate::reqopt_open_native::proof(&c,q.debit_ops,q.debit_bytes){return Err(POISONED);}},
   5=>{if q.flags>1||q.debit_ops!=0||q.debit_bytes!=crate::reqopt_payload::callback_address()||s.borrow_active!=0||!equal(&q.expected_page,&s.page)||c.reqopt_payload.enabled!=1{return Err(POISONED);}},
   4=>{let next=q.flags;
    if c.faulted||c.reqopt.work!=a::ACTIVE||c.reqopt.positive_active!=1||s.phase!=LIVE||s.borrow_active!=0||s.pinned!=0||s.block<1||s.block>=8||next!=s.block+1||q.debit_ops!=0||q.debit_bytes!=0||!equal(&q.expected_page,&s.page)||c.reqopt.completed!=(1<<(s.block-1))-1{return Err(POISONED);}
    let (ops,bytes)=block_cap(next).ok_or(POISONED)?;s.revision=s.revision.checked_add(1).ok_or(POISONED)?;
    c.reqopt.completed=(1<<s.block)-1;c.reqopt.block=next;s.block=next;s.remaining_ops=ops;s.remaining_bytes=bytes;
   },
   _=>return Err(POISONED),
  }publish(&mut c,s);s};
  #[cfg(test)] test_hold(q.action);
  #[cfg(test)]if q.action==4{ADVANCE_HOOK.with(|h|{if let Some(f)=h.borrow_mut().take(){f(l);}});}
  let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !positive(l,&c,&p)||!equal(&c.reqopt_native.current,&reply){return Err(POISONED);}
  #[cfg(test)]if injected(100+q.action){c.reqopt_native.current.pinned=1;c.reqopt_native.current.retirement_fault=CALLBACK;unsafe{*out=c.reqopt_native.current;}return Err(CALLBACK);}
  unsafe{*out=reply;}
  #[cfg(test)]if matches!(q.action,7|9)&&crate::reqopt_api::COST_REPLY_FAULT.with(|v|v.get()){unsafe{(*out).remaining_bytes+=1;}}
  #[cfg(test)]if q.action==4{CORRUPT_ADVANCE.with(|v|{if v.get()!=0{unsafe{let o=&mut*out;match v.get(){1=>o.remaining_ops+=1,2=>o.work.actual_bytes=0,3=>o.page.root.request=0,4=>o.cap.constructor_serial=1,5=>o.borrow_serial+=1,6=>o.revision+=1,7=>o.work.cleanup_steps+=1,_=>o.block-=1}}}});}
  Ok(OK)
 }));match result{Ok(Ok(v))=>v,Ok(Err(v))=>v,Err(_)=>CALLBACK}
}
pub(crate) fn debit(s:&mut Snapshot,ops:u64,bytes:u64)->bool{let Some(left_ops)=s.work.prepaid_ops.checked_sub(s.work.actual_ops)else{return false};let Some(left_bytes)=s.work.prepaid_bytes.checked_sub(s.work.actual_bytes)else{return false};if ops>s.remaining_ops||bytes>s.remaining_bytes||ops>left_ops||bytes>left_bytes{return false;}s.remaining_ops-=ops;s.remaining_bytes-=bytes;s.work.actual_ops+=ops;s.work.actual_bytes+=bytes;true}
pub(crate) fn active_native(l:&Ledger,p:&Cap)->bool{let mut stats:Stats=zero();unsafe{kpx_util_callback_stats_v1(l.2.ptr(),p,&mut stats)==OK}}
// Called by the unified source event callback while its ledger lock is held.
pub(crate) fn page_event(l:&Ledger,c:&mut Counts,p:&Cap,e:&Event)->u32{
 if !positive(l,c,p)||!active_native(l,p)||c.reqopt.thread!=a::current_thread()||e.size!=96||e.version!=1||e.row!=12||e.kind!=1||e.slot!=0||e.role!=0||e.request!=4096||e.operations!=0||e.byte_visits!=0||e.dictionary_serial!=0||e.entry_serial!=0{return POISONED;}
 #[cfg(test)]DRAIN_PAGE_ACTION.with(|v|{if v.get()!=0&&v.get()==e.action{v.set(0);test_drain(c,crate::reqopt_work::PAGE);}});
 if let Err(code)=crate::reqopt_work::callback(c,if e.action>=13{crate::reqopt_work::CLEANUP}else{crate::reqopt_work::PAGE}){return code;}
 if e.action==14&&!c.reqopt_payload.retired(){return POISONED;}
 let mut s=c.reqopt_native.current;let before=s.page;let serial=before.root.allocation_serial;
 if s.borrow_active!=1||s.revision.checked_add(1)!=Some(e.sequence){return POISONED;}
 let valid=match e.action{1=>s.phase==NONE&&e.pointer==0&&e.allocation_serial==0&&e.flags==0,2=>s.phase==EMPTY&&e.pointer!=0&&e.allocation_serial==serial&&e.flags==0,3=>s.phase==ALLOCATED&&e.pointer==before.root.pointer&&e.allocation_serial==serial&&e.flags==0,13=>s.phase==EMPTY&&e.pointer==0&&e.allocation_serial==serial&&e.flags==1,14=>matches!(s.phase,ALLOCATED|LIVE)&&e.pointer==before.root.pointer&&e.allocation_serial==serial&&e.flags==0,_=>false};if !valid{return POISONED;}
 let refusal=injected(e.action);let mut code=OK;s.revision=e.sequence;if matches!(e.action,1..=3)&&!debit(&mut s,8,8192){code=LIMIT;}
 match e.action{
  1=>{if refusal{code=LIMIT;}if code==OK{s.phase=EMPTY;s.page=zero();s.page.root.allocation_serial=serial+1;s.page.page_serial=1;s.page.root.request=4096;s.page.root.constructor_serial=p.constructor_serial;s.page.root.state=EMPTY;s.page.root.kind=1;s.page.state=EMPTY;s.page.registry_attached=1;}},
  2=>{s.phase=ALLOCATED;s.page.root.pointer=e.pointer;s.page.root.state=ALLOCATED;s.page.state=ALLOCATED;},
  3=>{if code==OK&&!refusal{s.phase=LIVE;s.page.root.state=LIVE;s.page.state=LIVE;}},
  13=>{if s.work.cleanup_steps<8{return POISONED;}s.work.cleanup_steps-=8;s.phase=PENDING;s.page.state=PENDING;s.page.root.state=PENDING;if !refusal{s.phase=RETIRED;s.page.state=RETIRED;s.page.root.state=0;s.page.root.request=0;s.page.registry_attached=0;}},
  14=>{let origin=if before.root.state==ALLOCATED{256}else{512};s.page.root.physical_dead=1;s.phase=DEAD;s.page.state=DEAD;s.page.root.state=DEAD|origin;if !refusal{s.phase=RETIRED;s.page.state=RETIRED;s.page.root.state=0;s.page.root.pointer=0;s.page.root.request=0;s.page.registry_attached=0;}},
  _=>return POISONED,
 }
 if refusal&&e.action!=1{code=CALLBACK;s.pinned=1;s.retirement_fault=CALLBACK;}c.reqopt_native.before=before;publish(c,s);code
}
#[cfg(not(test))]fn injected(_:u32)->bool{false}
#[cfg(test)]std::thread_local!{pub static PAGE_NULL:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static INJECT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static HOLD:std::cell::RefCell<Option<(std::sync::mpsc::Sender<()>,std::sync::mpsc::Receiver<()>)>>=const{std::cell::RefCell::new(None)};pub static BEFORE_LATE:std::cell::RefCell<Option<Box<dyn FnOnce(&'static Ledger)>>> = const{std::cell::RefCell::new(None)};}
#[cfg(test)]fn injected(action:u32)->bool{INJECT.with(|v|v.get()==action)}
#[cfg(test)]fn test_hold(action:u32){if action==1{HOLD.with(|h|{if let Some((tx,rx))=h.borrow_mut().take(){let _=tx.send(());let _=rx.recv_timeout(std::time::Duration::from_secs(5));}});}}

// Adjacent block allowance comes from the original one-time prepayment.
fn block_cap(n:u32)->Option<(u64,u64)>{[(160,81920),(272,139264),(272,139264),(592,25344),(256,131072),(128,65536),(448,70656),(192,98304)].get(n.checked_sub(1)? as usize).copied()}
pub fn advance(l:&Ledger,next:u32)->Result<(),Fault>{
 // Authenticate local eligibility before reserving/calling foreign code.
 {let c=l.0.lock().map_err(|_|err("Advance source mutex"))?;let f=c.reqopt;let s=c.reqopt_native.current;
  if !positive(l,&c,&s.cap)||f.thread!=a::current_thread()||f.work!=a::ACTIVE||s.borrow_active!=0||s.phase!=LIVE||s.block>=8||next!=s.block+1||f.completed!=(1<<(s.block-1))-1{return Err(err("Advance source authority"));}}
 crate::reqopt_work::charge(l,crate::reqopt_work::EXTERNAL)?;
 let _callbacks=crate::reqopt_work::Callbacks::begin(l,1,0)?;
 let s=snapshot_record(l);let mut out:Snapshot=zero();let code=unsafe{kpx_util_advance_v1(l.2.ptr(),&s,next,&mut out)};
 if code!=OK{return Err(Fault::new(if code==LIMIT{kouphonic_ffmpeg_abi::LIMIT}else{kouphonic_ffmpeg_abi::POISONED},"Native block advance refused"));}
 let current=snapshot_record(l);if !equal(&out,&current){return Err(err("Native advance return mismatch"));}Ok(())
}
#[cfg(test)]std::thread_local!{pub static CORRUPT_ADVANCE:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static ADVANCE_HOOK:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger)>>>=const{std::cell::RefCell::new(None)};}

#[cfg(test)]std::thread_local!{
 pub static BEFORE_BOOTSTRAP:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger)>>>=const{std::cell::RefCell::new(None)};
 pub static BEFORE_RETIRE:std::cell::RefCell<Option<Box<dyn FnOnce(&Ledger)>>>=const{std::cell::RefCell::new(None)};
 pub static DRAIN_PAGE_ACTION:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static DRAIN_SNAPSHOT_ACTION:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static DRAIN_SNAPSHOT_PHASE:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
}
#[cfg(test)]fn test_drain(c:&mut Counts,kind:usize){
 while c.reqopt.control.used[kind]<crate::reqopt_work::CALLS[kind]{c.reqopt.control.debit(kind).unwrap();}
 assert_eq!(c.reqopt.control.debit(kind).unwrap_err().status,kouphonic_ffmpeg_abi::LIMIT);
}
#[cfg(test)]#[link(name="avutil")]unsafe extern "C"{
 fn kpx_util_readback_v1(o:*mut c_void,c:*const Cap,s:*mut Snapshot,stats:*mut Stats)->u32;
}
#[cfg(test)]pub fn test_native_stats(l:&Ledger)->(u32,[u64;4],[u32;4]){
 let s=snapshot_record(l);let mut out:Snapshot=zero();let mut stats:Stats=zero();
 let code=unsafe{kpx_util_readback_v1(l.2.ptr(),&s.cap,&mut out,&mut stats)};
 (code,stats.values,stats.flags)
}
