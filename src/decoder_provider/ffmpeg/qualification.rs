//! Candidate qualification observations. Never constructs a runtime-policy permit.
use super::*;
use std::{path::PathBuf,sync::OnceLock};
static CONTROL:OnceLock<Control>=OnceLock::new();
struct Control{root:PathBuf,done:AtomicBool,result:Mutex<Option<serde_json::Value>>}
struct InspectionEnd;
struct Payload{callback:Box<Callback>,_runtime:Arc<OptionalRuntime>}
fn loaded()->Vec<bool>{["kouphonic_ffmpeg_adapter.dll","avcodec-62.dll","avformat-62.dll","avutil-60.dll"].into_iter().map(|n|{let n:Vec<u16>=n.encode_utf16().chain([0]).collect();!unsafe{windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(n.as_ptr())}.is_null()}).collect()}
fn fixture(gain:i16)->Vec<u8>{
 let mut b=vec![0u8;47];b[..6].copy_from_slice(b"OggS\0\x02");b[14..18].copy_from_slice(&19u32.to_le_bytes());b[26]=1;b[27]=19;b[28..38].copy_from_slice(b"OpusHead\x01\x02");b[38..40].copy_from_slice(&312u16.to_le_bytes());b[40..44].copy_from_slice(&48000u32.to_le_bytes());b[44..46].copy_from_slice(&gain.to_le_bytes());
 let mut crc=0u32;for v in &b{crc^=u32::from(*v)<<24;for _ in 0..8{crc=if crc&0x80000000!=0{(crc<<1)^0x04c11db7}else{crc<<1};}}b[22..26].copy_from_slice(&crc.to_le_bytes());b
}
pub(crate) fn original_worker(){
 let Some(c)=CONTROL.get()else{return;};
 let runtime=OptionalRuntime::unavailable("Candidate structural observations are not ordinary qualification");
 let api=unsafe{kouphonic_ffmpeg_adapter::source_publication::same_link_metadata_api()};
 let mut rows=Vec::new();
 for (index,gain) in [0,1536,-1536,i16::MIN,i16::MAX,0].into_iter().enumerate(){
  let path=c.root.join(format!("header-{index}.ogg"));let mut bytes=fixture(gain);if index==5{bytes[22]^=1;}std::fs::write(&path,&bytes).unwrap();
  let observation=import_source::identify(&path).unwrap();let file=Arc::new(import_source::open_verified_overlapped(&observation).unwrap());let source=io::FileSource::new(file,observation,None).unwrap();
  let mut o=Opening::allocate(runtime.clone(),api,source,decode::Cancellation::default(),None,None,native_reservation::Kind::Ogg).unwrap();
  let source=o.original_source();assert_eq!(unsafe{api.open.unwrap()(&source,abi::AUTO,&mut o.id)},abi::OK);let id=o.id;
  o.callback.as_mut().unwrap().resources().unwrap().native_opened(id).unwrap();o.callback.as_mut().unwrap().resources().unwrap().begin_initialization().unwrap();
  assert_eq!(kouphonic_ffmpeg_adapter::source_final::diagnostic::view().0,0);
  let marker=abi::SourcePreflightV1{source_id:999,flags:91,..Default::default()};let mut facts=marker;
  let status=unsafe{kouphonic_ffmpeg_adapter::source_preflight::kp_ffmpeg_source_preflight_v1(1,id,&source,72,&mut facts)};
  assert_eq!(status,if index==5{abi::INVALID}else{abi::OK});
  if index==5{assert_eq!(facts,marker);}else{assert_eq!(facts.header_gain_q8,i32::from(gain));assert_eq!((facts.channels,facts.pre_skip,facts.flags),(2,312,abi::PREFLIGHT_HEADER_ONLY));}
  let mut again=marker;assert_eq!(unsafe{kouphonic_ffmpeg_adapter::source_preflight::kp_ffmpeg_source_preflight_v1(1,id,&source,72,&mut again)},status);assert_eq!(again,facts);
  assert_eq!(kouphonic_ffmpeg_adapter::source_final::diagnostic::view().0,0);assert!(runtime.header_gain_policy().is_none());
  o.close().unwrap();let receipt=kouphonic_ffmpeg_adapter::source_final::diagnostic::closed_receipt(id,source).ok().unwrap();
  let callback=o.callback.take().unwrap();let file=callback.source.file.clone();
  // SAFETY: actual synchronous inspection, original callback and successful
  // native close. The typed host machinery proves original File destruction.
  let closed=unsafe{kouphonic_ffmpeg_host::source_final::ClosedCallback::from_closed_original(Payload{callback,_runtime:runtime.clone()},source,id,&file)};
  let retired=closed.retire_on_original().ok().unwrap();let before=retired.retire_file(file).ok().unwrap();
  let proof=unsafe{before.finish_original_inspection(InspectionEnd)}.ok().unwrap();assert_eq!(receipt.release(proof),abi::OK);
  assert!(native_reservation::snapshot().is_none());assert_eq!(kouphonic_ffmpeg_adapter::state().ticket,0);
  use std::os::windows::fs::OpenOptionsExt;
  assert!(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).is_ok());
  rows.push(serde_json::json!({"gain_q8":gain,"status":status,"header_only":true,"gain_applied":false,"Rc_before_and_after":0,"idle_ticket_typed_release":true,"exclusive_reopen":true,"original_thread":format!("{:?}",std::thread::current().id())}));
 }
 *c.result.lock().unwrap()=Some(serde_json::json!({"header_cycles":rows,"ordinary_policy":false,"Opus_PCM":false}));c.done.store(true,Ordering::Release);
}
pub(crate) fn run(mode:&str)->serde_json::Value{
 assert!(loaded().iter().all(|v|!*v));
 if mode=="ordinary-startup-refusal"{
  let runtime=unsafe{OptionalRuntime::initialize_startup()};assert!(!runtime.available());assert!(runtime.header_gain_policy().is_none());assert!(loaded().iter().all(|v|!*v));
  return serde_json::json!({"actual_ordinary_startup_refused":runtime.unavailable_reason(),"no_private_module_loaded":true,"policy_minted":false,"worker_started":false});
 }
 assert_eq!(mode,"ordinary-qualification");
 unsafe{kouphonic_ffmpeg_adapter::initialize(super::external_lifecycle::descriptor,super::external_lifecycle::released,false)}.unwrap();
 let m=kouphonic_ffmpeg_host::candidate::manifest().unwrap();let api=unsafe{kouphonic_ffmpeg_adapter::source_publication::same_link_metadata_api()};
 let mut cap=abi::Capabilities{size:size_of::<abi::Capabilities>()as u32,..Default::default()};assert_eq!(unsafe{api.capabilities.unwrap()(&mut cap)},abi::OK);
 let reason=startup_binding::validate(&m,kouphonic_ffmpeg_adapter::set_id(),api,cap).unwrap_err();
 assert!(header_gain::runtime_policy(&m,cap).is_none());let old=kouphonic_ffmpeg_host::approved().unwrap();assert_ne!(m.set_id,old.set_id);
 let root=std::env::current_exe().unwrap().parent().unwrap().join("qualification-install");std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();assert!(CONTROL.set(Control{root,done:AtomicBool::new(false),result:Mutex::new(None)}).is_ok());
 let library=crate::worker::LibraryWorker::start(crate::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();let mut engine=crate::playback::app_engine::start(library.playback_authority(),OptionalRuntime::unavailable("Ordinary policy missing")).unwrap();
 let end=std::time::Instant::now()+std::time::Duration::from_secs(20);while !CONTROL.get().unwrap().done.load(Ordering::Acquire){assert!(std::time::Instant::now()<end);std::thread::yield_now();}
 engine.request_close();assert!(engine.join());library.shutdown().unwrap();let result=CONTROL.get().unwrap().result.lock().unwrap().take().unwrap();
 serde_json::json!({"target_graph_sha256":kouphonic_ffmpeg_host::hash(include_bytes!("../../../native/optional-ffmpeg/host/src/candidate-set.json")).unwrap(),"qualification_inputs_sha256":kouphonic_ffmpeg_host::hash(include_bytes!("../../../../QUALIFICATION_INPUTS.json")).unwrap(),"graph_set":m.set_id,"ordinary_policy_refusal":reason,"header":result,"bridge":kouphonic_ffmpeg_adapter::report(),"original_Engine_and_library_joined":true,"policy_minted":false,"ordinary_admission":false,"full_resource_admission":false})
}
