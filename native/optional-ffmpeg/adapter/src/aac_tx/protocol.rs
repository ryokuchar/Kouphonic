// GPL-3.0-only. Bounded callback protocol; no native object layouts or allocators.
use super::{abi::*,model};
use std::{ffi::c_void,mem::size_of,panic::{catch_unwind,AssertUnwindSafe},sync::Mutex};
pub const ROOT_BEGIN:u32=1;pub const ROOT_PUBLISH:u32=2;pub const ROOT_END:u32=3;
pub const CALL_BEGIN:u32=4;pub const CALL_END:u32=5;pub const CAND_BEGIN:u32=6;pub const CAND_END:u32=7;pub const RESET:u32=8;
pub const RESERVE:u32=9;pub const RETURNED:u32=10;pub const NULL:u32=11;pub const COMMIT:u32=12;pub const CONSUME:u32=13;pub const PREFREE:u32=14;pub const CREDIT:u32=15;pub const FAULT:u32=16;pub const CHECK:u32=17;pub const AFTER_INIT:u32=18;pub const QUERY:u32=19;pub const ROLLBACK:u32=20;pub const MATCH_QUERY:u32=21;
pub const FREE:u32=0;pub const PENDING:u32=1;pub const RET:u32=2;pub const LIVE:u32=3;pub const DEAD_OLD:u32=4;pub const DEAD_FREE:u32=5;pub const DEAD_NULL:u32=6;
pub const OPEN:u32=1;pub const COMMIT_OK:u32=2;pub const COMMIT_BAD:u32=4;pub const CONSUME_OK:u32=8;pub const CONSUME_BAD:u32=16;pub const NULL_BAD:u32=32;pub const CREDIT_BAD:u32=64;
pub const NONE:u32=u32::MAX;pub const GRANT:usize=4_360_016;pub const ROWS:usize=4793;pub const NODES:usize=8985;pub const FRAMES:usize=14;pub const ROOTS:usize=521;
type R<T=()> = Result<T,u32>;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct Fault{pub status:u32,pub cause:u64,pub native:i32,pub message:&'static str}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct FailureRecord{pub result:ResultKey,pub fault:Option<Fault>,pub tree:u64,pub allocation:u64,pub action:u32,pub kind:u32}
#[repr(C)]#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Header{pub source:Source,pub counters:[u64;5],pub counts:[usize;3],pub state:u32,pub flags:u32,pub primary:FailureRecord,pub retirement:FailureRecord,pub operation_result:ResultKey}
#[repr(C)]pub struct ElementSerials{pub slots:[u64;256],pub next:u64}
#[repr(C)]pub struct State{pub header:Header,pub roots:[Root;ROOTS],pub tickets:[Ticket;ROWS],pub nodes:[Node;NODES],pub attempts:[Attempt;FRAMES],pub elements:ElementSerials,pub model:ModelTable}
// Opaque pointers are compared, never dereferenced, inside State. The pinned
// Ledger owner controls the callback pointer's lifetime; state mutations lock it.
unsafe impl Send for State{}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct Controls{pub fail_ordinal:u64,pub fail_kind:u32,pub fail_second_child:bool,pub refuse_action:u32,pub refuse_kind:u32,pub growth_only:bool,pub panic:bool,pub change_after_hold:bool,pub force_pfa_refusal:bool,pub used:bool,pub null_used:bool,pub probe_pairs:bool,pub probe_rebind:bool,pub probes:u64,pub fault_at_reserves:u64,pub kinds:[u64;7],pub witness:[Option<Event>;4],pub reserves:u64,pub native_nulls:u64,pub work_before_array:u64,pub realloc_links:u64,pub rebinds:u64,pub resets:u64,pub rejected:u64,pub peak_charge:usize,pub peak_rows:usize,pub peak_frames:usize,pub last_fault:u64,pub stale:Option<Event>}
pub struct Ledger{pub state:Mutex<Box<State>>,pub controls:Mutex<Controls>,pub element_pointers:Mutex<[usize;256]>}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum MetadataAllocationError{Layout,State,Controller}
// The admitted metadata grant covers both original allocations, not codec TX
// payloads. Only one Ledger is published by the original source Family mutex.
pub const METADATA_BYTES:usize=895128;
#[derive(Clone,Copy)]pub struct Allocation{pub allocate:unsafe fn(u32,u64,std::alloc::Layout)->*mut u8,pub deallocate:unsafe fn(u32,u64,*mut u8,std::alloc::Layout)->bool}
unsafe fn global_allocate(_site:u32,_source:u64,layout:std::alloc::Layout)->*mut u8{unsafe{std::alloc::alloc(layout)}}
unsafe fn global_deallocate(_site:u32,_source:u64,p:*mut u8,layout:std::alloc::Layout)->bool{unsafe{std::alloc::dealloc(p,layout)};true}
const GLOBAL:Allocation=Allocation{allocate:global_allocate,deallocate:global_deallocate};
fn try_uninit<T>(site:MetadataAllocationError,kind:u32,source:u64,allocation:Allocation)->Result<Box<std::mem::MaybeUninit<T>>,MetadataAllocationError>{
 let layout=std::alloc::Layout::new::<T>();
 let pointer=unsafe{(allocation.allocate)(kind,source,layout)}.cast::<std::mem::MaybeUninit<T>>();
 if pointer.is_null(){return Err(site);}
 Ok(unsafe{Box::from_raw(pointer)})
}
#[derive(Clone,Copy,PartialEq,Eq)]pub(super) struct Stamp{header:Header,root:Root,node:Node,frame:Attempt,target:Ticket,pred:Ticket}
impl Ledger{
 pub fn try_new(phase:u32,source:Source)->Result<Box<Self>,MetadataAllocationError>{
  unsafe{Self::try_new_in(phase,source,GLOBAL)}
 }
 /// Caller must use dispose_allocated with the same allocator after success.
 /// Returned storage must be compatible with global Box pointer/layout rules.
 pub unsafe fn try_new_in(phase:u32,source:Source,allocation:Allocation)->Result<Box<Self>,MetadataAllocationError>{
  if size_of::<State>()!=891776||size_of::<Self>()!=3352||size_of::<State>().checked_add(size_of::<Self>())!=Some(METADATA_BYTES){return Err(MetadataAllocationError::Layout);}
  let mut raw=try_uninit::<State>(MetadataAllocationError::State,3,source.generation,allocation)?;unsafe{
   std::ptr::write_bytes(raw.as_mut_ptr().cast::<u8>(),0,size_of::<State>());
   std::ptr::addr_of_mut!((*raw.as_mut_ptr()).header).write(Header{state:phase,source,..Header::default()});
   std::ptr::addr_of_mut!((*raw.as_mut_ptr()).model).write(ModelTable{states:model::STATES,codelets:model::CODELETS,roles:model::ROLES,transitions:model::TRANSITIONS});
  }
  let s=unsafe{raw.assume_init()};
  let mut control=match try_uninit::<Self>(MetadataAllocationError::Controller,4,source.generation,allocation){Ok(value)=>value,Err(error)=>{
   let pointer=Box::into_raw(s);unsafe{std::ptr::drop_in_place(pointer);(allocation.deallocate)(3,source.generation,pointer.cast(),std::alloc::Layout::new::<State>());}return Err(error);
  }};
  control.write(Self{state:Mutex::new(s),controls:Mutex::new(Controls::default()),element_pointers:Mutex::new([0;256])});
  Ok(unsafe{control.assume_init()})
 }
 // Historical component controls use the infallible convenience only in their
 // own diagnostic construction. Production issue always propagates try_new.
 #[cfg(any(test,feature="backend-verification"))]
 pub fn new(phase:u32,source:Source)->Box<Self>{Self::try_new(phase,source).expect("Diagnostic AAC metadata allocation")}
 pub fn source(&self)->Source{self.state.lock().unwrap().header.source}
 pub fn phase(&self,n:u32){self.state.lock().unwrap().header.state=n;}
 pub fn bind_element(&self,slot:usize,pointer:usize)->u64{let mut s=self.state.lock().unwrap();assert!(slot<256&&pointer!=0&&s.elements.slots[slot]==0);assert!(!s.roots[9+slot*2..11+slot*2].iter().any(|r|r.state!=0));s.elements.next=s.elements.next.checked_add(1).unwrap();let id=s.elements.next;s.elements.slots[slot]=id;self.element_pointers.lock().unwrap()[slot]=pointer;id}
 pub fn clean(&self)->bool{let s=self.state.lock().unwrap();s.header.counts==[0;3]&&s.attempts.iter().all(|a|a.state==0)&&s.roots.iter().all(|r|r.state==0)}
 pub fn charged(&self)->usize{self.state.lock().unwrap().header.counts[0]}
 pub fn set_controls(&self,c:Controls){*self.controls.lock().unwrap()=c;}
 pub fn diagnostics(&self)->Controls{*self.controls.lock().unwrap()}
}
/// Original owner destruction before physical allocator credit. No native
/// callbacks or source ownership are substituted by these storage operations.
pub unsafe fn dispose_allocated(value:Box<Ledger>,allocation:Allocation)->bool{
 let pointer=Box::into_raw(value);
 let state_mutex=unsafe{std::ptr::addr_of!((*pointer).state).read()};
 let state=state_mutex.into_inner().unwrap_or_else(|e|e.into_inner());let source=state.header.source.generation;
 let state=Box::into_raw(state);unsafe{std::ptr::drop_in_place(state)};
 let state_freed=unsafe{(allocation.deallocate)(3,source,state.cast(),std::alloc::Layout::new::<State>())};
 unsafe{std::ptr::drop_in_place(std::ptr::addr_of_mut!((*pointer).controls));std::ptr::drop_in_place(std::ptr::addr_of_mut!((*pointer).element_pointers));}
 let controller_freed=unsafe{(allocation.deallocate)(4,source,pointer.cast(),std::alloc::Layout::new::<Ledger>())};state_freed&&controller_freed
}
impl State{
 fn issue(&mut self,i:usize)->R<u64>{let n=self.header.counters[i].checked_add(1).ok_or(100u32)?;self.header.counters[i]=n;Ok(n)}
 fn root(&self,tree:u64)->R<usize>{self.roots.iter().position(|r|r.state!=0&&r.tree==tree&&tree!=0).ok_or(101u32)}
 fn node(&self,tree:u64,array:u64,index:u32)->R<usize>{self.nodes.iter().position(|n|n.tree==tree&&n.array==array&&n.index==index&&tree!=0).ok_or(102u32)}
 fn ticket(&self,id:u64)->R<usize>{self.tickets.iter().position(|t|t.state!=0&&t.serial==id&&id!=0).ok_or(103u32)}
 fn frame(&self,id:u64)->R<usize>{self.attempts.iter().position(|a|a.state!=0&&a.id==id&&id!=0).ok_or(104u32)}
 fn owned_node(&self,e:&Event)->R<usize>{let i=self.node(e.tree,e.array,e.index)?;let n=self.nodes[i];if n.mode==0||n.occupant==0||n.occupant!=e.occupant{return Err(105)}Ok(i)}
 fn healthy(&self)->bool{self.header.flags==0&&matches!(self.header.state,2|3)}
 fn chain(&self,id:u64)->R{let mut id=id;let mut previous=0;for _ in 0..FRAMES{let a=self.attempts[self.frame(id)?];let n=self.nodes[self.node(a.tree,a.array,a.index)?];if n.mode!=1||n.occupant!=a.occupant||a.kind==2&&n.attempt!=a.id||a.kind==1&&a.parent!=0&&n.attempt!=a.parent{return Err(106)}if previous!=0&&previous==a.kind{return Err(107)}if a.parent==0{return if a.kind==1&&a.array==0&&a.index==0{Ok(())}else{Err(108)}}previous=a.kind;id=a.parent;}Err(109)}
 fn bound_frame(&self,e:&Event,kind:u32)->R<usize>{let i=self.frame(e.attempt)?;let a=self.attempts[i];if (a.tree,a.array,a.index,a.occupant)!=(e.tree,e.array,e.index,e.occupant)||(kind!=0&&a.kind!=kind){return Err(110)}self.chain(a.id)?;Ok(i)}
 fn state_id(&self,q:Shape)->R<u32>{self.model.states.iter().position(|s|(s.kind,s.len,s.inv,s.map_dir,s.flags)==(q.kind,q.len,q.inv,q.map_dir,q.flags)).map(|x|x as u32).ok_or(111u32)}
 fn make_frame(&mut self,e:&Event,kind:u32,parent:u64,request:u32,cd:u32,occupant:u64)->R<usize>{let i=self.attempts.iter().position(|a|a.state==0).ok_or(112u32)?;let id=self.issue(2)?;self.attempts[i]=Attempt{id,parent,tree:e.tree,array:e.array,occupant,index:e.index,kind,start_nb:e.start_nb,state:1,request_state:request,codelet:cd,child0_state:NONE,child_count:0,result:ResultKey::default()};Ok(i)}
 fn retain_result(&mut self,i:usize,result:ResultKey){let old=self.attempts[i].result;if old.origin==0||old.origin==1&&old.native_return!=-12{self.attempts[i].result=result;}}
 fn transition(&self,a:Attempt,child:u32)->bool{self.model.transitions.iter().any(|t|t.parent_state==a.request_state&&t.codelet==a.codelet&&if a.child_count==0{t.child0==child}else{a.child_count==1&&t.child0==a.child0_state&&t.child1==child})}
 fn terminal(&self,a:Attempt)->bool{self.model.transitions.iter().any(|t|t.parent_state==a.request_state&&t.codelet==a.codelet&&match a.child_count{0=>t.child0==NONE,1=>t.child0==a.child0_state&&t.child1==NONE,2=>t.child0==a.child0_state&&t.child1!=NONE,_=>false})}
 fn child_frames(&self,id:u64)->bool{self.attempts.iter().any(|a|a.state!=0&&a.parent==id)}
 fn allocation_live(t:Ticket)->bool{matches!(t.state,PENDING|RET|LIVE)}
 fn buffers_live(&self,e:&Event)->bool{self.tickets.iter().any(|t|t.state!=0&&t.tree==e.tree&&t.parent_array==e.array&&t.index==e.index&&t.cleanup_occupant==e.occupant&&t.kind>=4&&Self::allocation_live(*t))}
 fn array_empty(&self,id:u64)->bool{!self.tickets.iter().any(|t|t.state!=0&&t.parent_array==id&&Self::allocation_live(*t))&&!self.nodes.iter().any(|n|n.tree!=0&&n.array==id&&n.mode==1)}
 fn incoming(&self,id:u64)->(usize,usize){let(mut count,mut first)=(0,0);for(i,t)in self.tickets.iter().enumerate(){if t.state!=0&&t.predecessor==id&&t.flags&OPEN!=0{if count==0{first=i}count+=1}}(count,first)}
 fn ticket_event(&self,e:&Event,realloc:bool)->R<usize>{let i=self.ticket(e.serial)?;let t=self.tickets[i];if (t.tree,t.parent_array,t.index,t.cleanup_occupant,t.creation_attempt,t.created_occupant,t.kind,t.logical as u64,t.physical as u64)!=(e.tree,e.array,e.index,e.occupant,e.attempt,e.created_occupant,e.kind,e.logical,e.physical){return Err(113)}if if realloc{t.predecessor!=e.predecessor}else{e.predecessor!=0}{return Err(114)}self.owned_node(e)?;Ok(i)}
 pub(super) fn precheck(&self,e:&Event)->R<usize>{
  if self.roots[self.root(e.tree)?].role!=e.role{return Err(123)}if matches!(e.action,COMMIT|CONSUME|ROLLBACK){self.bound_frame(e,0)?;}
  let i=self.ticket_event(e,matches!(e.action,COMMIT|CONSUME|ROLLBACK))?;let t=self.tickets[i];
  match e.action{
   COMMIT=>{if t.state!=RET||t.pointer!=e.pointer||t.flags&(COMMIT_OK|COMMIT_BAD)!=0{return Err(155)}if t.kind==1&&self.nodes.iter().filter(|n|n.tree==0).count()<4{return Err(156)}}
   CONSUME=>{if t.kind!=2||t.predecessor==0||t.flags&OPEN==0||t.flags&CONSUME_BAD!=0||t.flags&(COMMIT_OK|COMMIT_BAD)==0||!matches!(t.state,LIVE|RET)||t.pointer!=e.pointer{return Err(157)}let p=self.tickets[self.ticket(t.predecessor)?];if p.state!=DEAD_OLD||p.flags&CONSUME_BAD!=0||self.incoming(p.serial)!=(1,i)||(p.tree,p.parent_array,p.index,p.cleanup_occupant,p.creation_attempt)!=(t.tree,t.parent_array,t.index,t.cleanup_occupant,t.creation_attempt){return Err(158)}}
   ROLLBACK=>{if t.state!=DEAD_NULL||t.pointer!=0||e.pointer!=0||t.flags&NULL_BAD!=0||e.origin!=1||e.native_return!=-12{return Err(167)}}
   CREDIT|PREFREE=>{if !matches!(t.state,LIVE|RET)||t.pointer==0||t.pointer!=e.pointer||t.flags&CREDIT_BAD!=0{return Err(159)}let(n,j)=self.incoming(t.serial);if n!=0&&(n!=1||self.tickets[j].state!=DEAD_NULL||self.tickets[j].flags&NULL_BAD==0){return Err(160)}if t.kind==1&&!self.array_empty(t.serial){return Err(161)}}
   _=>return Err(170)
  }Ok(i)
 }
 fn prior_result(&self,mut id:u64,ret:i32)->ResultKey{let original=id;for _ in 0..FRAMES{if id==0{break}if let Ok(i)=self.frame(id){let a=self.attempts[i];if a.result.origin!=0{return a.result}id=a.parent}else{break}}
  if self.header.primary.result.origin!=0{self.header.primary.result}else{ResultKey{native_return:ret,origin:if ret<0{1}else{0},attempt:original,failure:0}}
 }
 fn fail(&mut self,e:&Event,cause:u32){
  let id=self.issue(4).unwrap_or(0);let result=ResultKey{native_return:-12,origin:2,attempt:e.attempt,failure:id};let record=FailureRecord{result,fault:Some(Fault{status:1,cause:cause as u64,native:-12,message:"TX ownership fault"}),tree:e.tree,allocation:e.serial,action:e.action,kind:e.kind};
  if self.header.primary.result.origin==0{self.header.primary=record}else if self.header.retirement.result.origin==0{self.header.retirement=record}self.header.flags=1;
 }
 pub(super) fn stamp(&self,e:&Event)->Stamp{Stamp{header:self.header,root:self.root(e.tree).ok().map(|i|self.roots[i]).unwrap_or_default(),node:self.node(e.tree,e.array,e.index).ok().map(|i|self.nodes[i]).unwrap_or_default(),frame:self.frame(e.attempt).ok().map(|i|self.attempts[i]).unwrap_or_default(),target:self.ticket(e.serial).ok().map(|i|self.tickets[i]).unwrap_or_default(),pred:self.ticket(e.predecessor).ok().map(|i|self.tickets[i]).unwrap_or_default()}}
 pub(super) fn stable(&self,e:&Event,stamp:Stamp)->bool{self.stamp(e)==stamp}
 fn physical(n:usize)->Option<usize>{n.checked_add(7).map(|x|x/8*8).and_then(|x|x.checked_add(120)).filter(|x|*x<=8*1024*1024)}
 fn payload(&self,a:Attempt,kind:u32,n:usize)->bool{
  let q=self.model.states[a.request_state as usize];let cd=self.model.codelets[a.codelet as usize];let family=cd.family&0xffff;let len=q.len as usize;let pres=q.flags&(1u64<<61)!=0;let inplace=q.flags&1!=0;
  // Family ordinals are generated/pinned in generated/MODEL_BASIS.json.
  match family{
   0=>kind==4&&n==4*len&&(len==15||pres||q.map_dir!=0), // factor
   1=>kind==4&&n==4*len&&(inplace||q.map_dir!=0), // wrapper/cycles
   2=>kind==5&&n==8*len*len || kind==4&&q.map_dir!=0&&n==4*len,
   3=>kind==6&&n==8*len || kind==4&&q.map_dir!=0&&n==4*len,
   4=>kind==4&&n==8*len || kind==6&&n==8*len || kind==5&&a.child_count==2&&(n==8*len||a.child0_state!=NONE&&n==8*self.model.states[a.child0_state as usize].len as usize),
   5=>kind==4&&n==4*len,
   6=>kind==4&&n==2*len || kind==5&&n==if q.inv!=0{8*len}else{4*len},
   7=>false, // FULL_IMDCT excluded
   8=>kind==4&&q.map_dir!=0&&n==4*len,
   9=>kind==4&&n==4*len || kind==5&&n==(if q.inv!=0{8*len}else{4*len}) || kind==6&&n==4*len,
   10|11=>kind==4&&q.map_dir!=0&&n==4*len,
   12|13|14=>kind==4&&n==4*len,
   15=>kind==4&&n==8*len || kind==6&&n==8*len,
   16=>kind==4&&n==4*len || kind==5&&n==8*len,
   _=>false
  }
 }
 fn same_work(t:&Ticket,e:&Event)->bool{t.state!=FREE&&t.kind==2&&(t.tree,t.parent_array,t.index,t.cleanup_occupant,t.creation_attempt)==(e.tree,e.array,e.index,e.occupant,e.attempt)}
 fn work_growth(&self,state:u32,old:usize,new:usize)->bool{let mut cap=0;let q=self.model.states[state as usize];let count=q.eligible.iter().map(|x|x.count_ones() as usize).sum::<usize>();for k in 1..=count{let demand=k*16;if demand>cap{let grown=demand+demand/16+32;if cap==old&&grown==new{return true}cap=grown}}false}
 fn drop_ticket(&mut self,i:usize){let t=self.tickets[i];self.header.counts[0]-=t.physical;self.header.counts[1]-=1;if let Ok(r)=self.root(t.tree){self.roots[r].charged-=t.physical;self.roots[r].allocations-=1;}self.tickets[i]=Ticket::default();}
 pub(super) fn validate_common(&self,e:&Event)->R{let s=self.header.source;if e.size as usize!=size_of::<Event>()||e.version!=2||e.generation!=s.generation||e.nonce!=s.nonce||e.parent!=s.parent||!(1..=21).contains(&e.action){return Err(115)}if e.action!=FAULT&&e.flags!=0{return Err(116)}Ok(())}
 fn apply(&mut self,e:&Event,r:&mut Reply,element_pointer:Option<usize>)->R{
  self.validate_common(e)?;
  if e.action==ROOT_BEGIN{
   if !self.healthy()||e.tree!=0||e.array!=0||e.occupant!=0||e.attempt!=0||!(1..=11).contains(&e.role)||self.roots.iter().any(|x|x.state==1){return Err(117)}
   let role=self.model.roles[(e.role-1)as usize];let st=self.state_id(e.shape)?;if st!=role.state{return Err(118)}
   let index=if e.role<=9{if e.start_nb!=0||e.element_serial!=0||e.pointer!=0{return Err(119)}(e.role-1)as usize}else{let slot=e.start_nb as usize;if slot>=256||e.element_serial==0||self.elements.slots[slot]!=e.element_serial||element_pointer!=Some(e.pointer)||e.pointer==0{return Err(120)}9+slot*2+(e.role-10)as usize};
   if self.roots[index].state!=0{return Err(121)}let ni=self.nodes.iter().position(|n|n.tree==0).ok_or(122u32)?;let tree=self.issue(0)?;let occupancy=self.issue(1)?;
   self.roots[index]=Root{tree,element_serial:e.element_serial,occupant:occupancy,element_pointer:e.pointer,role:e.role,pending:1,state:1,..Root::default()};self.nodes[ni]=Node{tree,array:0,index:0,occupant:occupancy,attempt:0,mode:1};self.header.counts[2]+=1;r.tree=tree;r.occupant=occupancy;return Ok(())
  }
  let ri=self.root(e.tree)?;let ni=if e.action==CAND_BEGIN{let i=self.node(e.tree,e.array,e.index)?;if self.nodes[i].occupant!=e.occupant{return Err(105)}i}else{self.owned_node(e)?};
  if self.roots[ri].role!=e.role{return Err(123)}
  match e.action{
   ROOT_PUBLISH=>{if !self.healthy()||e.array!=0||e.attempt!=0||self.attempts.iter().any(|a|a.state!=0&&a.tree==e.tree)||self.roots[ri].array==0||self.roots[ri].state!=1||self.ticket(self.roots[ri].array).ok().map(|i|self.tickets[i].state)!=Some(LIVE){return Err(124)}self.roots[ri].state=2;self.roots[ri].pending=0;self.nodes[ni].mode=2;}
   ROOT_END=>{if e.array!=0||e.attempt!=0||self.attempts.iter().any(|a|a.state!=0&&a.tree==e.tree){return Err(125)}if self.tickets.iter().any(|t|t.state!=0&&t.tree==e.tree){if self.header.flags!=0&&!self.tickets.iter().any(|t|t.state!=0&&t.tree==e.tree&&Self::allocation_live(*t)){self.roots[ri].state=3;}return Err(126)}self.nodes[ni]=Node::default();self.header.counts[2]-=1;self.roots[ri]=Root::default();}
   CHECK=>{if !self.healthy(){r.result=self.prior_result(e.attempt,-12);return Err(127)}}
   MATCH_QUERY=>{
    self.bound_frame(e,1)?;if !self.healthy()||e.kind!=2||e.predecessor!=0||e.physical!=0{return Err(174)}
    let mut current=self.tickets.iter().filter(|t|Self::same_work(t,e));let first=current.next();
    if e.serial==0{if e.pointer!=0||e.logical!=0||first.is_some(){return Err(174)}r.serial=0;}
    else{let t=self.tickets[self.ticket(e.serial)?];if first.map(|x|x.serial)!=Some(t.serial)||current.next().is_some()||t.state!=LIVE||t.flags&COMMIT_OK==0||t.flags&OPEN!=0||self.incoming(t.serial).0!=0||t.pointer!=e.pointer||e.pointer==0||e.logical!=t.logical as u64{return Err(174)}r.serial=t.logical as u64;}
   }
   QUERY=>{if e.serial==0{r.serial=self.header.counts[0] as u64}else{let t=self.tickets[self.ticket(e.serial)?];if(t.tree,t.parent_array,t.index,t.cleanup_occupant,t.creation_attempt)!=(e.tree,e.array,e.index,e.occupant,e.attempt)||!matches!(t.state,LIVE|RET)||t.pointer!=e.pointer{return Err(128)}r.serial=t.logical as u64;}}
   CALL_BEGIN=>{
    if !self.healthy()||self.nodes[ni].mode!=1||e.start_nb>=2{return Err(129)}let state=self.state_id(e.shape)?;
    if self.attempts.iter().any(|a|a.state!=0&&a.kind==1&&a.parent==e.attempt&&(a.tree,a.array,a.index,a.occupant)==(e.tree,e.array,e.index,e.occupant)){return Err(168)}
    if e.attempt==0{if e.array!=0||e.index!=0||e.start_nb!=0{return Err(130)}}else{let a=self.attempts[self.bound_frame(e,2)?];if e.start_nb!=a.child_count||!self.transition(a,state){return Err(131)}}
    if e.attempt!=0{let pi=self.frame(e.attempt)?;let old=self.attempts[pi].result;if old.origin==1&&old.native_return!=-12{self.attempts[pi].result=ResultKey::default();}}
    let ai=self.make_frame(e,1,e.attempt,state,NONE,e.occupant)?;r.attempt=self.attempts[ai].id;r.parent_attempt=e.attempt;
   }
   CAND_BEGIN=>{
    if !self.healthy()||e.attempt!=0||self.nodes[ni].mode==1{return Err(132)}let parent=self.attempts[self.frame(e.parent_attempt)?];self.chain(parent.id)?;
    if parent.kind!=1||e.start_nb!=parent.start_nb||e.index!=parent.start_nb||e.shape.codelet>=94{return Err(133)}
    let t=self.tickets[self.ticket(e.array)?];if t.state!=LIVE||t.kind!=1||(t.tree,t.parent_array,t.index,t.cleanup_occupant)!=(parent.tree,parent.array,parent.index,parent.occupant){return Err(134)}
    let q=self.model.states[parent.request_state as usize];let cd=e.shape.codelet as usize;let authority=self.model.codelets[cd];
    if self.state_id(e.shape)?!=parent.request_state||q.eligible[cd/64]&(1u64<<(cd%64))==0||authority.cpu_flags!=0&&(e.shape.cpu_flags&(authority.cpu_flags as u32&!(2113929216u32)))==0{return Err(135)}
    let child=if e.child_array!=0{let i=self.ticket(e.child_array)?;let a=self.tickets[i];if a.kind!=1||a.state!=LIVE||(a.tree,a.parent_array,a.index,a.cleanup_occupant)!=(e.tree,e.array,e.index,e.occupant)||!self.array_empty(a.serial){return Err(136)}Some(i)}else{None};
    if parent.result.origin==1&&parent.result.native_return!=-12{let pi=self.frame(parent.id)?;self.attempts[pi].result=ResultKey::default();}
    let occupancy=self.issue(1)?;let ai=self.make_frame(e,2,parent.id,parent.request_state,e.shape.codelet,occupancy)?;
    if let Some(i)=child{self.tickets[i].cleanup_occupant=occupancy;}
    self.nodes[ni].occupant=occupancy;self.nodes[ni].attempt=self.attempts[ai].id;self.nodes[ni].mode=1;r.occupant=occupancy;r.attempt=self.attempts[ai].id;
   }
   CALL_END=>{
    let ai=self.frame(e.attempt)?;let a=self.attempts[ai];if a.kind!=1||(a.tree,a.array,a.index,a.occupant,a.parent,a.start_nb)!=(e.tree,e.array,e.index,e.occupant,e.parent_attempt,e.start_nb)||self.child_frames(a.id)||self.state_id(e.shape)?!=a.request_state{return Err(137)}self.chain(a.id)?;if self.tickets.iter().any(|t|t.state!=0&&t.creation_attempt==a.id&&(t.kind==2&&Self::allocation_live(*t)||matches!(t.state,PENDING|RET))){return Err(171)}
    let result=if e.native_return>=0&&self.healthy(){ResultKey{native_return:0,origin:0,attempt:a.id,failure:0}}else{self.prior_result(a.id,e.native_return)};
    if a.parent!=0{let pi=self.frame(a.parent)?;if result.native_return>=0&&self.healthy(){if self.attempts[pi].child_count!=a.start_nb||!self.transition(self.attempts[pi],a.request_state){return Err(138)}if a.start_nb==0{self.attempts[pi].child0_state=a.request_state}self.attempts[pi].child_count+=1;}else{self.retain_result(pi,result);}}
    self.attempts[ai]=Attempt::default();self.header.operation_result=result;self.roots[ri].last_attempt=a.id;r.result=result;
   }
   CAND_END=>{
    let ai=self.bound_frame(e,2)?;let a=self.attempts[ai];if self.child_frames(a.id){return Err(139)}if self.tickets.iter().any(|t|t.state!=0&&t.creation_attempt==a.id&&matches!(t.state,PENDING|RET)){return Err(172)}if e.native_return<0&&self.buffers_live(e){return Err(169)}
    if e.native_return>=0&&self.healthy()&&!self.terminal(a){return Err(140)}
    let result=if e.native_return>=0&&self.healthy(){ResultKey{native_return:0,origin:0,attempt:a.id,failure:0}}else{self.prior_result(a.id,e.native_return)};
    if result.origin!=0{let pi=self.frame(a.parent)?;self.retain_result(pi,result);}
    self.nodes[ni].mode=2;self.nodes[ni].attempt=0;self.attempts[ai]=Attempt::default();r.attempt=a.id;r.result=result;
   }
   RESET=>{
    if e.shape.map_dir!=0||e.logical!=0||self.buffers_live(e){return Err(141)}
    if e.child_array!=0{let t=self.tickets[self.ticket(e.child_array)?];if t.kind!=1||(t.parent_array,t.index,t.cleanup_occupant)!=(e.array,e.index,e.occupant)||!self.array_empty(t.serial){return Err(142)}}
    if e.attempt!=0{let ai=self.bound_frame(e,2)?;if self.child_frames(e.attempt){return Err(143)}self.attempts[ai].child0_state=NONE;self.attempts[ai].child_count=0;}else{self.nodes[ni].mode=2;}
   }
   RESERVE=>{
    if !self.healthy()||!(1..=6).contains(&e.kind)||e.serial!=0||(e.pointer!=0&&!(e.kind==2&&e.predecessor!=0))||e.logical==0||Self::physical(e.logical as usize)!=Some(e.physical as usize){return Err(144)}let ai=self.bound_frame(e,0)?;let a=self.attempts[ai];
    if e.kind==2{let mut current=self.tickets.iter().filter(|t|Self::same_work(t,e));let first=current.next();if if e.predecessor==0{first.is_some()}else{first.map(|x|x.serial)!=Some(e.predecessor)||current.next().is_some()}{return Err(173)}}
    let pred=if e.predecessor!=0{let p=self.tickets[self.ticket(e.predecessor)?];if e.kind!=2||p.state!=LIVE||p.flags&COMMIT_OK==0||p.flags&OPEN!=0||(p.tree,p.parent_array,p.index,p.cleanup_occupant,p.creation_attempt)!=(e.tree,e.array,e.index,e.occupant,e.attempt)||p.logical>=e.logical as usize||self.incoming(p.serial).0!=0{return Err(146)}if e.pointer!=p.pointer||e.pointer==0{return Err(175)}Some(p)}else{None};
    if self.header.counts[0].checked_add(e.physical as usize).filter(|n|*n<=GRANT).is_none(){return Err(145)}
    let valid=match e.kind{1=>a.kind==1&&e.logical==1280&&pred.is_none()&&!self.tickets.iter().any(|t|t.state!=0&&t.tree==e.tree&&t.parent_array==e.array&&t.index==e.index&&t.kind==1),2=>a.kind==1&&self.work_growth(a.request_state,pred.map(|p|p.logical).unwrap_or(0),e.logical as usize),3=>a.kind==2&&e.logical==self.model.states[a.request_state as usize].len as u64*4&&pred.is_none(),_=>a.kind==2&&pred.is_none()&&self.payload(a,e.kind,e.logical as usize)};
    if !valid{return Err(147)}if e.kind>=3&&self.tickets.iter().any(|t|t.state!=0&&Self::allocation_live(*t)&&(t.tree,t.parent_array,t.index,t.cleanup_occupant,t.kind)==(e.tree,e.array,e.index,e.occupant,e.kind)){return Err(148)}
    let i=self.tickets.iter().position(|t|t.state==0).ok_or(149u32)?;if e.kind==1&&self.nodes.iter().filter(|n|n.tree==0).count()<4{return Err(150)}let serial=self.issue(3)?;
    self.tickets[i]=Ticket{tree:e.tree,serial,parent_array:e.array,created_occupant:e.occupant,cleanup_occupant:e.occupant,creation_attempt:e.attempt,predecessor:e.predecessor,pointer:0,logical:e.logical as usize,physical:e.physical as usize,index:e.index,kind:e.kind,state:PENDING,flags:if pred.is_some(){OPEN}else{0}};
    self.header.counts[0]+=e.physical as usize;self.header.counts[1]+=1;self.roots[ri].charged+=e.physical as usize;self.roots[ri].allocations+=1;r.serial=serial;
   }
   RETURNED=>{
    let i=self.ticket_event(e,true)?;self.bound_frame(e,0)?;let t=self.tickets[i];if t.state!=PENDING||t.pointer!=0||e.pointer==0{return Err(151)}
    let old=if t.predecessor!=0{let j=self.ticket(t.predecessor)?;let p=self.tickets[j];if p.state!=LIVE||self.incoming(p.serial)!=(1,i){return Err(152)}Some(j)}else{None};
    self.tickets[i].state=RET;self.tickets[i].pointer=e.pointer;if let Some(j)=old{self.tickets[j].state=DEAD_OLD;}
   }
   NULL=>{
    let i=self.ticket_event(e,true)?;self.bound_frame(e,0)?;let t=self.tickets[i];if t.state!=PENDING||t.pointer!=0||e.pointer!=0||e.origin!=1||e.native_return!=-12{return Err(153)}
    if t.predecessor!=0{let p=self.tickets[self.ticket(t.predecessor)?];if p.state!=LIVE||self.incoming(p.serial)!=(1,i){return Err(154)}}
    let ai=self.frame(t.creation_attempt)?;if self.attempts[ai].result.origin==0{self.attempts[ai].result=ResultKey{native_return:-12,origin:1,attempt:t.creation_attempt,failure:0};}self.tickets[i].state=DEAD_NULL;
   }
   ROLLBACK=>{let i=self.precheck(e)?;let t=self.tickets[i];if t.state!=DEAD_NULL||t.pointer!=0||e.pointer!=0||t.flags&NULL_BAD!=0{return Err(167)}self.drop_ticket(i);}
   COMMIT=>{
    let i=self.precheck(e)?;let t=self.tickets[i];
    if t.kind==1{for index in 0..4{let j=self.nodes.iter().position(|n|n.tree==0).ok_or(156u32)?;self.nodes[j]=Node{tree:t.tree,array:t.serial,index,occupant:0,attempt:0,mode:0};self.header.counts[2]+=1;}if t.parent_array==0{self.roots[ri].array=t.serial;self.roots[ri].pointer=t.pointer;}}
    self.tickets[i].state=LIVE;self.tickets[i].flags|=COMMIT_OK;
   }
   CONSUME=>{
    let i=self.precheck(e)?;let t=self.tickets[i];if t.kind!=2||t.predecessor==0||t.flags&OPEN==0||t.flags&CONSUME_BAD!=0||t.flags&(COMMIT_OK|COMMIT_BAD)==0||!matches!(t.state,LIVE|RET)||t.pointer!=e.pointer{return Err(157)}let j=self.ticket(t.predecessor)?;let p=self.tickets[j];if p.state!=DEAD_OLD||p.flags&CONSUME_BAD!=0||self.incoming(p.serial)!=(1,i){return Err(158)}self.drop_ticket(j);self.tickets[i].flags=(self.tickets[i].flags&!OPEN)|CONSUME_OK;
   }
   PREFREE=>{
    let i=self.precheck(e)?;let t=self.tickets[i];if !matches!(t.state,LIVE|RET)||t.pointer==0||t.pointer!=e.pointer{return Err(159)}
    let(n,j)=self.incoming(t.serial);if n!=0&&(n!=1||self.tickets[j].state!=DEAD_NULL||self.tickets[j].flags&NULL_BAD==0){return Err(160)}
    if t.kind==1&&!self.array_empty(t.serial){return Err(161)}
   }
   CREDIT=>{
    let i=self.precheck(e)?;let t=self.tickets[i];
    if t.kind==1{if !self.array_empty(t.serial){return Err(163)}for n in &mut self.nodes{if n.tree==t.tree&&n.array==t.serial{*n=Node::default();self.header.counts[2]-=1;}}}
    self.tickets[i].state=DEAD_FREE;
    if t.flags&(OPEN|COMMIT_BAD|CONSUME_BAD)!=0||self.incoming(t.serial).0!=0{self.tickets[i].flags|=CREDIT_BAD;self.fail(e,164);}else{self.drop_ticket(i);}
   }
   FAULT=>{if e.attempt!=0{self.bound_frame(e,0)?;}self.fail(e,e.flags);}
   AFTER_INIT=>{self.bound_frame(e,2)?;if !self.healthy(){r.result=self.prior_result(e.attempt,-12);return Err(165)}}
   _=>return Err(166)
  }
  Ok(())
 }
}

pub unsafe extern "C" fn callback(opaque:*mut c_void,event:*const Event,reply:*mut Reply)->u32{
 if opaque.is_null()||event.is_null()||reply.is_null(){return 1}let ledger=unsafe{&*(opaque as *const Ledger)};let e=unsafe{*event};
 let result=catch_unwind(AssertUnwindSafe(||dispatch(ledger,e)));
 let(r,status)=match result{Ok(x)=>x,Err(_)=>(Reply{size:size_of::<Reply>()as u32,version:2,status:1,..Reply::default()},1)};unsafe{reply.write(r)}status
}
fn dispatch(ledger:&Ledger,e:Event)->(Reply,u32){
 let mut r=Reply{size:size_of::<Reply>()as u32,version:2,..Reply::default()};
 let mut s=ledger.state.lock().unwrap_or_else(|p|p.into_inner());let element=if e.action==ROOT_BEGIN&&e.role>=10&&e.start_nb<256{Some(ledger.element_pointers.lock().unwrap()[e.start_nb as usize])}else{None};
 #[cfg(any(test,feature="backend-verification"))]{
  let mut c=ledger.controls.lock().unwrap();
  if e.action==COMMIT||e.action==CONSUME||e.action==CREDIT||e.action==ROLLBACK{
   let valid=s.validate_common(&e).and_then(|_|s.precheck(&e)).ok();
   if !c.used&&e.action==c.refuse_action&&(c.refuse_kind==0||e.kind==c.refuse_kind)&&(!c.growth_only||e.predecessor!=0)&&valid.is_some(){
    c.used=true;let stamp=s.stamp(&e);let panic=c.panic;let change=c.change_after_hold;drop(c);drop(s);
    let caught=catch_unwind(AssertUnwindSafe(||{if change{let mut s=ledger.state.lock().unwrap();if let Ok(i)=s.ticket(e.serial){s.tickets[i].cleanup_occupant=s.tickets[i].cleanup_occupant.wrapping_add(1);}}if panic{panic!("injected TX callback panic")}}));
    s=ledger.state.lock().unwrap_or_else(|p|p.into_inner());
    if !s.stable(&e,stamp){r.status=1;return(r,1)}let i=valid.unwrap();
    if e.action==COMMIT{s.tickets[i].flags|=COMMIT_BAD;}
    else if e.action==CONSUME{let j=s.ticket(e.predecessor).unwrap();s.tickets[i].flags|=CONSUME_BAD;s.tickets[j].flags|=CONSUME_BAD;}
    else if e.action==ROLLBACK{s.tickets[i].flags|=NULL_BAD;}else{s.tickets[i].state=DEAD_FREE;s.tickets[i].flags|=CREDIT_BAD;}
    s.fail(&e,if caught.is_err(){201}else{200});{let mut c=ledger.controls.lock().unwrap();c.fault_at_reserves=c.reserves;}r.status=1;r.result=s.prior_result(e.attempt,-12);return(r,1)
   }
  }
 }
 let result=s.apply(&e,&mut r,element);
 if result.is_ok(){if e.action==MATCH_QUERY{return(r,0)}let mut c=ledger.controls.lock().unwrap();
  c.peak_charge=c.peak_charge.max(s.header.counts[0]);c.peak_rows=c.peak_rows.max(s.header.counts[1]);c.peak_frames=c.peak_frames.max(s.attempts.iter().filter(|a|a.state!=0).count());
  if e.action==RESERVE{c.reserves+=1;c.kinds[e.kind as usize]+=1;if e.kind==2&&e.array==0{c.work_before_array+=1}if e.predecessor!=0{c.realloc_links+=1}c.stale=Some(Event{serial:r.serial,created_occupant:e.occupant,..e});
   #[cfg(any(test,feature="backend-verification"))]{
    let second=c.fail_second_child&&e.kind>=4&&s.frame(e.attempt).ok().and_then(|i|s.frame(s.attempts[i].parent).ok()).map(|j|s.attempts[j].start_nb==1).unwrap_or(false);
    if !c.null_used&&(c.fail_ordinal!=0&&c.reserves==c.fail_ordinal||c.fail_kind!=0&&e.kind==c.fail_kind||second){r.flags|=1;c.null_used=true;}
   }
  }
  if e.action==COMMIT{c.witness[0]=Some(e)}if e.action==CONSUME{c.witness[1]=Some(e)}if e.action==CALL_END{c.witness[2]=Some(e)}if e.action==CAND_BEGIN{c.witness[3]=Some(e);if e.child_array!=0{c.rebinds+=1}}
  if e.action==NULL{c.native_nulls+=1}if e.action==RESET{c.resets+=1}
  #[cfg(any(test,feature="backend-verification"))]if e.action==AFTER_INIT&&e.native_return>=0&&c.force_pfa_refusal&&!c.used{if let Ok(i)=s.frame(e.attempt){let family=s.model.codelets[s.attempts[i].codelet as usize].family&0xffff;if family==4&&s.model.states[s.attempts[i].request_state as usize].len==20&&e.shape.map_dir!=0{c.used=true;r.flags|=2;}}}

  #[cfg(any(test,feature="backend-verification"))]{
   let pair=c.probe_pairs&&e.predecessor!=0&&(e.action==COMMIT||e.action==CONSUME);
   let rebind=c.probe_rebind&&e.action==CAND_BEGIN&&e.child_array!=0;
   if pair||rebind{
    let mut events=[Event::default();3];let count;
    let mut stamp_event=e;
    if pair{
     if e.action==COMMIT{
      events[0]=Event{action:CONSUME,predecessor:e.predecessor.wrapping_add(9999),..e};
      events[1]=Event{action:COMMIT,..e};
      let t=s.tickets[s.ticket(e.predecessor).unwrap()];events[2]=Event{action:PREFREE,serial:t.serial,predecessor:0,pointer:t.pointer,logical:t.logical as u64,physical:t.physical as u64,created_occupant:t.created_occupant,attempt:t.creation_attempt,..e};count=3;
     }else{events[0]=e;count=1;}
    }else{
     let t=s.tickets[s.ticket(e.child_array).unwrap()];
     stamp_event=Event{serial:t.serial,predecessor:0,..e};
     events[0]=Event{action:PREFREE,serial:t.serial,predecessor:0,pointer:t.pointer,logical:t.logical as u64,physical:t.physical as u64,created_occupant:t.created_occupant,attempt:t.creation_attempt,..e};count=1;
     assert_ne!(t.created_occupant,t.cleanup_occupant);assert_eq!(t.cleanup_occupant,r.occupant);
    }
    let stamp=s.stamp(&stamp_event);drop(c);drop(s);
    for bad in &events[..count]{let mut out=Reply::default();let rejected=unsafe{callback((ledger as *const Ledger).cast_mut().cast(),bad,&mut out)};assert_ne!(rejected,0);}
    s=ledger.state.lock().unwrap_or_else(|p|p.into_inner());assert!(s.stable(&stamp_event,stamp));ledger.controls.lock().unwrap().probes+=count as u64;
   }

  }
 }else if e.action!=MATCH_QUERY&&!matches!(result,Err(173|175)){let mut c=ledger.controls.lock().unwrap();c.rejected=1;}
 if let Err(code)=result{
  // Rejected stale authority is read-only. A valid current allocation/lifecycle
  // admission failure records the cause before native code can report ENOMEM.
  if s.validate_common(&e).is_ok()&&s.owned_node(&e).is_ok()&&matches!(code,100|112|145|148|149|150)&&s.healthy(){s.fail(&e,code);}
  if r.result.origin==0{r.result=s.prior_result(e.attempt,-12)}r.status=1;
  #[cfg(any(test,feature="backend-verification"))] if std::env::var_os("KPT_TRACE").is_some(){eprintln!("reject action={} code={} kind={} tree={} array={} index={} occupant={} attempt={} serial={} pred={} len={} flags={} cd={}",e.action,code,e.kind,e.tree,e.array,e.index,e.occupant,e.attempt,e.serial,e.predecessor,e.shape.len,e.shape.flags,e.shape.codelet);}
  (r,1)
 }else{(r,0)}
}
