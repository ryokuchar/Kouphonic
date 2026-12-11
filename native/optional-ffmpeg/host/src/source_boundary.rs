//! Loaded scalar/source preparation functions from one original locked graph.
//! No numerical, task, transport or final-release credential crosses this ABI.
use kouphonic_ffmpeg_abi as a;
use crate::{Manifest,Installation};
use std::{ffi::c_void,path::PathBuf};
const ENTRIES:[&str;9]=["kp_ffmpeg_get_api","kp_ffmpeg_source_preflight_v1","kp_ffmpeg_resource_geometry_v1","kp_ffmpeg_lifecycle_v1","kp_ffmpeg_runtime_limits_v1","kp_ffmpeg_native_heap_v1","kp_ffmpeg_metadata_budget_v1","kp_ffmpeg_shared_heap_v1","kp_ffmpeg_c_budget_v1"];
pub fn graph(m:&Manifest)->Result<(),String>{
 crate::graph(m)?;let n=m.nodes.iter().find(|n|n.name==m.adapter).ok_or("Adapter absent")?;
 for name in ENTRIES{let e=n.image.exports.get(name).ok_or("Source boundary entry absent")?;if !e.executable||e.forward.is_some(){return Err("Source boundary entry must be direct CODE".into());}}
 Ok(())
}
pub(crate) struct SourceBoundary{api:a::Api,preflight:a::GetSourcePreflightV1,_geometry:a::GetResourceGeometryV1,limits:a::GetRuntimeLimitsV1,heap:a::GetNativeHeapV1,budget:a::SetMetadataBudgetV1,shared:a::GetSharedHeapV1,c_budget:a::SetMetadataBudgetV1}
pub struct SourceInstallation{boundary:SourceBoundary,set_id:String,origins:Vec<PathBuf>}
impl Installation{
 pub fn into_source(self)->Result<SourceInstallation,String>{Ok(SourceInstallation{boundary:self.source_boundary.ok_or("No loaded source boundary")?,set_id:self.set_id,origins:self.origins})}
}
impl SourceInstallation{
 pub fn api(&self)->a::Api{self.boundary.api}
 pub fn set_id(&self)->&str{&self.set_id}
 pub fn origins(&self)->&[PathBuf]{&self.origins}
 /// # Safety
 /// Original serial open thread, valid disjoint caller buffers and still-pinned
 /// original Source/context. This invokes header work and confers no admission.
 pub unsafe fn preflight(&self,id:u64,source:&a::Source,out:&mut a::SourcePreflightV1)->u32{unsafe{(self.boundary.preflight)(a::SOURCE_PREFLIGHT_VERSION,id,source,std::mem::size_of::<a::SourcePreflightV1>()as u32,out)}}
}
#[cfg(windows)]
pub(crate) unsafe fn code(adapter:*mut c_void,p:usize)->Result<(),String>{
 use windows_sys::Win32::System::Memory::*;
 let mut m=std::mem::MaybeUninit::<MEMORY_BASIC_INFORMATION>::uninit();
 if unsafe{VirtualQuery(p as *const c_void,m.as_mut_ptr(),std::mem::size_of::<MEMORY_BASIC_INFORMATION>())}!=std::mem::size_of::<MEMORY_BASIC_INFORMATION>(){return Err("Boundary code extent unavailable".into());}
 let m=unsafe{m.assume_init()};
 if m.AllocationBase!=adapter||m.State!=MEM_COMMIT||m.Protect&PAGE_GUARD!=0||!matches!(m.Protect&0xff,PAGE_EXECUTE|PAGE_EXECUTE_READ|PAGE_EXECUTE_READWRITE|PAGE_EXECUTE_WRITECOPY){return Err("Boundary function outside original adapter executable memory".into());}Ok(())
}
#[cfg(windows)]
pub(crate) unsafe fn bind(adapter:*mut c_void,api:a::Api)->Result<SourceBoundary,String>{
 use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
 if !api.complete(){return Err("Source boundary table incomplete".into());}
 for p in [api.capabilities.unwrap()as usize,api.open.unwrap()as usize,api.read.unwrap()as usize,api.seek.unwrap()as usize,api.drain.unwrap()as usize,api.cancel.unwrap()as usize,api.close.unwrap()as usize,api.last_error.unwrap()as usize,api.stream_info.unwrap()as usize]{unsafe{code(adapter,p)}?;}
 let preflight=unsafe{GetProcAddress(adapter,a::SOURCE_PREFLIGHT_ENTRY.as_ptr())}.ok_or("Source preflight absent")?;
 let geometry=unsafe{GetProcAddress(adapter,a::RESOURCE_GEOMETRY_ENTRY.as_ptr())}.ok_or("Resource geometry absent")?;
 unsafe{code(adapter,preflight as usize)}?;unsafe{code(adapter,geometry as usize)}?;
 let limits=unsafe{GetProcAddress(adapter,a::RUNTIME_LIMITS_ENTRY.as_ptr())}.ok_or("Runtime limits absent")?;
 unsafe{code(adapter,limits as usize)}?;
 let heap=unsafe{GetProcAddress(adapter,a::NATIVE_HEAP_ENTRY.as_ptr())}.ok_or("Native heap entry absent")?;
 let budget=unsafe{GetProcAddress(adapter,a::NATIVE_BUDGET_ENTRY.as_ptr())}.ok_or("Metadata budget entry absent")?;
 unsafe{code(adapter,heap as usize)}?;unsafe{code(adapter,budget as usize)}?;
 let shared=unsafe{GetProcAddress(adapter,b"kp_ffmpeg_shared_heap_v1\0".as_ptr())}.ok_or("Shared heap entry absent")?;
 let c_budget=unsafe{GetProcAddress(adapter,b"kp_ffmpeg_c_budget_v1\0".as_ptr())}.ok_or("C budget entry absent")?;
 unsafe{code(adapter,shared as usize)}?;unsafe{code(adapter,c_budget as usize)}?;
 Ok(SourceBoundary{api,preflight:unsafe{std::mem::transmute(preflight)},_geometry:unsafe{std::mem::transmute(geometry)},limits:unsafe{std::mem::transmute(limits)},heap:unsafe{std::mem::transmute(heap)},budget:unsafe{std::mem::transmute(budget)},shared:unsafe{std::mem::transmute(shared)},c_budget:unsafe{std::mem::transmute(c_budget)}})
}
#[cfg(feature="candidate-verification")]
pub fn controls(installation:&SourceInstallation)->serde_json::Value{
 use windows_sys::Win32::System::Memory::*;
 let mut m=std::mem::MaybeUninit::<MEMORY_BASIC_INFORMATION>::uninit();assert_eq!(unsafe{VirtualQuery(installation.boundary.api.capabilities.unwrap()as *const c_void,m.as_mut_ptr(),std::mem::size_of::<MEMORY_BASIC_INFORMATION>())},std::mem::size_of::<MEMORY_BASIC_INFORMATION>());let adapter=unsafe{m.assume_init()}.AllocationBase;
 assert!(unsafe{code(adapter,windows_sys::Win32::System::Threading::GetCurrentProcess as usize)}.is_err());let data=17u64;assert!(unsafe{code(adapter,&data as *const _ as usize)}.is_err());
 let manifest=crate::candidate::manifest().unwrap();let mut count=0;
 for kind in 0..3{let mut m=manifest.clone();let a=m.nodes.iter_mut().find(|n|n.name==m.adapter).unwrap();let name=ENTRIES[1];if kind==0{a.image.exports.remove(name);}else{let e=a.image.exports.get_mut(name).unwrap();if kind==1{e.executable=false;}else{e.forward=Some("kernel32.GetCurrentProcess".into());}}assert!(graph(&m).is_err());count+=1;}
 serde_json::json!({"all_nine_Api2_functions_owned_executable":true,"extensions_owned_executable":true,"foreign_module_refused":true,"noncode_refused":true,"structural_graph_refusals":count,"ordinary_policy":false})
}

