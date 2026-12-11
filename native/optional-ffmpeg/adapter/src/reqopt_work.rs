// GPL-3.0-only. Finite control-work envelopes, separate from payload Work.
#![allow(dead_code)]
use crate::{backing::{Counts,Ledger},decode::Fault,reqopt_authority as a};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::{marker::PhantomData,rc::Rc};
pub const GUARD:usize=0;pub const EXTERNAL:usize=1;pub const SNAPSHOT:usize=2;
pub const PAGE:usize=3;pub const TERMINAL:usize=4;pub const CLEANUP:usize=5;
pub const OWNED:usize=6;pub const STAGE:usize=7;
pub const CALLS:[u64;8]=[32,24,64,8,8,64,64,8];
pub const MAX_COUNTS:u64=110592;
pub const OPS:u64=65536;
pub const BYTES:u64=16*MAX_COUNTS+65536;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Account {
 pub used:[u64;8],pub operations:u64,pub byte_visits:u64,pub reserved:u32,pub exhausted:u32,
 pub callback_serial:u64,pub callback_snapshot:u32,pub callback_page:u32,
 pub callback_live:u32,pub callback_owned:u32,
 pub open_serial:u64,pub open_live:u32,pub open_left:u32,
}
fn fault(message:&'static str)->Fault{Fault::new(POISONED,message)}
impl Account {
 pub const ZERO:Self=Self{used:[0;8],operations:0,byte_visits:0,reserved:0,exhausted:0,
  callback_serial:0,callback_snapshot:0,callback_page:0,callback_live:0,callback_owned:0,open_serial:0,open_live:0,open_left:0};
 pub fn reserve(&mut self)->Result<(),Fault>{
  if self.reserved!=0||*self!=Self::ZERO||std::mem::size_of::<Counts>()as u64>MAX_COUNTS{return Err(fault("Control-work prepayment/geometry"));}
  self.reserved=1;Ok(())
 }
 pub fn debit(&mut self,kind:usize)->Result<(),Fault>{
  if self.reserved!=1||kind>=8{return Err(fault("Control-work authority"));}
  if (kind!=CLEANUP&&self.exhausted!=0)||self.used[kind]>=CALLS[kind]{if kind!=CLEANUP{self.exhausted=1;}return Err(Fault::new(LIMIT,"Control-work exhausted"));}
  self.used[kind]+=1;self.operations+=OPS;self.byte_visits+=BYTES;Ok(())
 }
 fn prepare_callbacks(&mut self,snapshots:u32,pages:u32,owned:u32)->Result<u64,Fault>{
  if self.reserved!=1||self.callback_live!=0||self.callback_snapshot!=0||self.callback_page!=0||
   self.callback_owned!=0||!matches!((snapshots,pages,owned),(4,3,0)|(1,0,0)|(2,0,15)|(2,0,2)|(5,0,15)) {return Err(fault("Callback reservation authority"));}
  let serial=self.callback_serial.checked_add(1).ok_or(fault("Callback reservation serial exhausted"))?;
  // Both capacities are proved before either is spent. No foreign entry on LIMIT.
  if self.exhausted!=0||self.used[SNAPSHOT]>CALLS[SNAPSHOT]||self.used[PAGE]>CALLS[PAGE]||self.used[OWNED]>CALLS[OWNED]||
   u64::from(snapshots)>CALLS[SNAPSHOT]-self.used[SNAPSHOT]||u64::from(pages)>CALLS[PAGE]-self.used[PAGE]||u64::from(owned)>CALLS[OWNED]-self.used[OWNED] {
   self.exhausted=1;return Err(Fault::new(LIMIT,"Normal callback credits exhausted before native entry"));
  }
  let count=u64::from(snapshots)+u64::from(pages)+u64::from(owned);
  self.used[SNAPSHOT]+=u64::from(snapshots);self.used[PAGE]+=u64::from(pages);self.used[OWNED]+=u64::from(owned);
  self.operations+=count*OPS;self.byte_visits+=count*BYTES;
  self.callback_serial=serial;self.callback_snapshot=snapshots;self.callback_page=pages;self.callback_owned=owned;self.callback_live=1;
  Ok(serial)
 }
 fn callback(&mut self,kind:usize)->Result<(),Fault>{
  if kind==CLEANUP{return self.debit(CLEANUP);}
  if self.reserved!=1||self.callback_live!=1{return Err(fault("Unreserved normal callback"));}
  let remaining=match kind{SNAPSHOT=>&mut self.callback_snapshot,PAGE=>&mut self.callback_page,OWNED=>&mut self.callback_owned,_=>return Err(fault("Callback credit category"))};
  if *remaining==0{return Err(fault("Callback exceeded original paid credits"));}
  // Already debited before foreign entry. Later normal exhaustion cannot revoke
  // the original in-flight operation's paid right to report ownership facts.
  *remaining-=1;Ok(())
 }
}
pub fn charge(l:&Ledger,kind:usize)->Result<(),Fault>{let mut c=l.0.lock().map_err(|_|fault("Control-work mutex"))?;c.reqopt.control.debit(kind)}
// Caller already owns the source mutex; never recursively acquire it.
pub fn callback(c:&mut Counts,kind:usize)->Result<(),u32>{c.reqopt.control.callback(kind).map_err(|e|if e.status==LIMIT{1}else{2})}

// Non-Send/non-Sync local receipt. It remains on the original synchronous caller
// until the native invocation actually returns; it never owns an escaped frame.
pub struct Callbacks<'a>{ledger:&'a Ledger,key:a::Key,serial:u64,thread:u32,_local:PhantomData<Rc<()>>}
impl<'a>Callbacks<'a>{
 pub fn begin(l:&'a Ledger,snapshots:u32,pages:u32)->Result<Self,Fault>{Self::begin_inner(l,snapshots,pages,0)}
 pub fn global(l:&'a Ledger)->Result<Self,Fault>{Self::begin_inner(l,5,0,15)}
 pub fn owned(l:&'a Ledger,credits:u32)->Result<Self,Fault>{Self::begin_inner(l,2,0,credits)}
 fn begin_inner(l:&'a Ledger,snapshots:u32,pages:u32,owned:u32)->Result<Self,Fault>{
  let mut c=l.0.lock().map_err(|_|fault("Callback reservation mutex"))?;
  let f=c.reqopt;let thread=a::current_thread();
  if c.faulted||f.thread!=thread||f.key.ledger!=l as*const Ledger as usize||f.key.generation!=c.generation||
   f.work!=a::ACTIVE||f.positive_active!=1||f.positive_serial==0{return Err(fault("Original callback reservation source"));}
  let serial=c.reqopt.control.prepare_callbacks(snapshots,pages,owned)?;
  Ok(Self{ledger:l,key:f.key,serial,thread,_local:PhantomData})
 }
}
impl Drop for Callbacks<'_>{
 fn drop(&mut self){
  let(mut c,poisoned)=match self.ledger.0.lock(){Ok(c)=>(c,false),Err(e)=>(e.into_inner(),true)};
  let f=&mut c.reqopt;
  if poisoned||f.key!=self.key||f.thread!=self.thread||a::current_thread()!=self.thread||
   f.control.callback_live!=1||f.control.callback_serial!=self.serial {
   f.work=a::PINNED;f.accounting.get_or_insert(fault("Original callback reservation return uncertain"));return;
  }
  // Unused paid credits expire without any quota refund or prepayment reset.
  f.control.callback_snapshot=0;f.control.callback_page=0;f.control.callback_owned=0;f.control.callback_live=0;
 }
}

// One original authorization right, independent of the later normal bundles.
// Its holder spans the synchronous open, never an escaped parser/native frame.
pub struct OpenCallbacks<'a>{ledger:&'a Ledger,key:a::Key,serial:u64,thread:u32,_local:PhantomData<Rc<()>>}
impl<'a>OpenCallbacks<'a>{pub fn begin(l:&'a Ledger)->Result<Self,Fault>{
 let mut c=l.0.lock().map_err(|_|fault("Open authorization mutex"))?;let f=c.reqopt;let thread=a::current_thread();
 if c.faulted||f.thread!=thread||f.key.ledger!=l as*const Ledger as usize||f.key.generation!=c.generation||f.work!=a::ACTIVE||f.positive_active!=1||f.positive_serial==0||f.control.open_live!=0||f.control.open_left!=0||f.control.callback_live!=0{return Err(fault("Original open authorization source"));}
 let serial=f.control.open_serial.checked_add(1).ok_or(fault("Open authorization serial exhausted"))?;
 c.reqopt.control.debit(SNAPSHOT)?;c.reqopt.control.open_serial=serial;c.reqopt.control.open_live=1;c.reqopt.control.open_left=1;
 Ok(Self{ledger:l,key:f.key,serial,thread,_local:PhantomData})
}}
pub fn open_callback(c:&mut Counts)->Result<(),u32>{let a=&mut c.reqopt.control;
 if a.reserved!=1||a.open_live!=1||a.open_left!=1{return Err(2);}a.open_left=0;Ok(())}
impl Drop for OpenCallbacks<'_>{fn drop(&mut self){
 let(mut c,poisoned)=match self.ledger.0.lock(){Ok(c)=>(c,false),Err(e)=>(e.into_inner(),true)};let f=&mut c.reqopt;
 if poisoned||f.key!=self.key||f.thread!=self.thread||a::current_thread()!=self.thread||f.control.open_live!=1||f.control.open_serial!=self.serial||f.control.open_left>1{
  f.work=a::PINNED;f.accounting.get_or_insert(fault("Open authorization return uncertain"));return;}
 f.control.open_left=0;f.control.open_live=0;
}}
