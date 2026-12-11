// GPL-3.0-only. Standalone host ledger/FFI; never referenced by ordinary code.

include!("records.rs");
use std::{cell::UnsafeCell, panic::{catch_unwind, AssertUnwindSafe}, sync::mpsc};
pub const OK:u32=0;pub const LIMIT:u32=1;pub const POISONED:u32=2;pub const CALLBACK:u32=3;pub const BUSY:u32=4;
pub const NONE:u32=0;pub const EMPTY:u32=1;pub const ALLOCATED:u32=2;pub const LIVE:u32=3;pub const DEAD:u32=4;pub const QUARANTINE:u32=5;pub const PENDING_DEBT:u32=6;pub const RETIRED:u32=7;
pub const RESERVE:u32=1;pub const OBSERVE:u32=2;pub const COMMIT:u32=3;pub const ROLLBACK:u32=13;pub const ACK:u32=14;
/// All-zero is a valid representation for this own-record type.
pub unsafe trait ZeroRecord {}
pub fn zero<T:ZeroRecord>() -> T { unsafe { std::mem::zeroed() } }
#[repr(C)]#[derive(Clone,Copy)]pub struct Snapshot {
 pub size:u32,pub version:u32,pub phase:u32,pub block:u32,
 pub cap:Cap,pub page:PageAnchor,pub work:Work,
 pub revision:u64,pub borrow_serial:u64,pub remaining_ops:u64,pub remaining_bytes:u64,
 pub borrow_active:u32,pub pinned:u32,pub retirement_fault:u32,pub reserved:u32,
}
#[repr(C)]#[derive(Clone,Copy)]pub struct Request {
 pub size:u32,pub version:u32,pub action:u32,pub flags:u32,
 pub revision:u64,pub borrow_serial:u64,pub debit_ops:u64,pub debit_bytes:u64,
 pub expected_page:PageAnchor,pub block:u32,pub reserved:u32,
}
pub type SnapshotFn=Option<unsafe extern "C" fn(*mut c_void,*const Cap,*const Request,*mut Snapshot)->u32>;
#[repr(C)]#[derive(Clone,Copy)]pub struct Bridge {pub context:*mut c_void,pub snapshot:SnapshotFn}
#[repr(C)]pub struct NativeRegistry {
 pub current:Snapshot,pub original:PageJournal,pub bridge:Bridge,
 pub free_count:u64,pub cleanup_remaining:u64,pub last_frame:u64,
 pub busy:u32,pub attached:u32,pub physical_dead:u32,pub quarantined:u32,pub used:u32,pub reserved:u32,
}
#[repr(C)]#[derive(Clone,Copy,Debug)]pub struct Stats {
 pub original_pointer:u64,pub free_count:u64,pub cleanup_remaining:u64,pub last_frame:u64,
 pub busy:u32,pub physical_dead:u32,pub quarantined:u32,pub used:u32,
}
#[repr(C)]#[derive(Clone,Copy)]pub struct Claim {
 pub size:u32,pub version:u32,pub owner_serial:u64,pub scope_serial:u64,pub thread_id:u32,pub reserved:u32,pub cap:Cap,
}
#[repr(C)]#[derive(Clone,Copy)]pub struct Ticket {pub claim:Claim,pub frame:usize,pub borrow_serial:u64,pub state:u32,pub reserved:u32}
#[repr(C)]#[derive(Clone,Copy)]pub struct Report {
 pub size:u32,pub version:u32,pub status:u32,pub end_status:u32,
 pub owner_serial:u64,pub scope_serial:u64,pub caller_frame:u64,pub utility_frame:u64,pub borrow_serial:u64,pub remaining_ops:u64,pub remaining_bytes:u64,
 pub found:u32,pub leaf_calls:u32,pub ticket_valid:u32,pub reserved:u32,
}
#[repr(C)]#[derive(Clone,Copy,Debug)]pub struct Diag {
 pub size:u32,pub version:u32,pub state:u32,pub thread_id:u32,
 pub owner_serial:u64,pub scope_serial:u64,pub frame:u64,pub frames_created:u64,pub borrow_serial:u64,
 pub leaf_used:u32,pub local_fault:u32,
}
#[link(name="avutil")]unsafe extern "C" {
 pub fn kpx_util_layout_v1(out:*mut u64,n:u32)->u32;
 pub fn kpx_util_init_v1(o:*mut c_void,bytes:u64,s:*const Snapshot,b:Bridge)->u32;
 pub fn kpx_util_bootstrap_v1(o:*mut c_void,s:*const Snapshot,r:*mut Outcome)->u32;
 pub fn kpx_util_finish_v1(o:*mut c_void,s:*const Snapshot,r:*mut Outcome)->u32;
 pub fn kpx_util_readback_v1(o:*mut c_void,c:*const Cap,s:*mut Snapshot,st:*mut Stats)->u32;
 pub fn kpx_util_retire_v1(o:*mut c_void,c:*const Cap)->u32;
 pub fn kpx_util_claim_v1(o:*mut c_void,s:*const Snapshot,c:*mut Claim)->u32;
 pub fn kpx_util_cancel_claim_v1(o:*mut c_void,c:*const Claim)->u32;
 pub fn kpx_util_attach_v1(o:*mut c_void,c:*const Claim,x:*mut Exec,t:*mut Ticket)->u32;
 pub fn kpx_util_lookup_v1(o:*mut c_void,t:*const Ticket,x:*mut Exec,q:usize,r:*mut Report)->u32;
 pub fn kpx_util_end_v1(o:*mut c_void,t:*const Ticket,x:*mut Exec)->u32;
 pub fn kpx_util_diag_v1(o:*mut c_void,c:*const Cap,d:*mut Diag)->u32;
 pub fn kpx_util_callback_stats_v1(o:*mut c_void,c:*const Cap,s:*mut Stats)->u32;
}
#[link(name="avformat")]unsafe extern "C" {pub fn kpx_format_probe_v1(o:*mut c_void,s:*const Snapshot,q:usize,r:*mut Report)->u32;}
#[link(name="avutil")]unsafe extern "C" {pub fn av_max_alloc(n:usize);}
fn cap_eq(a:&Cap,b:&Cap)->bool {
 a.size==b.size&&a.version==b.version&&a.ledger==b.ledger&&a.event.map(|f|f as usize)==b.event.map(|f|f as usize)&&
 a.source_generation==b.source_generation&&a.source_lease==b.source_lease&&a.owner_nonce==b.owner_nonce&&
 a.work_epoch==b.work_epoch&&a.constructor_serial==b.constructor_serial&&a.domain==b.domain&&a.work_kind==b.work_kind&&
 a.key_tag==b.key_tag&&a.value_tag==b.value_tag&&a.flags==b.flags&&a.reserved==b.reserved
}
fn page_eq(a:&PageAnchor,b:&PageAnchor)->bool {
 // Own repr(C) records: no padding; fields initialized before use.
 unsafe {std::slice::from_raw_parts(a as *const _ as *const u8,size_of::<PageAnchor>())==
 std::slice::from_raw_parts(b as *const _ as *const u8,size_of::<PageAnchor>())}
}
#[derive(Clone,Copy,Debug,PartialEq)]pub enum Injection {None,Refuse,Panic,ChangeSource,ChangePointer,RefundWork}
pub struct Hold {pub entered:mpsc::Sender<(Snapshot,Stats)>,pub release:mpsc::Receiver<()>}
pub struct LedgerData {
 pub current:Snapshot,pub before_event:PageAnchor,pub fault_action:u32,pub fault:Injection,
 pub event_calls:u32,pub snapshot_calls:u32,pub borrowed_frames:u32,
 pub prefix_recorded:bool,pub hold:Option<Hold>,pub hold_action:u32,pub owner:*mut c_void,
 pub observed_busy:u32,pub callback_frame_distance:u64,
}
pub struct Ledger {pub data:UnsafeCell<LedgerData>}
unsafe impl ZeroRecord for Cap {} unsafe impl ZeroRecord for PageAnchor {}
unsafe impl ZeroRecord for Outcome {} unsafe impl ZeroRecord for Snapshot {}
unsafe impl ZeroRecord for Stats {} unsafe impl ZeroRecord for NativeRegistry {}
unsafe impl ZeroRecord for Claim {} unsafe impl ZeroRecord for Ticket {} unsafe impl ZeroRecord for Exec {}
unsafe impl ZeroRecord for Report {} unsafe impl ZeroRecord for Diag {}
unsafe extern "C" fn snapshot_callback(context:*mut c_void,cap:*const Cap,q:*const Request,out:*mut Snapshot)->u32 {
 let result=catch_unwind(AssertUnwindSafe(||unsafe {
  if context.is_null()||cap.is_null()||q.is_null()||out.is_null(){return POISONED;}
  let d=&mut *(*(context as *mut Ledger)).data.get();let q=&*q;
  if !cap_eq(&*cap,&d.current.cap)||q.size!=size_of::<Request>()as u32||q.version!=1||q.reserved!=0||q.flags>1||
   q.block!=d.current.block||q.revision!=d.current.revision||q.borrow_serial!=d.current.borrow_serial{return POISONED;}
  d.snapshot_calls+=1;
  match q.action {
   1=>{
    if d.current.borrow_active!=0||!page_eq(&q.expected_page,&d.current.page){return POISONED;}
    if q.flags==1 {
     if q.debit_ops!=0||q.debit_bytes!=0||d.current.work.cleanup_steps<8{return POISONED;}
    }else if q.debit_ops!=8||q.debit_bytes!=16384{return POISONED;}
    if q.debit_ops>d.current.remaining_ops||q.debit_bytes>d.current.remaining_bytes{return LIMIT;}
    let Some(next_borrow)=d.current.borrow_serial.checked_add(1)else{return POISONED;};
    let Some(next_revision)=d.current.revision.checked_add(1)else{return POISONED;};
    d.current.remaining_ops-=q.debit_ops;d.current.remaining_bytes-=q.debit_bytes;
    d.current.work.actual_ops+=q.debit_ops;d.current.work.actual_bytes+=q.debit_bytes;
    if q.flags==1{d.current.work.cleanup_steps-=8;}
    d.current.borrow_serial=next_borrow;d.current.revision=next_revision;d.current.borrow_active=1;d.borrowed_frames+=1;
   },
   2=>{
    if q.flags!=0||q.debit_ops!=0||q.debit_bytes!=0||d.current.borrow_active!=1||!page_eq(&q.expected_page,&d.before_event){return POISONED;}
   },
   3=>{
    if q.flags!=1||q.debit_ops!=0||q.debit_bytes!=0||d.current.borrow_active!=1||!page_eq(&q.expected_page,&d.current.page){return POISONED;}
    let Some(next)=d.current.revision.checked_add(1)else{return POISONED;};d.current.revision=next;d.current.borrow_active=0;
   },
   _=>return POISONED,
  }
  *out=d.current;
  let mut callback_stats:Stats=zero();assert_eq!(kpx_util_callback_stats_v1(d.owner,cap,&mut callback_stats),OK);
  let mut readback:Snapshot=zero();let mut read_stats:Stats=zero();d.observed_busy=kpx_util_readback_v1(d.owner,cap,&mut readback,&mut read_stats);
  if d.hold_action==100+q.action {
   if let Some(hold)=d.hold.take(){
    let mut stats:Stats=zero();assert_eq!(kpx_util_callback_stats_v1(d.owner,cap,&mut stats),OK);
    hold.entered.send((d.current,stats)).unwrap();hold.release.recv().unwrap();
   }
  }
  if d.fault_action==100+q.action {
   if d.fault==Injection::Panic {panic!("expected caught snapshot panic after persistent prefix");}
   if d.fault==Injection::Refuse {return CALLBACK;}
  }
  OK
 }));result.unwrap_or(CALLBACK)
}
fn latch(d:&mut LedgerData) {d.current.pinned=1;if d.current.retirement_fault==0{d.current.retirement_fault=CALLBACK;}}
unsafe extern "C" fn event_callback(context:*mut c_void,cap:*const Cap,e:*const Event,out:*mut Outcome)->u32 {
 let marker=0u64;
 let result=catch_unwind(AssertUnwindSafe(||unsafe {
  if context.is_null()||cap.is_null()||e.is_null()||out.is_null(){return POISONED;}
  let d=&mut *(*(context as *mut Ledger)).data.get();let e=&*e;
  if !cap_eq(&*cap,&d.current.cap)||e.size!=size_of::<Event>()as u32||e.version!=1||e.row!=12||e.kind!=1||e.slot!=0||e.role!=0||e.request!=4096||e.operations!=0||e.byte_visits!=0||e.dictionary_serial!=0||e.entry_serial!=0||
   d.current.borrow_active!=1||d.current.revision.checked_add(1)!=Some(e.sequence){return POISONED;}
  let before=d.current.page;let serial=before.root.allocation_serial;
  let valid=match e.action {
   RESERVE=>d.current.phase==NONE&&e.pointer==0&&e.allocation_serial==0&&e.flags==0,
   OBSERVE=>d.current.phase==EMPTY&&e.pointer!=0&&e.allocation_serial==serial&&e.flags==0,
   COMMIT=>d.current.phase==ALLOCATED&&e.pointer==before.root.pointer&&e.allocation_serial==serial&&e.flags==0,
   ROLLBACK=>d.current.phase==EMPTY&&e.pointer==0&&e.allocation_serial==serial&&e.flags==1,
   ACK=>(d.current.phase==ALLOCATED||d.current.phase==LIVE)&&e.pointer==before.root.pointer&&e.allocation_serial==serial&&e.flags==0,
   _=>false};if !valid{return POISONED;}
  d.before_event=before;d.event_calls+=1;d.current.revision=e.sequence;d.prefix_recorded=false;
  let injection=if d.fault_action==e.action {d.fault}else{Injection::None};
  let mut status=OK;
  if matches!(e.action,RESERVE|OBSERVE|COMMIT) {
   if d.current.remaining_ops<8||d.current.remaining_bytes<8192{status=LIMIT;}
   else{d.current.remaining_ops-=8;d.current.remaining_bytes-=8192;d.current.work.actual_ops+=8;d.current.work.actual_bytes+=8192;}
  }
  if e.action==RESERVE {
   if injection==Injection::Refuse||injection==Injection::Panic{status=LIMIT;}
   if status==OK {
    d.current.phase=EMPTY;d.current.page=zero();d.current.page.root.allocation_serial=1;
    d.current.page.root.request=4096;d.current.page.root.constructor_serial=d.current.cap.constructor_serial;
    d.current.page.root.state=EMPTY;d.current.page.root.kind=1;d.current.page.page_serial=1;
    d.current.page.state=EMPTY;d.current.page.registry_attached=1;
   }
  }else if e.action==OBSERVE {
   // Observation is a nonfallible physical fact, even when commit/work refuses.
   d.current.phase=ALLOCATED;d.current.page.root.pointer=e.pointer;d.current.page.root.state=ALLOCATED;d.current.page.state=ALLOCATED;
  }else if e.action==COMMIT {
   if status==OK&&injection==Injection::None{d.current.phase=LIVE;d.current.page.root.state=LIVE;d.current.page.state=LIVE;}
  }else if e.action==ROLLBACK {
   if d.current.work.cleanup_steps<8{return POISONED;}d.current.work.cleanup_steps-=8;
   d.current.phase=PENDING_DEBT;d.current.page.state=PENDING_DEBT;d.current.page.root.state=6;
   if injection==Injection::None {d.current.phase=RETIRED;d.current.page.state=RETIRED;d.current.page.root.state=0;d.current.page.root.request=0;d.current.page.registry_attached=0;}
  }else if e.action==ACK {
   let origin=if before.root.state==ALLOCATED{256}else{512};
   d.current.page.root.physical_dead=1;d.current.phase=DEAD;d.current.page.state=DEAD;d.current.page.root.state=DEAD|origin;
   // The hold is after physical death and before credit, using copied facts.
   if let Some(hold)=d.hold.take(){
    let mut stats:Stats=zero();assert_eq!(kpx_util_callback_stats_v1(d.owner,cap,&mut stats),OK);
    hold.entered.send((d.current,stats)).unwrap();hold.release.recv().unwrap();
   }
   if injection==Injection::None {d.current.phase=RETIRED;d.current.page.state=RETIRED;d.current.page.root.state=0;d.current.page.root.pointer=0;d.current.page.root.request=0;d.current.page.registry_attached=0;}
  }
  d.prefix_recorded=true;
  if injection==Injection::ChangeSource{d.current.cap.source_lease+=1;}
  if injection==Injection::ChangePointer{d.current.page.root.pointer=d.current.page.root.pointer.wrapping_add(1);}
  if injection==Injection::RefundWork{d.current.remaining_ops+=100;}
  if matches!(injection,Injection::Refuse|Injection::Panic)&&e.action!=RESERVE {latch(d);status=CALLBACK;}
  if injection==Injection::Panic{panic!("expected caught page callback panic after physical prefix");}
  let mut stats:Stats=zero();assert_eq!(kpx_util_callback_stats_v1(d.owner,cap,&mut stats),OK);d.callback_frame_distance=(&marker as *const _ as usize).abs_diff(stats.last_frame as usize)as u64;
  let mut sink:Snapshot=zero();let mut stats:Stats=zero();d.observed_busy=kpx_util_readback_v1(d.owner,cap,&mut sink,&mut stats);
  *out=zero();(*out).size=size_of::<Outcome>()as u32;(*out).version=1;(*out).status=status;(*out).sequence=d.current.revision;
  (*out).retirement_status=d.current.retirement_fault;status
 }));
 match result {Ok(v)=>v,Err(_)=>unsafe {
  // Prefix state is already stored. No lock/borrow guard is held across panic.
  let d=&mut *(*(context as *mut Ledger)).data.get();if d.prefix_recorded{latch(d);}
  if !out.is_null(){*out=zero();(*out).size=size_of::<Outcome>()as u32;(*out).version=1;(*out).status=CALLBACK;(*out).retirement_status=d.current.retirement_fault;}
  CALLBACK
 }}
}

