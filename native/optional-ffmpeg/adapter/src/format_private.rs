//! GPL-3.0-only. Original demux private containing root, not its variable children.
use crate::{backing::{Counts, Ledger}, decode::Fault, opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{FLAC, MP4, WAVPACK, LIMIT, POISONED};
use std::ffi::c_void;
pub const SITE:u32=106;
pub const SUFFIX:usize=48;
pub fn base(kind:u32)->usize{match kind{MP4=>520,FLAC=>32,WAVPACK=>112,_=>0}}
unsafe extern "C"{fn kp_format_private_sizes_v1(out:*mut[u32;8])->i32;}
pub fn sizes()->Result<(),Fault>{let mut v=[32,1,0,0,0,0,0,0];if unsafe{kp_format_private_sizes_v1(&mut v)}!=0||v!=[32,1,520,32,112,48,1,0]{return Err(Fault::new(POISONED,"Format private native layout v1"));}Ok(())}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Private{
 pub ticket:Ticket,pub request:usize,pub serial:u32,pub next_serial:u32,pub used:bool,
 pub creates:u64,pub frees:u64,pub rollbacks:u64,pub pending_frees:u64,
 pub primary:Option<Fault>,pub retirement:Option<Fault>,pub retirement_failed:bool,
}
impl Default for Private{fn default()->Self{Self::ZERO}}
impl Private{
 pub const ZERO:Self=Self{ticket:Ticket::ZERO,request:0,serial:0,next_serial:0,used:false,creates:0,frees:0,rollbacks:0,pending_frees:0,primary:None,retirement:None,retirement_failed:false};
 pub fn counts(&self)->(usize,usize,usize){let c=self.ticket.counts;(c.bytes,c.count,c.pending)}
 pub fn retired(&self)->bool{self.request==0&&self.counts()==(0,0,0)}
 pub fn arm(&mut self,kind:u32){let b=base(kind);self.request=if b==0{0}else{b+SUFFIX};self.used=false;}
}
pub fn parent_freed(l:&Ledger)->Result<(),Fault>{let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());let f=&mut c.format_private;if f.counts()!=(0,0,0)||f.retirement_failed{return Err(f.primary.or(f.retirement).unwrap_or(Fault::new(POISONED,"Format private retirement incomplete")));}f.request=0;f.used=false;Ok(())}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.format_private.primary.or(if cleanup{c.format_private.retirement}else{None})}
fn fail(c:&mut Counts,a:u32,cleanup:bool)->u32{
 let e=Fault::new(POISONED,match a{3=>"Format private commit invariant",4=>"Format private rollback invariant",6=>"Format private credit invariant",99=>"Format private callback panic",_=>"Format private ticket invariant"});
 c.faulted=true;if cleanup{c.format_private.retirement_failed=true;c.format_private.retirement.get_or_insert(e);}else{c.format_private.primary.get_or_insert(e);}POISONED
}
fn current(c:&Counts,g:u64,n:u64,p:usize)->bool{c.generation==g&&n!=0&&c.stream_objects.nonce==n&&c.stream_objects.parent==p&&c.stream_objects.phase==1&&c.format.count==1&&c.format.pending==0&&c.format_private.request!=0}
fn valid(c:&Counts,a:u32,key:u32,p:usize,b:usize)->bool{
 let f=c.format_private;let t=f.ticket;
 if b!=f.request||key==0||key!=f.serial||t.counts.bytes!=b{return false;}
 match a{3=>t.status==1&&p!=0&&(t.pointer==0||t.pointer==p),4=>t.status==1&&p==0&&t.pointer==0,5=>c.faulted&&matches!(t.status,1|2)&&t.pointer==p&&p!=0,6|8=>t.status==2&&t.pointer==p&&p!=0,_=>false}
}
type Stamp=(Private,bool,u64,usize,u32,crate::format_root::FormatCounts);
fn stamp(c:&Counts)->Stamp{(c.format_private,c.faulted,c.stream_objects.nonce,c.stream_objects.parent,c.stream_objects.phase,c.format)}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,action:u32,p:usize,b:usize)->u32{
 if raw.is_null()||site!=SITE{return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};let a=action&255;let key=action&!255;let active=std::cell::Cell::new(None);
 match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,a,key,p,b,&active))){Ok(v)=>v,Err(_)=>{
  let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !current(&c,g,n,parent)||active.get()!=Some(stamp(&c)){return POISONED;}
  if a!=2{if !(valid(&c,a,key,p,b)||(a==3&&c.format_private.serial==key&&c.format_private.ticket.status==2&&c.format_private.ticket.pointer==p&&c.format_private.ticket.counts.bytes==b)){return POISONED;}if matches!(a,4..=6){c.format_private.ticket.status=3;if a==5{c.format_private.pending_frees+=1;}if a==6{c.format_private.frees+=1;}}}
  fail(&mut c,99,a>=4)
 }}
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,a:u32,key:u32,p:usize,b:usize,active:&std::cell::Cell<Option<Stamp>>)->u32{
 let expected={let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !current(&c,g,n,parent)||b!=c.format_private.request||!matches!(a,2..=6|8){return POISONED;}
  if a==2{if key!=0||p!=0{return POISONED;}}else{if !valid(&c,a,key,p,b){return POISONED;}if a==8{return 0;}}
  let s=stamp(&c);active.set(Some(s));s};
 #[cfg(test)]match a{4=>hook(&AFTER_NULL),5=>hook(&AFTER_PENDING_FREE),6=>hook(&AFTER_FREE),_=>{}}
 #[cfg(feature="backend-verification")] let refused_native=a==6&&crate::s1a_verification::after_stream_objects_free(g,106);
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !current(&c,g,n,parent)||stamp(&c)!=expected{return POISONED;}
 if a==2{
  if c.faulted{if let Some(e)=c.format_private.retirement{c.format_private.primary.get_or_insert(e);}return POISONED;}
  #[cfg(test)]let refuse=REFUSE_RESERVE.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
  if refuse||c.format_private.used||c.format_private.counts()!=(0,0,0){c.format_private.primary.get_or_insert(Fault::new(LIMIT,"Format private allocation grant"));return LIMIT;}
  let Some(serial)=c.format_private.next_serial.checked_add(1).filter(|s|*s<=0x00ff_ffff)else{c.format_private.primary.get_or_insert(Fault::new(LIMIT,"Format private serial exhausted"));return LIMIT;};
  let key=serial<<8;let f=&mut c.format_private;f.next_serial=serial;f.serial=key;f.used=true;f.ticket=Ticket::reserve(b);let s=stamp(&c);active.set(Some(s));drop(c);
  #[cfg(test)]hook(&BEFORE_ALLOC);
  let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if current(&c,g,n,parent)&&!c.faulted&&stamp(&c)==s{key}else{POISONED};
 }
 if !valid(&c,a,key,p,b){return POISONED;}
 match a{
  3=>{c.format_private.ticket.pointer=p;
   #[cfg(test)]let refuse=REFUSE_COMMIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
   if c.faulted||refuse{return fail(&mut c,3,false);}c.format_private.ticket.status=2;c.format_private.ticket.counts.pending=0;c.format_private.creates+=1;let s=stamp(&c);active.set(Some(s));drop(c);
   #[cfg(test)]hook(&AFTER_COMMIT);
   let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if current(&c,g,n,parent)&&!c.faulted&&stamp(&c)==s{0}else{POISONED};
  },
  4=>{#[cfg(test)]let refuse=REFUSE_ROLLBACK.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
   if refuse{c.format_private.ticket.status=3;return fail(&mut c,4,true);}c.format_private.ticket=Ticket::ZERO;c.format_private.rollbacks+=1;
  },
  5=>{c.format_private.ticket.status=3;c.format_private.pending_frees+=1;c.format_private.retirement_failed=true;},
  6=>{c.format_private.frees+=1;
   #[cfg(test)]let refuse=REFUSE_CREDIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
   #[cfg(feature="backend-verification")] if refused_native{c.format_private.ticket.status=3;return fail(&mut c,6,true);}
   if refuse{c.format_private.ticket.status=3;return fail(&mut c,6,true);}c.format_private.ticket=Ticket::ZERO;
  },_=>unreachable!()
 }0
}
#[cfg(test)]pub type Hook=std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)]fn hook(h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|v.borrow_mut().take());if let Some(f)=f{f();}}
#[cfg(test)]std::thread_local!{
 pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
}
