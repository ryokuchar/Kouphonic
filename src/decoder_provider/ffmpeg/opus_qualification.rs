//! Complete Opus gain fixtures reach original current-authority admission.
//! Refusal is evidence of the missing dependency, never applied-once PCM.
use super::*;
use std::sync::OnceLock;
struct Control{done:AtomicBool,failed:AtomicBool,result:Mutex<Option<serde_json::Value>>}
static CONTROL:OnceLock<Control>=OnceLock::new();
struct Payload{callback:Box<Callback>,_runtime:Arc<OptionalRuntime>}
struct InspectionEnd;
fn info_words(i:abi::StreamInfo)->[u64;16]{[i.size as u64,i.container as u64,i.codec as u64,i.profile as u64,i.stream_index as u64,i.stream_count as u64,i.flags as u64,i.default_audio_count as u64,i.total_frames,i.declared_duration as u64,i.timebase_num as u64,i.timebase_den as u64,i.raw_pts as u64,i.segment_revision,i.integrity_status as u64,i.reserved as u64]}
fn spec_words(s:abi::Spec)->[u64;7]{[s.size as u64,s.sample_rate as u64,s.channels as u64,s.representation as u64,s.valid_bits as u64,s.reserved as u64,s.speaker_mask]}
pub(crate) fn failed()->bool{CONTROL.get().is_some_and(|c|c.failed.load(Ordering::Acquire))}
pub(crate) fn original_worker(){
 let Some(control)=CONTROL.get()else{return;};let inputs:serde_json::Value=serde_json::from_str(include_str!("../../../../OPUS_GAIN_INPUTS.json")).unwrap();let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();let runtime=OptionalRuntime::unavailable("Opus original authority and applied-once policy remain unqualified");let api=unsafe{kouphonic_ffmpeg_adapter::source_publication::same_link_metadata_api()};let mut rows=Vec::new();
 for input in inputs["fixtures"].as_array().unwrap(){
  let path=root.join(input["path"].as_str().unwrap());let observation=import_source::identify(&path).unwrap();let file=Arc::new(import_source::open_verified_overlapped(&observation).unwrap());let source=io::FileSource::new(file,observation,None).unwrap();let mut o=Opening::allocate(runtime.clone(),api,source,decode::Cancellation::default(),None,None,native_reservation::Kind::Ogg).unwrap();let source=o.original_source();assert_eq!(unsafe{api.open.unwrap()(&source,abi::AUTO,&mut o.id)},abi::OK);let id=o.id;
  o.callback.as_mut().unwrap().resources().unwrap().native_opened(id).unwrap();o.callback.as_mut().unwrap().resources().unwrap().begin_initialization().unwrap();
  let mut header=abi::SourcePreflightV1::default();assert_eq!(unsafe{kouphonic_ffmpeg_adapter::source_preflight::kp_ffmpeg_source_preflight_v1(1,id,&source,72,&mut header)},abi::OK);assert_eq!(i64::from(header.header_gain_q8),input["gain_q8"].as_i64().unwrap());
  let mut info=abi::StreamInfo{size:80,total_frames:777,..Default::default()};let mut spec=abi::Spec{size:32,sample_rate:12345,..Default::default()};let before=(info_words(info),spec_words(spec));let status=unsafe{api.stream_info.unwrap()(id,&mut info,&mut spec)};assert_ne!(status,abi::OK,"Unexpected Opus authority success requires separate PCM qualification");assert_eq!((info_words(info),spec_words(spec)),before);
  let mut error=abi::ErrorInfo{size:size_of::<abi::ErrorInfo>()as u32,..Default::default()};let mut text=[0u8;512];assert_eq!(unsafe{api.last_error.unwrap()(id,&mut error,text.as_mut_ptr(),512)},abi::OK);let message=String::from_utf8_lossy(&text[..text.iter().position(|b|*b==0).unwrap_or(text.len())]).into_owned();let rc=kouphonic_ffmpeg_adapter::state().rc;
  if let Err(error)=o.close(){control.failed.store(true,Ordering::Release);rows.push(serde_json::json!({"gain_q8":input["gain_q8"],"status":status,"native_primary":message,"close_failed":format!("{error:?}"),"retained":true,"gain_applied_once_qualified":false}));std::mem::forget(o);break;}
  let receipt=kouphonic_ffmpeg_adapter::source_final::diagnostic::closed_receipt(id,source).ok().unwrap();let callback=o.callback.take().unwrap();let file=callback.source.file.clone();
  // SAFETY: actual synchronous failed inspection, successful native close and
  // original callback/File destruction; no task or source authority is forged.
  let closed=unsafe{kouphonic_ffmpeg_host::source_final::ClosedCallback::from_closed_original(Payload{callback,_runtime:runtime.clone()},source,id,&file)};let retired=closed.retire_on_original().ok().unwrap();let before=retired.retire_file(file).ok().unwrap();let host=unsafe{before.finish_original_inspection(InspectionEnd)}.ok().unwrap();assert_eq!(receipt.release(host),abi::OK);assert!(native_reservation::snapshot().is_none());assert_eq!(kouphonic_ffmpeg_adapter::state().ticket,0);
  use std::os::windows::fs::OpenOptionsExt;assert!(std::fs::OpenOptions::new().read(true).share_mode(0).open(path).is_ok());
  rows.push(serde_json::json!({"gain_q8":input["gain_q8"],"complete_stream":true,"header_only_before_constructor":true,"status":status,"native_primary":message,"native_error_status":error.status,"Rc_before_close":rc,"native_id":id,"outputs_unchanged":true,"typed_original_release":true,"exclusive_reopen":true,"gain_applied_once_qualified":false,"PCM_published":false,"policy_minted":false}));
 }
 *control.result.lock().unwrap()=Some(serde_json::json!(rows));control.done.store(true,Ordering::Release);
}
pub(crate) fn run()->serde_json::Value{
 unsafe{kouphonic_ffmpeg_adapter::initialize(super::external_lifecycle::descriptor,super::external_lifecycle::released,false)}.unwrap();assert!(CONTROL.set(Control{done:AtomicBool::new(false),failed:AtomicBool::new(false),result:Mutex::new(None)}).is_ok());let root=std::env::current_exe().unwrap().parent().unwrap().join("opus-qualification-install");std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();let library=crate::worker::LibraryWorker::start(crate::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();let mut engine=crate::playback::app_engine::start(library.playback_authority(),OptionalRuntime::unavailable("No Opus policy")).unwrap();let end=std::time::Instant::now()+std::time::Duration::from_secs(20);while !CONTROL.get().unwrap().done.load(Ordering::Acquire){assert!(std::time::Instant::now()<end);std::thread::yield_now();}engine.request_close();let joined=engine.join();assert_eq!(joined,!failed());library.shutdown().unwrap();
 serde_json::json!({"fixtures":CONTROL.get().unwrap().result.lock().unwrap().take().unwrap(),"original_Engine_clean_join":joined,"library_joined":true,"bridge":kouphonic_ffmpeg_adapter::report(),"Opus_applied_once_qualification":false,"ordinary_admission":false,"numerical_policy":false,"actual_playback_tasks":0})
}
