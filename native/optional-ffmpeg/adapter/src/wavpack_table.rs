//! GPL-3.0-only. Original WavPack pointer-table realloc tickets, including in-place consumption.
use crate::{backing::{Counts,Ledger},decode::Fault,opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const MAX:usize=144;
pub const GRANT:usize=280;
unsafe extern "C" {
 fn kp_wavpack_table_sizes_v1(out:*mut[u32;8])->i32;
 #[cfg(test)] pub fn kp_wavpack_table_grow_v1(ctx:*mut ffmpeg_sys_next::AVCodecContext,count:u32)->i32;
 #[cfg(test)] pub fn kp_wavpack_table_view_v1(ctx:*mut ffmpeg_sys_next::AVCodecContext,out:*mut[u64;8])->i32;
}
pub fn sizes()->Result<(),Fault>{let mut v=[32,1,0,0,0,0,0,0];if unsafe{kp_wavpack_table_sizes_v1(&mut v)}!=0||v!=[32,1,8,18,144,280,80,24]{return Err(Fault::new(POISONED,"WavPack table layout v1"));}Ok(())}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Table {
 pub rows:[Ticket;2],pub serials:[u32;2],pub next_serial:u32,
 pub nonce:u64,pub parent:usize,
 pub creates:u64,pub frees:u64,pub consumes:u64,pub rollbacks:u64,pub pending_frees:u64,
 pub peak_bytes:usize,pub peak_count:usize,
 pub primary:Option<Fault>,pub retirement:Option<Fault>,pub retirement_failed:bool,
}
impl Table {
 pub const ZERO:Self=Self{rows:[Ticket::ZERO;2],serials:[0;2],next_serial:0,nonce:0,parent:0,creates:0,frees:0,consumes:0,rollbacks:0,pending_frees:0,peak_bytes:0,peak_count:0,primary:None,retirement:None,retirement_failed:false};
 pub fn retired(&self)->bool{self.rows.iter().all(|t|t.counts.retired())}
 pub fn counts(&self)->(usize,usize,usize){self.rows.iter().fold((0,0,0),|(b,c,p),t|(b+t.counts.bytes,c+t.counts.count,p+t.counts.pending))}
}
impl Default for Table{fn default()->Self{Self::ZERO}}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.wavpack_table.primary.or(if cleanup{c.wavpack_table.retirement}else{None})}
fn bound(c:&Counts,g:u64,n:u64,parent:usize)->bool{crate::common_root::matches(c,g,n,parent)}
fn family(c:&Counts,n:u64,parent:usize)->bool{c.wavpack_table.nonce==n&&c.wavpack_table.parent==parent}
fn fail(c:&mut Counts,a:u32,cleanup:bool)->u32{let e=Fault::new(POISONED,match a{3=>"WavPack table commit invariant",4=>"WavPack table rollback invariant",6=>"WavPack table credit invariant",7=>"WavPack table consumed credit invariant",99=>"WavPack table callback panic",_=>"WavPack table original ticket invariant"});c.faulted=true;if cleanup{c.wavpack_table.retirement_failed=true;c.wavpack_table.retirement.get_or_insert(e);c.common.retirement.get_or_insert(e);c.first_codec_retirement.get_or_insert(e);}else{c.wavpack_table.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}POISONED}
fn ticket(c:&Counts,a:u32,key:u32,p:usize,b:usize)->Option<usize>{c.wavpack_table.rows.iter().enumerate().position(|(i,t)|key!=0&&c.wavpack_table.serials[i]==key&&t.counts.bytes==b&&b!=0&&match a{3=>t.status==1,4=>t.status==1&&p==0,5=>c.faulted&&matches!(t.status,1|2)&&t.pointer==p&&p!=0,1|6|7=>t.status==2&&t.pointer==p&&p!=0,_=>false})}
type Stamp=([Ticket;2],[u32;2],u32,u64,usize);
fn stamp(c:&Counts)->Stamp{let t=&c.wavpack_table;(t.rows,t.serials,t.next_serial,t.nonce,t.parent)}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,action:u32,p:usize,b:usize)->u32{
 if raw.is_null(){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};let a=action&255;let key=action&!255;let active=std::cell::Cell::new(None);
 match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,a,key,p,b,&active))){Ok(v)=>v,Err(_)=>{let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !bound(&c,g,n,parent)||!family(&c,n,parent)||active.get()!=Some(stamp(&c)){return POISONED;}if matches!(a,4|5|6|7){let Some(i)=ticket(&c,a,key,p,b)else{return POISONED;};c.wavpack_table.rows[i].status=3;match a{5=>c.wavpack_table.pending_frees+=1,6=>c.wavpack_table.frees+=1,7=>c.wavpack_table.consumes+=1,_=>{}}}fail(&mut c,99,a>=4)}}
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,a:u32,key:u32,p:usize,b:usize,active:&std::cell::Cell<Option<Stamp>>)->u32{
 let expected={let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !bound(&c,g,n,parent)||(a==2&&(b==0||b>MAX||b%8!=0)){return POISONED;}
  if a==1&&key==0&&p==0&&b==0{return if c.wavpack_table.retired()&&!c.faulted{0}else{POISONED};}
  if !matches!(a,1..=7)||(a!=2&&(!family(&c,n,parent)||ticket(&c,a,key,p,b).is_none())){return POISONED;}
  let s=stamp(&c);active.set(Some(s));s};
 #[cfg(test)]match a{4=>hook(&AFTER_NULL),5=>hook(&AFTER_PENDING_FREE),6=>hook(&AFTER_FREE),7=>hook(&AFTER_CONSUMED),_=>{}}
 #[cfg(feature="backend-verification")]let refused=a==6&&crate::s1a_verification::after_wavpack_table_free(g);
 #[cfg(not(feature="backend-verification"))]let refused=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !bound(&c,g,n,parent)||stamp(&c)!=expected||(a!=2&&!family(&c,n,parent)){return POISONED;}
 if a==1{return if !c.faulted{0}else{POISONED};}
 if a==2{
  if c.faulted{if let Some(e)=c.wavpack_table.retirement{c.wavpack_table.primary.get_or_insert(e);c.common.primary.get_or_insert(e);}return POISONED;}
  if key!=0||p!=0||!matches!(c.common.phase,2|3){return fail(&mut c,a,false);}
  if !c.wavpack_table.retired()&&!family(&c,n,parent){return fail(&mut c,a,false);}
  let old=c.wavpack_table.rows.iter().find(|t|t.status==2).map_or(0,|t|t.counts.bytes);
  #[cfg(test)]let refuse=REFUSE_RESERVE.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;
  let at=c.wavpack_table.rows.iter().position(|t|t.counts.retired());
  if refuse||b!=old+8||b>MAX||at.is_none()||c.wavpack_table.rows.iter().any(|t|t.status==1)||c.wavpack_table.counts().0.checked_add(b).is_none_or(|v|v>GRANT){let e=Fault::new(LIMIT,"WavPack table allocation grant");c.wavpack_table.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;}
  let Some(serial)=c.wavpack_table.next_serial.checked_add(1).filter(|s|*s<=0x00ff_ffff)else{let e=Fault::new(LIMIT,"WavPack table serial exhausted");c.wavpack_table.primary.get_or_insert(e);c.common.primary.get_or_insert(e);return LIMIT;};let key=serial<<8;let i=at.unwrap();
  c.wavpack_table.next_serial=serial;c.wavpack_table.rows[i]=Ticket::reserve(b);c.wavpack_table.serials[i]=key;c.wavpack_table.nonce=n;c.wavpack_table.parent=parent;
  let(bytes,count,_)=c.wavpack_table.counts();c.wavpack_table.peak_bytes=c.wavpack_table.peak_bytes.max(bytes);c.wavpack_table.peak_count=c.wavpack_table.peak_count.max(count);let s=stamp(&c);active.set(Some(s));drop(c);
  #[cfg(test)]hook(&BEFORE_ALLOC);
  let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if bound(&c,g,n,parent)&&family(&c,n,parent)&&!c.faulted&&stamp(&c)==s{key}else{POISONED};
 }
 let Some(i)=ticket(&c,a,key,p,b)else{return POISONED;};
 match a{
  3=>{c.wavpack_table.rows[i].pointer=p;#[cfg(test)]let refuse=REFUSE_COMMIT.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if p==0||c.faulted||refuse{return fail(&mut c,a,false);}c.wavpack_table.rows[i].status=2;c.wavpack_table.rows[i].counts.pending=0;c.wavpack_table.creates+=1;let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(&AFTER_COMMIT);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if bound(&c,g,n,parent)&&family(&c,n,parent)&&!c.faulted&&stamp(&c)==s{0}else{POISONED};},
  4=>{#[cfg(test)]let refuse=REFUSE_ROLLBACK.with(|v|v.replace(false));#[cfg(not(test))]let refuse=false;if refuse{c.wavpack_table.rows[i].status=3;return fail(&mut c,a,true);}c.wavpack_table.rows[i]=Ticket::ZERO;c.wavpack_table.serials[i]=0;c.wavpack_table.rollbacks+=1;},
  5=>{c.wavpack_table.rows[i].status=3;c.wavpack_table.pending_frees+=1;},
  6|7=>{if a==6{c.wavpack_table.frees+=1;}else{c.wavpack_table.consumes+=1;}#[cfg(test)]let refuse=if a==6{REFUSE_CREDIT.with(|v|v.replace(false))}else{REFUSE_CONSUMED.with(|v|v.replace(false))};#[cfg(not(test))]let refuse=false;if refuse||refused{c.wavpack_table.rows[i].status=3;return fail(&mut c,a,true);}c.wavpack_table.rows[i]=Ticket::ZERO;c.wavpack_table.serials[i]=0;},_=>unreachable!()
 }
 if c.wavpack_table.retired(){c.wavpack_table.nonce=0;c.wavpack_table.parent=0;}0
}
#[cfg(test)]type Hook=std::cell::RefCell<Option<Box<dyn FnOnce()>>>;
#[cfg(test)]fn hook(h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|v.borrow_mut().take());if let Some(f)=f{f();}}
#[cfg(test)]std::thread_local!{
 pub static REFUSE_RESERVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_COMMIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_ROLLBACK:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CREDIT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static REFUSE_CONSUMED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_CONSUMED:Hook=const{std::cell::RefCell::new(None)};
}
