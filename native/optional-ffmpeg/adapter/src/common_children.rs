//! GPL-3.0-only. Four selected common containing roots; payloads/properties/refs excluded.
use crate::{backing::Ledger,codec_root::CodecCounts,common_root::{failure,matches},decode::Fault};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
pub const REQUESTS:[usize;4]=[416,104,104,104];
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct Row {pub counts:CodecCounts,pub pointer:usize,pub status:u32,pub reserve_calls:u64,pub creates:u64,pub frees:u64,pub refused_commit_frees:u64}
impl Row {pub const ZERO:Self=Self{counts:CodecCounts::ZERO,pointer:0,status:0,reserve_calls:0,creates:0,frees:0,refused_commit_frees:0};}
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct Children(pub [Row;4]);
impl Children {pub const ZERO:Self=Self([Row::ZERO;4]);pub fn retired(self)->bool{self.0.iter().all(|r|r.counts.retired())}}
fn message(site:u32,action:u32)->&'static str {
 match (site,action){
 (2,2)=>"Common Frame grant",(3,2)=>"Common buffer Packet grant",(4,2)=>"Common input Packet grant",(5,2)=>"Common properties Packet grant",
 (2,3)=>"Common Frame commit invariant",(3,3)=>"Common buffer Packet commit invariant",(4,3)=>"Common input Packet commit invariant",(5,3)=>"Common properties Packet commit invariant",
 (2,4)=>"Common Frame rollback invariant",(3,4)=>"Common buffer Packet rollback invariant",(4,4)=>"Common input Packet rollback invariant",(5,4)=>"Common properties Packet rollback invariant",
 (2,6)=>"Common Frame credit invariant",(3,6)=>"Common buffer Packet credit invariant",(4,6)=>"Common input Packet credit invariant",(5,6)=>"Common properties Packet credit invariant",
 _=>"Common child original ticket"}
}
pub fn process(l:&Ledger,g:u64,n:u64,parent:usize,site:u32,action:u32,pointer:usize,bytes:usize)->u32{
 let Some(index)=site.checked_sub(2).filter(|i|*i<4).map(|i|i as usize) else {
  let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !matches(&c,g,n,parent){return POISONED;}return failure(&mut c,"Common child site",action>=4);
 };
 {let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !matches(&c,g,n,parent){return POISONED;}
  if bytes!=REQUESTS[index]{return failure(&mut c,"Common child request size",action>=4);}
  let row=c.common.children.0[index];if action==6&&(row.status!=2||row.pointer!=pointer){return failure(&mut c,"Common child original free ticket",true);}
 }
 #[cfg(test)] if action==4{hook(&AFTER_NULL,site);}
 #[cfg(test)] if action==5{hook(&AFTER_PENDING_FREE,site);}
 #[cfg(test)] if action==6{hook(&AFTER_FREE,site);}
 #[cfg(feature="backend-verification")] let refuse_native=if action==6{crate::s1a_verification::after_common_child_free(g,site)}else{false};
 #[cfg(not(feature="backend-verification"))] let refuse_native=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !matches(&c,g,n,parent){return POISONED;}
 let row=c.common.children.0[index];
 let result=match action {
  2=>{
   c.common.children.0[index].reserve_calls+=1;
   // A cleanup failure must not invent a new primary LIMIT when the paired
   // second original call site asks for its permit. Preserve native work cause.
   if c.faulted{return POISONED;}
   #[cfg(test)] let refuse=take(&REFUSE_RESERVE,site);#[cfg(not(test))] let refuse=false;
   if c.common.phase!=2||c.common.status!=2||!row.counts.retired()||refuse{c.common.primary.get_or_insert(Fault::new(LIMIT,message(site,2)));return LIMIT;}
   let r=&mut c.common.children.0[index];r.counts=CodecCounts{bytes:bytes,count:1,pending:1,peak_bytes:bytes,peak_count:1};r.status=1;0
  },
  3=>{
   if row.status!=1||pointer==0{return failure(&mut c,"Common child commit ticket",false);}
   c.common.children.0[index].pointer=pointer;
   #[cfg(test)] let refuse=take(&REFUSE_COMMIT,site);#[cfg(not(test))] let refuse=false;
   if c.faulted||refuse{return failure(&mut c,message(site,3),false);}
   let r=&mut c.common.children.0[index];r.counts.pending=0;r.status=2;r.creates+=1;0
  },
  4=>{
   if row.status!=1{return failure(&mut c,"Common child NULL ticket",true);}
   #[cfg(test)] let refuse=take(&REFUSE_ROLLBACK,site);#[cfg(not(test))] let refuse=false;
   if refuse{c.common.children.0[index].status=3;return failure(&mut c,message(site,4),true);}
   let r=&mut c.common.children.0[index];r.counts.bytes=0;r.counts.count=0;r.counts.pending=0;r.status=0;0
  },
  5=>{
   if row.status!=1||row.pointer!=pointer{return failure(&mut c,"Common child pending free ticket",true);}
   let r=&mut c.common.children.0[index];r.status=3;r.refused_commit_frees+=1;0
  },
  6=>{
   if row.status!=2||row.pointer!=pointer{return failure(&mut c,"Common child original free ticket",true);}
   #[cfg(test)] let refuse=take(&REFUSE_CREDIT,site);#[cfg(not(test))] let refuse=false;
   c.common.children.0[index].frees+=1;
   if refuse||refuse_native{c.common.children.0[index].status=3;return failure(&mut c,message(site,6),true);}
   let r=&mut c.common.children.0[index];r.counts.bytes=0;r.counts.count=0;r.counts.pending=0;r.pointer=0;r.status=0;0
  },
  _=>failure(&mut c,"Common child action",action>=4)
 };
 drop(c);
 #[cfg(test)] if action==2&&result==0{hook(&BEFORE_ALLOC,site);}
 result
}
#[cfg(test)] type Hook=std::cell::RefCell<Option<(u32,Box<dyn FnOnce()>)>>;
#[cfg(test)] fn hook(h:&'static std::thread::LocalKey<Hook>,site:u32){let f=h.with(|h|{let mut h=h.borrow_mut();if h.as_ref().is_some_and(|(s,_)|*s==site){h.take().map(|(_,f)|f)}else{None}});if let Some(f)=f{f();}}
#[cfg(test)] fn take(h:&'static std::thread::LocalKey<std::cell::Cell<u32>>,site:u32)->bool{h.with(|v|if v.get()==site{v.set(0);true}else{false})}
#[cfg(test)] std::thread_local!{
 pub static REFUSE_RESERVE:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_COMMIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_ROLLBACK:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static REFUSE_CREDIT:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_PENDING_FREE:Hook=const{std::cell::RefCell::new(None)};
 pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};
}
