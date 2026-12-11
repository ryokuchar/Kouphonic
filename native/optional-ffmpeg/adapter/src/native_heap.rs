//! Aggregate requested storage for the five admitted Rust native components.
//! C heaps, TLS/stack/allocator overhead and whole-process memory are excluded.
use std::{alloc::Layout,sync::Mutex};
pub const TYPED_BYTES:usize=2*944+32768;
pub const METADATA_BYTES:usize=895128;
pub const LIMIT:usize=TYPED_BYTES+METADATA_BYTES;
pub const ROWS:usize=5;
pub const IO:u32=1;pub const SCRATCH:u32=2;pub const STATE:u32=3;pub const CONTROLLER:u32=4;
#[derive(Clone,Copy)]struct Row{source:u64,site:u32,state:u32,pointer:usize,bytes:usize,align:usize,shared:u64}
impl Row{const EMPTY:Self=Self{source:0,site:0,state:0,pointer:0,bytes:0,align:0,shared:0};}
struct Heap{rows:[Row;ROWS],peak:usize,allocations:u64,frees:u64,refused:u64,poisoned:bool,
 task:u64,task_thread:u32,last_thread:u32,opens:u64,closes:u64,
 armed:bool,skip:u32,budget:usize,task_budget:usize,last_refused:u64,fault_thread:u32}
static HEAP:Mutex<Heap>=Mutex::new(Heap{rows:[Row::EMPTY;ROWS],peak:0,allocations:0,frees:0,refused:0,poisoned:false,
 task:0,task_thread:0,last_thread:0,opens:0,closes:0,armed:false,skip:0,budget:METADATA_BYTES,task_budget:METADATA_BYTES,last_refused:0,fault_thread:0});
