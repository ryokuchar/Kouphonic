//! Actual original-worker source preflight; header facts never admit playback.
use super::*;
use std::sync::atomic::AtomicU64;
static CONTROL:OnceLock<Arc<Control>>=OnceLock::new();
struct Control{debt:bool,failed:AtomicBool,valid:PathBuf,bad:PathBuf,ready:AtomicBool,id:AtomicU64,leg:AtomicUsize,thread:AtomicU32,reads:AtomicUsize,completed:AtomicUsize,result:Mutex<Option<serde_json::Value>>}
pub(crate) fn active()->bool{CONTROL.get().is_some()}
pub(crate) fn failed_close()->bool{CONTROL.get().is_some_and(|c|c.failed.load(Ordering::Acquire))}
pub(crate) fn observed_read(){if let Some(c)=CONTROL.get(){c.reads.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn completed_io(){if let Some(c)=CONTROL.get(){c.completed.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn native_null(id:u64,site:u32)->bool{CONTROL.get().is_some_and(|c|site==2&&id==c.id.load(Ordering::Acquire)&&c.leg.load(Ordering::Acquire)==2&&c.thread.load(Ordering::Acquire)==unsafe{windows_sys::Win32::System::Threading::GetCurrentThreadId()})}
fn runtime()->Arc<OptionalRuntime>{let api=native::api();let mut capabilities=abi::Capabilities{size:size_of::<abi::Capabilities>()as u32,..Default::default()};assert_eq!(unsafe{api.capabilities.unwrap()(&mut capabilities)},abi::OK);Arc::new(OptionalRuntime{api:Some(api),capabilities,set_id:"source header preflight only".into(),unavailable:String::new(),poisoned:AtomicBool::new(false),header_policy:None})}
fn fixture()->Vec<u8>{
 let mut bytes=vec![0u8;47];bytes[..6].copy_from_slice(b"OggS\0\x02");bytes[14..18].copy_from_slice(&19u32.to_le_bytes());bytes[26]=1;bytes[27]=19;bytes[28..36].copy_from_slice(b"OpusHead");bytes[36]=1;bytes[37]=2;bytes[38..40].copy_from_slice(&312u16.to_le_bytes());bytes[40..44].copy_from_slice(&48000u32.to_le_bytes());
 let mut crc=0u32;for b in &bytes{crc^=u32::from(*b)<<24;for _ in 0..8{crc=if crc&0x80000000!=0{(crc<<1)^0x04c11db7}else{crc<<1};}}bytes[22..26].copy_from_slice(&crc.to_le_bytes());bytes
}
pub(crate) fn original_worker<A:Authority+'static>(owner:&crate::playback::session::source::Owner<A>){
 let c=CONTROL.get().unwrap();c.thread.store(unsafe{windows_sys::Win32::System::Threading::GetCurrentThreadId()},Ordering::Release);let runtime=owner.runtime_for_finalization();let api=runtime.require().unwrap();
 let query:abi::GetSourcePreflightV1=kouphonic_ffmpeg_adapter::source_preflight::kp_ffmpeg_source_preflight_v1;
 let marker=abi::SourcePreflightV1{source_id:777,flags:99,..Default::default()};let mut rows=Vec::new();let mut last_id=0;
 for leg in 0..if c.debt{1}else{5}{
  c.leg.store(leg+1,Ordering::Release);let path=if leg==3{&c.bad}else{&c.valid};let observation=import_source::identify(path).unwrap();let file=Arc::new(import_source::open_verified_overlapped(&observation).unwrap());let weak=Arc::downgrade(&file);
  let source=io::FileSource::new(file,observation,None).unwrap();let mut opening=Opening::allocate(runtime.clone(),api,source,decode::Cancellation::default(),None,None,native_reservation::Kind::Ogg).unwrap();let src=opening.original_source();
  assert_eq!(unsafe{api.open.unwrap()(&src,abi::AUTO,&mut opening.id)},abi::OK);let id=opening.id;assert!(id>last_id);last_id=id;c.id.store(id,Ordering::Release);opening.callback.as_mut().unwrap().resources().unwrap().native_opened(id).unwrap();opening.callback.as_mut().unwrap().resources().unwrap().begin_initialization().unwrap();
  let before=crate::native_owner_allocation::native_scratch_report();let reads=c.reads.load(Ordering::Acquire);let completed=c.completed.load(Ordering::Acquire);let mut refused=0;
  macro_rules! deny{($v:expr,$id:expr,$source:expr,$bytes:expr)=>{{let mut out=marker;assert_ne!(unsafe{query($v,$id,$source,$bytes,&mut out)},abi::OK);assert_eq!(out,marker);refused+=1;}}}
  deny!(2,id,&src,72);deny!(1,id+1,&src,72);deny!(1,id,&src,64);let mut wrong=src;wrong.length+=1;deny!(1,id,&wrong,72);wrong=src;wrong.flags^=1;deny!(1,id,&wrong,72);wrong=src;wrong.context=std::ptr::null_mut();deny!(1,id,&wrong,72);
  std::thread::scope(|s|s.spawn(move||{let mut out=marker;assert_ne!(unsafe{query(1,id,&src,72,&mut out)},abi::OK);assert_eq!(out,marker);}).join().unwrap());refused+=1;
  let mut words=[0x5a5a5a5a5a5a5a5au64;9];unsafe{words.as_mut_ptr().cast::<abi::Source>().write(src)};let saved=words;assert_ne!(unsafe{query(1,id,words.as_ptr().cast(),72,words.as_mut_ptr().cast())},abi::OK);assert_eq!(words,saved);refused+=1;
  assert_eq!(c.reads.load(Ordering::Acquire),reads);assert_eq!(crate::native_owner_allocation::native_scratch_report().requests,before.requests);
  if c.debt{kouphonic_ffmpeg_adapter::resource_geometry::allocation_controls::arm_scratch_credit_fault(id);}
  let mut out=marker;let status=unsafe{query(1,id,&src,72,&mut out)};let after=crate::native_owner_allocation::native_scratch_report();
  let failed=c.debt||leg==1||leg==3;assert_eq!(status,if c.debt{abi::POISONED}else if leg==1{abi::LIMIT}else if leg==3{abi::INVALID}else{abi::OK});
  if failed{assert_eq!(out,marker);}else{assert_eq!((out.size,out.version,out.source_id,out.container,out.flags),(72,1,id,abi::OGG,abi::PREFLIGHT_HEADER_ONLY));assert_eq!((out.channels,out.mapping_family,out.header_gain_q8,out.pre_skip),(2,0,0,312));assert_eq!((out.header_read_bytes,out.id_page_bytes,out.header_requests,out.scratch_request_bytes),(47,47,3,32768));}
  assert_eq!(after.requests,before.requests+1);assert_eq!(after.refused-before.refused,usize::from(leg==1));assert_eq!(after.live_bytes,0);assert!(!after.invalid);
  let after_reads=c.reads.load(Ordering::Acquire);let mut again=marker;assert_eq!(unsafe{query(1,id,&src,72,&mut again)},status);assert_eq!(again,out);assert_eq!(crate::native_owner_allocation::native_scratch_report().requests,after.requests);assert_eq!(c.reads.load(Ordering::Acquire),after_reads);
  let mut cancel_status=None;if leg==1||leg==4{assert_eq!(unsafe{api.cancel.unwrap()(id)},abi::OK);let mut canceled=marker;let got=unsafe{query(1,id,&src,72,&mut canceled)};assert_eq!(got,if leg==1{abi::LIMIT}else{abi::CANCELED});assert_eq!(canceled,marker);cancel_status=Some(got);assert_eq!(crate::native_owner_allocation::native_scratch_report().requests,after.requests);assert_eq!(c.reads.load(Ordering::Acquire),after_reads);}
  let mut competing=99;assert_eq!(unsafe{api.open.unwrap()(&src,abi::AUTO,&mut competing)},abi::BUSY);assert_eq!(competing,0);
  if c.debt{
   let debt_before=kouphonic_ffmpeg_adapter::resource_geometry::allocation_controls::preflight_backing_view();assert_eq!(debt_before,[32768,1,0,0,1,0]);
   let closed=opening.close();assert!(closed.is_err());assert_eq!(opening.id,0);assert!(opening.callback.is_none());drop(opening);
   assert!(runtime.poisoned.load(Ordering::Acquire));assert_eq!(weak.strong_count(),1);drop(weak);assert!(!exclusive(path));assert!(native_reservation::snapshot().is_some());assert_eq!(native::view().0,0);
   let debt_after=kouphonic_ffmpeg_adapter::resource_geometry::allocation_controls::preflight_backing_view();assert_eq!(debt_after,debt_before);assert_eq!(kouphonic_ffmpeg_adapter::resource_geometry::allocation_controls::scratch_credit_hits(),1);
   let mut unavailable=99;assert_ne!(unsafe{api.open.unwrap()(&src,abi::AUTO,&mut unavailable)},abi::OK);assert_eq!(unavailable,0);
   c.failed.store(true,Ordering::Release);
   rows.push(serde_json::json!({"leg":leg,"native_id":id,"status":status,"negative_unchanged":refused,"callback_reads":after_reads-reads,"IO_completed":c.completed.load(Ordering::Acquire)-completed,"scratch_before":before,"scratch_after":after,"reply_unchanged":out==marker,"cached_or_sticky_no_repeat_work":true,"physical_free_before_credit_fault":true,"credit_fault_hits":1,"typed_before_close":debt_before,"typed_after_close":debt_after,"close_error":format!("{closed:?}"),"runtime_poisoned":true,"callback_pinned":true,"File_value_dropped":false,"exclusive_reopen":false,"native_ledger_empty":false,"native_reopen_refused":true,"Rc":0}));continue;
  }
  assert!(opening.close().is_ok());let mut closed=marker;assert_ne!(unsafe{query(1,id,&src,72,&mut closed)},abi::OK);assert_eq!(closed,marker);drop(opening.callback.take());drop(opening);assert_eq!(weak.strong_count(),0);drop(weak);assert!(exclusive(path));assert!(native_reservation::snapshot().is_none());assert_eq!(native::view().0,0);
  rows.push(serde_json::json!({"leg":leg,"native_id":id,"thread":c.thread.load(Ordering::Acquire),"status":status,"negative_unchanged":refused,"callback_reads":after_reads-reads,"IO_completed":c.completed.load(Ordering::Acquire)-completed,"scratch_before":before,"scratch_after":after,"reply":format!("{out:?}"),"reply_only_on_success":!failed,"cached_or_sticky_no_repeat_work":true,"cancel_status":cancel_status,"closed_refused":true,"File_value_dropped":true,"exclusive_reopen":true,"native_ledger_empty":true,"Rc":0}));
 }
 let result=serde_json::json!({"cycles":rows,"scratch":crate::native_owner_allocation::native_scratch_report(),"native_io":crate::native_owner_allocation::native_io_report(),"callback":crate::native_owner_allocation::callback_report(),"combined":crate::native_owner_allocation::combined_report(),"actual_worker":c.thread.load(Ordering::Acquire),"actual_header_only_sources":true,"decoder_initialized":false,"PCM_publication":false,"numerical_policy":false,"external_startup":false,"task_jobs":0,"full_resource_admission":false});*c.result.lock().unwrap()=Some(result);c.ready.store(true,Ordering::Release);
}
pub fn run(_path:&Path,mode:&str)->serde_json::Value{
 assert!(matches!(mode,"preflight-controls"|"preflight-retirement-debt"));assert!(!cfg!(test));let origins=original_module_origins();let root=std::env::current_exe().unwrap().parent().unwrap().join("preflight-install");std::fs::create_dir(&root).unwrap();let exe=root.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation").unwrap();let valid=root.join("valid-id-page.ogg");let bad=root.join("bad-crc-id-page.ogg");let bytes=fixture();std::fs::write(&valid,&bytes).unwrap();let mut broken=bytes.clone();broken[22]^=1;std::fs::write(&bad,&broken).unwrap();
 let c=Arc::new(Control{debt:mode=="preflight-retirement-debt",failed:AtomicBool::new(false),valid,bad,ready:AtomicBool::new(false),id:AtomicU64::new(0),leg:AtomicUsize::new(0),thread:AtomicU32::new(0),reads:AtomicUsize::new(0),completed:AtomicUsize::new(0),result:Mutex::new(None)});assert!(CONTROL.set(c.clone()).is_ok());
 let library=crate::worker::LibraryWorker::start(crate::storage::AppPaths::from_executable(&exe).unwrap()).unwrap();let mut engine=crate::playback::app_engine::start(library.playback_authority(),runtime()).unwrap();until(||c.ready.load(Ordering::Acquire));let result=c.result.lock().unwrap().take().unwrap();engine.request_close();let joined=engine.join();assert_eq!(joined,!c.debt);library.shutdown().unwrap();assert_eq!(native_reservation::snapshot().is_some(),c.debt);assert_eq!(native::view().0,0);
 serde_json::json!({"mode":mode,"observations":result,"original_thread_join_completed":true,"original_engine_joined":joined,"original_roots_retained":c.debt,"library_joined":true,"module_origins":origins,"adapter_layout":kouphonic_ffmpeg_adapter::reqopt_source_authority_layout(),"preflight_reply_bytes":size_of::<abi::SourcePreflightV1>(),"source_wrapper_bytes":SOURCE_BOX_BYTES,"actual_task_jobs":0,"ordinary_playback_admission":false,"external_admission":false,"full_resource_admission":false})
}
