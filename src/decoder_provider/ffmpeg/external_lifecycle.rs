//! Actual original task/transport witnesses, kept opaque across the C boundary.
use super::*;
use std::{sync::Mutex,mem::ManuallyDrop,thread::ThreadId};
struct Authority{source:abi::Source,thread:ThreadId,task:Option<crate::playback::session::serial::ExternalTaskWitness>}
// Abandonment retains the actual witness; a native ticket can still reference it.
static AUTHORITY:Mutex<Option<ManuallyDrop<Box<Authority>>>>=Mutex::new(None);
thread_local!{static REFUSED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
static REFUSED_CONTEXT:u8=0;
static WITNESS_REFUSALS:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
pub(crate) fn witness_refused(){WITNESS_REFUSALS.fetch_add(1,Ordering::Relaxed);}
unsafe extern "C" fn refused(_context:*mut c_void,_source:*const abi::Source,action:u32)->u32{abi::LIMIT}
fn same(a:abi::Source,b:abi::Source)->bool{a.size==b.size&&a.flags==b.flags&&a.context==b.context&&a.length==b.length&&matches!((a.read_at,b.read_at),(Some(x),Some(y))if std::ptr::fn_addr_eq(x,y))}
unsafe extern "C" fn validate(context:*mut c_void,source:*const abi::Source,action:u32)->u32{
 catch_unwind(AssertUnwindSafe(||{if context.is_null()||source.is_null(){return abi::INVALID;}let a=unsafe{&*context.cast::<Authority>()};if a.thread!=std::thread::current().id()||!same(a.source,unsafe{*source})||a.task.as_ref().is_some_and(|t|!t.valid_for(action)){abi::POISONED}else{abi::OK}})).unwrap_or(abi::INTERNAL)
}
pub(super) fn bind_callback(source:abi::Source,callback:&Callback){
 let task=native_final::continuation::external_witness(callback.source.transport_cancel.as_ref());
 // Fallible exact stable context before native open; no raw Arc internals.
 let mut storage=Vec::<Authority>::new();let reserved={let _request=crate::native_owner_allocation::authority_request(std::alloc::Layout::new::<Authority>(),native_final::continuation::authority_null());storage.try_reserve_exact(1)};if reserved.is_err()||storage.capacity()!=1{REFUSED.with(|v|v.set(true));return;}storage.push(Authority{source,thread:std::thread::current().id(),task});let payload=unsafe{Box::from_raw(Box::into_raw(storage.into_boxed_slice())as *mut Authority)};
 let mut v=AUTHORITY.lock().unwrap();assert!(v.is_none(),"Previous external authority still retained");*v=Some(ManuallyDrop::new(payload));
}
pub(super) fn descriptor()->abi::HostSourceV1{if REFUSED.with(|v|v.get()){return abi::HostSourceV1{size:32,version:1,context:(&REFUSED_CONTEXT as *const u8).cast_mut().cast(),validate:Some(refused),kind:0,reserved:0};}{let v=AUTHORITY.lock().unwrap();let a=v.as_ref().expect("Actual original source authority");abi::HostSourceV1{size:32,version:1,context:(&***a as *const Authority).cast_mut().cast(),validate:Some(validate),kind:u32::from(a.task.is_some()),reserved:0}}}
pub(super) fn released(context:*mut c_void){if context==(&REFUSED_CONTEXT as *const u8).cast_mut().cast(){REFUSED.with(|v|v.set(false));return;}{let mut v=AUTHORITY.lock().unwrap();let a=v.as_mut().expect("Original authority retained through release");assert_eq!((&***a as *const Authority).cast_mut().cast::<c_void>(),context);drop(unsafe{ManuallyDrop::take(a)});v.take();}}
pub fn run(mode:&str)->serde_json::Value{
 if mode=="opus-gain-admission-probe"{return super::opus_qualification::run();}
 if mode.starts_with("ordinary-"){return super::qualification::run(mode);}
 assert!(matches!(mode,"cont-seek"|"cont-seek-adaptive"|"cont-seek-cancel"|"cont-adaptive-pair"|"cont-pair"|"cont-permit-gates"|"cont-file-held"|"cont-cancel-B"|"cont-authority-null-A"|"cont-authority-null-B"|"cont-close-failure"|"cont-admission-failure"));
 // Original startup precedes any Engine/library/private import or source owner.
 unsafe{kouphonic_ffmpeg_adapter::initialize(descriptor,released,mode=="cont-permit-gates")}.unwrap();
 let inputs:serde_json::Value=serde_json::from_str(include_str!("../../../../FIXTURE_INPUTS.json")).unwrap();let path=std::path::Path::new(inputs[0]["path"].as_str().unwrap());
 let mut value=native_final::continuation::run(path,mode);value["external_lifecycle"]=serde_json::json!({"actual_loaded_C_boundary":true,"ordinary_admission":false,"numerical_policy":false,"host_witness_refusals":WITNESS_REFUSALS.load(Ordering::Relaxed),"bridge":kouphonic_ffmpeg_adapter::report()});value
}

// Observations only: aliases of the actual task/transport allocations add no rows.
pub(crate) fn observed_memory(source:abi::Source,segment:&worker::Segment)->Option<[usize;3]>{
 let slot=AUTHORITY.lock().ok()?;let a=slot.as_ref()?;if a.thread!=std::thread::current().id()||!same(a.source,source){return None;}
 Some([size_of::<Authority>(),a.task.as_ref()?.observed_memory(segment)?,size_of::<Mutex<Option<ManuallyDrop<Box<Authority>>>>>()])
}