fn lock()->std::sync::MutexGuard<'static,Heap>{HEAP.lock().unwrap_or_else(|e|{let mut h=e.into_inner();h.poisoned=true;h})}
fn requested(h:&Heap)->usize{h.rows.iter().filter(|r|r.state!=0).map(|r|r.bytes).sum()}
fn refuse(h:&mut Heap,source:u64){h.refused=h.refused.saturating_add(1);h.last_refused=source;h.fault_thread=if h.task==source{h.task_thread}else{0};}
/// Trusted typed callers only. NULL follows the same constructor failure path
/// for budget refusal and underlying allocator NULL; neither publishes a row.
pub unsafe fn allocate(site:u32,source:u64,layout:Layout)->*mut u8{
 let index={let mut h=lock();
  let expected=match site{IO=>944,SCRATCH=>32768,STATE=>891776,CONTROLLER=>3352,_=>0};
  if source==0||layout.size()!=expected||expected==0{h.poisoned=true;refuse(&mut h,source);return std::ptr::null_mut();}
  let count=h.rows.iter().filter(|r|r.state!=0&&r.site==site).count();
  let metadata=h.rows.iter().filter(|r|r.state!=0&&matches!(r.site,STATE|CONTROLLER)).map(|r|r.bytes).sum::<usize>();
  let budget=if h.task==source{h.task_budget}else{METADATA_BYTES};
  let total=requested(&h);let slot=h.rows.iter().position(|r|r.state==0);
  if h.poisoned||slot.is_none()||count>=if site==IO{2}else{1}||total.checked_add(layout.size()).is_none_or(|n|n>LIMIT)
   ||matches!(site,STATE|CONTROLLER)&&metadata.checked_add(layout.size()).is_none_or(|n|n>budget){refuse(&mut h,source);return std::ptr::null_mut();}
  let index=slot.unwrap();h.rows[index]=Row{source,site,state:1,pointer:0,bytes:layout.size(),align:layout.align(),shared:0};h.peak=h.peak.max(total+layout.size());index
 };
 #[cfg(not(test))] {
  let Some(token)=crate::shared_c_budget::reserve(1,source,layout.size())else{let mut h=lock();h.rows[index]=Row::EMPTY;refuse(&mut h,source);return std::ptr::null_mut();};
  lock().rows[index].shared=token;
 }
 let pointer=unsafe{std::alloc::alloc(layout)};
 #[cfg(not(test))] {let token=lock().rows[index].shared;let ok=if pointer.is_null(){crate::shared_c_budget::cancel(token,source)}else{crate::shared_c_budget::commit(token,source,pointer as usize)};
  if !ok{let mut h=lock();h.poisoned=true;drop(h);if !pointer.is_null(){unsafe{std::alloc::dealloc(pointer,layout)}}return std::ptr::null_mut();}
 }

 let mut h=lock();let row=h.rows[index];
 if row.state!=1||row.source!=source||row.site!=site||row.bytes!=layout.size()||row.align!=layout.align(){
  h.poisoned=true;drop(h);if !pointer.is_null(){unsafe{std::alloc::dealloc(pointer,layout)}}return std::ptr::null_mut();
 }
 if pointer.is_null(){h.rows[index]=Row::EMPTY;refuse(&mut h,source);}else{h.rows[index].pointer=pointer as usize;h.rows[index].state=2;h.allocations=h.allocations.saturating_add(1);}pointer
}
/// Validate the exact original live pointer/layout before consuming it. Credit
/// occurs only after the actual deallocation; failed identity never frees twice.
pub unsafe fn deallocate(site:u32,source:u64,pointer:*mut u8,layout:Layout)->bool{
 let index={let mut h=lock();let index=h.rows.iter().position(|r|r.state==2&&r.pointer==pointer as usize&&r.source==source&&r.site==site&&r.bytes==layout.size()&&r.align==layout.align());
  let Some(index)=index else{h.poisoned=true;return false;};h.rows[index].state=3;index};
 unsafe{std::alloc::dealloc(pointer,layout)};
 let mut h=lock();let row=h.rows[index];if row.state!=3||row.pointer!=pointer as usize||row.source!=source||row.site!=site{h.poisoned=true;return false;}
 #[cfg(not(test))] if !crate::shared_c_budget::credit(row.shared,source,pointer as usize){h.poisoned=true;return false;}
 h.rows[index]=Row::EMPTY;h.frees=h.frees.saturating_add(1);true
}
pub fn healthy()->bool{!lock().poisoned}
pub fn source_retired(source:u64)->bool{let h=lock();!h.poisoned&&!h.rows.iter().any(|r|r.state!=0&&r.source==source)}
pub fn overlaps(pointer:usize,bytes:usize)->bool{let start=&HEAP as*const _ as usize;pointer<start+std::mem::size_of_val(&HEAP)&&start<pointer.saturating_add(bytes)}
pub fn configure_metadata(bytes:usize,skip:u32)->Result<(),u32>{
 if bytes>METADATA_BYTES||skip>1{return Err(1);}
 let mut h=lock();if h.poisoned||h.task!=0||h.rows.iter().any(|r|r.state!=0){return Err(2);}
 h.armed=bytes!=METADATA_BYTES;h.skip=skip;h.budget=bytes;Ok(())
}
pub fn task_open(source:u64,thread:u32){let mut h=lock();if source==0||h.task!=0{h.poisoned=true;return;}
 #[cfg(not(test))] if !crate::shared_c_budget::task_open(source){h.poisoned=true;return;}
 h.task=source;h.task_thread=thread;h.last_thread=thread;h.opens=h.opens.saturating_add(1);h.task_budget=METADATA_BYTES;
 if h.armed{if h.skip!=0{h.skip-=1;}else{h.task_budget=h.budget;h.armed=false;}}
}
pub fn task_close(source:u64)->bool{let mut h=lock();
 if h.task!=source{return true;}if h.poisoned||h.rows.iter().any(|r|r.state!=0&&r.source==source){h.poisoned=true;return false;}
 #[cfg(not(test))] if !crate::shared_c_budget::task_close(source){h.poisoned=true;return false;}
 h.task=0;h.task_thread=0;h.task_budget=METADATA_BYTES;h.closes=h.closes.saturating_add(1);true
}
#[derive(Clone,Copy,Debug)]pub struct Snapshot{pub live:usize,pub pending:usize,pub peak:usize,pub allocations:u64,pub frees:u64,pub refused:u64,pub count:u32,pub pending_count:u32,pub poisoned:bool,pub static_bytes:usize,pub source:u64,pub fault_thread:u32,pub last_thread:u32,pub opens:u64,pub closes:u64,pub task:u64}
pub fn snapshot()->Snapshot{let h=lock();Snapshot{live:h.rows.iter().filter(|r|matches!(r.state,2|3)).map(|r|r.bytes).sum(),pending:h.rows.iter().filter(|r|r.state==1).map(|r|r.bytes).sum(),peak:h.peak,allocations:h.allocations,frees:h.frees,refused:h.refused,
 count:h.rows.iter().filter(|r|matches!(r.state,2|3)).count()as u32,pending_count:h.rows.iter().filter(|r|r.state==1).count()as u32,poisoned:h.poisoned,static_bytes:std::mem::size_of::<Mutex<Heap>>(),source:h.last_refused,fault_thread:h.fault_thread,last_thread:h.last_thread,opens:h.opens,closes:h.closes,task:h.task}}