pub struct OwnerStorage {pub ptr:*mut c_void,pub layout:std::alloc::Layout}
impl Drop for OwnerStorage {fn drop(&mut self){unsafe{std::alloc::dealloc(self.ptr as *mut u8,self.layout)}}}
pub struct Fixture {pub host:Option<Box<Ledger>>,pub owner:Option<OwnerStorage>,pub cap:Cap}
impl Fixture {
 pub fn new(id:u64,ops:u64,bytes:u64)->Self {Self::new_bound(id,id,id,id,8,ops,bytes,0,0)}
 pub fn new_bound(id:u64,constructor:u64,generation:u64,lease:u64,block:u32,ops:u64,bytes:u64,actual_ops:u64,actual_bytes:u64)->Self {
  let host=Box::new(Ledger{data:UnsafeCell::new(LedgerData{current:zero(),before_event:zero(),fault_action:0,fault:Injection::None,event_calls:0,snapshot_calls:0,borrowed_frames:0,prefix_recorded:false,hold:None,hold_action:0,owner:std::ptr::null_mut(),observed_busy:0,callback_frame_distance:0})});
  let ptr=&*host as *const Ledger as *mut c_void;let mut cap:Cap=zero();cap.size=size_of::<Cap>()as u32;cap.version=1;cap.ledger=ptr;cap.event=Some(event_callback);
  cap.source_generation=generation;cap.source_lease=lease;cap.owner_nonce=id;cap.work_epoch=id;cap.constructor_serial=constructor;cap.domain=0x524f5031;cap.work_kind=1;cap.key_tag=1;cap.value_tag=1;
  let mut s:Snapshot=zero();s.size=size_of::<Snapshot>()as u32;s.version=1;s.cap=cap;s.block=block;s.work.epoch=id;
  s.work.actual_ops=actual_ops;s.work.actual_bytes=actual_bytes;s.work.prepaid_ops=2672;s.work.spent_ops=2672;s.work.prepaid_bytes=804608;s.work.spent_bytes=804608;s.work.cleanup_steps=134;s.work.state=1;s.remaining_ops=ops;s.remaining_bytes=bytes;
  let mut sizes=[0u64;16];unsafe{assert_eq!(kpx_util_layout_v1(sizes.as_mut_ptr(),16),OK)};
  assert_eq!(&sizes[..2],&[1,16]);assert_eq!(sizes[8],1880);assert!(sizes[2]<=16384);
  let layout=std::alloc::Layout::from_size_align(sizes[2]as usize,sizes[3]as usize).unwrap();
  let storage=unsafe{std::alloc::alloc_zeroed(layout)}as *mut c_void;assert!(!storage.is_null());
  unsafe {let d=&mut *host.data.get();d.current=s;d.owner=storage;assert_eq!(kpx_util_init_v1(storage,sizes[2],&s,Bridge{context:ptr,snapshot:Some(snapshot_callback)}),OK);}
  Self{host:Some(host),owner:Some(OwnerStorage{ptr:storage,layout}),cap}
 }
 pub fn ptr(&self)->*mut c_void {self.owner.as_ref().unwrap().ptr}
 pub fn data(&mut self)->&mut LedgerData {unsafe{&mut *self.host.as_ref().unwrap().data.get()}}
 pub fn snapshot(&self)->(Snapshot,Stats) {let mut s=zero();let mut st=zero();unsafe{assert_eq!(kpx_util_readback_v1(self.ptr(),&self.cap,&mut s,&mut st),OK)};(s,st)}
 pub fn diag(&self)->Diag {let mut d=zero();unsafe{assert_eq!(kpx_util_diag_v1(self.ptr(),&self.cap,&mut d),OK)};d}
 pub fn bootstrap(&mut self)->Outcome {let s=self.snapshot().0;let mut r=zero();unsafe{kpx_util_bootstrap_v1(self.ptr(),&s,&mut r);}r}
 pub fn finish(&mut self)->Outcome {let s=self.snapshot().0;let mut r=zero();unsafe{kpx_util_finish_v1(self.ptr(),&s,&mut r);}r}
 pub fn probe(&mut self,query:usize)->Report {let s=self.snapshot().0;let mut r=zero();unsafe{kpx_format_probe_v1(self.ptr(),&s,query,&mut r);}r}
 pub fn fault(&mut self,action:u32,fault:Injection){let d=self.data();d.fault_action=action;d.fault=fault;}
 pub fn hold(&mut self,action:u32,hold:Hold){let d=self.data();d.hold_action=action;d.hold=Some(hold);}
}
impl Drop for Fixture {
 fn drop(&mut self){
  if self.owner.is_none(){return;}
  let mut s:Snapshot=zero();let mut st:Stats=zero();let ptr=self.ptr();
  let read=unsafe{kpx_util_readback_v1(ptr,&self.cap,&mut s,&mut st)};
  if read==OK&&st.quarantined==0&&(s.phase==LIVE||s.phase==ALLOCATED){
   self.fault(0,Injection::None);let mut out=zero();unsafe{kpx_util_finish_v1(ptr,&s,&mut out);}
  }
  let closed=unsafe{kpx_util_retire_v1(ptr,&self.cap)};
  if closed!=OK {
   println!("retained_bridge_owner={{\"read_status\":{read},\"retire_status\":{closed},\"request\":{},\"physical_dead\":{},\"quarantined\":{}}}",s.page.root.request,st.physical_dead,st.quarantined);
   if let Some(o)=self.owner.take(){std::mem::forget(o);}if let Some(h)=self.host.take(){std::mem::forget(h);}
  }
 }
}
pub fn original_snapshot_fn_for_reinit()->SnapshotFn{Some(snapshot_callback)}
