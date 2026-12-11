//! GPL-3.0-only. Original shared indexes and MOV timing/edit children.
//! Data requests have no footer. SC contents and its later allocation death are distinct.
use crate::{backing::{Counts,Ledger},decode::Fault,opus_pool::Ticket};
use kouphonic_ffmpeg_abi::{LIMIT,POISONED};
use std::ffi::c_void;
pub const MAX:usize=8*1024*1024;
pub const ROWS:usize=100;
pub const MP4_GRANT:usize=ROWS*MAX;
pub const OTHER_GRANT:usize=33*MAX;
pub const INDEX:u32=1;pub const TTS:u32=2;pub const RANGES:u32=3;pub const DURATION:u32=4;
pub const CURRENT:u32=1;pub const LOCAL:u32=2;pub const DETACHED:u32=3;pub const REPLACED:u32=4;
pub const BIND:u32=1;pub const LOOKUP:u32=2;pub const CONTENTS:u32=3;pub const GONE:u32=4;
pub const PREPARE:u32=5;pub const RESERVE:u32=6;pub const COMMIT:u32=7;pub const ROLLBACK:u32=8;pub const CONSUME:u32=9;pub const FREE:u32=10;pub const WORK:u32=11;pub const EDIT_BEGIN:u32=12;pub const EDIT_END:u32=13;pub const TXN_END:u32=14;pub const CHECK:u32=15;
pub const AUTH_REJECTION:u32=0x10000000;
const CLEANUP:u32=512;const NOALLOC:u32=2048;const OVERFLOW:u32=4096;const TOO_BIG:u32=8192;const NOOP_NULL:u32=16384;
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]#[repr(C)]pub struct Message{
 pub size:u32,pub version:u32,pub op:u32,pub kind:u32,pub role:u32,pub flags:u32,
 pub owner:u64,pub id:u64,pub prior:u64,pub scope:u64,pub txn:u64,
 pub pointer:usize,pub aux:usize,pub other:usize,pub bytes:u64,pub old_bytes:u64,
 pub status:u32,pub outcome:u32,pub native_error:i32,pub reserved:u32,
}
impl Message{pub fn new(op:u32)->Self{Self{size:120,version:1,op,..Self::default()}}}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Row{pub ticket:Ticket,pub id:u64,pub owner:u64,pub prior:u64,pub request:usize,pub scope:u64,pub kind:u32,pub role:u32,pub dead:bool,pub commit_failed:bool}
impl Row{pub const ZERO:Self=Self{ticket:Ticket::ZERO,id:0,owner:0,prior:0,request:0,scope:0,kind:0,role:0,dead:false,commit_failed:false};}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Group{pub id:u64,pub pointer:usize,pub birth:u64,pub birth_pointer:usize,pub phase:u32}
impl Group{pub const ZERO:Self=Self{id:0,pointer:0,birth:0,birth_pointer:0,phase:0};}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Edit{pub id:u64,pub owner:u64,pub index_owner:u64,pub old_index:u64,pub old_tts:u64}
impl Edit{pub const ZERO:Self=Self{id:0,owner:0,index_owner:0,old_index:0,old_tts:0};}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Txn{pub id:u64,pub old:u64,pub new:u64,pub scope:u64,pub mode:u32,pub outcome:u32}
impl Txn{pub const ZERO:Self=Self{id:0,old:0,new:0,scope:0,mode:0,outcome:0};}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Indexes{
 pub rows:[Row;ROWS],pub groups:[Group;32],pub edit:Edit,pub txn:Txn,pub next_id:u64,pub mp4:bool,
 pub creates:[u64;4],pub frees:[u64;4],pub consumes:u64,pub rollbacks:u64,pub pending_frees:u64,
 pub group_creates:u64,pub group_gone:u64,pub edit_begins:u64,pub edit_ends:u64,
 pub peak_bytes:usize,pub peak_count:usize,pub peak_detached:usize,
 pub primary:Option<Fault>,pub retirement:Option<Fault>,pub blocked:Option<Fault>,pub work_null:bool,pub stopped:bool,pub retirement_failed:bool,
}
impl Indexes{
 pub const ZERO:Self=Self{rows:[Row::ZERO;ROWS],groups:[Group::ZERO;32],edit:Edit::ZERO,txn:Txn::ZERO,next_id:0,mp4:false,creates:[0;4],frees:[0;4],consumes:0,rollbacks:0,pending_frees:0,group_creates:0,group_gone:0,edit_begins:0,edit_ends:0,peak_bytes:0,peak_count:0,peak_detached:0,primary:None,retirement:None,blocked:None,work_null:false,stopped:false,retirement_failed:false};
 pub fn counts(&self)->(usize,usize,usize){self.rows.iter().fold((0,0,0),|(b,c,p),r|(b+r.ticket.counts.bytes,c+r.ticket.counts.count,p+r.ticket.counts.pending))}
 pub fn kind_counts(&self,k:u32)->(usize,usize,usize){self.rows.iter().filter(|r|r.kind==k).fold((0,0,0),|(b,c,p),r|(b+r.ticket.counts.bytes,c+r.ticket.counts.count,p+r.ticket.counts.pending))}
 pub fn retired(&self)->bool{self.counts()==(0,0,0)&&self.groups.iter().all(|g|g.id==0)&&self.edit.id==0&&self.txn.id==0&&!self.retirement_failed}
}
impl Default for Indexes{fn default()->Self{Self::ZERO}}
unsafe extern "C"{fn kp_mov_index_sizes_v1(out:*mut[u32;16])->i32;}
pub fn sizes()->Result<[u32;16],Fault>{let mut v=[0;16];v[0]=64;v[1]=1;let expected=[64,1,120,8,24,12,16,8,100,32,8388608,40,96,1656,864,524288];if unsafe{kp_mov_index_sizes_v1(&mut v)}!=0||v!=expected||size_of::<Message>()!=120||align_of::<Message>()!=8{return Err(Fault::new(POISONED,"MOV index native layout v1"));}Ok(v)}
pub fn ledger_fault(l:&Ledger,cleanup:bool)->Option<Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());c.mov_index.primary.or(if cleanup{c.mov_index.retirement}else{None})}
pub fn parent_freed(l:&Ledger)->Result<(),Fault>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.mov_index.retired(){Ok(())}else{Err(c.mov_index.primary.or(c.mov_index.retirement).unwrap_or(Fault::new(POISONED,"MOV index retirement incomplete")))}}
fn fail(c:&mut Counts,op:u32,cleanup:bool)->u32{let e=Fault::new(POISONED,match op{COMMIT=>"MOV index commit invariant",ROLLBACK=>"MOV index rollback invariant",CONSUME=>"MOV index consumed credit invariant",FREE=>"MOV index credit invariant",CONTENTS=>"MOV index SC contents incomplete",GONE=>"MOV index SC death invariant",EDIT_END=>"MOV index edit retirement incomplete",99=>"MOV index callback panic",_=>"MOV index ticket invariant"});c.faulted=true;c.mov_index.stopped=true;if cleanup{c.mov_index.retirement_failed=true;c.mov_index.retirement.get_or_insert(e);if !c.mov_index.work_null&&(c.mov_index.edit.id!=0||c.mov_index.txn.id!=0&&c.mov_index.txn.outcome==1){let cause=c.mov_index.retirement.unwrap();c.mov_index.blocked.get_or_insert(cause);c.mov_index.primary.get_or_insert(cause);}}else{c.mov_index.primary.get_or_insert(e);}POISONED}
fn current(c:&Counts,g:u64,n:u64,p:usize)->bool{c.generation==g&&n!=0&&c.stream_objects.nonce==n&&c.stream_objects.parent==p&&c.stream_objects.phase==1}
fn stream(c:&Counts,id:u64,p:Option<usize>)->bool{c.stream_objects.rows.iter().any(|r|r.site==87&&r.serial as u64==id&&id!=0&&r.ancestor==0&&r.ticket.status==2&&r.ticket.pointer!=0&&p.is_none_or(|p|p==r.ticket.pointer)&&r.nonce==c.stream_objects.nonce&&r.parent==c.stream_objects.parent)}
fn group(c:&Counts,id:u64)->Option<usize>{c.mov_index.groups.iter().position(|r|r.id==id&&id!=0)}
fn owner(c:&Counts,m:&Message,cleanup:bool)->bool{if m.kind==INDEX{return stream(c,m.owner,None);}if !c.mov_index.mp4{return false;}group(c,m.owner).is_some_and(|i|if cleanup{matches!(c.mov_index.groups[i].phase,1..=3)}else{c.mov_index.groups[i].phase==1})}
fn at(c:&Counts,id:u64)->Option<usize>{c.mov_index.rows.iter().position(|r|r.id==id&&id!=0)}
fn matches(r:Row,m:&Message)->bool{r.owner==m.owner&&r.kind==m.kind&&r.role==m.role&&r.ticket.pointer==m.pointer&&m.pointer!=0&&(m.id==0||r.id==m.id)&&(r.scope==m.scope||r.scope==0&&m.role==CURRENT)}
fn scope(c:&Counts,m:&Message)->bool{
 match m.role{
  CURRENT=>m.scope==0||edit_ok(c,m),
  LOCAL=>edit_ok(c,m),
  DETACHED=>{let e=c.mov_index.edit;m.scope!=0&&e.id==m.scope&&((m.kind==INDEX&&m.owner==e.index_owner)||(m.kind==TTS&&m.owner==e.owner))},
  REPLACED=>m.scope==0&&c.mov_index.txn.id!=0&&c.mov_index.txn.mode==4,
  _=>false,
 }
}
fn prepared(c:&Counts,m:&Message)->Option<usize>{if !scope(c,m){return None;}c.mov_index.rows.iter().position(|r|matches(*r,m)&&!r.dead&&matches!(r.ticket.status,1|2)&&r.ticket.pointer!=0)}
fn old(c:&Counts,m:&Message)->bool{if m.prior==0{return m.pointer==0&&!c.mov_index.rows.iter().any(|r|r.id!=0&&r.kind==m.kind&&r.owner==m.owner&&r.role==m.role);}at(c,m.prior).is_some_and(|i|{let r=c.mov_index.rows[i];!r.dead&&r.ticket.status==2&&r.ticket.pointer==m.pointer&&r.request as u64==m.old_bytes&&r.kind==m.kind&&r.owner==m.owner&&r.role==m.role})}
fn edit_ok(c:&Counts,m:&Message)->bool{let e=c.mov_index.edit;if m.scope==0{return m.kind!=DURATION&&!(c.mov_index.edit.id!=0&&((m.kind==INDEX&&m.owner==c.mov_index.edit.index_owner)||(m.kind==TTS&&m.owner==c.mov_index.edit.owner)));}e.id==m.scope&&e.id!=0&&if m.kind==INDEX{m.owner==e.index_owner&&m.role==CURRENT}else{m.owner==e.owner&&(m.kind==TTS&&m.role==CURRENT||m.kind==DURATION&&m.role==LOCAL)}}
fn next(c:&mut Counts)->Option<u64>{let id=c.mov_index.next_id.checked_add(1)?;c.mov_index.next_id=id;Some(id)}
fn stop(c:&mut Counts)->u32{if let Some(e)=c.mov_index.retirement.or(c.demux_tables.retirement).or(c.stream_objects.retirement){c.mov_index.blocked.get_or_insert(e);c.mov_index.primary.get_or_insert(e);}c.mov_index.stopped=true;c.mov_index.primary.map_or(POISONED,|e|e.status)}
fn limit(c:&mut Counts,text:&'static str)->u32{c.mov_index.stopped=true;c.mov_index.primary.get_or_insert(Fault::new(LIMIT,text));LIMIT}
type Stamp=(Indexes,[crate::stream_objects::Row;128],u64,usize,u32,u32,u64,bool,crate::format_root::FormatCounts,crate::demux_tables::Tables);
fn stamp(c:&Counts)->Stamp{let s=&c.stream_objects;(c.mov_index,s.rows,s.nonce,s.parent,s.phase,s.next_serial,s.next_nonce,c.faulted,c.format,c.demux_tables)}
fn snapshot(m:&mut Message,r:Row){m.id=r.id;m.bytes=r.request as u64;m.status=r.ticket.status;}
fn rejected_replacement(c:&Counts,m:&Message)->bool{
 if m.size!=120||m.version!=1||m.reserved!=0||m.op!=RESERVE||m.role!=CURRENT||!(1..=3).contains(&m.kind)||m.flags&!255!=0||!matches!(m.flags&255,1..=5)||m.scope!=0||m.bytes>MAX as u64||m.prior!=0||m.pointer!=0||c.mov_index.txn.id!=0||!owner(c,m,false)||!c.mov_index.retirement_failed{return false;}
 let mut found=false;for r in c.mov_index.rows.iter().filter(|r|r.id!=0&&r.kind==m.kind&&r.owner==m.owner&&r.role==CURRENT){if !r.dead||r.ticket.status!=3||r.ticket.counts.pending!=0{return false;}found=true;}found
}
fn valid(c:&Counts,m:&Message)->bool{
 if m.reserved!=0||m.size!=120||m.version!=1||!(1..=15).contains(&m.op){return false;}
 match m.op{
  BIND=>c.mov_index.mp4&&m.pointer!=0&&stream(c,m.prior,Some(m.aux))&&!c.mov_index.groups.iter().any(|r|r.id!=0&&r.pointer==m.pointer),
  LOOKUP=>true,
  CONTENTS|GONE=>group(c,m.owner).is_some_and(|i|{let r=c.mov_index.groups[i];r.pointer==m.pointer&&if m.op==CONTENTS{r.phase==1}else{matches!(r.phase,1..=3)}}),
  EDIT_BEGIN=>c.mov_index.mp4&&c.mov_index.edit.id==0&&c.mov_index.txn.id==0&&group(c,m.owner).is_some_and(|i|c.mov_index.groups[i].phase==1)&&stream(c,m.prior,None)&&[ (INDEX,m.prior,m.pointer),(TTS,m.owner,m.aux)].into_iter().all(|(k,o,p)|if p==0{!c.mov_index.rows.iter().any(|r|r.id!=0&&r.kind==k&&r.owner==o&&r.role==CURRENT)}else{c.mov_index.rows.iter().any(|r|r.kind==k&&r.owner==o&&r.role==CURRENT&&r.ticket.pointer==p&&r.ticket.status==2&&!r.dead)}),
  EDIT_END=>m.scope!=0&&m.scope==c.mov_index.edit.id&&m.owner==c.mov_index.edit.owner&&c.mov_index.txn.id==0,
  TXN_END=>m.txn!=0&&m.txn==c.mov_index.txn.id,
  _=>{
   if !(1..=4).contains(&m.kind)||!(1..=4).contains(&m.role)||!owner(c,m,m.op!=RESERVE&&m.op!=WORK){return false;}
   match m.op{
    PREPARE=>prepared(c,m).is_some(),
    CHECK=>prepared(c,m).is_some_and(|i|c.mov_index.rows[i].request as u64==m.bytes),
    RESERVE=>m.role==(if m.kind==DURATION{LOCAL}else{CURRENT})&&m.bytes<=MAX as u64&&matches!(m.flags&255,1..=5)&&m.flags&!(255|256)==0&&(m.flags&256!=0)==(m.scope!=0)&&edit_ok(c,m)&&old(c,m)&&c.mov_index.txn.id==0,
    COMMIT|ROLLBACK=>m.txn!=0&&m.txn==c.mov_index.txn.id&&m.id==c.mov_index.txn.new&&at(c,m.id).is_some_and(|i|{let r=c.mov_index.rows[i];r.ticket.status==1&&!r.dead&&r.owner==m.owner&&r.kind==m.kind&&r.request as u64==m.bytes&&if m.op==COMMIT{m.pointer!=0}else{m.pointer==0&&r.ticket.pointer==0}}),
    FREE|CONSUME=>at(c,m.id).is_some_and(|i|{let r=c.mov_index.rows[i];scope(c,m)&&matches(r,m)&&!r.dead&&r.request as u64==m.bytes&&if m.op==FREE{matches!(r.ticket.status,1|2)}else{m.outcome==1&&r.ticket.status==4&&m.txn==c.mov_index.txn.id||matches!(m.outcome,2|3)&&r.ticket.status==2&&(m.txn==0||m.txn==c.mov_index.txn.id)}}),
    WORK=>m.native_error==-12&&if m.flags&NOALLOC==0{m.txn!=0&&m.txn==c.mov_index.txn.id&&m.id==c.mov_index.txn.new&&at(c,m.id).is_some_and(|i|c.mov_index.rows[i].ticket.status==1&&c.mov_index.rows[i].ticket.pointer==0)}else{m.id==0&&m.txn==0&&edit_ok(c,m)&&(m.flags&OVERFLOW!=0&&m.aux.checked_mul(m.other).is_none()||m.flags&TOO_BIG!=0&&m.aux>m.other||m.flags&NOOP_NULL!=0&&m.aux<=m.other)},
    _=>false,
   }
  }
 }
}
pub unsafe extern "C" fn event(raw:*mut c_void,g:u64,n:u64,parent:usize,site:u32,action:u32,p:usize,b:usize)->u32{
 if raw.is_null()||site!=224||action!=0||p==0||p%align_of::<Message>()!=0||b!=120{return POISONED;}
 let l=unsafe{&*raw.cast::<Ledger>()};{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !current(&c,g,n,parent){return POISONED;}}
 let original=unsafe{*(p as *const Message)};let mut message=original;let active=std::cell::RefCell::new(None);
 let code=match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||process(l,g,n,parent,&mut message,&active))){Ok(code)=>code,Err(_)=>{
  let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !current(&c,g,n,parent)||active.borrow().as_ref()!=Some(&stamp(&c)){return POISONED;}
  if original.op==COMMIT{if let Some(i)=at(&c,original.id){c.mov_index.rows[i].commit_failed=true;}}
  if original.op==GONE{if let Some(i)=group(&c,original.owner){c.mov_index.groups[i].phase=4;c.mov_index.group_gone+=1;}}
  if matches!(original.op,FREE|CONSUME|ROLLBACK){if let Some(i)=at(&c,original.id){if original.op==FREE&&c.mov_index.rows[i].ticket.status==1{c.mov_index.pending_frees+=1;}c.mov_index.rows[i].dead=true;c.mov_index.rows[i].ticket.status=3;if original.op==FREE{c.mov_index.frees[(original.kind-1)as usize]+=1;}if original.op==CONSUME{c.mov_index.consumes+=1;}}}
  fail(&mut c,99,matches!(original.op,FREE|CONSUME|ROLLBACK|CONTENTS|GONE|EDIT_END))
 }};
 // Stale/rejected callbacks never overwrite the native stack payload.
 if code==0{unsafe{*(p as *mut Message)=message;}}code
}
fn process(l:&Ledger,g:u64,n:u64,parent:usize,m:&mut Message,active:&std::cell::RefCell<Option<Stamp>>)->u32{
 let expected={let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !current(&c,g,n,parent){return POISONED;}if rejected_replacement(&c,m){return stop(&mut c)|AUTH_REJECTION;}if !valid(&c,m){return POISONED;}stamp(&c)};*active.borrow_mut()=Some(expected);
 #[cfg(test)]match m.op{FREE=>hook(m.kind,m.role,&AFTER_FREE),CONSUME=>hook(m.kind,m.role,&AFTER_CONSUME),ROLLBACK=>hook(m.kind,m.role,&AFTER_NULL),GONE=>hook(0,0,&AFTER_SC_FREE),_=>{}}
 #[cfg(feature="backend-verification")]let host_refused=matches!(m.op,FREE|GONE)&&crate::mov_index_verification::after_physical(g,m.op,m.kind,m.role);#[cfg(not(feature="backend-verification"))]let host_refused=false;
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());if !current(&c,g,n,parent)||active.borrow().as_ref()!=Some(&stamp(&c))||!valid(&c,m){return POISONED;}
 match m.op{
  LOOKUP=>{m.owner=c.mov_index.groups.iter().find(|r|r.id!=0&&r.pointer==m.pointer&&r.phase!=4).map_or(0,|r|r.id);},
  BIND=>{if c.faulted||c.mov_index.stopped{return stop(&mut c);}let Some(i)=c.mov_index.groups.iter().position(|r|r.id==0)else{return limit(&mut c,"MOV index SC group grant");};let Some(id)=next(&mut c)else{return limit(&mut c,"MOV index identity exhausted");};c.mov_index.groups[i]=Group{id,pointer:m.pointer,birth:m.prior,birth_pointer:m.aux,phase:1};c.mov_index.group_creates+=1;m.owner=id;},
  CONTENTS=>{let i=group(&c,m.owner).unwrap();let debt=c.mov_index.rows.iter().any(|r|r.id!=0&&r.kind!=INDEX&&r.owner==m.owner);c.mov_index.groups[i].phase=if debt{3}else{2};if debt{return fail(&mut c,CONTENTS,true);}},
  GONE=>{let i=group(&c,m.owner).unwrap();let r=c.mov_index.groups[i];let debt=c.mov_index.rows.iter().any(|r|r.id!=0&&r.kind!=INDEX&&r.owner==m.owner);c.mov_index.group_gone+=1;if r.phase==1||debt||host_refused{c.mov_index.groups[i].phase=4;return fail(&mut c,GONE,true);}c.mov_index.groups[i]=Group::ZERO;},
  PREPARE=>{snapshot(m,c.mov_index.rows[prepared(&c,m).unwrap()]);},
  CHECK=>{if m.flags&CLEANUP==0&&(c.faulted||c.mov_index.stopped){return stop(&mut c);}},
  EDIT_BEGIN=>{
   if c.faulted||c.mov_index.stopped{return stop(&mut c);}let Some(id)=next(&mut c)else{return limit(&mut c,"MOV index identity exhausted");};let mut ids=[0;2];for(j,(k,o,p))in[(INDEX,m.prior,m.pointer),(TTS,m.owner,m.aux)].into_iter().enumerate(){if p!=0{let i=c.mov_index.rows.iter().position(|r|r.kind==k&&r.owner==o&&r.role==CURRENT&&r.ticket.pointer==p&&!r.dead&&r.ticket.status==2).unwrap();ids[j]=c.mov_index.rows[i].id;c.mov_index.rows[i].role=DETACHED;c.mov_index.rows[i].scope=id;}}
   c.mov_index.edit=Edit{id,owner:m.owner,index_owner:m.prior,old_index:ids[0],old_tts:ids[1]};c.mov_index.edit_begins+=1;c.mov_index.peak_detached=c.mov_index.peak_detached.max(ids.iter().filter(|id|**id!=0).count());m.scope=id;m.id=ids[0];m.prior=ids[1];
  },
  EDIT_END=>{if c.mov_index.rows.iter().any(|r|r.id!=0&&r.scope==m.scope&&!r.dead){return fail(&mut c,EDIT_END,true);}c.mov_index.edit=Edit::ZERO;c.mov_index.edit_ends+=1;},
  RESERVE=>{
   if c.faulted||c.mov_index.stopped{return stop(&mut c)|AUTH_REJECTION;}
   #[cfg(test)]let refused=take(&REFUSE_RESERVE,m.kind,m.role);#[cfg(not(test))]let refused=false;
   let slots=if c.mov_index.mp4{100}else{33};let grant=if c.mov_index.mp4{MP4_GRANT}else{OTHER_GRANT};let bytes=(m.bytes as usize).max(1);
   let Some(i)=c.mov_index.rows.iter().position(|r|r.id==0)else{return limit(&mut c,"MOV index allocation grant")|AUTH_REJECTION;};
   if refused||c.mov_index.counts().1>=slots||c.mov_index.counts().2!=0||c.mov_index.counts().0.checked_add(bytes).is_none_or(|n|n>grant){return limit(&mut c,"MOV index allocation grant")|AUTH_REJECTION;}
   let Some(id)=next(&mut c)else{return limit(&mut c,"MOV index identity exhausted")|AUTH_REJECTION;};let Some(txn)=next(&mut c)else{return limit(&mut c,"MOV index identity exhausted")|AUTH_REJECTION;};
   c.mov_index.rows[i]=Row{ticket:Ticket::reserve(bytes),id,owner:m.owner,prior:m.prior,request:m.bytes as usize,scope:if m.role==LOCAL{m.scope}else{0},kind:m.kind,role:m.role,dead:false,commit_failed:false};c.mov_index.txn=Txn{id:txn,old:m.prior,new:id,scope:m.scope,mode:m.flags&255,outcome:0};c.mov_index.peak_bytes=c.mov_index.peak_bytes.max(c.mov_index.counts().0);c.mov_index.peak_count=c.mov_index.peak_count.max(c.mov_index.counts().1);m.id=id;m.txn=txn;
   *active.borrow_mut()=Some(stamp(&c));drop(c);#[cfg(test)]hook(m.kind,m.role,&BEFORE_ALLOC);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if current(&c,g,n,parent)&&active.borrow().as_ref()==Some(&stamp(&c))&&!c.faulted{0}else{POISONED};
  },
  COMMIT=>{
   let i=at(&c,m.id).unwrap();c.mov_index.rows[i].ticket.pointer=m.pointer;let txn=c.mov_index.txn;c.mov_index.txn.outcome=1;
   if txn.old!=0{let old=at(&c,txn.old).unwrap();if txn.mode==4{c.mov_index.rows[old].role=REPLACED;}else{c.mov_index.rows[old].ticket.status=4;}}
   #[cfg(test)]let refused=take(&REFUSE_COMMIT,m.kind,m.role);#[cfg(not(test))]let refused=false;
   if refused||c.faulted{c.mov_index.rows[i].commit_failed=true;return fail(&mut c,COMMIT,false);}c.mov_index.rows[i].ticket.status=2;c.mov_index.rows[i].ticket.counts.pending=0;c.mov_index.creates[(m.kind-1)as usize]+=1;
   *active.borrow_mut()=Some(stamp(&c));drop(c);#[cfg(test)]hook(m.kind,m.role,&AFTER_COMMIT);let c=l.0.lock().unwrap_or_else(|e|e.into_inner());return if current(&c,g,n,parent)&&active.borrow().as_ref()==Some(&stamp(&c))&&!c.faulted{0}else{POISONED};
  },
  WORK=>{c.mov_index.primary.get_or_insert(crate::decode::native(-12));c.mov_index.work_null=true;c.mov_index.stopped=true;if m.txn!=0{c.mov_index.txn.outcome=2;}},
  ROLLBACK=>{let i=at(&c,m.id).unwrap();#[cfg(test)]let refused=take(&REFUSE_ROLLBACK,m.kind,m.role);#[cfg(not(test))]let refused=false;if refused{c.mov_index.rows[i].dead=true;c.mov_index.rows[i].ticket.status=3;return fail(&mut c,ROLLBACK,true);}c.mov_index.rows[i]=Row::ZERO;c.mov_index.rollbacks+=1;},
  FREE|CONSUME=>{
   let i=at(&c,m.id).unwrap();let r=c.mov_index.rows[i];if m.op==FREE{c.mov_index.frees[(m.kind-1)as usize]+=1;}else{c.mov_index.consumes+=1;}
   #[cfg(test)]let refused=take(if m.op==FREE{&REFUSE_CREDIT}else{&REFUSE_CONSUME},m.kind,m.role);#[cfg(not(test))]let refused=false;
   if refused||host_refused||r.commit_failed||r.ticket.status==1{c.mov_index.rows[i].dead=true;c.mov_index.rows[i].ticket.status=3;if r.ticket.status==1{c.mov_index.pending_frees+=1;}return fail(&mut c,m.op,true);}c.mov_index.rows[i]=Row::ZERO;
  },
  TXN_END=>{let t=c.mov_index.txn;let old_done=t.old==0||at(&c,t.old).is_none_or(|i|c.mov_index.rows[i].dead)||t.outcome==2&&at(&c,t.old).is_some_and(|i|c.mov_index.rows[i].ticket.status==2);let new_done=at(&c,t.new).is_none_or(|i|c.mov_index.rows[i].ticket.status==2||c.mov_index.rows[i].dead||c.mov_index.rows[i].ticket.pointer!=0&&c.faulted);if !old_done||!new_done{return fail(&mut c,TXN_END,true);}c.mov_index.txn=Txn::ZERO;},
  _=>return POISONED,
 }0
}
#[cfg(test)]pub type Hook=std::cell::RefCell<Option<((u32,u32),Box<dyn FnOnce()>)>>;
#[cfg(test)]fn hook(kind:u32,role:u32,h:&'static std::thread::LocalKey<Hook>){let f=h.with(|v|if v.borrow().as_ref().is_some_and(|(s,_)|s.0==kind&&(s.1==0||s.1==role)){v.borrow_mut().take()}else{None});if let Some((_,f))=f{f();}}
#[cfg(test)]fn take(h:&'static std::thread::LocalKey<std::cell::Cell<(u32,u32)>>,kind:u32,role:u32)->bool{h.with(|v|if v.get().0==kind&&(v.get().1==0||v.get().1==role){v.set((0,0));true}else{false})}
#[cfg(test)]std::thread_local!{
 pub static REFUSE_RESERVE:std::cell::Cell<(u32,u32)>=const{std::cell::Cell::new((0,0))};pub static REFUSE_COMMIT:std::cell::Cell<(u32,u32)>=const{std::cell::Cell::new((0,0))};pub static REFUSE_ROLLBACK:std::cell::Cell<(u32,u32)>=const{std::cell::Cell::new((0,0))};pub static REFUSE_CREDIT:std::cell::Cell<(u32,u32)>=const{std::cell::Cell::new((0,0))};pub static REFUSE_CONSUME:std::cell::Cell<(u32,u32)>=const{std::cell::Cell::new((0,0))};
 pub static BEFORE_ALLOC:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_COMMIT:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_NULL:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_FREE:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_CONSUME:Hook=const{std::cell::RefCell::new(None)};pub static AFTER_SC_FREE:Hook=const{std::cell::RefCell::new(None)};
}
