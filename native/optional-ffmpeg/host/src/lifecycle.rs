//! Normal host ownership bridge. Rust receipts remain in this EXE; only C
//! descriptors/challenges cross the native boundary. No numerical permit here.
use crate::{source_boundary::SourceInstallation,source_final::RetiredSource};
use kouphonic_ffmpeg_abi as a;
use std::{ffi::c_void,sync::OnceLock,thread::ThreadId};
struct Runtime{installation:SourceInstallation,table:a::LifecycleV1,limits:a::NativeRuntimeLimitsV1,descriptor:fn()->a::HostSourceV1,released:fn(*mut c_void)}
static RUNTIME:OnceLock<Runtime>=OnceLock::new();
fn runtime()->&'static Runtime{RUNTIME.get().expect("Original source lifecycle startup")}
/// # Safety
/// Original main before UI/COM/workers/private loaders. Callbacks retain actual
/// source/task owners and never unwind or reenter the serial native interface.
pub unsafe fn initialize(descriptor:fn()->a::HostSourceV1,released:fn(*mut c_void))->Result<(),String>{
 let m:crate::Manifest=serde_json::from_slice(include_bytes!("source-set.json")).map_err(|e|e.to_string())?;
 crate::source_boundary::graph(&m)?;let installation=unsafe{crate::StartupGate::begin()}?.load_source(m)?.into_source()?;
 let table=installation.lifecycle()?;let mut c=a::Capabilities{size:std::mem::size_of::<a::Capabilities>()as u32,..Default::default()};
 if unsafe{table.api.capabilities.unwrap()(&mut c)}!=a::OK||c.size!=std::mem::size_of::<a::Capabilities>()as u32||c.abi_version!=2||c.production_codecs!=31||c.boundary_codecs!=31||(c.avutil_version,c.avcodec_version,c.avformat_version)!=(3934311,4066151,4064103){return Err("Source lifecycle capabilities differ from compiled graph".into());}
 let limits=installation.runtime_limits()?;
 let shared=installation.shared_heap()?;if shared.pending_bytes!=0||shared.active_task!=0{return Err("Shared heap task is not idle at startup".into());}
 let heap=installation.native_heap()?;if heap.live_bytes!=0||heap.pending_bytes!=0||heap.active_task_source!=0{return Err("Native heap is not idle at startup".into());}
 crate::storage_policy::validate(limits,heap,shared)?;
 RUNTIME.set(Runtime{installation,table,limits,descriptor,released}).map_err(|_|"Source lifecycle already initialized".into())
}
pub fn available()->bool{RUNTIME.get().is_some()}
pub fn set_id()->&'static str{runtime().installation.set_id()}
pub fn runtime_limits()->a::NativeRuntimeLimitsV1{runtime().limits}
pub fn native_heap()->Result<a::NativeHeapV1,String>{runtime().installation.native_heap()}
pub fn metadata_budget(bytes:u64,skip:u32)->u32{runtime().installation.metadata_budget(bytes,skip)}
pub fn runtime_limits_request(version:u32,bytes:u32,out:&mut a::NativeRuntimeLimitsV1)->u32{runtime().installation.runtime_limits_request(version,bytes,out)}
pub fn origins()->&'static[std::path::PathBuf]{runtime().installation.origins()}
pub fn api()->a::Api{let mut api=runtime().table.api;api.open=Some(open);api}
unsafe extern "C" fn open(source:*const a::Source,kind:u32,out:*mut u64)->u32{
 if out.is_null(){return a::INVALID;}unsafe{*out=0;}
 let host=(runtime().descriptor)();let code=unsafe{runtime().table.open_source.unwrap()(&host,source,kind,out)};
 if code!=a::OK{(runtime().released)(host.context);}code
}
fn same(a:a::Source,b:a::Source)->bool{a.size==b.size&&a.flags==b.flags&&a.context==b.context&&a.length==b.length&&matches!((a.read_at,b.read_at),(Some(x),Some(y))if std::ptr::fn_addr_eq(x,y))}
pub struct ClosedSource{ticket:u64,id:u64,source:a::Source,thread:ThreadId,context:*mut c_void}
pub fn closed(id:u64,source:a::Source)->Result<ClosedSource,u32>{
 let host=(runtime().descriptor)();let mut ticket=0;let code=unsafe{runtime().table.closed.unwrap()(id,&source,&mut ticket)};
 if code!=a::OK{return Err(code);}Ok(ClosedSource{ticket,id,source,thread:std::thread::current().id(),context:host.context})
}
struct Final{closed:ClosedSource,proof:Option<RetiredSource>}
unsafe extern "C" fn consume(context:*mut c_void,challenge:*const a::FinalChallengeV1)->u32{
 if context.is_null()||challenge.is_null(){return a::INVALID;}let f=unsafe{&mut*context.cast::<Final>()};let c=unsafe{*challenge};let s=&f.closed;
 if c.size!=64||c.version!=1||c.ticket!=s.ticket||c.native_id!=s.id||c.host_context!=s.context||!same(c.source,s.source)||!f.proof.as_ref().is_some_and(|p|p.matches(s.source,s.id,s.thread)){return a::POISONED;}
 drop(f.proof.take());a::OK
}
impl ClosedSource{
 pub fn release(self,proof:RetiredSource)->u32{
  if !proof.matches(self.source,self.id,self.thread){return a::POISONED;}
  let mut f=Final{closed:self,proof:Some(proof)};let host=a::HostFinalV1{size:24,version:1,context:(&mut f as *mut Final).cast(),consume:Some(consume)};
  let code=unsafe{runtime().table.release.unwrap()(f.closed.ticket,&host)};
  if code==a::OK{if f.proof.is_some(){return a::POISONED;}(runtime().released)(f.closed.context);}code
 }
}

pub fn shared_heap()->Result<a::SharedHeapV1,String>{runtime().installation.shared_heap()}
pub fn c_budget(bytes:u64,skip:u32)->u32{runtime().installation.c_budget(bytes,skip)}
