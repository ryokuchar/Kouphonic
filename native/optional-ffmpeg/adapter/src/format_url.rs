//! GPL-3.0-only. One original one-byte empty input URL; not general metadata.
use crate::{backing::{Counts,Ledger,Owner},codec_root::CodecCounts,decode::Fault};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::{cell::Cell,ffi::c_void};
pub const REQUEST:usize=1;
pub const NATIVE_REGISTRY:usize=152;
pub type Event=unsafe extern "C" fn(*mut c_void,u64,u64,u64,usize,u32,usize,usize)->u32;
#[repr(C)] #[derive(Clone,Copy)]
pub struct Input {pub size:u32,pub version:u32,pub event:Option<Event>,pub ledger:*mut c_void,pub generation:u64,pub constructor:u64,pub work:u64,pub parent:usize}
unsafe extern "C" {
 pub fn kp_avformat_open_input_empty_url_owned_v1(input:*const Input,context:*mut *mut ffmpeg_sys_next::AVFormatContext,format:*const ffmpeg_sys_next::AVInputFormat,options:*mut *mut ffmpeg_sys_next::AVDictionary,entered:*mut u32)->i32;
 fn kp_format_url_sizes_v1(out:*mut [u32;16])->i32;
}

pub fn sizes()->Result<(),Fault>{
 let mut v=[0;16];v[0]=64;v[1]=1;
 if unsafe{kp_format_url_sizes_v1(&mut v)}!=0 || v!=[64,1,1,56,72,152,2,632,0,0,0,0,0,0,0,0] || size_of::<Input>()!=56 {return Err(Fault::new(POISONED,"Format URL native layout"));}Ok(())
}
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct Family {
 pub counts:CodecCounts,pub parent:usize,pub pointer:usize,
 pub nonce:u64,pub next_nonce:u64,pub work:u64,pub next_work:u64,
 pub phase:u32,pub status:u32,pub attempts:u32,pub dead:bool,pub work_done:bool,
 pub creates:u64,pub frees:u64,pub nulls:u64,pub parents:u64,
 pub primary:Option<Fault>,pub retirement:Option<Fault>,
}
impl Family {
 pub const ZERO:Self=Self{counts:CodecCounts::ZERO,parent:0,pointer:0,nonce:0,next_nonce:0,work:0,next_work:0,phase:0,status:0,attempts:0,dead:false,work_done:false,creates:0,frees:0,nulls:0,parents:0,primary:None,retirement:None};
 pub fn retired(self)->bool{self.phase==0&&self.counts.retired()&&(self.nonce==0||self.work_done)}
}
pub fn issue(o:Owner,parent:usize)->Result<Input,Fault>{
 #[cfg(feature="backend-verification")]crate::url_verification::before_issue(o);
 sizes()?;let mut c=o.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
 if c.generation!=o.generation{return Err(Fault::new(POISONED,"Format URL issue generation"));}
 if c.faulted||!c.format_url.retired()||c.format.bytes!=632||c.format.count!=1||c.format.pending!=0||parent==0||c.format_default.parent!=parent||c.format_default.phase!=3||!c.format_default.work_done||c.format_default.dead||c.format_default.primary.or(c.format_default.retirement).is_some(){return Err(Fault::new(POISONED,"Format URL constructor ownership"));}
 let nonce=c.format_url.next_nonce.checked_add(1).ok_or(Fault::new(LIMIT,"Format URL constructor exhausted"))?;
 let work=c.format_url.next_work.checked_add(1).ok_or(Fault::new(LIMIT,"Format URL work exhausted"))?;
 let f=&mut c.format_url;f.nonce=nonce;f.next_nonce=nonce;f.work=work;f.next_work=work;f.parent=parent;f.pointer=0;f.phase=1;f.status=0;f.attempts=0;f.dead=false;f.work_done=false;f.primary=None;f.retirement=None;
 Ok(Input{size:56,version:1,event:Some(event),ledger:(o.ledger as *const Ledger).cast_mut().cast(),generation:o.generation,constructor:nonce,work,parent})
}
// Ordinary callers retain the original operational-or-retirement result.
pub fn returned(o:Owner,input:Input,code:i32,p:usize)->Result<(),Fault>{
 match complete_return(o,input,code,p)?{Some(retirement)=>Err(retirement),None=>Ok(())}
}
// Owned-open must classify its genuine native result before later retirement.
// Complete authentication/work exactly once; debt stays on the original Family.
pub fn returned_operation(o:Owner,input:Input,code:i32,p:usize)->Result<(),Fault>{
 complete_return(o,input,code,p).map(|_|())
}
fn complete_return(o:Owner,input:Input,code:i32,p:usize)->Result<Option<Fault>,Fault>{
 // The issued envelope is authority: equal counters from another ledger/generation
 // must not complete this owner's work, even after its parent has retired.
 if input.size!=size_of::<Input>() as u32 || input.version!=1 ||
    input.ledger!=(o.ledger as *const Ledger).cast_mut().cast::<c_void>() ||
    input.generation==0 || input.generation!=o.generation || input.parent==0 ||
    input.constructor==0 || input.work==0 ||
    !input.event.is_some_and(|f|std::ptr::fn_addr_eq(f,event as Event)) {
  return Err(Fault::new(POISONED,"Format URL return capability"));
 }
 let mut c=o.ledger.0.lock().unwrap_or_else(|e|e.into_inner());let f=c.format_url;
 if c.generation!=o.generation||f.nonce!=input.constructor||f.work!=input.work||f.parent!=input.parent||f.work_done{return Err(Fault::new(POISONED,"Format URL return identity"));}
 if code<0&&f.phase==1&&f.counts.retired(){c.format_url.phase=0;}
 c.format_url.work_done=true;
 if let Some(e)=c.format_url.primary{return Err(e);}
 if code>=0&&(p==0||f.parent!=p||f.phase!=3||f.attempts!=1||f.status!=2){poison(&mut c,"Format URL return invariant",false);}
 if let Some(e)=c.format_url.primary{return Err(e);}Ok(c.format_url.retirement)
}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.format_url.primary.or(if cleanup{c.format_url.retirement}else{None})}
fn poison(c:&mut Counts,message:&'static str,cleanup:bool)->u32{let e=Fault::new(POISONED,message);c.faulted=true;if cleanup{c.format_url.retirement.get_or_insert(e);}else{c.format_url.primary.get_or_insert(e);}POISONED}
type Stamp=(Family,crate::format_root::FormatCounts,u64,bool);
fn stamp(c:&Counts)->Stamp{(c.format_url,c.format,c.generation,c.faulted)}
fn valid(c:&Counts,g:u64,n:u64,w:u64,parent:usize,a:u32,key:u32,p:usize,b:usize)->bool{
 let f=c.format_url;
 if c.generation!=g||n==0||w==0||f.nonce!=n||f.work!=w||f.phase==0||c.format.bytes!=632||c.format.count!=1{return false;}
 if matches!(a,1..=4)&&f.primary.or(f.retirement).is_some(){return false;}
 if f.parent!=parent{return false;}
 match a {
  1=>f.phase==1&&parent!=0&&key==0&&p==0&&b==0&&!f.work_done&&!c.faulted,
  3=>f.phase==3&&parent!=0&&f.attempts==0&&f.status==0&&key==0&&p==0&&b==1&&!f.work_done&&!c.faulted,
  4=>f.phase==3&&key==256&&f.status==1&&b==1&&p!=0&&(f.pointer==0||f.pointer==p)&&!f.work_done,
  5=>f.phase==3&&key==0&&f.status==1&&b==1&&p==0&&f.pointer==0&&!f.work_done,
  6=>key==256&&matches!(f.status,1|2)&&p!=0&&f.pointer==p&&b==1&&!f.dead,
  7=>key==256&&f.status==2&&p!=0&&f.pointer==p&&b==1&&!f.dead,
  8=>key==256&&matches!(f.status,1|2)&&p!=0&&f.pointer==p&&b==1&&!f.dead,
  9=>key==0&&p==0&&b==0&&matches!(f.phase,2|3),
  10=>key==0&&p==0&&b==0&&f.phase==1&&parent!=0,
  11=>f.phase==3&&key==0&&p==f.pointer&&b==1,
  _=>false,
 }
}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,w:u64,parent:usize,action:u32,p:usize,b:usize)->u32{
 if raw.is_null(){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};let a=action&255;let key=action&!255;let active=Cell::new(None);
 match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,w,parent,a,key,p,b,&active))){Ok(v)=>v,Err(_)=>{
  let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if active.get()!=Some(stamp(&c)){return POISONED;}
  if matches!(a,5|7|8){c.format_url.status=3;}
  poison(&mut c,"Format URL callback panic",matches!(a,5..=9))
 }}
}
fn process(l:&Ledger,g:u64,n:u64,w:u64,parent:usize,a:u32,key:u32,p:usize,b:usize,active:&Cell<Option<Stamp>>)->u32{
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());
 // This rejection must precede hooks, fault latching and every current-owner write.
 if !valid(&c,g,n,w,parent,a,key,p,b){return POISONED;}
 if a==6{return 0;}
 match a {
  1=>c.format_url.phase=3,
  3=>{
   #[cfg(test)]let refuse=REFUSE_RESERVE.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
   if refuse{c.format_url.primary=Some(Fault::new(LIMIT,"Format URL allocation grant"));return LIMIT;}
   c.format_url.attempts=1;c.format_url.status=1;c.format_url.counts=CodecCounts{bytes:1,count:1,pending:1,peak_bytes:1,peak_count:1};
  },
  4=>{
   c.format_url.pointer=p;
   #[cfg(test)]let refuse=REFUSE_COMMIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
   if refuse{return poison(&mut c,"Format URL commit invariant",false);}
   c.format_url.status=2;c.format_url.counts.pending=0;c.format_url.creates+=1;
  },
  5=>c.format_url.nulls+=1,
  7|8=>{c.format_url.dead=true;c.format_url.frees+=1;},
  9=>{c.format_url.parents+=1;if c.format_url.counts.retired(){c.format_url.phase=0;}else{c.format_url.phase=4;return poison(&mut c,"Format URL parent pinned",true);}},
  10=>{c.format_url.primary=Some(Fault::new(LIMIT,"Format URL native registry full"));c.format_url.phase=0;return LIMIT;},
  11=>return poison(&mut c,"Format URL original field changed",false),
  _=>return POISONED,
 }
 let expected=stamp(&c);active.set(Some(expected));drop(c);
 #[cfg(test)]match a{3=>hook(&BEFORE_ALLOC),4=>hook(&AFTER_COMMIT),5=>hook(&AFTER_NULL),7|8=>hook(&AFTER_FREE),9=>hook(&AFTER_PARENT),_=>{}}
 #[cfg(feature="backend-verification")]let refused_native=a==7&&crate::s1a_verification::after_stream_objects_free(g,109);
 #[cfg(feature="backend-verification")]let refused_null=a==5&&crate::url_verification::after_null(g);
 #[cfg(feature="backend-verification")]if a==3{crate::url_verification::before_alloc(g);}
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if stamp(&c)!=expected{return POISONED;}
 match a {
  5=>{
   #[cfg(test)]let refuse=REFUSE_ROLLBACK.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
   #[cfg(feature="backend-verification")]if refused_null{c.format_url.status=3;return poison(&mut c,"Format URL rollback invariant",true);}
   if refuse{c.format_url.status=3;return poison(&mut c,"Format URL rollback invariant",true);}
   c.format_url.counts=CodecCounts::ZERO;c.format_url.status=0;
  },
  7=>{
   #[cfg(test)]let refuse=REFUSE_CREDIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
   #[cfg(feature="backend-verification")]if refused_native{c.format_url.status=3;return poison(&mut c,"Format URL credit invariant",true);}
   if refuse{c.format_url.status=3;return poison(&mut c,"Format URL credit invariant",true);}
   c.format_url.counts=CodecCounts::ZERO;c.format_url.status=0;c.format_url.pointer=0;
  },
  8=>c.format_url.status=3,
  _=>{},
 }
 if a==3{256}else{0}
}
#[cfg(test)]pub type Hook=std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)]fn hook(h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|v.borrow_mut().take());if let Some(f)=f{f();}}
#[cfg(test)]std::thread_local!{
 pub static REFUSE_RESERVE:Cell<bool>=const{Cell::new(false)};
 pub static REFUSE_COMMIT:Cell<bool>=const{Cell::new(false)};
 pub static REFUSE_CREDIT:Cell<bool>=const{Cell::new(false)};
 pub static REFUSE_ROLLBACK:Cell<bool>=const{Cell::new(false)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PARENT:Hook=const{std::cell::RefCell::new(None)};
}

pub fn returned_unentered(o:Owner,input:Input,parent:usize)->Result<(),Fault>{
 if input.size!=56||input.version!=1||input.ledger!=(o.ledger as*const Ledger).cast_mut().cast()||input.generation!=o.generation||input.generation==0||input.constructor==0||input.work==0||input.parent==0||input.parent!=parent||!input.event.is_some_and(|f|std::ptr::fn_addr_eq(f,event as Event)){return Err(Fault::new(POISONED,"Format URL unentered capability"));}
 let mut c=o.ledger.0.lock().map_err(|_|Fault::new(POISONED,"URL unentered mutex"))?;let f=c.format_url;
 if c.generation!=o.generation||f.nonce!=input.constructor||f.work!=input.work||f.parent!=parent||f.phase!=1||f.status!=0||f.attempts!=0||f.pointer!=0||!f.counts.retired()||f.work_done||f.primary.or(f.retirement).is_some()||c.format.bytes!=632||c.format.count!=1||c.format.pending!=0||c.format_default.parent!=parent||c.format_default.phase!=3{return Err(Fault::new(POISONED,"Format URL unentered identity/state"));}
 c.format_url.phase=0;c.format_url.work_done=true;Ok(())
}
