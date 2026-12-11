//! Explicit external preparation on the actual original Engine worker.
use super::*;
use std::{path::{Path,PathBuf},sync::{OnceLock,Mutex,atomic::{AtomicUsize,AtomicBool,Ordering}}};
static CONTROL:OnceLock<Arc<Control>>=OnceLock::new();
struct Control{boundary:Arc<PreparationRuntime>,valid:PathBuf,bad:PathBuf,leg:AtomicUsize,reads:AtomicUsize,ready:AtomicBool,failed:AtomicBool,result:Mutex<Option<serde_json::Value>>}
pub(crate) fn event_failure()->bool{CONTROL.get().is_some_and(|c|c.leg.load(Ordering::Acquire)==5)}
pub(crate) fn before_read(cancel:&decode::Cancellation){if let Some(c)=CONTROL.get(){let read=c.reads.fetch_add(1,Ordering::Relaxed)+1;if c.leg.load(Ordering::Acquire)==4&&read==3{cancel.request();}}}
pub(crate) fn consume_roots<A:Authority+'static,H,S>(provider:crate::playback::session::source::Owner<A>,admit:std::rc::Rc<std::cell::RefCell<H>>,server:std::rc::Rc<std::cell::RefCell<S>>,safe:bool)->bool{
 if CONTROL.get().is_some_and(|c|c.failed.load(Ordering::Acquire)){std::mem::forget((server,admit,provider));false}else{drop(server);drop(admit);drop(provider);safe}
}
fn exclusive(path:&Path)->bool{use std::os::windows::fs::OpenOptionsExt;std::fs::OpenOptions::new().read(true).share_mode(0).open(path).is_ok()}
fn loaded()->Vec<bool>{["kouphonic_ffmpeg_adapter.dll","avcodec-62.dll","avformat-62.dll","avutil-60.dll"].into_iter().map(|name|{let wide:Vec<u16>=name.encode_utf16().chain([0]).collect();!unsafe{windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(wide.as_ptr())}.is_null()}).collect()}
fn until(mut f:impl FnMut()->bool){let end=std::time::Instant::now()+std::time::Duration::from_secs(20);while !f(){assert!(std::time::Instant::now()<end);std::thread::yield_now();}}
fn fixture()->Vec<u8>{let mut b=vec![0u8;47];b[..6].copy_from_slice(b"OggS\0\x02");b[14..18].copy_from_slice(&19u32.to_le_bytes());b[26]=1;b[27]=19;b[28..38].copy_from_slice(b"OpusHead\x01\x02");b[38..40].copy_from_slice(&312u16.to_le_bytes());b[40..44].copy_from_slice(&48000u32.to_le_bytes());let mut crc=0u32;for v in &b{crc^=u32::from(*v)<<24;for _ in 0..8{crc=if crc&0x80000000!=0{(crc<<1)^0x04c11db7}else{crc<<1};}}b[22..26].copy_from_slice(&crc.to_le_bytes());b}
pub(crate) fn original_worker(){
 if CONTROL.get().is_none(){return;}
 let c=CONTROL.get().unwrap();let mut rows=Vec::new();let mut last=0;
 for leg in 0..6{
  c.leg.store(leg+1,Ordering::Release);c.reads.store(0,Ordering::Release);let path=if leg==1{&c.bad}else{&c.valid};let observation=import_source::identify(path).unwrap();let opened=c.boundary.open(observation,decode::Cancellation::default());
  if leg==4{let e=opened.err().expect("Actual named event creation must fail");assert_eq!(e.diagnostic.cause,Cause::Io);assert!(native_reservation::snapshot().is_none());assert!(exclusive(path));rows.push(serde_json::json!({"leg":leg,"actual_event_failure":format!("{e:?}"),"callback_reads":0,"no_native_owner":true,"exclusive_reopen":true}));continue;}
  let mut p=opened.unwrap();let id=p.opening.id;assert!(id>last);last=id;let weak=Arc::downgrade(&p.opening.callback.as_ref().unwrap().source.file);let api=c.boundary.installation.api();
  let marker=abi::SourcePreflightV1{source_id:777,flags:99,..Default::default()};let mut refused=0;
  for n in 0..4{let mut source=p.source;if n==1{source.length+=1;}if n==2{source.flags^=1;}if n==3{source.context=std::ptr::null_mut();}let mut out=marker;assert_ne!(unsafe{c.boundary.installation.preflight(if n==0{id+1}else{id},&source,&mut out)},abi::OK);assert_eq!(out,marker);refused+=1;}
  let source=p.source;std::thread::scope(|scope|scope.spawn(move||{let mut out=marker;assert_ne!(unsafe{c.boundary.installation.preflight(id,&source,&mut out)},abi::OK);assert_eq!(out,marker);}).join().unwrap());refused+=1;assert_eq!(c.reads.load(Ordering::Acquire),0);
  if leg==2{assert_eq!(unsafe{api.cancel.unwrap()(id)},abi::OK);}
  let result=p.preflight();let expected=match leg{1=>abi::INVALID,2|3=>abi::CANCELED,_=>abi::OK};assert_eq!(result.as_ref().err().copied().unwrap_or(abi::OK),expected);
  if let Ok(f)=result{assert_eq!((f.channels,f.pre_skip,f.header_read_bytes,f.id_page_bytes,f.header_requests),(2,312,47,47,3));}
  let reads=c.reads.load(Ordering::Acquire);assert_eq!(reads,match leg{2=>0,3=>3,_=>5});assert_eq!(p.preflight(),result);assert_eq!(c.reads.load(Ordering::Acquire),reads);
  if leg==0{assert_eq!(unsafe{api.cancel.unwrap()(id)},abi::OK);assert_eq!(p.preflight(),Err(abi::CANCELED));assert_eq!(c.reads.load(Ordering::Acquire),reads);}
  let source=p.source;let close=p.close();if close.is_err(){c.failed.store(true,Ordering::Release);std::mem::forget(p);panic!("Original source close refused; retained original owners");}
  let mut closed=marker;assert_ne!(unsafe{c.boundary.installation.preflight(id,&source,&mut closed)},abi::OK);assert_eq!(closed,marker);drop(p);assert_eq!(weak.strong_count(),0);drop(weak);assert!(exclusive(path));assert!(native_reservation::snapshot().is_none());
  rows.push(serde_json::json!({"leg":leg,"native_id":id,"status":expected,"bound_set":c.boundary.set_id(),"original_worker":format!("{:?}",std::thread::current().id()),"negative_unchanged":refused,"callback_reads":reads,"cached_or_sticky_no_work":true,"host_facts_only_after_success":true,"closed_refused":true,"File_value_dropped":true,"exclusive_reopen":true,"native_ledger_empty":true,"facts":format!("{result:?}")}));
 }
 *c.result.lock().unwrap()=Some(serde_json::json!({"cycles":rows,"actual_task_jobs":0,"source_callback_bytes":size_of::<Callback>(),"host_preparation_inline_bytes":size_of::<SourcePreparation>(),"ordinary_available":c.boundary.ordinary_available(),"numerical_policy":false,"PCM":false,"full_resource":false}));c.ready.store(true,Ordering::Release);
}
pub fn run(mode:&str)->serde_json::Value{
 assert!(matches!(mode,"external-preparation"|"external-image-null"|"external-hash-refusal"|"external-extra-entry"));assert!(!cfg!(test));let before=loaded();assert!(before.iter().all(|v|!*v));
 let boundary=unsafe{PreparationRuntime::initialize_candidate()};
 if mode!="external-preparation"{let error=boundary.err().expect("Negative startup must refuse");let after=loaded();assert!(after.iter().all(|v|!*v));return serde_json::json!({"mode":mode,"loaded_before":before,"loaded_after":after,"startup_refused":error,"worker_started":false,"ordinary_admission":false,"full_resource_admission":false});}
 let boundary=boundary.unwrap();assert!(!boundary.ordinary_available());let after=loaded();assert!(after.iter().all(|v|*v));let set=boundary.set_id().to_string();let origins=boundary.origins().to_vec();let proof=kouphonic_ffmpeg_host::source_boundary::controls(&boundary.installation);
 let root=std::env::current_exe().unwrap().parent().unwrap().join("preparation-install");std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();let valid=root.join("valid-id-page.ogg");let bad=root.join("bad-crc-id-page.ogg");let b=fixture();std::fs::write(&valid,&b).unwrap();let mut b=b;b[22]^=1;std::fs::write(&bad,&b).unwrap();
 let c=Arc::new(Control{boundary,valid,bad,leg:AtomicUsize::new(0),reads:AtomicUsize::new(0),ready:AtomicBool::new(false),failed:AtomicBool::new(false),result:Mutex::new(None)});assert!(CONTROL.set(c.clone()).is_ok());
 let library=crate::worker::LibraryWorker::start(crate::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();let mut engine=crate::playback::app_engine::start(library.playback_authority(),c.boundary.runtime.clone()).unwrap();until(||c.ready.load(Ordering::Acquire));let result=c.result.lock().unwrap().take().unwrap();engine.request_close();let joined=engine.join();assert!(joined);library.shutdown().unwrap();assert!(native_reservation::snapshot().is_none());assert!(loaded().iter().all(|v|*v));
 serde_json::json!({"mode":mode,"loaded_before":before,"loaded_after":after,"compiled_diagnostic_set":set,"loaded_origins":origins,"boundary_controls":proof,"observations":result,"original_engine_joined":joined,"library_joined":true,"native_modules_retained":true,"ordinary_admission":false,"external_playback_admission":false,"full_resource_admission":false})
}
