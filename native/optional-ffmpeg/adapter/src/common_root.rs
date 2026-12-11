//! GPL-3.0-only. Owned-open v1 containing DecodeContext only; Frame/Packet children excluded.
use crate::{backing::{Counts,Ledger,Owner},codec_root::CodecCounts,decode::Fault};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const REQUEST:usize=248; // Native v1 sizeof witness, compile-time assertions and host probe model.
pub type Event=unsafe extern "C" fn(*mut c_void,u64,u64,usize,u32,u32,usize,usize)->u32;
#[repr(C)] #[derive(Clone,Copy)]
pub struct Input {pub size:u32,pub version:u32,pub event:Option<Event>,pub ledger:*mut c_void,pub generation:u64,pub nonce:u64}
unsafe extern "C" {
 pub fn kp_avcodec_open2_owned_v1(c:*mut ffmpeg_sys_next::AVCodecContext,codec:*const ffmpeg_sys_next::AVCodec,options:*mut *mut ffmpeg_sys_next::AVDictionary,owner:*const Input)->i32;
 fn kp_codec_common_sizes_v1(out:*mut [u32;8])->i32;
}
pub fn sizes()->Result<[u32;8],Fault>{
 let mut s=[32,1,0,0,0,0,0,0];
 if unsafe{kp_codec_common_sizes_v1(&mut s)}!=0 || s!=[32,1,248,152,416,104,40,32] || size_of::<Input>()!=40 {return Err(Fault::new(POISONED,"Common native layout v1"));}Ok(s)
}
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct Common {
 pub children:crate::common_children::Children,
 pub counts:CodecCounts,pub pointer:usize,pub parent:usize,pub nonce:u64,pub next_nonce:u64,
 pub phase:u32,pub status:u32,pub primary:Option<Fault>,pub retirement:Option<Fault>,
 pub opens:u64,pub creates:u64,pub frees:u64,pub refused_commit_frees:u64,
}
impl Common {
 pub const ZERO:Self=Self{children:crate::common_children::Children::ZERO,counts:CodecCounts::ZERO,pointer:0,parent:0,nonce:0,next_nonce:0,phase:0,status:0,primary:None,retirement:None,opens:0,creates:0,frees:0,refused_commit_frees:0};
 pub fn retired(self)->bool{self.counts.retired()&&self.children.retired()&&self.phase==0}
}
pub fn record_retirement(c:&mut Counts,e:Fault){if c.common.phase!=0{c.first_codec_retirement.get_or_insert(e);}}
pub(super) fn failure(c:&mut Counts,message:&'static str,cleanup:bool)->u32{
 let e=Fault::new(POISONED,message);c.faulted=true;
 if cleanup {c.common.retirement.get_or_insert(e);record_retirement(c,e);}else{c.common.primary.get_or_insert(e);}POISONED
}
pub fn issue(owner:Owner,parent:usize)->Result<Input,Fault>{
 sizes()?;crate::aac_elements::sizes()?;crate::alac_scratch::sizes()?;crate::flac_scratch::sizes()?;crate::wavpack_blocks::sizes()?;crate::wavpack_table::sizes()?;crate::wavpack_pcm::sizes()?;crate::wavpack_controls::sizes()?;crate::wavpack_framepool::sizes()?;crate::wavpack_arrays::sizes()?;crate::flac_framepool::sizes()?;crate::flac_pcm::sizes()?;crate::mov_framepool::sizes()?;crate::mov_pcm::sizes()?;crate::mov_controls::sizes()?;crate::flac_controls::sizes()?;let mut c=owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
 if c.generation!=owner.generation{return Err(Fault::new(POISONED,"Common issue generation"));}
 if c.faulted||!c.common.retired()||c.codec.bytes!=864||c.codec.pending!=0||parent==0{return Err(Fault::new(POISONED,"Common issue ownership"));}
 let Some(nonce)=c.common.next_nonce.checked_add(1).filter(|n|*n!=0) else {failure(&mut c,"Common nonce exhausted",false);return Err(Fault::new(POISONED,"Common nonce exhausted"));};
 c.common.nonce=nonce;c.common.next_nonce=nonce;c.common.parent=parent;c.common.phase=1;c.common.primary=None;c.common.retirement=None;c.first_codec_retirement=None;
 Ok(Input{size:40,version:1,event:Some(event),ledger:(owner.ledger as *const Ledger).cast_mut().cast(),generation:owner.generation,nonce})
}
pub fn open_return(owner:Owner,nonce:u64,success:bool)->Option<Fault>{
 let mut c=owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
 if c.generation!=owner.generation||c.common.nonce!=nonce{return Some(Fault::new(POISONED,"Common open identity"));}
 if c.common.phase==1{failure(&mut c,"Common owned entry not validated",false);}
 let primary=c.common.primary;c.common.phase=if success{3}else{4};crate::aac_tx::phase_locked(owner.ledger,c.common.phase);primary
}
pub fn closing(owner:Owner){let mut c=owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation==owner.generation&&c.common.phase!=0{c.common.phase=5;crate::aac_tx::phase_locked(owner.ledger,5);}}
pub fn parent_freed(owner:Owner)->Result<(),Fault>{
 let mut c=owner.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
 if c.generation!=owner.generation{return Err(Fault::new(POISONED,"Common parent generation"));}
 if c.common.phase==0{return Ok(());}
 if !crate::aac_tx::parent_freed(owner.ledger)||!c.common.counts.retired()||!c.common.children.retired()||!c.aac_elements.retired()||!c.alac_scratch.retired()||!c.flac_scratch.retired()||!c.wavpack_blocks.retired()||!c.wavpack_table.retired(){c.common.phase=6;return Err(c.first_codec_retirement.or(c.common.primary).unwrap_or(Fault::new(POISONED,"Common parent pinned")));}
 c.common.phase=if c.faulted{6}else{0};
 if let Some(e)=c.first_codec_retirement{return Err(e);}Ok(())
}
pub(super) fn matches(c:&Counts,g:u64,n:u64,parent:usize)->bool{c.generation==g&&c.common.nonce==n&&c.common.parent==parent&&c.common.phase!=0}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,action:u32,pointer:usize,bytes:usize)->u32{
 if site==80{return unsafe{crate::mov_framepool::event(raw,g,n,parent,action,pointer,bytes)};}
 if matches!(site,81|82){return unsafe{crate::mov_pcm::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if (83..=86).contains(&site){return unsafe{crate::mov_controls::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if matches!(site,74|75){return unsafe{crate::flac_pcm::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if (76..=79).contains(&site){return unsafe{crate::flac_controls::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if site==73{return unsafe{crate::flac_framepool::event(raw,g,n,parent,action,pointer,bytes)};}
 if matches!(site,71|72){return unsafe{crate::wavpack_arrays::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if site==70{return unsafe{crate::wavpack_framepool::event(raw,g,n,parent,action,pointer,bytes)};}
 if (66..=69).contains(&site){return unsafe{crate::wavpack_controls::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if matches!(site,64|65){return unsafe{crate::wavpack_pcm::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if site==63{return unsafe{crate::wavpack_table::event(raw,g,n,parent,action,pointer,bytes)};}
 if (45..=62).contains(&site){return unsafe{crate::wavpack_blocks::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if matches!(site,43|44){return unsafe{crate::flac_scratch::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if (37..=42).contains(&site){return unsafe{crate::alac_scratch::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if site==36{return unsafe{crate::aac_elements::event(raw,g,n,parent,action,pointer,bytes)};}
 if site==13{return unsafe{crate::cow::event(raw,g,n,parent,action,pointer,bytes)};}
 if matches!(site,11|12|14|15){return unsafe{crate::buffer_refs::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if site==10{return unsafe{crate::frame_pool::event(raw,g,n,parent,action,pointer,bytes)};}
 if (6..=9).contains(&site){return unsafe{crate::opus_pool::event(raw,g,n,parent,site,action,pointer,bytes)};}
 if raw.is_null(){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};
 match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,site,action,pointer,bytes))){Ok(s)=>s,Err(_)=>{
  let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !matches(&c,g,n,parent){return POISONED;}
  // Opening actions are primary work; only post-return retirement actions are cleanup.
  failure(&mut c,"Common callback panic",action>=4)
 }}
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,site:u32,action:u32,pointer:usize,bytes:usize)->u32{
 if site!=1{return crate::common_children::process(l,g,n,parent,site,action,pointer,bytes);}
 // Before every hold, validate identity and the original free ticket under the same guard.
 {let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !matches(&c,g,n,parent){return POISONED;}
  if site!=1||bytes!=REQUEST{return failure(&mut c,"Common site or size",action>=4);}
  if action==6&&(c.common.status!=2||c.common.pointer!=pointer){return failure(&mut c,"Common original free ticket",true);}
 }
 #[cfg(test)] if action==1 && PANIC_ACTION.with(|v|if v.get()==1{v.set(0);true}else{false}){panic!("injected validate callback panic");}
 #[cfg(test)] if action==4 {AFTER_NULL.with(|h|{let h=h.borrow_mut().take();if let Some(h)=h{h();}});}
 #[cfg(test)] if action==5 {AFTER_PENDING_FREE.with(|h|{let h=h.borrow_mut().take();if let Some(h)=h{h();}});}
 #[cfg(test)] if action==6 {AFTER_FREE.with(|h|{let h=h.borrow_mut().take();if let Some(h)=h{h();}});}
 #[cfg(feature="backend-verification")] let refuse_native=if action==6{crate::s1a_verification::after_common_free(g)}else{false};
 #[cfg(not(feature="backend-verification"))] let refuse_native=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !matches(&c,g,n,parent){return POISONED;}
 // Identity revalidation and every mutation below are one transaction; stale epochs are read-only.
 let result=match action {
  1=>{if c.common.phase!=1{return failure(&mut c,"Common duplicate open",false);}c.common.phase=2;c.common.opens+=1;0},
  2=>{
   #[cfg(test)] let refuse=REFUSE_RESERVE.with(|v|v.replace(false));#[cfg(not(test))] let refuse=false;
   if c.faulted||c.common.phase!=2||!c.common.counts.retired()||refuse{c.common.primary.get_or_insert(Fault::new(LIMIT,"Common containing grant"));return LIMIT;}
   c.common.counts=CodecCounts{bytes:REQUEST,count:1,pending:1,peak_bytes:REQUEST,peak_count:1};c.common.status=1;0
  },
  3=>{
   #[cfg(test)] let refuse=REFUSE_COMMIT.with(|v|v.replace(false));#[cfg(not(test))] let refuse=false;
   if c.common.status!=1||pointer==0{return failure(&mut c,"Common commit ticket",false);}
   c.common.pointer=pointer;
   #[cfg(test)] if PANIC_ACTION.with(|v|if v.get()==3{v.set(0);true}else{false}){drop(c);panic!("injected commit callback panic");}
   if c.faulted||refuse{return failure(&mut c,"Common commit invariant",false);}
   c.common.status=2;c.common.counts.pending=0;c.common.creates+=1;0
  },
  4=>{
   #[cfg(test)] let refuse=REFUSE_ROLLBACK.with(|v|v.replace(false));#[cfg(not(test))] let refuse=false;
   if c.common.status!=1{return failure(&mut c,"Common NULL ticket",true);}
   if refuse{c.common.status=3;return failure(&mut c,"Common NULL rollback invariant",true);}
   c.common.counts.bytes=0;c.common.counts.count=0;c.common.counts.pending=0;c.common.status=0;0
  },
  5=>{if c.common.status!=1||c.common.pointer!=pointer{return failure(&mut c,"Common pending free ticket",true);}c.common.refused_commit_frees+=1;c.common.status=3;0},
  6=>{
   if c.common.status!=2||c.common.pointer!=pointer{return failure(&mut c,"Common original free ticket",true);}
   #[cfg(test)] let refuse=REFUSE_CREDIT.with(|v|v.replace(false));#[cfg(not(test))] let refuse=false;
   c.common.frees+=1;if refuse||refuse_native{c.common.status=3;return failure(&mut c,"Common credit invariant",true);}
   c.common.counts.bytes=0;c.common.counts.count=0;c.common.counts.pending=0;c.common.pointer=0;c.common.status=0;0
  },
  _=>failure(&mut c,"Common unknown action",true)
 };
 drop(c);
 #[cfg(test)] if action==2&&result==0 {BEFORE_ALLOC.with(|h|{let h=h.borrow_mut().take();if let Some(h)=h{h();}});}
 result
}
#[cfg(test)] std::thread_local!{
 pub static PANIC_ACTION:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static BEFORE_ALLOC:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:std::cell::RefCell<Option<Box<dyn FnOnce()>>>=const{std::cell::RefCell::new(None)};
}
