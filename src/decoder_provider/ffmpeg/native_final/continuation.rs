//! GPL-3.0-only. Explicit private native continuation/PCM controls, no startup grant.
use super::*;
use crate::{playback,settings};
use crate::playback::session as s;
use crate::playback::session::serial::{TaskBinding,TaskRetirementPermit,NativeDecoderRetirementPermit};
use crate::decoder_provider::entry_retirement::*;
use std::cell::RefCell;
#[path="../../../../dev/diagnostics/support/native_continuation_output.rs"]mod output;
#[path="continuation_seek.rs"]mod seek_control;
pub(crate) use seek_control::{anchored as seek_anchored,after_read as seek_after_read};
static CONTROL:OnceLock<Arc<Control>>=OnceLock::new();
struct Control{mode:String,leg:AtomicUsize,a:PathBuf,b:PathBuf,events:Mutex<Vec<serde_json::Value>>,trace:Arc<output::Trace>,failed:AtomicBool,reads:AtomicUsize,ios:AtomicUsize}
#[derive(Clone,Copy)]enum Intent{Probe,Registered(pcm::Identity)}
struct Frame{id:u64,source:abi::Source,intent:Intent}
struct Track{segment:worker::Segment,label:&'static str,runtime:Option<Arc<OptionalRuntime>>,reservation:Option<EntryCleanupReservation>,token:Option<DetachedCallbackToken>,closed:Option<DetachedClosed<Payload>>,file:Option<Arc<std::fs::File>>,receipt:Option<ClosedSource>,id:u64,done:bool,failed_callback_file:Option<std::sync::Weak<std::fs::File>>,memory:Option<source_resources::NativeSourceMemory>,joined_memory:bool}
struct Local{binding:Option<TaskBinding>,last:Option<TaskBinding>,intent:Intent,frame:Option<Frame>,tracks:[Option<Track>;2]}
impl Default for Local{fn default()->Self{Self{binding:None,last:None,intent:Intent::Probe,frame:None,tracks:[None,None]}}}
thread_local!{static LOCAL:RefCell<Local>=RefCell::new(Local::default());}
pub(crate) fn active()->bool{CONTROL.get().is_some()}
fn event(v:serde_json::Value){if let Some(c)=CONTROL.get(){c.events.lock().unwrap().push(v);}}
pub(crate) fn observed_read(){if let Some(c)=CONTROL.get(){c.reads.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn completed_io(){if let Some(c)=CONTROL.get(){c.ios.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn enter(binding:TaskBinding){if active(){LOCAL.with(|l|{let mut l=l.borrow_mut();assert!(l.tracks.iter().flatten().all(|t|t.done));l.tracks=[None,None];l.last=l.binding.take();l.binding=Some(binding);});event(serde_json::json!({"event":"task_enter","thread":format!("{:?}",std::thread::current().id())}));}}
pub(crate) struct Scope{old:Option<Intent>}
impl Drop for Scope{fn drop(&mut self){if let Some(old)=self.old{LOCAL.with(|l|l.borrow_mut().intent=old);}}}
fn scope(intent:Intent)->Scope{let old=active().then(||LOCAL.with(|l|{let mut l=l.borrow_mut();let old=l.intent;l.intent=intent;old}));Scope{old}}
pub(crate) fn inspection_scope()->Scope{scope(Intent::Probe)}
pub(crate) fn registered_scope(segment:&worker::Segment)->Scope{scope(Intent::Registered(segment.identity))}
pub(crate) fn registered(segment:&worker::Segment)->s::Result<()>{if !active(){return Ok(());}LOCAL.with(|l|{let mut l=l.borrow_mut();assert!(l.binding.as_ref().unwrap().source_bound(segment));let slot=l.tracks.iter_mut().find(|t|t.is_none()).ok_or(s::Fault::InvalidRequest)?;*slot=Some(Track{segment:segment.clone(),label:"?",runtime:None,reservation:None,token:None,closed:None,file:None,receipt:None,id:0,done:false,failed_callback_file:None,memory:None,joined_memory:false});Ok(())})}
pub(crate) struct SourceOpening {
 outer:s::serial::NativeDecoderReservation,reservation:Option<EntryCleanupReservation>,label:&'static str,file_witness:Option<UnopenedFile>,
}
impl SourceOpening {
 pub(crate) fn begin<A:Authority+'static>(provider:&mut DecoderProvider<A>,segment:&worker::Segment,cancel:&transport::Cancellation)->Result<Self>{
  LOCAL.with(|l|{let l=l.borrow();let binding=l.binding.as_ref().ok_or_else(stale)?;if !binding.source_bound(segment)||!binding.owns_transport(cancel){return Err(stale());}let t=l.tracks.iter().flatten().find(|t|t.segment.identity==segment.identity).ok_or_else(stale)?;if t.runtime.is_some()||t.id!=0||t.done{return Err(stale());}Ok(())})?;
  let observation=provider.entry(segment)?.inspected.observation.clone();
  let a=import_source::identify(&CONTROL.get().unwrap().a).map_err(|_|stale())?;let label=if observation.path_key==a.path_key{"A"}else{let b=import_source::identify(&CONTROL.get().unwrap().b).map_err(|_|stale())?;assert_eq!(observation.path_key,b.path_key);"B"};
  LOCAL.with(|l|{let mut l=l.borrow_mut();l.tracks.iter_mut().flatten().find(|t|t.segment.identity==segment.identity).unwrap().label=label;});
  let outer=LOCAL.with(|l|l.borrow().binding.as_ref().unwrap().reserve_native_decoder(segment.clone()));
  let outer=match outer{Ok(o)=>o,Err(e)=>{event(serde_json::json!({"event":"owner_reservation_refused","label":label,"Rc":native::view().0,"provider_active":provider.active.load(Ordering::Acquire),"error":format!("{e:?}")}));return Err(match e{s::Fault::Transport(transport::Error::Capacity)=>failure(transport::SourceFault::ResourceLimit,Cause::Limit,"Continuation wrapper reservation refused"),_=>stale()});}};
  event(serde_json::json!({"event":"owner_reserved_before_File","label":label,"Rc":native::view().0,"provider_active":provider.active.load(Ordering::Acquire)}));
  Ok(Self{outer,reservation:None,label,file_witness:None})
 }
 pub(crate) fn file<A:Authority>(&mut self,provider:&mut DecoderProvider<A>,segment:&worker::Segment)->Result<Arc<std::fs::File>>{
  self.reservation=Some(provider.reserve_entry_cleanup(segment)?);
  let observation=provider.entry(segment)?.inspected.observation.clone();let label=self.label;
  let mut selected=observation.clone();if owner_fault("file",label){selected.path=std::env::current_exe().unwrap().parent().unwrap().join("absent-continuation-owner-input");assert!(!selected.path.exists());}
  let file=match import_source::open_verified_overlapped(&selected){Ok(file)=>Arc::new(file),Err(e)=>{event(serde_json::json!({"event":"preactivation_File_open_failed","label":label,"os_code":e.raw_os_error(),"Rc":native::view().0,"provider_active":provider.active.load(Ordering::Acquire)}));return Err(io_error(e));}};
  if mode(if label=="A"{"cont-callback-null-A"}else{"cont-callback-null-B"}){LOCAL.with(|l|{l.borrow_mut().tracks.iter_mut().flatten().find(|t|t.segment.identity==segment.identity).unwrap().failed_callback_file=Some(Arc::downgrade(&file));});}
  if owner_fault("unwind",label)||label=="B"&&mode("cont-preparation-policy-B"){self.file_witness=Some(UnopenedFile{label,file:Arc::downgrade(&file)});}
  if owner_fault("unwind",label){panic!("Injected preactivation unwind after verified File, before SourceGuard");}
  check_pinned(&provider.entry(segment)?.inspected.file,&observation)?;check_pinned(&file,&observation)?;Ok(file)
 }
 pub(crate) fn install<A:Authority>(mut self,provider:&DecoderProvider<A>,segment:&worker::Segment,boxed:Box<dyn worker::Source>)->Result<Box<dyn worker::Source>>{
  let reservation=self.reservation.take().ok_or_else(stale)?;
  LOCAL.with(|l|{let mut l=l.borrow_mut();let t=l.tracks.iter_mut().flatten().find(|t|t.segment.identity==segment.identity).unwrap();t.reservation=Some(reservation);t.runtime=Some(provider.runtime.clone());assert_eq!(native::view().0,0);});
  event(serde_json::json!({"event":"native_source_open","label":self.label,"identity":format!("{:?}",segment.identity),"Rc_before":native::view().0}));self.outer.install(boxed).map_err(|_|stale())
 }
}
pub(crate) fn inner_null(s:&worker::Segment)->bool {if !active(){return false;}LOCAL.with(|l|l.borrow().tracks.iter().flatten().find(|t|t.segment.identity==s.identity).is_some_and(|t|mode(if t.label=="A"{"cont-inner-null-A"}else{"cont-inner-null-B"})))}
pub(crate) fn preparation_observed(s:&worker::Segment,plan:&StoragePlan){if !active(){return;}let label=LOCAL.with(|l|l.borrow().tracks.iter().flatten().find(|t|t.segment.identity==s.identity).map(|t|t.label));
 event(serde_json::json!({"event":"common_source_preparation","label":label,"identity":format!("{:?}",s.identity),"frames":MAX_CHUNK_FRAMES,"channels":s.spec.layout.channels(),"representation":plan.representation,"elements":plan.elements,"pcm_bytes":plan.bytes,"source_box_bytes":SOURCE_BOX_BYTES,"source_box_and_pcm_payload":SOURCE_BOX_BYTES.checked_add(plan.bytes),"callback_bytes_already_native_host_group":size_of::<Callback>(),"reservation_inline":size_of::<source_owner::SourceReservation<crate::decoder_provider::symphonia::LayoutAuthority>>(),"native_ledger_empty":native_reservation::snapshot().is_none(),"Rc":native::view().0}));
}
pub(crate) fn common_provider(s:&worker::Segment){if active(){event(serde_json::json!({"event":"common_provider_optional_open","identity":format!("{:?}",s.identity)}));}}
pub(crate) fn test_binding<A:Authority>(binding:&mut SourceBinding<A>){if active()&&mode("cont-preparation-policy-B"){let b=LOCAL.with(|l|l.borrow().tracks.iter().flatten().find(|t|t.segment.identity==binding.segment.identity).is_some_and(|t|t.label=="B"));if b{binding.segment.decision.requested.explicit_f64_stage=!binding.segment.decision.requested.explicit_f64_stage;event(serde_json::json!({"event":"prepared_policy_changed_before_install","source":binding.segment.identity.source_generation}));}}}
struct UnopenedFile{label:&'static str,file:std::sync::Weak<std::fs::File>}
impl Drop for UnopenedFile{fn drop(&mut self){event(serde_json::json!({"event":"unopened_File_value_dropped","label":self.label,"strong":self.file.strong_count(),"Rc":native::view().0}));}}
fn owner_fault(kind:&str,label:&str)->bool{let c=CONTROL.get().unwrap();c.leg.load(Ordering::Acquire)==1&&c.mode.strip_prefix("cont-owner-").and_then(|s|s.strip_suffix(label)).is_some_and(|s|s.strip_suffix('-')==Some(kind))}
pub(crate) fn owner_null(segment:&worker::Segment)->bool{let label=LOCAL.with(|l|l.borrow().tracks.iter().flatten().find(|t|t.segment.identity==segment.identity).unwrap().label);owner_fault("null",label)}
pub(crate) fn opened(id:u64,source:abi::Source,file:&Arc<std::fs::File>)->Result<()>{LOCAL.with(|l|{
 let mut l=l.borrow_mut();if l.frame.is_some(){return Err(stale());}let intent=l.intent;
 if let Intent::Registered(identity)=intent{let t=l.tracks.iter_mut().flatten().find(|t|t.segment.identity==identity).ok_or_else(stale)?;let observation=import_source::identify(if t.label=="A"{&CONTROL.get().unwrap().a}else{&CONTROL.get().unwrap().b}).map_err(|_|stale())?;
  let token=t.reservation.take().ok_or_else(stale)?.bind_detached(source,id,file,&observation);t.token=Some(match token{Ok(t)=>t,Err(e)=>{std::mem::forget(e.original);return Err(stale());}});t.id=id;
 }
 l.frame=Some(Frame{id,source,intent});Ok(())
})}
struct InspectionEnd;
pub(crate) fn closed(id:u64,callback:Option<Box<Callback>>,runtime:Arc<OptionalRuntime>)->Result<()>{
 let Some(callback)=callback else{return Ok(())};let frame=LOCAL.with(|l|l.borrow_mut().frame.take()).ok_or_else(stale)?;
 if frame.id!=id{std::mem::forget((frame,callback));return Err(stale());}
 if matches!(frame.intent,Intent::Registered(_)){let mut out=abi::NativeResourceGeometryV1{flags:91,..Default::default()};let before=out;assert_ne!(unsafe{kouphonic_ffmpeg_adapter::resource_geometry::kp_ffmpeg_resource_geometry_v1(1,id,&frame.source,104,&mut out)},abi::OK);assert_eq!(out,before);event(serde_json::json!({"event":"closed_geometry_refused","id":id,"Rc":native::view().0,"unchanged":true}));}
 let receipt=if native::view().0==0&&!cfg!(feature="external-lifecycle-verification"){None}else{Some(match native::closed_receipt(id,frame.source){Ok(r)=>r,Err(_)=>{std::mem::forget(callback);return Err(stale());}})};
 let file=callback.source.file.clone();
 // SAFETY: exact known native close and synchronous I/O return. Later owned
 // decoder destruction/File uniqueness precede native source release.
 let original=unsafe{kouphonic_ffmpeg_host::source_final::ClosedCallback::from_closed_original(Payload{callback,_runtime:runtime},frame.source,id,&file)};
 match frame.intent{
  Intent::Probe=>{let retired=original.retire_on_original().ok().unwrap();let before=retired.retire_file(file).ok().unwrap();
   // SAFETY: actual synchronous inspection returned, callback/File are gone.
   let host=unsafe{before.finish_original_inspection(InspectionEnd)}.ok().unwrap();if let Some(r)=receipt{assert_eq!(r.release(host),abi::OK);}else{drop(host);}assert!(native_reservation::snapshot().is_none());
   event(serde_json::json!({"event":"probe_retired","Rc":native::view().0}));Ok(())},
  Intent::Registered(identity)=>LOCAL.with(|l|{let mut l=l.borrow_mut();let t=l.tracks.iter_mut().flatten().find(|t|t.segment.identity==identity).ok_or_else(stale)?;
   t.closed=Some(match t.token.take().ok_or_else(stale)?.bind_closed(original){Ok(c)=>c,Err(e)=>{std::mem::forget((e.original,file,receipt));return Err(stale());}});t.file=Some(file);t.receipt=receipt;Ok(())})
 }
}
pub(crate) fn closed_registered(segment:&worker::Segment,callback:Option<Box<Callback>>,runtime:Arc<OptionalRuntime>)->Result<()>{if callback.is_none(){return Ok(());}let id=LOCAL.with(|l|l.borrow().frame.as_ref().filter(|f|matches!(f.intent,Intent::Registered(i)if i==segment.identity)).map(|f|f.id)).ok_or_else(stale)?;closed(id,callback,runtime)}
pub(crate) fn decoder_destroyed(permit:NativeDecoderRetirementPermit){
 let mut failed=false;
 LOCAL.with(|l|{let mut l=l.borrow_mut();let index=l.tracks.iter().position(|t|t.as_ref().is_some_and(|t|t.segment.identity==permit.identity())).unwrap();
  let Local{binding,last,tracks,..}=&mut *l;let binding=binding.as_ref().unwrap();
  assert!(permit.authorizes(binding,&tracks[index].as_ref().unwrap().segment));let foreign_task=last.as_ref();let t=tracks[index].as_mut().unwrap();
  if let Some(file)=t.failed_callback_file.take(){event(serde_json::json!({"event":"failed_callback_File_value_dropped","label":t.label,"strong":file.strong_count(),"native_id":t.id}));}
  if t.id==0{drop(t.reservation.take());t.done=true;event(serde_json::json!({"event":"unopened_decoder_destroyed","label":t.label,"native_ledger_empty":native_reservation::snapshot().is_none(),"Rc":native::view().0}));return;}
  let Some(closed)=t.closed.take()else{failed=true;return;};let entry_file_strong=closed.entry_file_strong();
  if CONTROL.get().unwrap().mode=="cont-permit-gates"{
   let mut wrong=t.segment.clone();wrong.query_revision+=1;assert!(!permit.authorizes(binding,&wrong));
   std::thread::scope(|scope|assert!(scope.spawn(||!permit.authorizes(binding,&t.segment)).join().unwrap()));
   if let Some(old)=foreign_task{assert!(!permit.authorizes(old,&t.segment));}
   event(serde_json::json!({"event":"decoder_permit_gates","label":t.label,"stamp_refused":true,"thread_refused":true,"foreign_task_checked":foreign_task.is_some()}));
  }
  let file=t.file.take().unwrap();let weak=(mode("cont-file-weak-retry")&&t.label=="A").then(||Arc::downgrade(&file));
  let held=(mode("cont-file-held")&&t.label=="A").then(||file.clone());
  let (before,entry)=match closed.retire_native(file){Ok(v)=>v,Err(e)=>{
    assert!(weak.is_some()||held.is_some());assert_eq!(native::view().0,6);event(serde_json::json!({"event":"native_file_alias_refused","Rc":native::view().0,"retry":weak.is_some(),"error":format!("{:?}",e.error)}));
    if weak.is_some(){drop(weak);let(token,retired,file)=e.original;token.resume_native(retired,file).ok().unwrap()}
    else{std::mem::forget((e.original,held));failed=true;return;}
  }};
  // SAFETY: the private permit came only from actual original Box destruction;
  // its original task/source row matched above. Exact callback/native File are
  // now physically gone. Entry/output File allocation remains independent.
  let host=unsafe{before.finish_original_decoder(permit)}.ok().unwrap();
  if let Some(receipt)=t.receipt.take(){if receipt.release(host)!=abi::OK{std::mem::forget(entry);failed=true;return;}}else{drop(host);}
  assert!(native_reservation::snapshot().is_none());drop(entry);t.done=true;
  event(serde_json::json!({"event":"decoder_native_released","label":t.label,"source":t.segment.identity.source_generation,"entry_file_strong":entry_file_strong,"Rc":native::view().0,"owned_decoder_destroyed":true,"output_consumed_at_release":CONTROL.get().unwrap().trace.sessions.lock().unwrap().last().map(|s|s.lock().unwrap().consumed).unwrap_or(0)}));
 });
 if failed{CONTROL.get().unwrap().failed.store(true,Ordering::Release);LOCAL.with(|l|{for t in l.borrow().tracks.iter().flatten(){if let Some(r)=&t.runtime{r.poisoned.store(true,Ordering::Release);}}});}
}
pub(crate) fn disposed(id:pcm::Identity,consumed:bool){if active(){LOCAL.with(|l|{let mut l=l.borrow_mut();let index=l.tracks.iter().position(|t|t.as_ref().is_some_and(|t|t.segment.identity==id)).unwrap();let t=l.tracks[index].as_ref().unwrap();assert!(t.done||t.runtime.is_none()&&t.id==0&&t.reservation.is_none()&&t.token.is_none()&&t.closed.is_none()&&t.file.is_none());l.tracks[index]=None;});event(serde_json::json!({"event":"source_disposed","source":id.source_generation,"consumed":consumed}));}}
pub(crate) fn finish(permit:Option<TaskRetirementPermit>)->bool{
 let safe=permit.is_some()&&!CONTROL.get().unwrap().failed.load(Ordering::Acquire)&&LOCAL.with(|l|l.borrow().tracks.iter().flatten().all(|t|t.done||t.runtime.is_none()&&t.id==0&&t.reservation.is_none()&&t.token.is_none()&&t.closed.is_none()&&t.file.is_none()))&&native::view().0==0;
 event(serde_json::json!({"event":"task_native_finish","safe":safe,"permit":permit.is_some(),"Rc":native::view().0}));
 LOCAL.with(|l|{let mut l=l.borrow_mut();if safe{l.tracks=[None,None];}else{let tracks=std::mem::replace(&mut l.tracks,[None,None]);let binding=l.binding.take();std::mem::forget((tracks,binding));}});safe
}
pub(crate) fn admission_finished(stamp:Stamp,final_task:bool,owners:[usize;4],authority:usize){if active(){event(serde_json::json!({"event":"admission_finished","epoch":stamp.output_epoch,"final_task":final_task,"Entries":owners[0],"Shared":owners[1],"wrappers":owners[2],"SQL_captures":owners[3],"Authority":authority}));}}
pub(crate) fn metadata_observed(id:u64,api:abi::Api,info:abi::StreamInfo,spec:abi::Spec){
 let label=LOCAL.with(|l|{let l=l.borrow();l.frame.as_ref().and_then(|f|if let Intent::Registered(i)=f.intent{l.tracks.iter().flatten().find(|t|t.segment.identity==i).map(|t|t.label)}else{None})});
 event(serde_json::json!({"event":"metadata_published","native_id":id,"label":label,"rate":spec.sample_rate,"mask":spec.speaker_mask,"frames":info.total_frames,"native_representation":spec.representation,"valid_bits":spec.valid_bits}));
 if label.is_some(){seek_control::metadata(id,api,info);}
 if label==Some("B")&&!seek_control::hold(){CONTROL.get().unwrap().trace.freeze_consumption.store(false,Ordering::Release);}
 if label==Some("B")&&mode("cont-cancel-B"){LOCAL.with(|l|l.borrow().binding.as_ref().unwrap().request_cancel().unwrap());event(serde_json::json!({"event":"B_cancel_before_PCM"}));}
 if label==Some("A")&&mode("cont-public-gate"){
  let mut bytes=[0x5au8;256];let mut p=abi::Pcm{size:size_of::<abi::Pcm>()as u32,reserved:abi::F64,data:bytes.as_mut_ptr(),capacity_bytes:256,frames:73,representation:91,start_frame:83};let mut spec=abi::Spec{size:size_of::<abi::Spec>()as u32,sample_rate:12345,..Default::default()};
  assert_ne!(unsafe{api.read.unwrap()(id+1,&mut p,&mut spec)},abi::OK);assert_eq!(p.frames,73);assert!(bytes.iter().all(|b|*b==0x5a));
  std::thread::scope(|scope|{let read=api.read.unwrap();scope.spawn(move||{let mut bytes=[0x5au8;256];let mut p=abi::Pcm{size:size_of::<abi::Pcm>()as u32,reserved:abi::F64,data:bytes.as_mut_ptr(),capacity_bytes:256,frames:73,representation:91,start_frame:83};let mut s=abi::Spec{size:size_of::<abi::Spec>()as u32,sample_rate:12345,..Default::default()};assert_ne!(unsafe{read(id,&mut p,&mut s)},abi::OK);assert_eq!(p.frames,73);assert!(bytes.iter().all(|b|*b==0x5a));}).join().unwrap();});
  let mut external=abi::Api::default();assert_eq!(unsafe{kouphonic_ffmpeg_adapter::kp_ffmpeg_get_api(abi::ABI_VERSION,size_of::<abi::Api>()as u32,&mut external)},abi::OK);
  assert_ne!(unsafe{external.read.unwrap()(id,&mut p,&mut spec)},abi::OK);assert_eq!(p.frames,0);assert_eq!(spec.sample_rate,12345);assert!(bytes.iter().all(|b|*b==0x5a));event(serde_json::json!({"event":"PCM_publication_gates","foreign_id_refused":true,"foreign_thread_refused":true,"external_table_refused":true,"PCM_sentinels_unchanged":true}));
 }

}
fn runtime()->Arc<OptionalRuntime>{let api=unsafe{kouphonic_ffmpeg_adapter::source_publication::same_link_playback_api()};let mut capabilities=abi::Capabilities{size:size_of::<abi::Capabilities>()as u32,..Default::default()};assert_eq!(unsafe{api.capabilities.unwrap()(&mut capabilities)},abi::OK);Arc::new(OptionalRuntime{api:Some(api),capabilities,set_id:{#[cfg(feature="external-lifecycle-verification")]{kouphonic_ffmpeg_adapter::set_id().into()}#[cfg(not(feature="external-lifecycle-verification"))]{"private same-link native continuation".into()}},unavailable:String::new(),poisoned:AtomicBool::new(false),header_policy:None})}
fn import(library:&crate::worker::LibraryWorker,path:&Path,track:i64)->crate::worker::LibrarySource{
 let request=library.try_import_source(crate::worker::SourceKind::File,path).unwrap();until(||{let p=library.import_progress();p.request_id==request&&p.retired});assert_eq!(library.import_progress().committed,1);assert_eq!(library.import_progress().errors,0);
 library.try_source(crate::query::TrackId::new(track).unwrap(),31).unwrap();let mut value=None;until(||{if let Some(crate::worker::LibraryResult::Source{source,..})=library.try_result(){value=source;}value.is_some()});value.unwrap()
}
pub fn run(path:&Path,name:&str)->serde_json::Value{
 assert!(matches!(name,"cont-seek"|"cont-seek-adaptive"|"cont-seek-cancel"|"cont-authority-null-A"|"cont-authority-null-B"|"cont-adaptive-pair"|"cont-pair"|"cont-permit-gates"|"cont-file-weak-retry"|"cont-file-held"|"cont-cancel-B"|"cont-native-io-null-A"|"cont-native-io-null-B"|"cont-pin-copy-null-B"|"cont-public-gate"|"cont-close-failure"|"cont-drop-unwind"|"cont-admission-failure"|"cont-owner-null-A"|"cont-owner-null-B"|"cont-owner-file-A"|"cont-owner-file-B"|"cont-owner-unwind-A"|"cont-owner-unwind-B"|"cont-inner-null-A"|"cont-inner-null-B"|"cont-callback-null-A"|"cont-callback-null-B"|"cont-pcm-null-A"|"cont-pcm-null-B"|"cont-preparation-policy-B"|"cont-lease-null-B"|"cont-lease-diagnostic-null-B"|"cont-event-failure-B"|"cont-copy-path-null-B"|"cont-copy-bytes-null-B"|"cont-copy-key-null-B"|"cont-copy-endpoint-null-B"));assert!(!cfg!(test));let origins=original_module_origins();let manifest:serde_json::Value=serde_json::from_str(include_str!("../../../../../CONTINUATION_INPUTS_V2.json")).unwrap();
 // Manifest paths are repository-relative; find the explicit shared workspace.
 let workspace=Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(7).unwrap();let b=workspace.join(manifest[1]["media"]["path"].as_str().unwrap());
 let trace=Arc::new(output::Trace::default());trace.buffer_frames.store(64,Ordering::Release);
 let control=Arc::new(Control{mode:name.into(),leg:AtomicUsize::new(0),a:path.into(),b:b.clone(),events:Mutex::new(Vec::new()),trace:trace.clone(),failed:AtomicBool::new(false),reads:AtomicUsize::new(0),ios:AtomicUsize::new(0)});assert!(CONTROL.set(control.clone()).is_ok());
 let primitive_PCM=if name=="cont-pcm-null-A"{Some(pcm_storage::primitive_controls())}else{None};
 let root=std::env::current_exe().unwrap().parent().unwrap().join("continuation-install");std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();let mut library=crate::worker::LibraryWorker::start(crate::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();let mut engine=crate::playback::app_engine::start_with_output::<output::Factory>(library.playback_authority(),runtime()).unwrap();library.install_technical_probe(engine.handle().probe()).unwrap();let sources=[import(&library,path,1),import(&library,&b,2)];
 let sink=trace.clone();let mut player=playback::device::DevicePlayback::with_output_factory(engine.handle(),playback::device::EndpointPolicy::Default,Box::new(move|_,generation|Ok((output::Factory{trace:sink.clone(),generation},output::signals())))).unwrap();let mut settings=settings::audio::AudioSettings::default();settings.config.force_f64=!matches!(name,"cont-adaptive-pair"|"cont-seek-adaptive");player.capture_settings(settings).unwrap();if !seek_control::selected(name){player.enable_continuous();}player.set_gain(0.5).unwrap();
 if seek_control::selected(name){return seek_control::run(library,engine,player,sources,control,&manifest,workspace);}
 let expected:Vec<f64>=manifest.as_array().unwrap().iter().flat_map(|m|{let bytes=std::fs::read(workspace.join(m["oracle"]["path"].as_str().unwrap())).unwrap();bytes.as_chunks::<4>().0.iter().map(|b|f64::from(f32::from_le_bytes(*b))*0.5).collect::<Vec<_>>()}).collect();assert!(expected.iter().any(|x|*x!=0.0));let mut ended=Vec::new();
 let fatal=matches!(name,"cont-file-held"|"cont-close-failure"|"cont-drop-unwind"|"cont-admission-failure"|"cont-owner-unwind-A"|"cont-owner-unwind-B");
 for leg in 0..if fatal{1}else{2}{
  control.leg.store(leg+1,Ordering::Release);trace.freeze_consumption.store(true,Ordering::Release);
  let expect_failure=leg==0&&matches!(name,"cont-authority-null-A"|"cont-authority-null-B"|"cont-file-held"|"cont-cancel-B"|"cont-native-io-null-A"|"cont-native-io-null-B"|"cont-pin-copy-null-B"|"cont-public-gate"|"cont-close-failure"|"cont-drop-unwind"|"cont-admission-failure"|"cont-owner-null-A"|"cont-owner-null-B"|"cont-owner-file-A"|"cont-owner-file-B"|"cont-owner-unwind-A"|"cont-owner-unwind-B"|"cont-inner-null-A"|"cont-inner-null-B"|"cont-callback-null-A"|"cont-callback-null-B"|"cont-pcm-null-A"|"cont-pcm-null-B"|"cont-preparation-policy-B"|"cont-lease-null-B"|"cont-lease-diagnostic-null-B"|"cont-event-failure-B"|"cont-copy-path-null-B"|"cont-copy-bytes-null-B"|"cont-copy-key-null-B"|"cont-copy-endpoint-null-B");
  let generation=player.play_source(&sources[0],playback::decoder::DecoderFormat{sample_rate:8000,channels:1,bits_per_sample:32,total_frames:37},library.database_generation(),31+leg as u64).unwrap();
  let second=player.queue_successor(Some(&sources[1]),library.database_generation(),31+leg as u64).unwrap().unwrap();let mut finished=false;let mut end=None;
  until(||{let snapshot=player.snapshot();assert_eq!(snapshot.generation,generation);
   if !expect_failure{assert!(snapshot.failure.is_none(),"{snapshot:?} {:?}",player.failure_detail());}
   if snapshot.source_session==second&&player.needs_successor()&&!finished{player.queue_successor(None,0,0).unwrap();finished=true;}
   if snapshot.worker_completed{end=Some(snapshot);}end.is_some()
  });let end=end.unwrap();if name=="cont-cancel-B"&&leg==0{assert!(matches!(end.state,playback::device::DeviceState::Stopped|playback::device::DeviceState::Error),"{end:?}");}else{assert_eq!(end.failure.is_some(),expect_failure,"{end:?}");}if !expect_failure{assert_eq!(end.state,playback::device::DeviceState::Ended);}
  ended.push(serde_json::json!({"leg":leg,"injected_failure":expect_failure,"state":format!("{:?}",end.state),"failure":end.failure.as_ref().map(|f|format!("{f:?}")),"snapshot":format!("{end:?}"),"detail":player.failure_detail().map(|s|s.to_string()),"worker_completed":end.worker_completed,"output_ack":end.output_stop_acknowledged}));
  if !expect_failure||name=="cont-close-failure"{
   if !expect_failure{assert!(finished&&end.output_stop_acknowledged);assert_eq!(end.played_position_frames,2011);}
   let sessions=trace.sessions.lock().unwrap();assert_eq!(sessions.len(),leg as usize+1);let stats=sessions.last().unwrap().lock().unwrap();assert_eq!(stats.starts,1);assert_eq!(stats.halts,1);assert!(stats.closed);assert!(stats.samples.len()>=expected.len());
   let max_error=stats.samples[..expected.len()].iter().zip(&expected).map(|(a,b)|{assert!(a.is_finite());(a-b).abs()}).fold(0.0f64,f64::max);assert!(max_error<=2e-5,"FAAD-derived half-gain error {max_error}");assert!(stats.samples[..37].iter().all(|x|*x==0.0));
   event(serde_json::json!({"event":"PCM_oracle","leg":leg,"frames":expected.len(),"max_abs_error":max_error,"allowed_abs_error":2e-5}));
   let mut physical=0;for(start,frames)in &stats.writes{assert_eq!(*start,physical);physical+=*frames as u64;}assert_eq!(end.submitted_content_frames,expected.len()as u64);assert_eq!(end.starvation_frames,0);assert!(stats.samples[expected.len()..].iter().all(|x|*x==0.0));
   event(serde_json::json!({"event":"output_continuity","leg":leg,"ForceF64":name!="cont-adaptive-pair","starts":stats.starts,"halts":stats.halts,"content":end.submitted_content_frames,"starvation":end.starvation_frames,"padding":end.padding_frames,"physical":physical,"processing_precision":format!("{:?}",stats.precision),"mixed_boundary_write":stats.writes.iter().any(|(s,n)|*s<37&&*s+*n as u64>37)}));
  }
 }
 drop(player);let joined=engine.join();assert_eq!(joined,!fatal);library.shutdown().unwrap();
 serde_json::json!({"mode":name,"cfg_test":false,"events":control.events.lock().unwrap().clone(),"end_snapshots":ended,"expected_content_frames":expected.len(),"output_sessions":trace.sessions.lock().unwrap().len(),"persistent_join":joined,"Rc_final":native::view().0,"actual_callback_reads":control.reads.load(Ordering::Acquire),"actual_IO_completions":control.ios.load(Ordering::Acquire),"module_origins":origins,"attachment_layout":s::serial::attachment_layout(),"adapter_layout":kouphonic_ffmpeg_adapter::reqopt_source_authority_layout(),"native_decoder_owner_bytes":s::serial::native_decoder_owner_bytes(),"continuation_owner_quote":s::serial::native_decoder_owner_quote(),"inner_owner_quote":source_owner::quote(),"callback_owner_quote":callback_owner::quote(),"primitive_PCM":primitive_PCM,"startup_binding_controls":super::super::startup_binding::controls(),"diagnostic_free_final":crate::native_owner_allocation::diagnostic_free_witness::report(),"source_wrapper_bytes":SOURCE_BOX_BYTES,"external_admission":false,"resource_admission":false,"ordinary_dispatch":false,"private_PCM":true})
}

fn mode(name:&str)->bool{CONTROL.get().is_some_and(|c|c.mode==name&&c.leg.load(Ordering::Acquire)==1)}
pub(crate) fn before_decoder_receipt(){event(serde_json::json!({"event":"before_decoder_receipt_storage","inner":crate::native_owner_allocation::inner_report(),"outer":crate::native_owner_allocation::report(),"combined":crate::native_owner_allocation::combined_report(),"callback":crate::native_owner_allocation::callback_report(),"pcm":crate::native_owner_allocation::pcm_report()}));if mode("cont-drop-unwind"){panic!("Injected original decoder wrapper destructor unwind before receipt");}}
pub(super) fn output_close_error()->Option<transport::Error>{mode("cont-close-failure").then_some(transport::Error::Device(-95))}

pub(crate) fn task_outcome(report:&s::serial::Retirement,joined:bool){if active(){event(serde_json::json!({"event":"actual_task_retirement","report":format!("{report:?}"),"reusable":report.reusable(),"output_joined":joined,"wrapper_allocation":crate::native_owner_allocation::report(),"inner_allocation":crate::native_owner_allocation::inner_report(),"combined_allocation":crate::native_owner_allocation::combined_report(),"callback_allocation":crate::native_owner_allocation::callback_report(),"pcm_allocation":crate::native_owner_allocation::pcm_report(),"lease_allocation":crate::native_owner_allocation::lease_report(),"diagnostic_allocation":crate::native_owner_allocation::diagnostic_report(),"copy_allocation":crate::native_owner_allocation::copy_report(),"native_io_allocation":crate::native_owner_allocation::native_io_report(),"native_scratch_allocation":crate::native_owner_allocation::native_scratch_report(),"authority_allocation":crate::native_owner_allocation::authority_report(),"diagnostic_free_witness":crate::native_owner_allocation::diagnostic_free_witness::report()}));}}

pub(crate) fn disposition_refusal(id:pcm::Identity,consumed:bool)->bool{
 if !mode("cont-admission-failure")||!consumed{return false;}
 LOCAL.with(|l|{let l=l.borrow();let Some(t)=l.tracks.iter().flatten().find(|t|t.segment.identity==id&&t.label=="A")else{return false;};
  assert!(t.done);assert!(l.tracks.iter().flatten().any(|t|t.label=="B"&&t.id!=0));assert!(l.binding.as_ref().unwrap().observed_source_stamp(id).is_some());
  event(serde_json::json!({"event":"actual_consumed_admission_refused","source":id.source_generation,"native_A_retired":true,"B_opened":true,"Rc":native::view().0}));true
 })
}

pub(crate) fn callback_null()->bool {
 if !active(){return false;}
 LOCAL.with(|l|{let l=l.borrow();let Intent::Registered(id)=l.intent else{return false;};let Some(t)=l.tracks.iter().flatten().find(|t|t.segment.identity==id)else{return false;};mode(if t.label=="A"{"cont-callback-null-A"}else{"cont-callback-null-B"})})
}
pub(crate) fn callback_stage(stage:&str) {
 if !active(){return;}
 let label=LOCAL.with(|l|{let l=l.borrow();let Intent::Registered(id)=l.intent else{return None;};l.tracks.iter().flatten().find(|t|t.segment.identity==id).map(|t|t.label)});
 let snapshot=native_reservation::snapshot().unwrap();
 event(serde_json::json!({"event":"callback_storage_stage","stage":stage,"label":label,"serial":snapshot.serial,"phase":format!("{:?}",snapshot.phase),"native_id":snapshot.native_id,
  "callback_allocated":snapshot.quote.callback_allocated,"native_owner_acquired":snapshot.quote.native_owner_acquired,"host_callback_and_path_bytes":snapshot.quote.host_callback_and_path_bytes,"native_allocation_total_complete":snapshot.quote.native_allocation_total_complete,"Rc":native::view().0}));
}

pub(crate) fn pcm_null(s:&worker::Segment)->bool {
 if !active(){return false;}
 LOCAL.with(|l|{let l=l.borrow();l.tracks.iter().flatten().find(|t|t.segment.identity==s.identity).is_some_and(|t|mode(if t.label=="A"{"cont-pcm-null-A"}else{"cont-pcm-null-B"}))})
}
pub(crate) fn pcm_stage(s:&worker::Segment,stage:&str,elements:usize,width:usize,representation:u32) {
 if !active(){return;}
 let label=LOCAL.with(|l|l.borrow().tracks.iter().flatten().find(|t|t.segment.identity==s.identity).map(|t|t.label));
 event(serde_json::json!({"event":"PCM_storage_stage","stage":stage,"label":label,"frames":MAX_CHUNK_FRAMES,"channels":s.spec.layout.channels(),"elements":elements,"bytes":elements.checked_mul(width),"representation":representation,"native_ledger_empty":native_reservation::snapshot().is_none(),"Rc":native::view().0}));
}


pub(crate) fn lease_null(s:&worker::Segment)->bool{
 if !active(){return false;}
 // Source registration order in this finite A/B fixture; no authority follows.
 LOCAL.with(|l|l.borrow().tracks.iter().position(|t|t.as_ref().is_some_and(|t|t.segment.identity==s.identity))==Some(1))&&(mode("cont-lease-null-B")||mode("cont-lease-diagnostic-null-B"))
}
pub(crate) fn diagnostic_null(bytes:&[u8])->bool{
 mode("cont-lease-diagnostic-null-B")&&bytes==b"Output lease storage reservation refused"&&LOCAL.with(|l|l.borrow().binding.is_some())
}
pub(crate) fn event_failure()->bool{
 mode("cont-event-failure-B")&&LOCAL.with(|l|l.borrow().tracks.iter().flatten().any(|t|t.label=="B"&&t.id==0&&t.runtime.is_none()))
}
pub(crate) fn event_refused(error:&std::io::Error){event(serde_json::json!({"event":"actual_CreateEventW_refused","os_code":error.raw_os_error(),"native_ledger_empty":native_reservation::snapshot().is_none(),"Rc":native::view().0}));}
pub(crate) fn source_memory(s:&worker::Segment,bytes:usize,representation:u32,id:u64){
 if !active(){return;}
 LOCAL.with(|l|{let mut l=l.borrow_mut();let source=l.frame.as_ref().expect("Actual original frame").source;if let Some(t)=l.tracks.iter_mut().flatten().find(|t|t.segment.identity==s.identity&&!t.joined_memory){let memory=source_resources::NativeSourceMemory::capture(s,bytes,representation,id).expect("Actual original source/native memory");if let Some(geometry)=source_geometry(id,source){let memory=memory.with_geometry(geometry).expect("Exact source-bound compiler components");
 #[cfg(feature="external-lifecycle-verification")]let memory={let m=super::super::external_lifecycle::observed_memory(source,s).expect("Actual source-bound external authority");let mut wrong=source;wrong.length+=1;assert!(super::super::external_lifecycle::observed_memory(wrong,s).is_none());memory.with_external(m)};
 t.memory=Some(memory);}}});
}
pub(crate) fn join_resources(s:&worker::Segment,facts:&processing::ConversionFacts,plan:Option<crate::playback::session::transport_plan::TransportPlan>){
 if !active(){return;}
 let memory=LOCAL.with(|l|{let mut l=l.borrow_mut();let t=l.tracks.iter_mut().flatten().find(|t|t.segment.identity==s.identity&&!t.joined_memory)?;let memory=t.memory.take()?;t.joined_memory=true;Some(memory)});
 let Some(memory)=memory else{return;};let plan=plan.expect("Actual initialized output TransportPlan");let g=plan.geometry();
 let base=crate::application::Application::playback_requested_resource_accounting(s.decision.wire.tuple(),g.buffer_frames(),g.period_frames(),facts,None).expect("Actual transport/conversion categories");
 let report=memory.join(base.clone(),s,facts,s::serial::native_decoder_owner_bytes()).expect("Original host/source partition");
 let mut wrong=s.clone();wrong.query_revision+=1;assert!(memory.join(base.clone(),&wrong,facts,s::serial::native_decoder_owner_bytes()).is_err());
 wrong=s.clone();wrong.identity.source_generation+=1;assert!(memory.join(base.clone(),&wrong,facts,s::serial::native_decoder_owner_bytes()).is_err());
 assert!(memory.join(base,s,facts,usize::MAX).is_err());
 event(serde_json::json!({"event":"joined_original_host_resources","report":report,"wrong_stamp_refused":true,"wrong_source_refused":true,"overflow_refused":true}));
}

pub(crate) fn copy_null(site:&str)->bool{
 if site=="path"&&mode("cont-pin-copy-null-B")&&LEASE_COPY.with(|v|v.get()){return true;}
 if !active()||!LOCAL.with(|l|l.borrow().tracks.iter().flatten().any(|t|t.label=="B"&&t.id==0&&t.runtime.is_none())){return false;}
 match site{"path"=>mode("cont-copy-path-null-B"),"bytes"=>mode("cont-copy-bytes-null-B"),"key"=>mode("cont-copy-key-null-B"),"endpoint"=>mode("cont-copy-endpoint-null-B"),_=>false}
}

pub(crate) fn native_null(id:u64,site:u32)->bool{
 if !active(){return false;}
 LOCAL.with(|l|{let l=l.borrow();let Some(f)=l.frame.as_ref().filter(|f|f.id==id)else{return false};let Intent::Registered(identity)=f.intent else{return false};
 let Some(t)=l.tracks.iter().flatten().find(|t|t.segment.identity==identity)else{return false};
 match(site,t.label){(1,"A")=>mode("cont-native-io-null-A"),(1,"B")=>mode("cont-native-io-null-B"),(2,"A")=>mode("cont-native-scratch-null-A"),(2,"B")=>mode("cont-native-scratch-null-B"),_=>false}})
}
pub(crate) fn watch_diagnostic(bytes:&[u8])->bool{mode("cont-file-held")&&bytes==b"Previous optional decoder could not safely retire; restart required"&&LOCAL.with(|l|l.borrow().binding.is_some())}
fn source_geometry(id:u64,source:abi::Source)->Option<abi::NativeResourceGeometryV1>{
 let query:abi::GetResourceGeometryV1=kouphonic_ffmpeg_adapter::resource_geometry::kp_ffmpeg_resource_geometry_v1;
 let marker=abi::NativeResourceGeometryV1{source_id:777,flags:99,..Default::default()};let mut out=marker;
 let status=unsafe{query(1,id,&source,104,&mut out)};if status!=abi::OK{assert_eq!(out,marker);event(serde_json::json!({"event":"geometry_unavailable_original_failure","id":id,"status":status,"unchanged":true}));return None;}let geometry=out;let mut refused=0;
 macro_rules! deny{($version:expr,$id:expr,$source:expr,$bytes:expr)=>{{let mut value=marker;assert_ne!(unsafe{query($version,$id,$source,$bytes,&mut value)},abi::OK);assert_eq!(value,marker);refused+=1;}}}
 deny!(2,id,&source,104);deny!(1,id+1,&source,104);deny!(1,id,&source,96);let mut wrong=source;wrong.length+=1;deny!(1,id,&wrong,104);wrong=source;wrong.flags^=1;deny!(1,id,&wrong,104);wrong=source;wrong.context=std::ptr::null_mut();deny!(1,id,&wrong,104);
 std::thread::scope(|s|s.spawn(move||{let mut value=marker;assert_ne!(unsafe{query(1,id,&source,104,&mut value)},abi::OK);assert_eq!(value,marker);}).join().unwrap());refused+=1;
 let mut words=[0x5a5a5a5a5a5a5a5au64;13];unsafe{words.as_mut_ptr().cast::<abi::Source>().write(source)};let before=words;
 assert_ne!(unsafe{query(1,id,words.as_ptr().cast(),104,words.as_mut_ptr().cast())},abi::OK);assert_eq!(words,before);refused+=1;
 let mut again=marker;assert_eq!(unsafe{query(1,id,&source,104,&mut again)},abi::OK);assert_eq!(again,geometry);
 event(serde_json::json!({"event":"source_bound_native_geometry","id":id,"version":geometry.version,"size":geometry.size,"slot":geometry.adapter_static_bytes,"typed_grant":geometry.typed_grant_bytes,"refused_unchanged":refused,"no_sticky_poison":true,"external_admission":false}));Some(geometry)
}

thread_local!{static LEASE_COPY:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
pub(crate) struct LeaseCopyScope;
impl Drop for LeaseCopyScope{fn drop(&mut self){LEASE_COPY.with(|v|v.set(false));}}
pub(crate) fn lease_copy_scope(s:&worker::Segment)->LeaseCopyScope{
 let selected=active()&&LOCAL.with(|l|l.borrow().tracks.iter().position(|t|t.as_ref().is_some_and(|t|t.segment.identity==s.identity))==Some(1));LEASE_COPY.with(|v|v.set(selected));LeaseCopyScope
}

#[cfg(feature="external-lifecycle-verification")]
pub(crate) fn external_witness(cancel:Option<&transport::Cancellation>)->Option<s::serial::ExternalTaskWitness>{
 LOCAL.with(|l|{let l=l.borrow();match l.intent{Intent::Probe=>None,Intent::Registered(id)=>{let t=l.tracks.iter().flatten().find(|t|t.segment.identity==id).expect("Original registered source");let b=l.binding.as_ref().expect("Original Task");let cancel=cancel.expect("Original transport cancellation");
 if CONTROL.get().unwrap().mode=="cont-permit-gates"{let mut wrong=t.segment.clone();wrong.query_revision+=1;assert!(b.external_witness(&wrong,cancel).is_err());super::super::external_lifecycle::witness_refused();let segment=&t.segment;std::thread::scope(|s|assert!(s.spawn(move||b.external_witness(segment,cancel).is_err()).join().unwrap()));super::super::external_lifecycle::witness_refused();if let Some(old)=&l.last{assert!(old.external_witness(&t.segment,cancel).is_err());super::super::external_lifecycle::witness_refused();}}
 Some(b.external_witness(&t.segment,cancel).expect("Original bound task/transport"))}}})
}

#[cfg(feature="external-lifecycle-verification")]
pub(crate) fn authority_null()->bool{
 if !active(){return false;}
 LOCAL.with(|l|{let l=l.borrow();let Intent::Registered(id)=l.intent else{return false;};l.tracks.iter().flatten().find(|t|t.segment.identity==id).is_some_and(|t|mode(if t.label=="A"{"cont-authority-null-A"}else{"cont-authority-null-B"}))})
}
