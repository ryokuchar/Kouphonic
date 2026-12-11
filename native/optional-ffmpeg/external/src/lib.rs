//! Host-local typed facade over the loaded diagnostic C lifecycle. No native rlib.
use kouphonic_ffmpeg_abi as a;
use kouphonic_ffmpeg_host::{source_boundary::SourceInstallation,source_final::RetiredSource};
use std::{ffi::c_void,sync::{OnceLock,atomic::{AtomicUsize,Ordering}},thread::ThreadId};
struct Runtime{installation:SourceInstallation,table:a::LifecycleV1,descriptor:fn()->a::HostSourceV1,done:fn(*mut c_void),foreign_final:bool}
static RUNTIME:OnceLock<Runtime>=OnceLock::new();
static OPENS:AtomicUsize=AtomicUsize::new(0);static TASKS:AtomicUsize=AtomicUsize::new(0);static TICKETS:AtomicUsize=AtomicUsize::new(0);static PROOFS:AtomicUsize=AtomicUsize::new(0);static RELEASED:AtomicUsize=AtomicUsize::new(0);static WRONG_TICKET:AtomicUsize=AtomicUsize::new(0);static WRONG_PROOF:AtomicUsize=AtomicUsize::new(0);
static INSPECTION_PCM:AtomicUsize=AtomicUsize::new(0);static INSPECTION_SEEK:AtomicUsize=AtomicUsize::new(0);
static FOREIGN_FINAL:AtomicUsize=AtomicUsize::new(0);
static PREINFO_SEEK:AtomicUsize=AtomicUsize::new(0);
fn runtime()->&'static Runtime{RUNTIME.get().expect("Original external startup not complete")}
/// # Safety
/// Actual original startup, no workers/UI/COM/eager private modules. Descriptor
/// and done are audited host-local ownership boundaries, never scalar setters.
pub unsafe fn initialize(descriptor:fn()->a::HostSourceV1,done:fn(*mut c_void),foreign_final:bool)->Result<(),String>{let installation=unsafe{kouphonic_ffmpeg_host::candidate::initialize()}?;let table=installation.lifecycle()?;RUNTIME.set(Runtime{installation,table,descriptor,done,foreign_final}).map_err(|_|"External lifecycle already initialized".into())}
pub fn set_id()->&'static str{runtime().installation.set_id()}
pub fn origins()->Vec<serde_json::Value>{runtime().installation.origins().iter().filter_map(|p|{let name=p.file_name()?.to_str()?;name.starts_with("av").then(||serde_json::json!({"name":name,"original_runtime_directory":true,"process_import_retained":true,"actual_dynamic_origin":p}))}).collect()}
pub fn state()->a::LifecycleStateV1{let mut s=a::LifecycleStateV1::default();assert_eq!(unsafe{runtime().table.state.unwrap()(&mut s)},a::OK);assert_eq!((s.size,s.version),(120,1));s}
pub fn reqopt_source_authority_layout()->[usize;10]{state().layout.map(|v|v as usize)}
pub fn report()->serde_json::Value{let s=state();serde_json::json!({"set":set_id(),"seek_before_C6_refusals":PREINFO_SEEK.load(Ordering::Relaxed),"opaque_opens":OPENS.load(Ordering::Relaxed),"actual_task_opens":TASKS.load(Ordering::Relaxed),"closed_tickets":TICKETS.load(Ordering::Relaxed),"typed_host_proofs_consumed":PROOFS.load(Ordering::Relaxed),"released":RELEASED.load(Ordering::Relaxed),"wrong_ticket_refusals":WRONG_TICKET.load(Ordering::Relaxed),"wrong_proof_refusals":WRONG_PROOF.load(Ordering::Relaxed),"inspection_PCM_refusals":INSPECTION_PCM.load(Ordering::Relaxed),"inspection_seek_refusals":INSPECTION_SEEK.load(Ordering::Relaxed),"foreign_final_completions":FOREIGN_FINAL.load(Ordering::Relaxed),"native_ticket_remaining":s.ticket,"extra_native_static_bytes_observed":s.extra_static_bytes,"native_DLL_allocator_observed":false,"ordinary_policy":false})}
unsafe extern "C" fn open(source:*const a::Source,kind:u32,out:*mut u64)->u32{if !out.is_null(){unsafe{*out=0;}}let host=(runtime().descriptor)();let status=unsafe{runtime().table.open_source.unwrap()(&host,source,kind,out)};if status==a::OK{OPENS.fetch_add(1,Ordering::Relaxed);if host.kind==1{TASKS.fetch_add(1,Ordering::Relaxed);let before=state();assert_eq!(unsafe{runtime().table.api.seek.unwrap()(*out,0)},a::INVALID);let after=state();assert_eq!((before.rc,before.work,before.generation,before.ticket),(after.rc,after.work,after.generation,after.ticket));assert_eq!(after.rc,0);PREINFO_SEEK.fetch_add(1,Ordering::Relaxed);}else{
 let id=unsafe{*out};let mut bytes=[0x5au8;32];let mut p=a::Pcm{size:40,reserved:a::F64,data:bytes.as_mut_ptr(),capacity_bytes:32,frames:73,representation:91,start_frame:83};let mut spec=a::Spec{size:32,sample_rate:12345,..Default::default()};
 for read in [runtime().table.api.read.unwrap(),runtime().table.api.drain.unwrap()]{assert_eq!(unsafe{read(id,&mut p,&mut spec)},a::POISONED);assert_eq!(p.frames,73);assert_eq!(spec.sample_rate,12345);assert!(bytes.iter().all(|b|*b==0x5a));INSPECTION_PCM.fetch_add(1,Ordering::Relaxed);}
 assert_eq!(unsafe{runtime().table.api.seek.unwrap()(id,0)},a::POISONED);INSPECTION_SEEK.fetch_add(1,Ordering::Relaxed);
 }}else{(runtime().done)(host.context);}status}
