//! GPL-3.0-only. Selected non-Opus initial codec-private containing allocations.
//! One original CodecRoot, one request; pointed-to children and probes excluded.
use crate::{backing::{Counts,Owner},decode::Fault,opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use ffmpeg_sys_next as sys;
pub const EXPECTED:[usize;4]=[35456,152,272,80]; // Exact matched native getter: AAC, ALAC, FLAC, WavPack.
unsafe extern "C" {fn kp_codec_private_sizes_v1(out:*mut [u32;8])->i32;}
pub fn sizes()->Result<[usize;4],Fault>{let mut v=[32,1,0,0,0,0,0,0];if unsafe{kp_codec_private_sizes_v1(&mut v)}!=0||v[2..6]!=EXPECTED.map(|x|x as u32)||v[6]!=56||v[7]!=1{return Err(Fault::new(POISONED,"Codec private layout v1"));}Ok(EXPECTED)}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Private {pub ticket:Ticket,pub parent:usize,pub serial:u64,pub next_serial:u64,pub creates:u64,pub frees:u64,pub rollbacks:u64,pub retirement_failed:bool}
impl Private {pub const ZERO:Self=Self{ticket:Ticket::ZERO,parent:0,serial:0,next_serial:0,creates:0,frees:0,rollbacks:0,retirement_failed:false};pub fn retired(&self)->bool{self.ticket.counts.retired()}}
impl Default for Private{fn default()->Self{Self::ZERO}}
fn fail(c:&mut Counts,msg:&'static str,cleanup:bool)->Fault{let e=Fault::new(POISONED,msg);c.faulted=true;if cleanup{c.codec_private.retirement_failed=true;c.common.retirement.get_or_insert(e);c.first_codec_retirement.get_or_insert(e);}else{c.common.primary.get_or_insert(e);}e}
pub struct Control{owner:Owner,serial:u64,parent:usize,pointer:usize}
impl Control{
 pub unsafe fn reserve(owner:Owner,codec:*const sys::AVCodec)->Result<Option<Self>,Fault>{
  let index=match unsafe{(*codec).id}{sys::AVCodecID::AV_CODEC_ID_AAC=>0,sys::AVCodecID::AV_CODEC_ID_ALAC=>1,sys::AVCodecID::AV_CODEC_ID_FLAC=>2,sys::AVCodecID::AV_CODEC_ID_WAVPACK=>3,_=>return Ok(None)};
  let bytes=sizes()?[index];let mut c=owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
  #[cfg(test)]let refuse=REFUSE_RESERVE.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
  if c.generation!=owner.generation||c.faulted||!c.codec_private.retired()||refuse{return Err(Fault::new(LIMIT,"Codec private allocation grant"));}
  let serial=c.codec_private.next_serial.checked_add(1).ok_or(Fault::new(POISONED,"Codec private serial exhausted"))?;
  c.codec_private.ticket=Ticket::reserve(bytes);c.codec_private.serial=serial;c.codec_private.next_serial=serial;c.codec_private.parent=0;
  Ok(Some(Self{owner,serial,parent:0,pointer:0}))
 }
 fn matches(&self,c:&Counts)->bool{c.generation==self.owner.generation&&c.codec_private.serial==self.serial&&c.codec_private.parent==self.parent&&c.codec_private.ticket.pointer==self.pointer&&matches!(c.codec_private.ticket.status,1|2)&&!c.codec_private.retired()}
 pub unsafe fn commit(&mut self,parent:*mut sys::AVCodecContext)->Result<(),Fault>{
  let pointer=unsafe{(*parent).priv_data} as usize;let mut c=self.owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());if !self.matches(&c){return Err(Fault::new(POISONED,"Codec private commit identity"));}
  self.parent=parent as usize;self.pointer=pointer;c.codec_private.parent=self.parent;c.codec_private.ticket.pointer=pointer;
  #[cfg(test)]let refuse=REFUSE_COMMIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
  if pointer==0||c.faulted||c.codec_private.ticket.status!=1||refuse{return Err(fail(&mut c,"Codec private commit invariant",false));}
  c.codec_private.ticket.status=2;c.codec_private.ticket.counts.pending=0;c.codec_private.creates+=1;Ok(())
 }
 pub fn rollback(self)->Result<(),Fault>{
  #[cfg(test)]hook(&AFTER_NULL);
  let mut c=self.owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());if !self.matches(&c){return Err(Fault::new(POISONED,"Codec private rollback identity"));}
  #[cfg(test)]let refuse=REFUSE_ROLLBACK.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
  if c.codec_private.ticket.status!=1||refuse{c.codec_private.ticket.status=3;return Err(fail(&mut c,"Codec private rollback invariant",true));}
  c.codec_private.rollbacks+=1;c.codec_private.ticket=Ticket::ZERO;c.codec_private.parent=0;c.codec_private.serial=0;Ok(())
 }
 // Called only after the original Context destructor. A refused commit remains charged.
 pub fn parent_freed(self)->Result<(),Fault>{
  {let c=self.owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());if !self.matches(&c){return Err(Fault::new(POISONED,"Codec private credit identity"));}}
  #[cfg(test)]hook(&AFTER_FREE);
  #[cfg(feature="backend-verification")]let refused=crate::s1a_verification::after_codec_private_free(self.owner.generation);
  #[cfg(not(feature="backend-verification"))]let refused=false;
  let mut c=self.owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());if !self.matches(&c){return Err(Fault::new(POISONED,"Codec private credit identity"));}
  c.codec_private.frees+=1;
  #[cfg(test)]let refuse=REFUSE_CREDIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
  if c.codec_private.ticket.status!=2||refuse||refused{c.codec_private.ticket.status=3;return Err(fail(&mut c,"Codec private credit invariant",true));}
  c.codec_private.ticket=Ticket::ZERO;c.codec_private.parent=0;c.codec_private.serial=0;Ok(())
 }
}
#[cfg(test)]type Hook=std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)]fn hook(h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|v.borrow_mut().take());if let Some(f)=f{f();}}
#[cfg(test)]std::thread_local!{pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};}

#[cfg(test)]pub fn test_credit(owner:Owner,serial:u64,parent:usize,pointer:usize)->Result<(),Fault>{Control{owner,serial,parent,pointer}.parent_freed()}
