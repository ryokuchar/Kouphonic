//! GPL-3.0-only. Native-selected libopus request and containing control tickets.
//! Format/probe states, decode scratch, logging and other codec children excluded.
use crate::{backing::{Ledger,Owner},decode::Fault,opus_header::Header};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const GRANT:usize=4_710_632; // Same authenticated streams+coupled<=255 grammar.
pub type Event=unsafe extern "C" fn(*mut c_void,u64,u32,usize,usize,i32,i32,i32,*const u8)->u32;
unsafe extern "C" {
 pub fn kp_libopus_control_size()->u32;
 #[cfg(test)] pub fn kp_libopus_state_size(streams:i32,coupled:i32)->i32;
 fn kp_libopus_bind(c:*mut ffmpeg_sys_next::AVCodecContext,event:Event,owner:*mut c_void,generation:u64)->i32;
 #[cfg(test)] pub fn kp_libopus_test_fail_init(c:*mut ffmpeg_sys_next::AVCodecContext)->i32;
}
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct OpusState {
 pub counts:crate::codec_root::CodecCounts,
 pub pointer:usize,
 pub status:u32,
 pub expected:Option<Header>,
 pub primary:Option<Fault>,
 pub retirement:Option<Fault>,
 pub creates:u64,
 pub frees:u64,
 pub refused_commit_frees:u64,
}
impl OpusState {
 pub const ZERO:Self=Self{counts:crate::codec_root::CodecCounts::ZERO,pointer:0,status:0,expected:None,primary:None,retirement:None,creates:0,frees:0,refused_commit_frees:0};
 pub fn retired(self)->bool{self.counts.retired()}
}
impl Ledger {
 pub fn opus_primary(&self)->Option<Fault>{self.counts().opus.primary}
}
pub struct Control {owner:Owner,charged:bool,pending:bool}
impl Control {
 pub fn reserve(owner:Owner)->Result<Self,Fault>{
  let size=unsafe{kp_libopus_control_size()} as usize;
  if size!=56{return Err(Fault::new(POISONED,"Opus control layout mismatch"));}
  let mut c=owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
  if c.generation!=owner.generation || c.faulted || !c.opus_control.retired(){return Err(Fault::new(LIMIT,"Opus control grant"));}
  c.opus_control=crate::codec_root::CodecCounts{bytes:size,count:1,pending:1,peak_bytes:size,peak_count:1};
  Ok(Self{owner,charged:true,pending:true})
 }
 pub fn commit(&mut self)->Result<(),Fault>{
  let mut c=self.owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
  if c.generation!=self.owner.generation {
   self.charged=false;return Err(Fault::new(POISONED,"Opus control commit invariant"));
  }
  if c.faulted || c.opus_control.pending!=1 {
   self.charged=false;c.faulted=true;return Err(Fault::new(POISONED,"Opus control commit invariant"));
  }
  c.opus_control.pending=0;self.pending=false;Ok(())
 }
 pub fn retire(&mut self)->Result<(),Fault>{
  if !self.charged{return Ok(());}self.charged=false;
  let mut c=self.owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
  if c.generation!=self.owner.generation {return Err(Fault::new(POISONED,"Opus control credit invariant"));}
  if c.opus_control.bytes!=56 || c.opus_control.count!=1 || c.opus_control.pending!=usize::from(self.pending){
   c.faulted=true;return Err(Fault::new(POISONED,"Opus control credit invariant"));
  }
  c.opus_control.bytes=0;c.opus_control.count=0;c.opus_control.pending=0;Ok(())
 }
}
impl Drop for Control{fn drop(&mut self){let _=self.retire();}}
pub unsafe fn bind(owner:Owner,c:*mut ffmpeg_sys_next::AVCodecContext,header:Header)->Result<(),Fault>{
 crate::opus_pool::sizes()?;
 {
 let mut l=owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
 if l.generation!=owner.generation || l.faulted || !l.opus.retired(){return Err(Fault::new(POISONED,"Opus original plan binding"));}
 l.opus.expected=Some(header);
 }
 let code=unsafe{kp_libopus_bind(c,event,(owner.ledger as *const Ledger).cast_mut().cast(),owner.generation)};
 if code<0{return Err(crate::decode::native(code));}Ok(())
}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,op:u32,pointer:usize,size:usize,channels:i32,streams:i32,coupled:i32,mapping:*const u8)->u32 {
 if raw.is_null(){return POISONED;}let ledger=unsafe{&*raw.cast::<Ledger>()};
 let status=match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(ledger,g,op,pointer,size,channels,streams,coupled,mapping))){
 Ok(status)=>status,Err(_)=>record_callback_panic(ledger,g)
 };
 if status==POISONED {let mut c=ledger.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation==g{if let Some(e)=c.opus.retirement{crate::common_root::record_retirement(&mut c,e);}}}
 status
}
// Panic recording is a generation-qualified transaction too. A callback that
// outlives its generation may report failure, but cannot poison its successor.
fn record_callback_panic(l:&Ledger,g:u64)->u32 {
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
 if c.generation!=g{return POISONED;}
 c.faulted=true;
 c.opus.retirement.get_or_insert(Fault::new(POISONED,"Opus callback panic"));
 POISONED
}
fn process(l:&Ledger,g:u64,op:u32,pointer:usize,size:usize,channels:i32,streams:i32,coupled:i32,mapping:*const u8)->u32 {
 {
  let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
  if c.generation!=g{return POISONED;}
  if op==3 && (c.opus.status!=2 || c.opus.pointer!=pointer) {
   // Validation and mutation share this guard: never drop/relock after a
   // rejected ticket, because the ledger could belong to a successor then.
   c.faulted=true;
   c.opus.retirement.get_or_insert(Fault::new(POISONED,"Opus original generation"));
   return POISONED;
  }
 }
 // Native post-return hooks may pause or unwind. Do not hold the ledger lock
 // across them; revalidate under the final mutation guard after every hook.
 #[cfg(test)] let refuse_rollback=if op==4 {
  AFTER_NULL.with(|h|{let hook=h.borrow_mut().take();if let Some(hook)=hook{hook();}});
  REFUSE_ROLLBACK.with(|v|v.replace(false))
 }else{false};
 #[cfg(not(test))] let refuse_rollback=false;
 let refuse_credit=if op==3 {
  #[cfg(test)] AFTER_FREE.with(|h|{let hook=h.borrow_mut().take();if let Some(hook)=hook{hook();}});
  #[cfg(feature="backend-verification")] let refuse=crate::s1a_verification::after_opus_free(g);
  #[cfg(not(feature="backend-verification"))] let refuse=false;
  #[cfg(test)] let refuse=refuse|REFUSE_CREDIT.with(|v|v.replace(false));
  refuse
 }else{false};
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
 if c.generation!=g{return POISONED;}
 if op==3 && (c.opus.status!=2 || c.opus.pointer!=pointer) {
  c.faulted=true;
  c.opus.retirement.get_or_insert(Fault::new(POISONED,"Opus original generation"));
  return POISONED;
 }
 if op==4 && refuse_rollback {
  if c.opus.status!=1 {
   c.faulted=true;c.opus.retirement.get_or_insert(Fault::new(POISONED,"Opus state original ticket"));return POISONED;
  }
  c.faulted=true;c.opus.status=3;c.opus.retirement=Some(Fault::new(POISONED,"Opus NULL rollback invariant"));return POISONED;
 }
 if op==3 && refuse_credit {
  c.faulted=true;c.opus.frees+=1;c.opus.status=3;c.opus.retirement=Some(Fault::new(POISONED,"Opus state credit invariant"));return POISONED;
 }
 if op==1 {
  let valid=c.opus.expected.is_some_and(|h|channels==i32::from(h.channels)&&streams==i32::from(h.streams)&&coupled==i32::from(h.coupled)&&size as u64==h.state_bytes()&&!mapping.is_null()&&unsafe{std::slice::from_raw_parts(mapping,h.channels as usize)}==&h.mapping[..h.channels as usize]);
  #[cfg(test)] let refuse=REFUSE_RESERVE.with(|v|v.replace(false));
  #[cfg(not(test))] let refuse=false;
  if c.faulted || !c.opus.retired() || !valid || size>GRANT || refuse {c.opus.primary=Some(Fault::new(LIMIT,"Opus state grant"));return LIMIT;}
  #[cfg(not(test))] if !crate::shared_c_budget::opus_event(g,1,pointer,size){c.opus.primary=Some(Fault::new(LIMIT,"Opus aggregate state grant"));return LIMIT;}
  c.opus.counts=crate::codec_root::CodecCounts{bytes:size,count:1,pending:1,peak_bytes:size,peak_count:1};c.opus.status=1;return 0;
 }
 if op==2 {
  #[cfg(test)] let refuse=REFUSE_COMMIT.with(|v|v.replace(false));
  #[cfg(not(test))] let refuse=false;
  if c.faulted || c.opus.status!=1 || pointer==0 || refuse {c.faulted=true;c.opus.primary=Some(Fault::new(POISONED,"Opus state commit invariant"));return POISONED;}
  #[cfg(not(test))] if !crate::shared_c_budget::opus_event(g,2,pointer,size){c.faulted=true;c.opus.primary=Some(Fault::new(POISONED,"Opus aggregate state commit"));return POISONED;}
  c.opus.pointer=pointer;c.opus.status=2;c.opus.counts.pending=0;c.opus.creates+=1;return 0;
 }
 if op==8 {c.opus.refused_commit_frees+=1;c.opus.status=4;return 0;}
 if (op==3 && c.opus.status==2 && c.opus.pointer==pointer) || (op==4 && c.opus.status==1) {
  #[cfg(not(test))] if !crate::shared_c_budget::opus_event(g,op,pointer,size){c.faulted=true;c.opus.retirement=Some(Fault::new(POISONED,"Opus aggregate original credit"));return POISONED;}
  c.opus.counts.bytes=0;c.opus.counts.count=0;c.opus.counts.pending=0;c.opus.pointer=0;c.opus.status=0;
  if op==3{c.opus.frees+=1;}return 0;
 }
 c.faulted=true;c.opus.retirement=Some(Fault::new(POISONED,"Opus state original ticket"));POISONED
}
#[cfg(test)] std::thread_local! {
 pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static AFTER_NULL:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
 pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static AFTER_FREE:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
}
