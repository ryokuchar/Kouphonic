//! GPL-3.0-only. Selected AAC-LC/ALAC actual pool/entry/cold Buffer/reference allocations.
//! Embedded AVBuffer storage belongs to its entry. FramePool/arrays/COW remain separate.
use crate::{backing::{Counts,Ledger},decode::Fault,opus_pool::Ticket,mov_pcm as pcm};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const REQUESTS:[usize;4]=[120,136,96,72];
pub const LIMITS:[usize;4]=[3,16,16,32];
pub const ROWS:usize=67;
pub const GRANT:usize=6376;
unsafe extern "C"{fn kp_mov_control_sizes_v1(out:*mut[u32;16])->i32;}
pub fn sizes()->Result<(),Fault>{let mut v=[64,1,0,0,0,0,0,0,0,0,0,0,0,0,0,0];if unsafe{kp_mov_control_sizes_v1(&mut v)}!=0||v!=[64,1,120,136,96,72,3,16,16,32,6376,48,40,24,1,0]{return Err(Fault::new(POISONED,"AAC-LC/ALAC control native layout v1"));}Ok(())}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Row{pub ticket:Ticket,pub nonce:u64,pub parent:usize,pub serial:u32,pub ancestor:u32,pub site:u32}
impl Row{pub const ZERO:Self=Self{ticket:Ticket::ZERO,nonce:0,parent:0,serial:0,ancestor:0,site:0};}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Controls{
 pub rows:[Row;ROWS],pub next_serial:u32,pub creates:[u64;4],pub frees:[u64;4],pub peak:[usize;4],pub peak_bytes:usize,
 pub rollbacks:u64,pub pending_frees:u64,pub primary:Option<Fault>,pub retirement:Option<Fault>,pub blocked_retirement:Option<Fault>,pub retirement_failed:bool,
}
impl Controls{
 pub const ZERO:Self=Self{rows:[Row::ZERO;ROWS],next_serial:0,creates:[0;4],frees:[0;4],peak:[0;4],peak_bytes:0,rollbacks:0,pending_frees:0,primary:None,retirement:None,blocked_retirement:None,retirement_failed:false};
 pub fn counts(&self)->(usize,usize,usize){self.rows.iter().fold((0,0,0),|(b,c,p),r|(b+r.ticket.counts.bytes,c+r.ticket.counts.count,p+r.ticket.counts.pending))}
 pub fn site_counts(&self,site:u32)->(usize,usize,usize){self.rows.iter().filter(|r|r.site==site).fold((0,0,0),|(b,c,p),r|(b+r.ticket.counts.bytes,c+r.ticket.counts.count,p+r.ticket.counts.pending))}
 pub fn retired(&self)->bool{self.counts()==(0,0,0)}
}
impl Default for Controls{fn default()->Self{Self::ZERO}}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.mov_controls.primary.or(if cleanup{c.mov_controls.retirement}else{None})}
fn fail(c:&mut Counts,a:u32,cleanup:bool)->u32{let e=Fault::new(POISONED,match a{3=>"AAC-LC/ALAC controls commit invariant",4=>"AAC-LC/ALAC controls rollback invariant",6=>"AAC-LC/ALAC controls credit invariant",99=>"AAC-LC/ALAC controls callback panic",_=>"AAC-LC/ALAC controls ticket invariant"});c.faulted=true;if cleanup{c.mov_controls.retirement_failed=true;c.mov_controls.retirement.get_or_insert(e);c.common.retirement.get_or_insert(e);c.first_codec_retirement.get_or_insert(e);}else{c.mov_controls.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}POISONED}
fn current(c:&Counts,g:u64,n:u64,p:usize)->bool{crate::common_root::matches(c,g,n,p)&&c.common.phase==3}
fn row(c:&Counts,n:u64,p:usize,site:u32,key:u32)->Option<usize>{c.mov_controls.rows.iter().position(|r|key!=0&&r.serial==key&&r.site==site&&r.nonce==n&&r.parent==p)}
fn reserve_bound(c:&Counts,g:u64,n:u64,parent:usize,site:u32,key:u32,p:usize)->bool{
 if c.generation!=g||key==0{return false;}
 match site{
  83=>current(c,g,n,parent)&&c.mov_pcm.pools.iter().any(|r|r.serial==key&&r.nonce==n&&r.parent==parent&&r.ticket.status==2&&r.ticket.pointer==p),
  85=>current(c,g,n,parent)&&c.mov_pcm.data.iter().any(|d|d.serial==key&&d.ticket.status==2&&d.ticket.pointer==p&&c.mov_pcm.pools.iter().any(|r|r.serial==d.pool&&r.nonce==n&&r.parent==parent)),
  84=>{let Some(i)=row(c,n,parent,83,key)else{return false;};let root=c.mov_controls.rows[i];current(c,g,n,parent)&&root.ticket.status==2&&c.mov_pcm.data.iter().any(|d|d.pool==root.ancestor&&d.ticket.status==2&&d.ticket.pointer==p)},
  86=>[84,85].iter().any(|s|row(c,n,parent,*s,key).is_some_and(|i|{let r=c.mov_controls.rows[i];r.ticket.status==2&&r.ticket.pointer.checked_add(if *s==84{40}else{0})==Some(p)})),
  _=>false,
 }
}
fn valid(r:Row,a:u32,p:usize,b:usize,faulted:bool)->bool{r.ticket.counts.bytes==b&&match a{3=>r.ticket.status==1&&p!=0,4=>r.ticket.status==1&&p==0,5=>faulted&&matches!(r.ticket.status,1|2)&&r.ticket.pointer==p&&p!=0,6=>r.ticket.status==2&&r.ticket.pointer==p&&p!=0,_=>false}}
type Stamp=([Row;ROWS],u32,[pcm::Pool;3],[pcm::Block;16],u32);
fn stamp(c:&Counts)->Stamp{(c.mov_controls.rows,c.mov_controls.next_serial,c.mov_pcm.pools,c.mov_pcm.data,c.mov_pcm.next_serial)}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,action:u32,p:usize,b:usize)->u32{
 if raw.is_null()||!(83..=86).contains(&site){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};let a=action&255;let key=action&!255;let active=std::cell::Cell::new(None);
 match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,site,a,key,p,b,&active))){Ok(v)=>v,Err(_)=>{let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g||active.get()!=Some(stamp(&c)){return POISONED;}if a==2{if !reserve_bound(&c,g,n,parent,site,key,p){return POISONED;}}else{let Some(i)=row(&c,n,parent,site,key)else{return POISONED;};let r=c.mov_controls.rows[i];if !(valid(r,a,p,b,c.faulted)||(a==3&&r.ticket.status==2&&r.ticket.pointer==p&&r.ticket.counts.bytes==b)){return POISONED;}if matches!(a,4..=6){c.mov_controls.rows[i].ticket.status=3;if a==5{c.mov_controls.pending_frees+=1;}if a==6{c.mov_controls.frees[(site-83)as usize]+=1;}}}fail(&mut c,99,a>=4)}}
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,site:u32,a:u32,key:u32,p:usize,b:usize,active:&std::cell::Cell<Option<Stamp>>)->u32{
 let k=(site-83)as usize;if b!=REQUESTS[k]||!matches!(a,2..=6){return POISONED;}
 let expected={let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g{return POISONED;}if a==2{if !reserve_bound(&c,g,n,parent,site,key,p){return POISONED;}}else{let Some(i)=row(&c,n,parent,site,key)else{return POISONED;};if !valid(c.mov_controls.rows[i],a,p,b,c.faulted){return POISONED;}}let s=stamp(&c);active.set(Some(s));s};
 #[cfg(test)]match a{4=>hook(&AFTER_NULL,site),5=>hook(&AFTER_PENDING_FREE,site),6=>hook(&AFTER_FREE,site),_=>{}}
 #[cfg(feature="backend-verification")]let refused=a==6&&crate::s1a_verification::after_mov_controls_free(g,site);
 #[cfg(not(feature="backend-verification"))]let refused=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.generation!=g||stamp(&c)!=expected{return POISONED;}
 if a==2{
  if !reserve_bound(&c,g,n,parent,site,key,p){return POISONED;}if c.faulted{if let Some(e)=c.first_codec_retirement{c.mov_controls.blocked_retirement.get_or_insert(e);c.mov_controls.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}return POISONED;}
  #[cfg(test)]let refuse=take(&REFUSE_RESERVE,site);#[cfg(not(test))]let refuse=false;
  let at=c.mov_controls.rows.iter().position(|r|r.serial==0);
  if refuse||at.is_none()||c.mov_controls.counts().2!=0||c.mov_controls.site_counts(site).1>=LIMITS[k]||c.mov_controls.counts().0.checked_add(b).is_none_or(|v|v>GRANT){let e=Fault::new(LIMIT,"AAC-LC/ALAC controls allocation grant");c.mov_controls.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;}
  let Some(serial)=c.mov_controls.next_serial.checked_add(1).filter(|s|*s<=0x00ff_ffff)else{let e=Fault::new(LIMIT,"AAC-LC/ALAC controls serial exhausted");c.mov_controls.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;};let new_key=serial<<8;let i=at.unwrap();c.mov_controls.next_serial=serial;
  c.mov_controls.rows[i]=Row{ticket:Ticket::reserve(b),nonce:n,parent,serial:new_key,ancestor:key,site};c.mov_controls.peak[k]=c.mov_controls.peak[k].max(c.mov_controls.site_counts(site).1);c.mov_controls.peak_bytes=c.mov_controls.peak_bytes.max(c.mov_controls.counts().0);
  let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(&BEFORE_ALLOC,site);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if c.generation==g&&!c.faulted&&reserve_bound(&c,g,n,parent,site,key,p)&&stamp(&c)==s{new_key}else{POISONED};
 }
 let Some(i)=row(&c,n,parent,site,key)else{return POISONED;};let r=c.mov_controls.rows[i];if !valid(r,a,p,b,c.faulted){return POISONED;}
 match a{
  3=>{c.mov_controls.rows[i].ticket.pointer=p;#[cfg(test)]let refuse=take(&REFUSE_COMMIT,site);#[cfg(not(test))]let refuse=false;if c.faulted||refuse{return fail(&mut c,a,a>=4);}c.mov_controls.rows[i].ticket.status=2;c.mov_controls.rows[i].ticket.counts.pending=0;c.mov_controls.creates[k]+=1;let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(&AFTER_COMMIT,site);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if c.generation==g&&!c.faulted&&stamp(&c)==s{0}else{POISONED};},
  4=>{#[cfg(test)]let refuse=take(&REFUSE_ROLLBACK,site);#[cfg(not(test))]let refuse=false;if refuse{c.mov_controls.rows[i].ticket.status=3;return fail(&mut c,a,a>=4);}c.mov_controls.rows[i]=Row::ZERO;c.mov_controls.rollbacks+=1;},
  5=>{c.mov_controls.rows[i].ticket.status=3;c.mov_controls.pending_frees+=1;c.mov_controls.retirement_failed=true;},
  6=>{c.mov_controls.frees[k]+=1;#[cfg(test)]let refuse=take(&REFUSE_CREDIT,site);#[cfg(not(test))]let refuse=false;if refuse||refused{c.mov_controls.rows[i].ticket.status=3;return fail(&mut c,a,a>=4);}c.mov_controls.rows[i]=Row::ZERO;},_=>unreachable!()
 }0
}
#[cfg(test)]pub type Hook=std::cell::RefCell<Option<(u32,Box<dyn FnOnce()>)>>;
#[cfg(test)]fn hook(h:&'static std::thread::LocalKey<Hook>,site:u32){let f=h.with(|v|{let mut v=v.borrow_mut();if v.as_ref().is_some_and(|x|x.0==site){v.take().map(|x|x.1)}else{None}});if let Some(f)=f{f();}}
#[cfg(test)]fn take(v:&'static std::thread::LocalKey<std::cell::Cell<u32>>,site:u32)->bool{v.with(|v|if v.get()==site{v.set(0);true}else{false})}
#[cfg(test)]std::thread_local!{
 pub static REFUSE_RESERVE:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_COMMIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_ROLLBACK:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_CREDIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
}