impl SourceInstallation{
 pub fn native_heap(&self)->Result<a::NativeHeapV1,String>{
  let mut value=a::NativeHeapV1::default();
  if unsafe{(self.boundary.heap)(1,136,&mut value)}!=a::OK||value.size!=136||value.version!=1||value.limit_bytes!=929784||value.metadata_bytes!=895128||value.row_limit!=5||value.flags!=0||value.live_bytes.checked_add(value.pending_bytes).is_none_or(|n|n>value.limit_bytes)||value.peak_reserved_bytes>value.limit_bytes||value.static_bytes==0{return Err("Native heap component facts differ".into());}Ok(value)
 }
 pub fn shared_heap(&self)->Result<a::SharedHeapV1,String>{let mut value=a::SharedHeapV1::default();
  if unsafe{(self.boundary.shared)(1,144,&mut value)}!=a::OK||value.size!=144||value.version!=1||value.limit_bytes!=261497014||value.row_limit!=32768||value.flags!=0||value.live_bytes.checked_add(value.pending_bytes).is_none_or(|n|n>value.limit_bytes)||value.peak_reserved>value.limit_bytes||value.static_bytes==0{return Err("Shared heap family facts differ".into());}Ok(value)
 }
 pub fn c_budget(&self,bytes:u64,skip:u32)->u32{unsafe{(self.boundary.c_budget)(1,bytes,skip)}}
 pub fn metadata_budget(&self,bytes:u64,skip:u32)->u32{unsafe{(self.boundary.budget)(1,bytes,skip)}}
 pub fn runtime_limits(&self)->Result<a::NativeRuntimeLimitsV1,String>{
  let mut value=a::NativeRuntimeLimitsV1::default();
  if self.runtime_limits_request(1,std::mem::size_of_val(&value)as u32,&mut value)!=a::OK{return Err("Native runtime limits query failed".into());}
  validate_runtime_limits(value)?;Ok(value)
 }
 /// Safe scalar query on the retained matched entry; incompatible requests
 /// leave the complete caller-owned value unchanged and perform no source I/O.
 pub fn runtime_limits_request(&self,version:u32,bytes:u32,out:&mut a::NativeRuntimeLimitsV1)->u32{
  unsafe{(self.boundary.limits)(version,bytes,out)}
 }
 pub fn lifecycle(&self)->Result<kouphonic_ffmpeg_abi::LifecycleV1,String>{
  use windows_sys::Win32::System::{LibraryLoader::GetProcAddress,Memory::*};use kouphonic_ffmpeg_abi as a;
  let mut m=std::mem::MaybeUninit::<MEMORY_BASIC_INFORMATION>::uninit();if unsafe{VirtualQuery(self.boundary.api.capabilities.unwrap()as *const c_void,m.as_mut_ptr(),std::mem::size_of::<MEMORY_BASIC_INFORMATION>())}!=std::mem::size_of::<MEMORY_BASIC_INFORMATION>(){return Err("Lifecycle adapter origin".into());}let adapter=unsafe{m.assume_init()}.AllocationBase;
  let entry=unsafe{GetProcAddress(adapter,a::LIFECYCLE_ENTRY.as_ptr())}.ok_or("Lifecycle entry absent")?;unsafe{code(adapter,entry as usize)}?;let get:a::GetLifecycleV1=unsafe{std::mem::transmute(entry)};let mut table=a::LifecycleV1::default();if unsafe{get(1,120,&mut table)}!=a::OK||table.size!=120||table.version!=1||!table.api.complete(){return Err("Lifecycle table incompatible".into());}
  for p in [table.open_source.map(|f|f as usize),table.closed.map(|f|f as usize),table.release.map(|f|f as usize),table.state.map(|f|f as usize)]{unsafe{code(adapter,p.ok_or("Incomplete lifecycle table")?)}?;}
  for p in [table.api.capabilities.unwrap()as usize,table.api.open.unwrap()as usize,table.api.read.unwrap()as usize,table.api.seek.unwrap()as usize,table.api.drain.unwrap()as usize,table.api.cancel.unwrap()as usize,table.api.close.unwrap()as usize,table.api.last_error.unwrap()as usize,table.api.stream_info.unwrap()as usize]{unsafe{code(adapter,p)}?;}Ok(table)
 }
 pub unsafe fn geometry_raw(&self,v:u32,id:u64,s:*const kouphonic_ffmpeg_abi::Source,n:u32,out:*mut kouphonic_ffmpeg_abi::NativeResourceGeometryV1)->u32{unsafe{(self.boundary._geometry)(v,id,s,n,out)}}
}

/// Exact matched component/limit check, not a complete-resource permit.
pub fn validate_runtime_limits(v:a::NativeRuntimeLimitsV1)->Result<(),String>{
 let expected=a::NativeRuntimeLimitsV1{size:80,version:1,
  adapter_static_bytes:111184,lifecycle_static_bytes:240,
  publication_tls_payload_bytes:128,lifecycle_tls_payload_bytes:80,
  per_allocation_bytes:8*1024*1024,metadata_bytes:4*1024*1024,
  metadata_items:4096,metadata_depth:12,source_slots:1,flags:a::RUNTIME_LIBOPUS_AVUTIL_HEAP,typed_source_grant_bytes:34656};
 if v!=expected{return Err(format!("Native runtime components/limits differ: {v:?}"));}Ok(())
}
