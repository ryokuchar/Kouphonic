//! GPL-3.0-only. Original selected WavPack extended plane and Buffer pointer tables.
use crate::{backing::{Counts,Ledger},decode::Fault,opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const ROOTS:usize=6;
pub const PER_KIND:usize=3;
pub const GRANT:usize=672;
pub const NATIVE_STATIC:usize=496;
unsafe extern "C"{
 fn kp_wv_array_sizes_v1(out:*mut[u32;12])->i32;
 #[cfg(any(test,feature="backend-verification"))]pub fn kp_wv_array_view_v1(out:*mut[u64;8])->i32;
}
pub fn sizes()->Result<(),Fault>{let mut v=[48,1,0,0,0,0,0,0,0,0,0,0];if unsafe{kp_wv_array_sizes_v1(&mut v)}!=0||v!=[48,1,8,144,80,6,3,672,80,496,24,0]{return Err(Fault::new(POISONED,"WavPack extended array native layout v1"));}Ok(())}
fn shape(site:u32,b:usize)->bool{b%8==0&&match site{71=>(72..=144).contains(&b),72=>(8..=80).contains(&b),_=>false}}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Root{pub ticket:Ticket,pub nonce:u64,pub parent:usize,pub serial:u32,pub site:u32,pub prior:usize}
impl Root{pub const ZERO:Self=Self{ticket:Ticket::ZERO,nonce:0,parent:0,serial:0,site:0,prior:0};}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Arrays{
 pub roots:[Root;ROOTS],pub next_serial:u32,pub creates:u64,pub frees:u64,pub rollbacks:u64,pub pending_frees:u64,pub consumes:u64,
 pub peak_bytes:usize,pub peak_count:usize,pub primary:Option<Fault>,pub retirement:Option<Fault>,pub retirement_failed:bool,
}
impl Arrays{
 pub const ZERO:Self=Self{roots:[Root::ZERO;ROOTS],next_serial:0,creates:0,frees:0,rollbacks:0,pending_frees:0,consumes:0,peak_bytes:0,peak_count:0,primary:None,retirement:None,retirement_failed:false};
 pub fn counts(&self)->(usize,usize,usize){self.roots.iter().fold((0,0,0),|(b,c,p),r|(b+r.ticket.counts.bytes,c+r.ticket.counts.count,p+r.ticket.counts.pending))}
 pub fn retired(&self)->bool{self.counts()==(0,0,0)}
}
impl Default for Arrays{fn default()->Self{Self::ZERO}}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.wavpack_arrays.primary.or(if cleanup{c.wavpack_arrays.retirement}else{None})}
fn fail(c:&mut Counts,a:u32,cleanup:bool)->u32{let e=Fault::new(POISONED,match a{3=>"WavPack extended array commit invariant",4=>"WavPack extended array rollback invariant",6=>"WavPack extended array credit invariant",7=>"WavPack extended array consumed credit invariant",99=>"WavPack extended array callback panic",_=>"WavPack extended array ticket invariant"});c.faulted=true;if cleanup{c.wavpack_arrays.retirement_failed=true;c.wavpack_arrays.retirement.get_or_insert(e);c.common.retirement.get_or_insert(e);c.first_codec_retirement.get_or_insert(e);}else{c.wavpack_arrays.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}POISONED}
fn current(c:&Counts,g:u64,n:u64,p:usize)->bool{crate::common_root::matches(c,g,n,p)&&c.common.phase==3}
fn row(c:&Counts,n:u64,p:usize,key:u32)->Option<usize>{c.wavpack_arrays.roots.iter().position(|r|key!=0&&r.serial==key&&r.nonce==n&&r.parent==p)}
fn valid(r:Root,a:u32,p:usize,b:usize,faulted:bool)->bool{r.ticket.counts.bytes==b&&match a{3=>r.ticket.status==1&&p!=0,4=>r.ticket.status==1&&p==0,5=>faulted&&matches!(r.ticket.status,1|2)&&r.ticket.pointer==p&&p!=0,6|7=>r.ticket.status==2&&r.ticket.pointer==p&&p!=0,_=>false}}
type Stamp=([Root;ROOTS],u32);
fn stamp(c:&Counts)->Stamp{(c.wavpack_arrays.roots,c.wavpack_arrays.next_serial)}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,action:u32,p:usize,b:usize)->u32{
 if raw.is_null(){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};let request=action&255;let copy=request==9;let a=if copy{2}else{request};let key=action&!255;let active=std::cell::Cell::new(None);
 match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,site,a,key,p,b,copy,&active))){Ok(v)=>v,Err(_)=>{let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g||active.get()!=Some(stamp(&c)){return POISONED;}if a==2{if p==0&&!current(&c,g,n,parent){return POISONED;}}else{let Some(i)=row(&c,n,parent,key)else{return POISONED;};let r=c.wavpack_arrays.roots[i];if !(valid(r,a,p,b,c.faulted)||(a==3&&r.ticket.status==2&&r.ticket.pointer==p&&r.ticket.counts.bytes==b)){return POISONED;}if matches!(a,4..=7){c.wavpack_arrays.roots[i].ticket.status=3;if a==5{c.wavpack_arrays.pending_frees+=1;}if a==6{c.wavpack_arrays.frees+=1;}}}fail(&mut c,99,a>=4)}}
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,site:u32,a:u32,key:u32,p:usize,b:usize,copy:bool,active:&std::cell::Cell<Option<Stamp>>)->u32{
 if !shape(site,b)||!matches!(a,2..=8){return POISONED;}
 let expected={let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g{return POISONED;}if a==2{if key!=0||(p==0&&!current(&c,g,n,parent))||(p!=0&&!c.wavpack_arrays.roots.iter().any(|r|r.nonce==n&&r.parent==parent&&r.site==site&&r.ticket.status==2&&r.ticket.pointer==p)){return POISONED;}}else{let Some(i)=row(&c,n,parent,key)else{return POISONED;};if c.wavpack_arrays.roots[i].site!=site||!(valid(c.wavpack_arrays.roots[i],a,p,b,c.faulted)||(a==8&&c.wavpack_arrays.roots[i].ticket.status==1&&p==0)){return POISONED;}}let s=stamp(&c);active.set(Some(s));s};
 #[cfg(test)]match a{4=>hook(site,&AFTER_NULL),5=>hook(site,&AFTER_PENDING_FREE),6=>hook(site,&AFTER_FREE),7=>hook(site,&AFTER_CONSUME),_=>{}}
 #[cfg(feature="backend-verification")]let refused=a==6&&crate::s1a_verification::after_wavpack_arrays_free(g,site);
 #[cfg(not(feature="backend-verification"))]let refused=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g||stamp(&c)!=expected{return POISONED;}
 if a==2{
  if p==0&&!current(&c,g,n,parent){return POISONED;}if c.faulted{
   // Record only rejection by an already faulted owner, before allocation.
   // Genuine malloc NULL and its later cleanup do not enter this branch.
   if let Some(e)=c.first_codec_retirement.or(c.wavpack_arrays.retirement){c.wavpack_arrays.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}return POISONED;
  }
  #[cfg(test)]let refuse=take(&REFUSE_RESERVE,site);#[cfg(not(test))]let refuse=false;
  let at=c.wavpack_arrays.roots.iter().position(|r|r.serial==0);
  if refuse||c.wavpack_arrays.roots.iter().filter(|r|r.site==site&&r.serial!=0).count()>=PER_KIND||at.is_none()||c.wavpack_arrays.counts().2!=0||c.wavpack_arrays.counts().0.checked_add(b).is_none_or(|v|v>GRANT){let e=Fault::new(LIMIT,"WavPack extended array allocation grant");c.wavpack_arrays.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;}
  let Some(serial)=c.wavpack_arrays.next_serial.checked_add(1).filter(|s|*s<=0x00ff_ffff)else{let e=Fault::new(LIMIT,"WavPack extended array serial exhausted");c.wavpack_arrays.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;};let new_key=serial<<8;let i=at.unwrap();c.wavpack_arrays.next_serial=serial;
  c.wavpack_arrays.roots[i]=Root{ticket:Ticket::reserve(b),nonce:n,parent,serial:new_key,site,prior:if copy{0}else{p}};c.wavpack_arrays.peak_count=c.wavpack_arrays.peak_count.max(c.wavpack_arrays.counts().1);c.wavpack_arrays.peak_bytes=c.wavpack_arrays.peak_bytes.max(c.wavpack_arrays.counts().0);
  let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(site,&BEFORE_ALLOC);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if (p!=0||current(&c,g,n,parent))&&!c.faulted&&stamp(&c)==s{new_key}else{POISONED};
 }
 let Some(i)=row(&c,n,parent,key)else{return POISONED;};let r=c.wavpack_arrays.roots[i];if r.site!=site||!(valid(r,a,p,b,c.faulted)||(a==8&&r.ticket.status==1&&p==0)){return POISONED;}
 if a==7&&!c.wavpack_arrays.roots.iter().any(|v|v.nonce==n&&v.parent==parent&&v.site==site&&v.prior==p&&matches!(v.ticket.status,1|2)&&v.ticket.pointer!=0){return POISONED;}
 match a{
  8=>{let e=Fault::new(LIMIT,"WavPack extended array native registry grant");c.wavpack_arrays.primary.get_or_insert(e);return LIMIT;},
  7=>{c.wavpack_arrays.consumes+=1;#[cfg(test)]let refuse=take(&REFUSE_CONSUME,site);#[cfg(not(test))]let refuse=false;if refuse{c.wavpack_arrays.roots[i].ticket.status=3;return fail(&mut c,a,true);}c.wavpack_arrays.roots[i]=Root::ZERO;},
  3=>{c.wavpack_arrays.roots[i].ticket.pointer=p;#[cfg(test)]let refuse=take(&REFUSE_COMMIT,site);#[cfg(not(test))]let refuse=false;if c.faulted||refuse{return fail(&mut c,a,false);}c.wavpack_arrays.roots[i].ticket.status=2;c.wavpack_arrays.roots[i].ticket.counts.pending=0;c.wavpack_arrays.creates+=1;let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(site,&AFTER_COMMIT);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if c.generation==g&&!c.faulted&&stamp(&c)==s{0}else{POISONED};},
  4=>{#[cfg(test)]let refuse=take(&REFUSE_ROLLBACK,site);#[cfg(not(test))]let refuse=false;if refuse{c.wavpack_arrays.roots[i].ticket.status=3;return fail(&mut c,a,true);}c.wavpack_arrays.roots[i]=Root::ZERO;c.wavpack_arrays.rollbacks+=1;},
  5=>{c.wavpack_arrays.roots[i].ticket.status=3;c.wavpack_arrays.pending_frees+=1;c.wavpack_arrays.retirement_failed=true;},
  6=>{c.wavpack_arrays.frees+=1;#[cfg(test)]let refuse=take(&REFUSE_CREDIT,site);#[cfg(not(test))]let refuse=false;if refuse||refused{c.wavpack_arrays.roots[i].ticket.status=3;return fail(&mut c,a,true);}c.wavpack_arrays.roots[i]=Root::ZERO;},_=>unreachable!()
 }0
}
#[cfg(test)]pub type Hook=std::cell::RefCell<Option<(u32,Box<dyn FnOnce()>)>>;
#[cfg(test)]fn hook(site:u32,h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|{if v.borrow().as_ref().is_some_and(|v|v.0==site){v.borrow_mut().take().map(|v|v.1)}else{None}});if let Some(f)=f{f();}}
#[cfg(test)]fn take(h:&'static std::thread::LocalKey<std::cell::Cell<u32>>,site:u32)->bool{h.with(|v|if v.get()==site{v.set(0);true}else{false})}
#[cfg(test)]std::thread_local!{
 pub static REFUSE_RESERVE:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_COMMIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_ROLLBACK:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_CREDIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_CONSUME:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_CONSUME:Hook=const{std::cell::RefCell::new(None)};
}
