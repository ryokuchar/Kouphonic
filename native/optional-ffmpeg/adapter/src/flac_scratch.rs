//! GPL-3.0-only. Serial-owned original FLAC fast buffers and one pending successor.
use crate::{backing::{Counts,Ledger},decode::Fault,opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const LIMITS:[usize;2]=[2228256,557088];
pub const GRANT:usize=5013600;
unsafe extern "C" {fn kp_flac_scratch_sizes_v1(out:*mut[u32;8])->i32;}
pub fn sizes()->Result<(),Fault>{let mut v=[32,1,0,0,0,0,0,0];if unsafe{kp_flac_scratch_sizes_v1(&mut v)}!=0||v!=[32,1,2228256,557088,2,1,5013600,272]||size_of::<Scratch>()!=376{return Err(Fault::new(POISONED,"FLAC scratch layout v1"));}Ok(())}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Scratch {
 pub rows:[Ticket;4],pub serials:[u32;4],pub next_serial:u32,
 pub nonce:u64,pub parent:usize,pub creates:u64,pub frees:u64,pub rollbacks:u64,pub pending_frees:u64,
 pub peak_bytes:usize,pub peak_count:usize,pub primary:Option<Fault>,pub retirement:Option<Fault>,pub retirement_failed:bool,
}
impl Scratch {
 pub const ZERO:Self=Self{rows:[Ticket::ZERO;4],serials:[0;4],next_serial:0,nonce:0,parent:0,creates:0,frees:0,rollbacks:0,pending_frees:0,peak_bytes:0,peak_count:0,primary:None,retirement:None,retirement_failed:false};
 pub fn retired(&self)->bool{self.rows.iter().all(|t|t.counts.retired())}
 pub fn counts(&self)->(usize,usize,usize){self.rows.iter().fold((0,0,0),|(b,c,p),t|(b+t.counts.bytes,c+t.counts.count,p+t.counts.pending))}
}
impl Default for Scratch{fn default()->Self{Self::ZERO}}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{match l.0.lock(){Ok(c)=>c.flac_scratch.primary.or(if cleanup{c.flac_scratch.retirement}else{None}),Err(_)=>Some(Fault::new(POISONED,"FLAC scratch ledger poisoned"))}}
fn bound(c:&Counts,g:u64,n:u64,parent:usize)->bool{crate::common_root::matches(c,g,n,parent)}
fn family(c:&Counts,n:u64,parent:usize)->bool{c.flac_scratch.nonce==n&&c.flac_scratch.parent==parent}
fn fail(c:&mut Counts,a:u32,cleanup:bool)->u32{let e=Fault::new(POISONED,match a{3=>"FLAC scratch commit invariant",4=>"FLAC scratch rollback invariant",6=>"FLAC scratch credit invariant",99=>"FLAC scratch callback panic",_=>"FLAC scratch original ticket invariant"});c.faulted=true;if cleanup{c.flac_scratch.retirement_failed=true;c.flac_scratch.retirement.get_or_insert(e);c.common.retirement.get_or_insert(e);c.first_codec_retirement.get_or_insert(e);}else{c.flac_scratch.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}POISONED}
fn ticket(c:&Counts,role:usize,a:u32,key:u32,p:usize,b:usize)->Option<usize>{
 let candidates=if matches!(a,3|4){[role+2,role+2]}else if a==5{[role+2,role]}else{[role,role]};
 candidates.into_iter().find(|i|{let t=c.flac_scratch.rows[*i];key!=0&&c.flac_scratch.serials[*i]==key&&t.counts.bytes==b&&b!=0&&match a{3|4=>t.status==1,5=>c.faulted&&matches!(t.status,1|2)&&t.pointer==p,1|6=>t.status==2&&t.pointer==p,_=>false}})
}
type Stamp=([Ticket;4],[u32;4],u32);
fn stamp(c:&Counts)->Stamp{(c.flac_scratch.rows,c.flac_scratch.serials,c.flac_scratch.next_serial)}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,action:u32,p:usize,b:usize)->u32{
 if raw.is_null()||!matches!(site,43|44){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};let role=(site-43)as usize;let a=action&255;let key=action&!255;let active=std::cell::Cell::new(None);
 match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,role,a,key,p,b,&active))){Ok(v)=>v,Err(_)=>{let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !bound(&c,g,n,parent)||!family(&c,n,parent)||active.get()!=Some(stamp(&c)){return POISONED;}if matches!(a,4|5|6){let Some(i)=ticket(&c,role,a,key,p,b)else{return POISONED;};c.flac_scratch.rows[i].status=3;if a==6{c.flac_scratch.frees+=1;}if a==5{c.flac_scratch.pending_frees+=1;}}fail(&mut c,99,a>=4)}}
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,role:usize,a:u32,key:u32,p:usize,b:usize,active:&std::cell::Cell<Option<Stamp>>)->u32{
 let expected={let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !bound(&c,g,n,parent){return POISONED;}
  if a==1&&p==0&&b==0&&key==0 {return if c.flac_scratch.rows[role].counts.retired()&&!c.faulted{0}else{POISONED};}
  if a!=2&&(!family(&c,n,parent)||ticket(&c,role,a,key,p,b).is_none()){return POISONED;}
  if !matches!(a,1..=6){return POISONED;}let st=stamp(&c);active.set(Some(st));st};
 #[cfg(test)]match a{4=>hook(&AFTER_NULL),5=>hook(&AFTER_PENDING_FREE),6=>hook(&AFTER_FREE),_=>{}}
 #[cfg(feature="backend-verification")]let refused=a==6&&crate::s1a_verification::after_flac_scratch_free(g,role as u32);
 #[cfg(not(feature="backend-verification"))]let refused=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !bound(&c,g,n,parent)||stamp(&c)!=expected||(a!=2&&!family(&c,n,parent)){return POISONED;}
 if a==1{return if !c.faulted{0}else{POISONED};}
 if a==2{
  if c.faulted{if let Some(e)=c.flac_scratch.retirement{c.flac_scratch.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}return POISONED;}
  #[cfg(test)]let refuse=REFUSE_RESERVE.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
  if key!=0||p!=0||!matches!(c.common.phase,2|3)||(!c.flac_scratch.retired()&&!family(&c,n,parent)){return fail(&mut c,a,false);}
  if refuse||b==0||b>LIMITS[role]||!c.flac_scratch.rows[role+2].counts.retired()||c.flac_scratch.rows.iter().any(|t|t.status==1)||c.flac_scratch.counts().0.checked_add(b).is_none_or(|v|v>GRANT){let e=Fault::new(LIMIT,"FLAC scratch allocation grant");c.flac_scratch.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;}
  let Some(serial)=c.flac_scratch.next_serial.checked_add(1).filter(|s|*s<=0x00ff_ffff)else{return fail(&mut c,a,false);};let key=serial<<8;
  c.flac_scratch.next_serial=serial;c.flac_scratch.rows[role+2]=Ticket::reserve(b);c.flac_scratch.serials[role+2]=key;c.flac_scratch.nonce=n;c.flac_scratch.parent=parent;
  let(bytes,count,_)=c.flac_scratch.counts();c.flac_scratch.peak_bytes=c.flac_scratch.peak_bytes.max(bytes);c.flac_scratch.peak_count=c.flac_scratch.peak_count.max(count);let st=stamp(&c);active.set(Some(st));drop(c);
  #[cfg(test)]hook(&BEFORE_ALLOC);
  let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if bound(&c,g,n,parent)&&family(&c,n,parent)&&!c.faulted&&stamp(&c)==st{key}else{POISONED};
 }
 let Some(i)=ticket(&c,role,a,key,p,b)else{return POISONED;};
 match a{
  3=>{c.flac_scratch.rows[i].pointer=p;#[cfg(test)]let refuse=REFUSE_COMMIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if p==0||c.faulted||refuse||!c.flac_scratch.rows[role].counts.retired(){return fail(&mut c,a,false);}let mut t=c.flac_scratch.rows[i];t.status=2;t.counts.pending=0;c.flac_scratch.rows[role]=t;c.flac_scratch.serials[role]=key;c.flac_scratch.rows[i]=Ticket::ZERO;c.flac_scratch.serials[i]=0;c.flac_scratch.creates+=1;let st=stamp(&c);active.set(Some(st));drop(c);#[cfg(test)]hook(&AFTER_COMMIT);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if bound(&c,g,n,parent)&&family(&c,n,parent)&&!c.faulted&&stamp(&c)==st{0}else{POISONED};},
  4=>{#[cfg(test)]let refuse=REFUSE_ROLLBACK.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if refuse{c.flac_scratch.rows[i].status=3;return fail(&mut c,a,true);}c.flac_scratch.rows[i]=Ticket::ZERO;c.flac_scratch.serials[i]=0;c.flac_scratch.rollbacks+=1;},
  5=>{c.flac_scratch.rows[i].status=3;c.flac_scratch.pending_frees+=1;},
  6=>{c.flac_scratch.frees+=1;#[cfg(test)]let refuse=REFUSE_CREDIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if refuse||refused{c.flac_scratch.rows[i].status=3;return fail(&mut c,a,true);}c.flac_scratch.rows[i]=Ticket::ZERO;c.flac_scratch.serials[i]=0;},_=>unreachable!()
 }
 if c.flac_scratch.retired(){c.flac_scratch.nonce=0;c.flac_scratch.parent=0;}0
}
#[cfg(test)]type Hook=std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)]fn hook(h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|v.borrow_mut().take());if let Some(f)=f{f();}}
#[cfg(test)]std::thread_local!{pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};}