pub mod source_publication{use super::*;pub unsafe fn same_link_playback_api()->a::Api{let mut api=runtime().table.api;api.open=Some(open);api}pub unsafe fn same_link_metadata_api()->a::Api{unsafe{same_link_playback_api()}}}
pub unsafe fn kp_ffmpeg_get_api(v:u32,n:u32,out:*mut a::Api)->u32{if v!=2||n!=80||out.is_null(){return a::INVALID;}unsafe{*out=runtime().installation.api()};a::OK}
pub mod resource_geometry{
 use super::*;
 pub unsafe extern "C" fn kp_ffmpeg_resource_geometry_v1(v:u32,id:u64,s:*const a::Source,n:u32,out:*mut a::NativeResourceGeometryV1)->u32{unsafe{runtime().installation.geometry_raw(v,id,s,n,out)}}
 pub mod allocation_controls{pub fn request()->Option<(u64,u32,usize,usize)>{None}pub fn arm_scratch_credit_fault(_:u64){panic!("Same-link allocation fault unavailable across DLL ABI")}pub fn preflight_backing_view()->[usize;6]{panic!("Same-link backing observer unavailable")}pub fn scratch_credit_hits()->u32{0}}
}
pub mod source_preflight{use super::*;pub unsafe extern "C" fn kp_ffmpeg_source_preflight_v1(v:u32,id:u64,s:*const a::Source,n:u32,out:*mut a::SourcePreflightV1)->u32{if v!=1||n!=72||s.is_null()||out.is_null(){return a::INVALID;}unsafe{runtime().installation.preflight(id,&*s,&mut*out)}}}
pub mod source_final{
 use super::*;
 pub struct ClosedSource{ticket:u64,id:u64,source:a::Source,thread:ThreadId,context:*mut c_void}
 unsafe impl Send for ClosedSource{}
 struct Final{ticket:u64,id:u64,source:a::Source,thread:ThreadId,context:*mut c_void,proof:Option<RetiredSource>}
 fn same(a:a::Source,b:a::Source)->bool{a.size==b.size&&a.flags==b.flags&&a.context==b.context&&a.length==b.length&&matches!((a.read_at,b.read_at),(Some(x),Some(y))if std::ptr::fn_addr_eq(x,y))}
 unsafe extern "C" fn consume(context:*mut c_void,c:*const a::FinalChallengeV1)->u32{
  if context.is_null()||c.is_null(){return a::INVALID;}let f=unsafe{&mut*context.cast::<Final>()};let c=unsafe{*c};
  if c.size!=64||c.version!=1||c.ticket!=f.ticket||c.native_id!=f.id||c.host_context!=f.context||!same(c.source,f.source)||!f.proof.as_ref().is_some_and(|p|p.matches(f.source,f.id,f.thread)){return a::POISONED;}
  drop(f.proof.take());PROOFS.fetch_add(1,Ordering::Relaxed);a::OK
 }
 impl ClosedSource{
  pub fn release(self,proof:RetiredSource)->u32{
   if runtime().foreign_final{return std::thread::scope(|scope|match std::thread::Builder::new().name("kouphonic-final-proof-check".into()).spawn_scoped(scope,move||self.release_here(proof)){Ok(thread)=>thread.join().unwrap_or(a::POISONED),Err(_)=>a::POISONED});}self.release_here(proof)
  }
  fn release_here(self,proof:RetiredSource)->u32{
   if !proof.matches(self.source,self.id,self.thread){return a::POISONED;}
   let mut f=Final{ticket:self.ticket,id:self.id,source:self.source,thread:self.thread,context:self.context,proof:Some(proof)};let host=a::HostFinalV1{size:24,version:1,context:(&mut f as *mut Final).cast(),consume:Some(consume)};let release=runtime().table.release.unwrap();
   assert_ne!(unsafe{release(self.ticket+1,&host)},a::OK);assert!(f.proof.is_some());WRONG_TICKET.fetch_add(1,Ordering::Relaxed);
   f.id+=1;assert_ne!(unsafe{release(self.ticket,&host)},a::OK);assert!(f.proof.is_some());f.id-=1;WRONG_PROOF.fetch_add(1,Ordering::Relaxed);
   let status=unsafe{release(self.ticket,&host)};if status==a::OK{assert!(f.proof.is_none());RELEASED.fetch_add(1,Ordering::Relaxed);if self.thread!=std::thread::current().id(){FOREIGN_FINAL.fetch_add(1,Ordering::Relaxed);}(runtime().done)(self.context);}status
  }
 }
 pub mod diagnostic{
  use super::*;
  pub fn closed_receipt(id:u64,source:a::Source)->Result<ClosedSource,u32>{let host=(runtime().descriptor)();let mut ticket=0;let status=unsafe{runtime().table.closed.unwrap()(id,&source,&mut ticket)};if status!=a::OK{return Err(status);}TICKETS.fetch_add(1,Ordering::Relaxed);Ok(ClosedSource{ticket,id,source,thread:std::thread::current().id(),context:host.context})}
  pub fn api()->a::Api{runtime().installation.api()}
  pub fn view()->(u32,u32,u64){let s=state();(s.rc,s.work,s.generation)}
  pub fn prepare_existing(_:u64)->u32{a::POISONED}
  pub fn completed_facts(id:u64)->Result<(a::StreamInfo,a::Spec),u32>{let mut i=a::StreamInfo{size:80,..Default::default()};let mut s=a::Spec{size:32,..Default::default()};let code=unsafe{runtime().table.api.stream_info.unwrap()(id,&mut i,&mut s)};if code==a::OK{Ok((i,s))}else{Err(code)}}
  pub fn retained_open_debt(){panic!("Same-link mutation unavailable across DLL ABI")}
  pub fn changed_original_rust_thread(){panic!("Same-link mutation unavailable across DLL ABI")}
 }
}
