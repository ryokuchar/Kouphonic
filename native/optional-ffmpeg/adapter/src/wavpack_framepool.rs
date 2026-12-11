//! GPL-3.0-only. Original selected WavPack FramePool/refstruct containing requests.
use crate::{backing::{Counts,Ledger},decode::Fault,opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const REQUEST:usize=216;
pub const ROOTS:usize=2;
pub const GRANT:usize=REQUEST*ROOTS;
unsafe extern "C"{
 fn kp_wv_frame_pool_sizes_v1(out:*mut[u32;12])->i32;
 #[cfg(test)]pub fn kp_wavpack_frame_pool_ref_v1(ctx:*mut ffmpeg_sys_next::AVCodecContext)->*mut c_void;
 #[cfg(test)]pub fn av_refstruct_unref(ptr:*mut *mut c_void);
}
pub fn sizes()->Result<(),Fault>{let mut v=[48,1,0,0,0,0,0,0,0,0,0,0];if unsafe{kp_wv_frame_pool_sizes_v1(&mut v)}!=0||v!=[48,1,40,64,104,48,216,2,432,24,8,0]{return Err(Fault::new(POISONED,"WavPack FramePool native layout v1"));}Ok(())}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Root{pub ticket:Ticket,pub nonce:u64,pub parent:usize,pub serial:u32}
impl Root{pub const ZERO:Self=Self{ticket:Ticket::ZERO,nonce:0,parent:0,serial:0};}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct FramePools{
 pub roots:[Root;ROOTS],pub next_serial:u32,pub creates:u64,pub frees:u64,pub rollbacks:u64,pub pending_frees:u64,
 pub peak_bytes:usize,pub peak_count:usize,pub primary:Option<Fault>,pub retirement:Option<Fault>,pub retirement_failed:bool,
}
impl FramePools{
 pub const ZERO:Self=Self{roots:[Root::ZERO;ROOTS],next_serial:0,creates:0,frees:0,rollbacks:0,pending_frees:0,peak_bytes:0,peak_count:0,primary:None,retirement:None,retirement_failed:false};
 pub fn counts(&self)->(usize,usize,usize){self.roots.iter().fold((0,0,0),|(b,c,p),r|(b+r.ticket.counts.bytes,c+r.ticket.counts.count,p+r.ticket.counts.pending))}
 pub fn retired(&self)->bool{self.counts()==(0,0,0)}
}
impl Default for FramePools{fn default()->Self{Self::ZERO}}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.wavpack_framepool.primary.or(if cleanup{c.wavpack_framepool.retirement}else{None})}
fn fail(c:&mut Counts,a:u32,cleanup:bool)->u32{let e=Fault::new(POISONED,match a{3=>"WavPack FramePool commit invariant",4=>"WavPack FramePool rollback invariant",6=>"WavPack FramePool credit invariant",99=>"WavPack FramePool callback panic",_=>"WavPack FramePool ticket invariant"});c.faulted=true;if cleanup{c.wavpack_framepool.retirement_failed=true;c.wavpack_framepool.retirement.get_or_insert(e);c.common.retirement.get_or_insert(e);c.first_codec_retirement.get_or_insert(e);}else{c.wavpack_framepool.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}POISONED}
fn current(c:&Counts,g:u64,n:u64,p:usize)->bool{crate::common_root::matches(c,g,n,p)&&c.common.phase==3}
fn row(c:&Counts,n:u64,p:usize,key:u32)->Option<usize>{c.wavpack_framepool.roots.iter().position(|r|key!=0&&r.serial==key&&r.nonce==n&&r.parent==p)}
fn valid(r:Root,a:u32,p:usize,b:usize,faulted:bool)->bool{r.ticket.counts.bytes==b&&match a{3=>r.ticket.status==1&&p!=0,4=>r.ticket.status==1&&p==0,5=>faulted&&matches!(r.ticket.status,1|2)&&r.ticket.pointer==p&&p!=0,6=>r.ticket.status==2&&r.ticket.pointer==p&&p!=0,_=>false}}
type Stamp=([Root;ROOTS],u32);
fn stamp(c:&Counts)->Stamp{(c.wavpack_framepool.roots,c.wavpack_framepool.next_serial)}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,action:u32,p:usize,b:usize)->u32{
 if raw.is_null(){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};let a=action&255;let key=action&!255;let active=std::cell::Cell::new(None);
 match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,a,key,p,b,&active))){Ok(v)=>v,Err(_)=>{let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g||active.get()!=Some(stamp(&c)){return POISONED;}if a==2{if !current(&c,g,n,parent){return POISONED;}}else{let Some(i)=row(&c,n,parent,key)else{return POISONED;};let r=c.wavpack_framepool.roots[i];if !(valid(r,a,p,b,c.faulted)||(a==3&&r.ticket.status==2&&r.ticket.pointer==p&&r.ticket.counts.bytes==b)){return POISONED;}if matches!(a,4..=6){c.wavpack_framepool.roots[i].ticket.status=3;if a==5{c.wavpack_framepool.pending_frees+=1;}if a==6{c.wavpack_framepool.frees+=1;}}}fail(&mut c,99,a>=4)}}
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,a:u32,key:u32,p:usize,b:usize,active:&std::cell::Cell<Option<Stamp>>)->u32{
 if b!=REQUEST||!matches!(a,2..=6){return POISONED;}
 let expected={let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g{return POISONED;}if a==2{if key!=0||p!=0||!current(&c,g,n,parent){return POISONED;}}else{let Some(i)=row(&c,n,parent,key)else{return POISONED;};if !valid(c.wavpack_framepool.roots[i],a,p,b,c.faulted){return POISONED;}}let s=stamp(&c);active.set(Some(s));s};
 #[cfg(test)]match a{4=>hook(&AFTER_NULL),5=>hook(&AFTER_PENDING_FREE),6=>hook(&AFTER_FREE),_=>{}}
 #[cfg(feature="backend-verification")]let refused=a==6&&crate::s1a_verification::after_wavpack_framepool_free(g);
 #[cfg(not(feature="backend-verification"))]let refused=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g||stamp(&c)!=expected{return POISONED;}
 if a==2{
  if !current(&c,g,n,parent)||c.faulted{return POISONED;}
  #[cfg(test)]let refuse=REFUSE_RESERVE.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
  let at=c.wavpack_framepool.roots.iter().position(|r|r.serial==0);
  if refuse||at.is_none()||c.wavpack_framepool.counts().2!=0||c.wavpack_framepool.counts().0.checked_add(b).is_none_or(|v|v>GRANT){let e=Fault::new(LIMIT,"WavPack FramePool allocation grant");c.wavpack_framepool.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;}
  let Some(serial)=c.wavpack_framepool.next_serial.checked_add(1).filter(|s|*s<=0x00ff_ffff)else{let e=Fault::new(LIMIT,"WavPack FramePool serial exhausted");c.wavpack_framepool.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;};let new_key=serial<<8;let i=at.unwrap();c.wavpack_framepool.next_serial=serial;
  c.wavpack_framepool.roots[i]=Root{ticket:Ticket::reserve(b),nonce:n,parent,serial:new_key};c.wavpack_framepool.peak_count=c.wavpack_framepool.peak_count.max(c.wavpack_framepool.counts().1);c.wavpack_framepool.peak_bytes=c.wavpack_framepool.peak_bytes.max(c.wavpack_framepool.counts().0);
  let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(&BEFORE_ALLOC);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if current(&c,g,n,parent)&&!c.faulted&&stamp(&c)==s{new_key}else{POISONED};
 }
 let Some(i)=row(&c,n,parent,key)else{return POISONED;};let r=c.wavpack_framepool.roots[i];if !valid(r,a,p,b,c.faulted){return POISONED;}
 match a{
  3=>{c.wavpack_framepool.roots[i].ticket.pointer=p;#[cfg(test)]let refuse=REFUSE_COMMIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if c.faulted||refuse{return fail(&mut c,a,false);}c.wavpack_framepool.roots[i].ticket.status=2;c.wavpack_framepool.roots[i].ticket.counts.pending=0;c.wavpack_framepool.creates+=1;let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(&AFTER_COMMIT);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if c.generation==g&&!c.faulted&&stamp(&c)==s{0}else{POISONED};},
  4=>{#[cfg(test)]let refuse=REFUSE_ROLLBACK.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if refuse{c.wavpack_framepool.roots[i].ticket.status=3;return fail(&mut c,a,true);}c.wavpack_framepool.roots[i]=Root::ZERO;c.wavpack_framepool.rollbacks+=1;},
  5=>{c.wavpack_framepool.roots[i].ticket.status=3;c.wavpack_framepool.pending_frees+=1;c.wavpack_framepool.retirement_failed=true;},
  6=>{c.wavpack_framepool.frees+=1;#[cfg(test)]let refuse=REFUSE_CREDIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if refuse||refused{c.wavpack_framepool.roots[i].ticket.status=3;return fail(&mut c,a,true);}c.wavpack_framepool.roots[i]=Root::ZERO;},_=>unreachable!()
 }0
}
#[cfg(test)]pub type Hook=std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)]fn hook(h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|v.borrow_mut().take());if let Some(f)=f{f();}}
#[cfg(test)]std::thread_local!{
 pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
}
