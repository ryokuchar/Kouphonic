//! GPL-3.0-only. Actual selected floating AAC extended elements; contained storage once.
use crate::{backing::{Counts,Ledger},decode::Fault,opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const REQUEST:usize=554432;
pub const ROWS:usize=256;
pub const GRANT:usize=REQUEST*ROWS;
unsafe extern "C"{fn kp_aac_element_sizes_v1(out:*mut[u32;8])->i32;}
pub fn sizes()->Result<(),Fault>{let mut v=[32,1,0,0,0,0,0,0];if unsafe{kp_aac_element_sizes_v1(&mut v)}!=0||v!=[32,1,554432,4,64,256,141934592,1]||size_of::<Elements>()!=14472{return Err(Fault::new(POISONED,"AAC element layout v1"));}Ok(())}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Elements{pub rows:[Ticket;ROWS],pub nonce:u64,pub parent:usize,pub creates:u64,pub frees:u64,pub rollbacks:u64,pub pending_frees:u64,pub peak_bytes:usize,pub peak_count:usize,pub primary:Option<Fault>,pub retirement:Option<Fault>,pub retirement_failed:bool}
impl Elements{pub const ZERO:Self=Self{rows:[Ticket::ZERO;ROWS],nonce:0,parent:0,creates:0,frees:0,rollbacks:0,pending_frees:0,peak_bytes:0,peak_count:0,primary:None,retirement:None,retirement_failed:false};pub fn retired(&self)->bool{self.rows.iter().all(|t|t.counts.retired())}pub fn counts(&self)->(usize,usize,usize){self.rows.iter().fold((0,0,0),|(b,c,p),t|(b+t.counts.bytes,c+t.counts.count,p+t.counts.pending))}}
impl Default for Elements{fn default()->Self{Self::ZERO}}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{match l.0.lock(){Ok(c)=>fault(&c,cleanup),Err(_)=>Some(Fault::new(POISONED,"AAC element ledger poisoned"))}}
pub fn fault(c:&Counts,cleanup:bool)->Option<Fault>{c.aac_elements.primary.or(if cleanup{c.aac_elements.retirement}else{None})}
fn bound(c:&Counts,g:u64,n:u64,parent:usize,a:u32)->bool{crate::common_root::matches(c,g,n,parent)&&(a==2||(c.aac_elements.nonce==n&&c.aac_elements.parent==parent&&!c.aac_elements.retired()))}
fn fail(c:&mut Counts,a:u32,cleanup:bool)->u32{let e=Fault::new(POISONED,match a{3=>"AAC element commit invariant",4=>"AAC element rollback invariant",6=>"AAC element credit invariant",99=>"AAC element callback panic",_=>"AAC element original ticket invariant"});c.faulted=true;if cleanup{c.aac_elements.retirement_failed=true;c.aac_elements.retirement.get_or_insert(e);c.common.retirement.get_or_insert(e);c.first_codec_retirement.get_or_insert(e);}else{c.aac_elements.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}POISONED}
fn ticket(c:&Counts,a:u32,p:usize)->Option<usize>{c.aac_elements.rows.iter().position(|t|t.counts.bytes==REQUEST&&match a{3|4=>t.status==1,5=>c.faulted&&matches!(t.status,1|2)&&t.pointer==p,6=>t.status==2&&t.pointer==p,_=>false})}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,a:u32,p:usize,bytes:usize)->u32{if raw.is_null(){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,a,p,bytes))){Ok(v)=>v,Err(_)=>{let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !bound(&c,g,n,parent,a){return POISONED;}if matches!(a,4|5|6){if let Some(i)=ticket(&c,a,p){c.aac_elements.rows[i].status=3;if a==6{c.aac_elements.frees+=1;}if a==5{c.aac_elements.pending_frees+=1;}}}fail(&mut c,99,a>=4)}}}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,a:u32,p:usize,bytes:usize)->u32{
 {let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !bound(&c,g,n,parent,a){return POISONED;}if bytes!=REQUEST||!matches!(a,2|3|4|5|6){return fail(&mut c,a,a>=4);}if a!=2&&ticket(&c,a,p).is_none(){return fail(&mut c,a,a>=4);}}
 #[cfg(test)]match a{4=>hook(&AFTER_NULL),5=>hook(&AFTER_PENDING_FREE),6=>hook(&AFTER_FREE),_=>{}}
 #[cfg(feature="backend-verification")]let refused=a==6&&crate::s1a_verification::after_aac_element_free(g);
 #[cfg(not(feature="backend-verification"))]let refused=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !bound(&c,g,n,parent,a){return POISONED;}
 if a==2{
  if c.faulted{if let Some(e)=c.aac_elements.retirement{c.aac_elements.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}return POISONED;}
  #[cfg(test)]let refuse=REFUSE_RESERVE.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
  if p!=0||!matches!(c.common.phase,2|3){return fail(&mut c,a,false);}
  if !c.aac_elements.retired()&&(c.aac_elements.nonce!=n||c.aac_elements.parent!=parent){return fail(&mut c,a,false);}
  let at=c.aac_elements.rows.iter().position(|t|t.counts.retired());if refuse||at.is_none()||c.aac_elements.rows.iter().any(|t|t.status==1){let e=Fault::new(LIMIT,"AAC element allocation grant");c.aac_elements.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;}
  let i=at.unwrap();c.aac_elements.nonce=n;c.aac_elements.parent=parent;c.aac_elements.rows[i]=Ticket::reserve(REQUEST);let(b,count,_)=c.aac_elements.counts();c.aac_elements.peak_bytes=c.aac_elements.peak_bytes.max(b);c.aac_elements.peak_count=c.aac_elements.peak_count.max(count);drop(c);
  #[cfg(test)]hook(&BEFORE_ALLOC);
  let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if bound(&c,g,n,parent,a)&&!c.faulted&&c.aac_elements.rows[i].status==1{0}else{POISONED};
 }
 let Some(i)=ticket(&c,a,p)else{return POISONED;};
 match a{
  3=>{c.aac_elements.rows[i].pointer=p;#[cfg(test)]let refuse=REFUSE_COMMIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if p==0||c.faulted||refuse{return fail(&mut c,a,false);}c.aac_elements.rows[i].status=2;c.aac_elements.rows[i].counts.pending=0;if !crate::aac_tx::element_commit(l,&c,i,p){return fail(&mut c,a,false);}c.aac_elements.creates+=1;drop(c);#[cfg(test)]hook(&AFTER_COMMIT);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if bound(&c,g,n,parent,a)&&!c.faulted&&ticket(&c,6,p)==Some(i){0}else{POISONED};},
  4=>{#[cfg(test)]let refuse=REFUSE_ROLLBACK.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if refuse{c.aac_elements.rows[i].status=3;return fail(&mut c,a,true);}c.aac_elements.rows[i]=Ticket::ZERO;c.aac_elements.rollbacks+=1;},
  5=>{c.aac_elements.rows[i].status=3;c.aac_elements.pending_frees+=1;},
  6=>{c.aac_elements.frees+=1;#[cfg(test)]let refuse=REFUSE_CREDIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if refuse||refused||!crate::aac_tx::element_retire(l,i,p){c.aac_elements.rows[i].status=3;return fail(&mut c,a,true);}c.aac_elements.rows[i]=Ticket::ZERO;},_=>unreachable!()
 }
 if c.aac_elements.retired(){c.aac_elements.nonce=0;c.aac_elements.parent=0;}
 // Terminal free/rollback intentionally removes the final child witness.
 0
}
#[cfg(test)]type Hook=std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)]fn hook(h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|v.borrow_mut().take());if let Some(f)=f{f();}}
#[cfg(test)]std::thread_local!{pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};}
