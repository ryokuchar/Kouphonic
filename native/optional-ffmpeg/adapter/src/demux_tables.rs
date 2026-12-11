//! GPL-3.0-only. Original demux table requests, with explicit realloc consumption.
use crate::{backing::{Counts,Ledger},decode::Fault,opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const MAX:usize=8*1024*1024;
pub const ROWS:usize=195; // six tables*32 contexts + one realloc successor + two stream tables.
pub const MP4_GRANT:usize=(6*32+1)*MAX+512;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Row{pub ticket:Ticket,pub serial:u32,pub prior:u32,pub site:u32}
impl Row{pub const ZERO:Self=Self{ticket:Ticket::ZERO,serial:0,prior:0,site:0};}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Tables{pub rows:[Row;ROWS],pub next_serial:u32,pub creates:[u64;7],pub frees:[u64;7],pub rollbacks:u64,pub pending_frees:u64,pub consumes:u64,pub peak_bytes:usize,pub peak_count:usize,pub primary:Option<Fault>,pub retirement:Option<Fault>,pub retirement_failed:bool,pub mp4:bool}
impl Tables{
 pub const ZERO:Self=Self{rows:[Row::ZERO;ROWS],next_serial:0,creates:[0;7],frees:[0;7],rollbacks:0,pending_frees:0,consumes:0,peak_bytes:0,peak_count:0,primary:None,retirement:None,retirement_failed:false,mp4:false};
 pub fn counts(&self)->(usize,usize,usize){self.rows.iter().fold((0,0,0),|(b,c,p),r|(b+r.ticket.counts.bytes,c+r.ticket.counts.count,p+r.ticket.counts.pending))}
 pub fn site_counts(&self,site:u32)->(usize,usize,usize){self.rows.iter().filter(|r|r.site&255==site).fold((0,0,0),|(b,c,p),r|(b+r.ticket.counts.bytes,c+r.ticket.counts.count,p+r.ticket.counts.pending))}
 pub fn retired(&self)->bool{self.counts()==(0,0,0)&&!self.retirement_failed}
}
impl Default for Tables{fn default()->Self{Self::ZERO}}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.demux_tables.primary.or(if cleanup{c.demux_tables.retirement}else{None})}
pub fn parent_freed(l:&Ledger)->Result<(),Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.demux_tables.retired(){Ok(())}else{Err(c.demux_tables.primary.or(c.demux_tables.retirement).unwrap_or(Fault::new(POISONED,"Demux tables retirement incomplete")))}}
fn fail(c:&mut Counts,a:u32,cleanup:bool)->u32{let e=Fault::new(POISONED,match a{3=>"Demux tables commit invariant",4=>"Demux tables rollback invariant",6=>"Demux tables credit invariant",7=>"Demux tables consumed credit invariant",99=>"Demux tables callback panic",_=>"Demux tables ticket invariant"});c.faulted=true;if cleanup{c.demux_tables.retirement_failed=true;c.demux_tables.retirement.get_or_insert(e);}else{c.demux_tables.primary.get_or_insert(e);}POISONED}
fn current(c:&Counts,g:u64,n:u64,p:usize)->bool{c.generation==g&&n!=0&&c.stream_objects.nonce==n&&c.stream_objects.parent==p&&c.stream_objects.phase==1}
fn row(c:&Counts,site:u32,key:u32)->Option<usize>{c.demux_tables.rows.iter().position(|r|key!=0&&r.site==site&&r.serial==key)}
fn predecessor(c:&Counts,site:u32,key:u32,p:usize)->bool{if key==0{return p==0&&!c.demux_tables.rows.iter().any(|r|r.site==site&&r.serial!=0);}row(c,site,key).is_some_and(|i|{let r=c.demux_tables.rows[i];r.ticket.status==2&&r.ticket.pointer==p&&p!=0})}
// A native free-then-malloc replacement has no live predecessor. Refused
// retirement deliberately keeps its old row. Record why this allocation is
// rejected, without treating the dead row as valid allocation authority.
fn rejected_replacement(c:&Counts,site:u32,key:u32,p:usize)->Option<Fault>{
 if key!=0||p!=0||!c.faulted||!c.demux_tables.retirement_failed{return None;}
 let fault=c.demux_tables.retirement?;let mut found=false;
 for r in c.demux_tables.rows.iter().filter(|r|r.site==site&&r.serial!=0){
  if r.ticket.status!=3||r.ticket.pointer==0||r.ticket.counts.count!=1||r.ticket.counts.pending!=0||r.ticket.counts.bytes==0{return None;}found=true;
 }
 found.then_some(fault)
}
fn valid(r:Row,a:u32,p:usize,b:usize,faulted:bool)->bool{match a{3=>r.ticket.status==1&&p!=0&&r.ticket.counts.bytes==b,4=>r.ticket.status==1&&p==0&&r.ticket.counts.bytes==b,5=>faulted&&matches!(r.ticket.status,1|2)&&r.ticket.pointer==p&&p!=0&&b==0,6=>r.ticket.status==2&&r.ticket.pointer==p&&p!=0&&b==0,7=>r.ticket.status==4&&r.ticket.pointer==p&&p!=0&&b==0,_=>false}}
type Stamp=([Row;ROWS],u32,bool);
fn stamp(c:&Counts)->Stamp{let t=&c.demux_tables;(t.rows,t.next_serial,t.mp4)}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,action:u32,p:usize,b:usize)->u32{
 if raw.is_null(){return POISONED;}let l=unsafe{&*raw.cast::<Ledger>()};let a=action&255;let key=action&!255;let active=std::cell::Cell::new(None);
 match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,site,a,key,p,b,&active))){Ok(v)=>v,Err(_)=>{let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !current(&c,g,n,parent)||active.get()!=Some(stamp(&c)){return POISONED;}if a!=2{let Some(i)=row(&c,site,key)else{return POISONED;};let r=c.demux_tables.rows[i];if !(valid(r,a,p,b,c.faulted)||(a==3&&r.ticket.status==2&&r.ticket.pointer==p&&r.ticket.counts.bytes==b)){return POISONED;}if matches!(a,4..=7){c.demux_tables.rows[i].ticket.status=3;if a==5{c.demux_tables.pending_frees+=1;}if a==6{c.demux_tables.frees[((site&255)-91)as usize]+=1;}if a==7{c.demux_tables.consumes+=1;}}}fail(&mut c,99,a>=4)}}
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,site:u32,a:u32,key:u32,p:usize,b:usize,active:&std::cell::Cell<Option<Stamp>>)->u32{
 let base=site&255;let group=site>>8;if !(91..=97).contains(&base)||if base==91{group!=0}else{!(1..=32).contains(&group)}||!matches!(a,2..=8){return POISONED;}
 let k=(base-91)as usize;
 let expected={let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !current(&c,g,n,parent)||base!=91&&!c.demux_tables.mp4{return POISONED;}
  if a==8{if key!=0||p==0||b!=0{return POISONED;}return match c.demux_tables.rows.iter().find(|r|r.site==site&&r.ticket.pointer==p&&matches!(r.ticket.status,1|2)){Some(r)=>r.serial|u32::from(r.ticket.status==1),None=>POISONED};}
  if a==2{if b==0||b>if base==91{256}else{MAX}||base==91&&b%8!=0{return POISONED;}
   if !predecessor(&c,site,key,p){if let Some(e)=rejected_replacement(&c,site,key,p){c.demux_tables.primary.get_or_insert(e);}return POISONED;}
  }
  else{let Some(i)=row(&c,site,key)else{return POISONED;};if !valid(c.demux_tables.rows[i],a,p,b,c.faulted){return POISONED;}}
  let s=stamp(&c);active.set(Some(s));s};
 #[cfg(test)]match a{4=>hook(base,&AFTER_NULL),5=>hook(base,&AFTER_PENDING_FREE),6=>hook(base,&AFTER_FREE),7=>hook(base,&AFTER_CONSUME),_=>{}}
 #[cfg(feature="backend-verification")]let refused=matches!(a,6|7)&&crate::s1a_verification::after_demux_tables_free(g,base);#[cfg(not(feature="backend-verification"))]let refused=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !current(&c,g,n,parent)||stamp(&c)!=expected{return POISONED;}
 if a==2{
  if !predecessor(&c,site,key,p){return POISONED;}if c.faulted{if let Some(e)=c.demux_tables.retirement.or(c.stream_objects.retirement){c.demux_tables.primary.get_or_insert(e);}return POISONED;}
  #[cfg(test)]let refuse=take(&REFUSE_RESERVE,base);#[cfg(not(test))]let refuse=false;
  let count=c.demux_tables.rows.iter().filter(|r|r.serial!=0&&r.site&255==base).count();let limit=if base==91{2}else{32+usize::from(key!=0)};
  let at=c.demux_tables.rows.iter().position(|r|r.serial==0);let grant=if c.demux_tables.mp4{MP4_GRANT}else{512};
  if refuse||at.is_none()||count>=limit||c.demux_tables.counts().2!=0||c.demux_tables.counts().0.checked_add(b).is_none_or(|v|v>grant){c.demux_tables.primary.get_or_insert(Fault::new(LIMIT,"Demux tables allocation grant"));return LIMIT;}
  let Some(serial)=c.demux_tables.next_serial.checked_add(1).filter(|s|*s<=0x00ff_ffff)else{c.demux_tables.primary.get_or_insert(Fault::new(LIMIT,"Demux tables serial exhausted"));return LIMIT;};let key_new=serial<<8;c.demux_tables.next_serial=serial;c.demux_tables.rows[at.unwrap()]=Row{ticket:Ticket::reserve(b),serial:key_new,prior:key,site};c.demux_tables.peak_bytes=c.demux_tables.peak_bytes.max(c.demux_tables.counts().0);c.demux_tables.peak_count=c.demux_tables.peak_count.max(c.demux_tables.counts().1);let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(base,&BEFORE_ALLOC);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if current(&c,g,n,parent)&&!c.faulted&&stamp(&c)==s{key_new}else{POISONED};
 }
 let Some(i)=row(&c,site,key)else{return POISONED;};let r=c.demux_tables.rows[i];if !valid(r,a,p,b,c.faulted){return POISONED;}
 match a{
  3=>{c.demux_tables.rows[i].ticket.pointer=p;if r.prior!=0{let Some(old)=row(&c,site,r.prior)else{return fail(&mut c,3,false);};if c.demux_tables.rows[old].ticket.status!=2{return fail(&mut c,3,false);}c.demux_tables.rows[old].ticket.status=4;}
   #[cfg(test)]let refuse=take(&REFUSE_COMMIT,base);#[cfg(not(test))]let refuse=false;if c.faulted||refuse{return fail(&mut c,3,false);}c.demux_tables.rows[i].ticket.status=2;c.demux_tables.rows[i].ticket.counts.pending=0;c.demux_tables.creates[k]+=1;let s=stamp(&c);active.set(Some(s));drop(c);#[cfg(test)]hook(base,&AFTER_COMMIT);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if current(&c,g,n,parent)&&!c.faulted&&stamp(&c)==s{0}else{POISONED};},
  4=>{#[cfg(test)]let refuse=take(&REFUSE_ROLLBACK,base);#[cfg(not(test))]let refuse=false;if refuse{c.demux_tables.rows[i].ticket.status=3;return fail(&mut c,4,true);}c.demux_tables.rows[i]=Row::ZERO;c.demux_tables.rollbacks+=1;},
  5=>{c.demux_tables.rows[i].ticket.status=3;c.demux_tables.pending_frees+=1;c.demux_tables.retirement_failed=true;},
  6|7=>{if a==6{c.demux_tables.frees[k]+=1;}else{c.demux_tables.consumes+=1;}#[cfg(test)]let refuse=take(if a==6{&REFUSE_CREDIT}else{&REFUSE_CONSUME},base);#[cfg(not(test))]let refuse=false;if refuse||refused{c.demux_tables.rows[i].ticket.status=3;return fail(&mut c,a,true);}c.demux_tables.rows[i]=Row::ZERO;},_=>unreachable!()}0
}
#[cfg(test)]pub type Hook=std::cell::RefCell<Option<(u32,Box<dyn FnOnce()>)>>;
#[cfg(test)]fn hook(site:u32,h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|if v.borrow().as_ref().is_some_and(|(s,_)|*s==site){v.borrow_mut().take()}else{None});if let Some((_,f))=f{f();}}
#[cfg(test)]fn take(h:&'static std::thread::LocalKey<std::cell::Cell<u32>>,site:u32)->bool{h.with(|v|if v.get()==site{v.set(0);true}else{false})}
#[cfg(test)]std::thread_local!{pub static REFUSE_RESERVE:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_COMMIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_ROLLBACK:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_CREDIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static REFUSE_CONSUME:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_CONSUME:Hook=const{std::cell::RefCell::new(None)};}
