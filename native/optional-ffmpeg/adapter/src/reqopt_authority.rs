// GPL-3.0-only. Fixed production-compiled source controls; dispatch stays dormant.
#![allow(dead_code)]
pub mod wire {#![allow(dead_code,unused_imports)] include!("reqopt_authority/records.rs");}
pub use wire::{Cap,Event,Outcome};
use crate::{backing::Ledger,decode::Fault as Error};
use kouphonic_ffmpeg_abi::{Source,OK,LIMIT,POISONED,BUSY};
use std::{ffi::c_void,mem::size_of};
#[link(name="kernel32")]unsafe extern "system"{fn GetCurrentThreadId()->u32;}
const DORMANT:u32=0;const BOUND:u32=1;pub(crate) const RELEASED:u32=2;
pub const ATTACHED:u32=0;pub const PREPAID:u32=1;pub const ACTIVE:u32=2;pub const FAILED:u32=3;pub const PINNED:u32=4;pub const COMPLETE:u32=5;
const RC_SIX:u32=63;
pub const WIRE_POISONED:u32=2;
const CAPS:[(u64,u64);8]=[(160,81920),(272,139264),(272,139264),(592,25344),(256,131072),(128,65536),(448,70656),(192,98304)];
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct Key {pub ledger:usize,pub context:usize,pub read_at:usize,pub length:u64,pub generation:u64,pub lease:u64,pub owner:u64,pub epoch:u64,pub flags:u32,pub kind:u32}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Family {
 pub rust_thread:Option<std::thread::ThreadId>,
 pub control:crate::reqopt_work::Account,
 pub constructors:u32,pub positive_active:u32,pub positive_ended:u32,pub positive_reserved:u32,pub positive_serial:u64,pub default_nonce:u64,pub parent:usize,pub selected:Option<crate::reqopt_lazy::Selected>,
 pub key:Key,pub next_source:u64,pub next_epoch:u64,pub sequence:u64,
 pub state:u32,pub rc_mask:u32,pub work:u32,pub thread:u32,pub block:u32,pub completed:u32,pub failed_block:u32,pub borrow_live:u32,
 pub borrow_serial:u64,pub borrowed_ops:u64,pub borrowed_bytes:u64,
 pub remaining_ops:u64,pub remaining_bytes:u64,pub actual_ops:u64,pub actual_bytes:u64,pub prepaid_ops:u64,pub prepaid_bytes:u64,pub cleanup_steps:u64,
 pub primary:Option<Error>,pub accounting:Option<Error>,pub retirement:Option<Error>,
 pub adapter_closed:u32,pub worker_bound:u32,pub worker_joined:u32,pub reserved:u32,
}
impl Default for Family{fn default()->Self{Self::ZERO}}
impl Family {
 pub const ZERO:Self=Self{rust_thread:None,control:crate::reqopt_work::Account::ZERO,constructors:0,positive_active:0,positive_ended:0,positive_reserved:0,positive_serial:0,default_nonce:0,parent:0,selected:None,key:Key{ledger:0,context:0,read_at:0,length:0,generation:0,lease:0,owner:0,epoch:0,flags:0,kind:0},next_source:0,next_epoch:0,sequence:0,state:DORMANT,rc_mask:0,work:ATTACHED,thread:0,block:0,completed:0,failed_block:0,borrow_live:0,borrow_serial:0,borrowed_ops:0,borrowed_bytes:0,remaining_ops:0,remaining_bytes:0,actual_ops:0,actual_bytes:0,prepaid_ops:0,prepaid_bytes:0,cleanup_steps:0,primary:None,accounting:None,retirement:None,adapter_closed:0,worker_bound:0,worker_joined:0,reserved:0};
 pub fn retired(self)->bool{self.rc_mask==0&&matches!(self.state,DORMANT|RELEASED)}
 pub fn reused(self)->Result<Self,Error>{if !self.retired(){return Err(err("Source Rc not released"));}Ok(Self{next_source:self.next_source,next_epoch:self.next_epoch,..Self::ZERO})}
 pub fn Rc(self)->u32{self.rc_mask.count_ones()}
}
fn err(message:&'static str)->Error{Error::new(POISONED,message)}
fn thread()->u32{unsafe{GetCurrentThreadId()}}
pub(crate) fn cap(l:&Ledger,f:Family)->Cap{Cap{size:88,version:1,ledger:(l as*const Ledger).cast_mut().cast(),event:Some(event),source_generation:f.key.generation,source_lease:f.key.lease,owner_nonce:f.key.owner,work_epoch:f.key.epoch,constructor_serial:0,domain:0x524f5031,work_kind:1,key_tag:1,value_tag:1,flags:0,reserved:0}}
pub(crate) fn positive_cap(l:&Ledger,f:Family)->Cap{let mut c=cap(l,f);c.constructor_serial=f.positive_serial;c}
pub(crate) fn current_thread()->u32{thread()}
pub(crate) fn matches(l:&Ledger,generation:u64,f:Family,c:&Cap)->bool{c.constructor_serial==0&&base_matches(l,generation,f,c)}
pub(crate) fn base_matches(l:&Ledger,generation:u64,f:Family,c:&Cap)->bool{
 f.state==BOUND&&f.rc_mask==RC_SIX&&f.key.ledger==l as*const Ledger as usize&&f.key.generation==generation&&
 c.size==88&&c.version==1&&c.ledger== (l as*const Ledger).cast_mut().cast()&&c.event.is_some_and(|p|std::ptr::fn_addr_eq(p,event as unsafe extern "C" fn(*mut c_void,*const Cap,*const Event,*mut Outcome)->u32))&&
 c.source_generation==generation&&c.source_lease==f.key.lease&&c.owner_nonce==f.key.owner&&c.work_epoch==f.key.epoch&&c.domain==0x524f5031&&c.work_kind==1&&c.key_tag==1&&c.value_tag==1&&c.flags==0&&c.reserved==0
}
pub(crate) fn attach(l:&Ledger,g:u64,s:Source,kind:u32)->Result<Cap,Error>{
 let mut c=l.0.lock().map_err(|_|err("Source authority mutex poisoned"))?;
 if c.generation!=g||g==0||c.faulted||!c.reqopt.retired()||s.size!=size_of::<Source>()as u32||s.flags!=0||s.read_at.is_none()||s.length>i64::MAX as u64{return Err(err("Source attach authority"));}
 let source=c.reqopt.next_source.checked_add(1).ok_or(err("Source lease exhausted"))?;let epoch=c.reqopt.next_epoch.checked_add(1).ok_or(err("Source Work epoch exhausted"))?;
 let f=Family{key:Key{ledger:l as*const Ledger as usize,context:s.context as usize,read_at:s.read_at.unwrap()as usize,length:s.length,generation:g,lease:source,owner:source,epoch,flags:s.flags,kind},next_source:source,next_epoch:epoch,state:BOUND,rc_mask:RC_SIX,thread:thread(),rust_thread:Some(std::thread::current().id()),..Family::ZERO};
 c.reqopt=f;Ok(cap(l,f))
}
fn next_sequence(f:Family,q:&Event)->bool{f.sequence.checked_add(1)==Some(q.sequence)}
fn envelope(q:&Event)->bool{q.size==96&&q.version==1&&q.kind==0&&q.slot==0&&q.role==0&&q.allocation_serial==0&&q.dictionary_serial==0&&q.entry_serial==0&&q.pointer==0&&q.request==0}
fn transition(f:&mut Family,q:&Event)->u32{
 if !envelope(q)||!next_sequence(*f,q)||f.adapter_closed!=0||matches!(f.work,FAILED|PINNED|COMPLETE)||f.borrow_live!=0{return POISONED;}
 match q.action {
  15=>{if f.work!=ATTACHED||q.row!=0||q.flags!=0||q.operations!=2672||q.byte_visits!=804608{return POISONED;}f.prepaid_ops=2672;f.prepaid_bytes=804608;f.cleanup_steps=134;f.work=PREPAID;},
  18=>{
   if q.row==0||q.row>8{return POISONED;}let bit=1u32<<(q.row-1);
   if q.flags==1 {
    if f.work!=PREPAID||f.block!=0||f.completed!=bit-1||(q.operations,q.byte_visits)!=CAPS[q.row as usize-1]{return POISONED;}
    f.work=ACTIVE;f.block=q.row;f.remaining_ops=q.operations;f.remaining_bytes=q.byte_visits;
   }else if q.flags==2 {
    if f.work!=ACTIVE||f.block!=q.row||q.operations!=0||q.byte_visits!=0{return POISONED;}
    f.completed|=bit;f.block=0;f.work=PREPAID;
   }else{return POISONED;}
  },
  // WORK_COMPLETE is accepted only by the outer typed Decoder guard, never a
  // forgeable wire event. Positive constructor ends use original owner proofs.
  _=>return POISONED,
 }
 f.sequence=q.sequence;OK
}
/// Private ABI: valid, aligned, disjoint records and a live original Ledger.
pub unsafe extern "C" fn event(raw:*mut c_void,c:*const Cap,q:*const Event,out:*mut Outcome)->u32{
 if raw.is_null()||c.is_null()||q.is_null()||out.is_null(){return WIRE_POISONED;}
 let authority=unsafe{*c};if authority.ledger!=raw{return WIRE_POISONED;}let q=unsafe{*q};
 let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||->Result<u32,()>{
  let l=unsafe{&*raw.cast::<Ledger>()};let mut ledger=l.0.lock().map_err(|_|())?;
  if authority.constructor_serial!=0{return Ok(crate::reqopt_native::page_event(l,&mut ledger,&authority,&q));}
  if ledger.faulted||ledger.reqopt.positive_active!=0||!ledger.reqopt_native.retired()||!matches(l,ledger.generation,ledger.reqopt,&authority)||ledger.reqopt.thread!=thread(){return Ok(WIRE_POISONED);}
  let mut next=ledger.reqopt;let status=transition(&mut next,&q);if status==OK{ledger.reqopt=next;}Ok(match status{OK=>0,LIMIT=>1,_=>WIRE_POISONED})
 }));
 let status=match result{Ok(Ok(v))=>v,_=>WIRE_POISONED};
 unsafe{*out=Outcome{size:48,version:1,status,message:if status==OK{0}else{5},native_code:0,primary_kind:if status==OK{0}else{3},retirement_status:0,reserved:0,causal_serial:0,sequence:q.sequence};}status
}
pub fn request(c:&Cap,action:u32,block:u32,flags:u32,ops:u64,bytes:u64,sequence:u64)->(u32,Outcome){
 let q=Event{size:96,version:1,action,row:block,kind:0,slot:0,role:0,flags,allocation_serial:0,dictionary_serial:0,entry_serial:0,pointer:0,request:0,operations:ops,byte_visits:bytes,sequence};
 let mut out=Outcome{size:48,version:1,status:0,message:0,native_code:0,primary_kind:0,retirement_status:0,reserved:0,causal_serial:0,sequence:0};let wire_status=unsafe{event(c.ledger,c,&q,&mut out)};let status=match wire_status{0=>OK,1=>LIMIT,_=>POISONED};(status,out)
}
#[derive(Clone,Copy)]pub struct Borrow {pub authority:Cap,pub serial:u64,pub block:u32,pub thread:u32,pub ops_cap:u64,pub bytes_cap:u64}
pub fn borrow(l:&Ledger,a:&Cap)->Result<Borrow,Error>{
 let mut c=l.0.lock().map_err(|_|err("Source meter mutex poisoned"))?;let f=c.reqopt;
 if c.faulted||!c.reqopt_native.retired()||!matches(l,c.generation,f,a)||f.thread!=thread()||f.work!=ACTIVE||f.borrow_live!=0||f.adapter_closed!=0{return Err(err("Source meter borrow authority"));}
 let serial=f.borrow_serial.checked_add(1).ok_or(err("Source borrow serial exhausted"))?;
 c.reqopt.borrow_serial=serial;c.reqopt.borrow_live=1;c.reqopt.borrowed_ops=f.remaining_ops;c.reqopt.borrowed_bytes=f.remaining_bytes;
 Ok(Borrow{authority:*a,serial,block:f.block,thread:f.thread,ops_cap:f.remaining_ops,bytes_cap:f.remaining_bytes})
}
fn receipt(l:&Ledger,g:u64,f:Family,b:&Borrow)->bool{matches(l,g,f,&b.authority)&&f.thread==thread()&&b.thread==f.thread&&f.borrow_live==1&&b.serial==f.borrow_serial&&b.block==f.block&&b.ops_cap==f.borrowed_ops&&b.bytes_cap==f.borrowed_bytes}
pub fn consume(l:&Ledger,b:&Borrow,ops:u64,bytes:u64)->u32{
 let Ok(mut c)=l.0.lock()else{return POISONED};let f=c.reqopt;
 if c.faulted||!c.reqopt_native.retired()||!receipt(l,c.generation,f,b)||f.work!=ACTIVE{return POISONED;}
 let Some(left_ops)=f.prepaid_ops.checked_sub(f.actual_ops)else{return POISONED};let Some(left_bytes)=f.prepaid_bytes.checked_sub(f.actual_bytes)else{return POISONED};
 if ops>f.remaining_ops||bytes>f.remaining_bytes||ops>left_ops||bytes>left_bytes{return LIMIT;}
 c.reqopt.remaining_ops-=ops;c.reqopt.remaining_bytes-=bytes;c.reqopt.actual_ops+=ops;c.reqopt.actual_bytes+=bytes;OK
}
pub fn returned(l:&Ledger,b:&Borrow)->u32{
 let Ok(mut c)=l.0.lock()else{return POISONED};if !c.reqopt_native.retired()||!receipt(l,c.generation,c.reqopt,b){return POISONED;}
 c.reqopt.borrow_live=0;OK
}
pub fn fail(l:&Ledger,a:&Cap,original:Error)->u32{
 let Ok(mut c)=l.0.lock()else{return POISONED};let f=c.reqopt;
 if !matches(l,c.generation,f,a)||f.thread!=thread()||f.adapter_closed!=0||matches!(f.work,FAILED|PINNED)||original.status==OK{return POISONED;}
 let Some(seq)=f.sequence.checked_add(1)else{return POISONED};c.reqopt.primary.get_or_insert(original);c.reqopt.sequence=seq;
 if f.borrow_live!=0{c.reqopt.work=PINNED;c.reqopt.accounting.get_or_insert(err("Unreturned original Work borrow"));return POISONED;}
 c.reqopt.failed_block=f.block;c.reqopt.block=0;c.reqopt.work=FAILED;OK
}
pub(crate) fn publication_fault(l:&Ledger)->Option<Error>{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());if c.reqopt.retired()||crate::source_publication::permits(l,c.generation,c.reqopt){None}else{c.reqopt.primary.or(c.reqopt.accounting).or(c.reqopt.retirement).or(Some(err("Owned corridor incomplete; publication disabled")))}}
pub(crate) fn can_retire(l:&Ledger)->bool{let c=l.0.lock().unwrap_or_else(|e|e.into_inner());let f=c.reqopt;f.retired()||f.borrow_live==0&&matches!(f.work,FAILED|PINNED|COMPLETE)}
pub(crate) fn adapter_retired(l:&Ledger)->Result<(),Error>{
 let mut c=l.0.lock().map_err(|_|err("Source close mutex poisoned"))?;let f=&mut c.reqopt;if f.retired(){return Ok(());}
 if f.borrow_live!=0||!matches!(f.work,FAILED|PINNED|COMPLETE){return Err(err("Original source Work not terminal"));}
 f.adapter_closed=1;if !final_components(l,&c){return Err(err("Original final source components retained"));}let f=&mut c.reqopt;if f.work==PINNED||f.accounting.is_some()||f.retirement.is_some()||f.work==COMPLETE&&f.primary.is_some(){return Err(f.retirement.or(f.accounting).or(f.primary).unwrap_or(err("Source Work pinned")));}Ok(())
}
pub(crate) fn primary(l:&Ledger)->Option<Error>{l.0.lock().unwrap_or_else(|e|e.into_inner()).reqopt.primary}
// Final host File/token/module/worker binding is not invented here. There is no
// production release API; original six Rc controls persist after adapter ACK.
#[cfg(test)]pub struct BoundWorker {ledger:&'static Ledger,key:Key,handle:Option<std::thread::JoinHandle<()>>}
#[cfg(test)]impl BoundWorker {
 fn join_inner(&mut self)->Result<Key,Error>{
  let result=self.handle.take().ok_or(err("Original worker already joined"))?.join();let mut c=self.ledger.0.lock().unwrap_or_else(|e|e.into_inner());
  if c.reqopt.key!=self.key||c.reqopt.worker_bound!=1{return Err(err("Joined worker changed source"));}
  c.reqopt.worker_joined=1;
  if result.is_err(){c.reqopt.work=PINNED;c.reqopt.retirement.get_or_insert(err("Original source worker panicked"));return Err(err("Original source worker panicked"));}Ok(self.key)
 }
}
#[cfg(test)]impl Drop for BoundWorker{fn drop(&mut self){if self.handle.is_some(){let _=self.join_inner();}}}
#[cfg(test)]pub fn test_spawn(l:&'static Ledger,a:&Cap,f:impl FnOnce()+Send+'static)->Result<BoundWorker,Error>{
 let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());let old=c.reqopt;
 if !matches(l,c.generation,old,a)||old.thread!=thread()||old.worker_bound!=0||old.adapter_closed!=0{return Err(err("Original worker source binding"));}
 let handle=std::thread::Builder::new().spawn(f).map_err(|_|err("Original worker creation failed"))?;c.reqopt.worker_bound=1;
 Ok(BoundWorker{ledger:l,key:old.key,handle:Some(handle)})
}
pub(crate) fn final_components(l:&Ledger,c:&crate::backing::Counts)->bool{c.reqopt_open.retired()&&c.reqopt_payload.retired()&&c.reqopt_native.retired()&&!(!l.1.retired() || c.faulted || c.bytes != 0 || c.count != 0 || c.pending != 0 || !c.frames.retired() || !c.md5.retired() || !c.avio.retired() || !c.buffers.retired() || !c.format.retired() || !c.mov_stream_private.retired() || !c.format_private.retired() || !c.format_url.retired() || !c.format_default.retired() || !c.format_packets.retired() || !c.codec.retired() || !c.opus.retired() || !c.opus_control.retired() || !c.common.retired() || !c.opus_pools.retired() || !c.frame_pool.retired() || !c.packet.retired() || !c.assembly.retired() || !c.ogg_controls.retired() || !c.codec_extradata.retired() || !c.packet_properties.retired() || !c.packet_skip.retired() || !c.frame_descriptor.retired() || !c.frame_array.retired() || !c.frame_backing.retired() || !c.codec_private.retired() || !c.aac_elements.retired()||!c.alac_scratch.retired()||!c.flac_scratch.retired()||!c.wavpack_blocks.retired()||!c.wavpack_table.retired()||!c.wavpack_pcm.retired()||!c.wavpack_controls.retired()||!c.wavpack_framepool.retired()||!c.wavpack_arrays.retired()||!c.flac_framepool.retired()||!c.flac_pcm.retired()||!c.mov_framepool.retired()||!c.stream_objects.retired()||!c.mov_index.retired()||!c.demux_tables.retired()||!c.mov_pcm.retired()||!c.mov_controls.retired()||!c.flac_controls.retired() || !c.ogg_structures.retired())}
#[cfg(test)]pub fn test_join_release(l:&Ledger,a:&Cap,mut worker:BoundWorker)->u32{
 // Join outside all ledger/lifecycle locks. Drop also joins; never detach.
 let Ok(key)=worker.join_inner()else{return POISONED};let mut c=l.0.lock().unwrap_or_else(|e|e.into_inner());let f=c.reqopt;
 if !final_components(l,&c)||!matches(l,c.generation,f,a)||key!=f.key||f.adapter_closed!=1||f.work!=FAILED||f.borrow_live!=0||f.worker_joined!=1||f.primary.is_none()||f.accounting.is_some()||f.retirement.is_some(){return POISONED;}
 c.reqopt.rc_mask=0;c.reqopt.state=RELEASED;OK
}
