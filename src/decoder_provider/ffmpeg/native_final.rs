//! Explicit non-default same-link host/C6 lifetime diagnostic. No ordinary grant.
use super::*;
use kouphonic_ffmpeg_adapter::source_final::{ClosedSource,diagnostic as native};
use kouphonic_ffmpeg_host::source_final::{ClosedOriginal,OriginalJoin};
use std::{path::{Path,PathBuf},sync::{OnceLock,atomic::{AtomicU32,AtomicUsize}}};
#[path="native_final/entry_split.rs"]
pub(crate) mod entry_split;
#[path="native_final/preactivation.rs"]
pub(crate) mod preactivation;
#[path="native_final/task.rs"]
pub(crate) mod task;
#[path="native_final/publication.rs"]
pub(crate) mod publication;
#[path="native_final/continuation.rs"]
pub(crate) mod continuation;
#[path="native_final/preflight.rs"]
pub(crate) mod preflight;
static SETUP:OnceLock<Arc<Setup>>=OnceLock::new();
static READS:AtomicUsize=AtomicUsize::new(0);
static IO_COMPLETED:AtomicUsize=AtomicUsize::new(0);
static ROOTS_RETIRED:AtomicBool=AtomicBool::new(false);
static ORIGINAL_THREAD:AtomicU32=AtomicU32::new(0);
struct Setup{path:PathBuf,mode:String,state:Mutex<State>}
struct State{ready:bool,status:u32,close:u32,bundle:Option<Bundle>,extra_file:Option<Arc<std::fs::File>>,
    extra_weak:Option<std::sync::Weak<std::fs::File>>,extra_cancel:Option<decode::Cancellation>,token_serial:u64,
    receipt_status:u32,changed_source_refused:bool,duplicate_receipt_refused:bool}
struct Payload{callback:Box<Callback>,_runtime:Arc<OptionalRuntime>}
struct Bundle{original:Option<ClosedOriginal<Payload>>,receipt:Option<ClosedSource>,id:u64}
pub(crate) fn observed_read(){preflight::observed_read();entry_split::observed_read();preactivation::observed_read();task::observed_read();publication::observed_read();continuation::observed_read();if SETUP.get().is_some(){READS.fetch_add(1,Ordering::Relaxed);}}
pub(crate) fn completed_io(){preflight::completed_io();entry_split::completed_io();preactivation::completed_io();task::completed_io();publication::completed_io();continuation::completed_io();if SETUP.get().is_some(){IO_COMPLETED.fetch_add(1,Ordering::Relaxed);}}

/// The original App Engine make path calls this on its actual provider thread.
/// It shares Opening's normal producer, real Callback/read_at/FileSource and
/// reservation/close path. No replacement callback or source worker is made.
pub(crate) fn original_worker_hook<A:Authority+'static>(owner:&crate::playback::session::source::Owner<A>){
    #[cfg(feature="external-lifecycle-verification")]super::qualification::original_worker();
    #[cfg(feature="external-lifecycle-verification")]super::opus_qualification::original_worker();
    if preflight::active(){preflight::original_worker(owner);return;}
    if entry_split::active(){entry_split::original_worker(owner);return;}
    let Some(setup)=SETUP.get()else{return;};
    ORIGINAL_THREAD.store(unsafe{windows_sys::Win32::System::Threading::GetCurrentThreadId()},Ordering::Release);
    if setup.mode=="provider-weak"{
        // Deliberately retained original Weak is a negative lifetime control.
        let view=owner.observe_persistent_backing(|p|p.persistent_backing_witness()).unwrap();std::mem::forget(view);
    }
    let runtime=owner.runtime_for_finalization();let api=runtime.require().unwrap();
    let observation=import_source::identify(&setup.path).unwrap();
    let file=Arc::new(import_source::open_verified_overlapped(&observation).unwrap());
    let source=io::FileSource::new(file,observation,None).unwrap();
    let cancel=decode::Cancellation::default();
    if setup.mode=="source-canceled"{cancel.request();}
    let mut opening=Opening::allocate(runtime.clone(),api,source,cancel,None,None,native_reservation::Kind::Mp4).unwrap();
    let src=opening.original_source();
    assert_eq!(unsafe{api.open.unwrap()(&src,abi::AUTO,&mut opening.id)},abi::OK);
    let id=opening.id;
    opening.callback.as_mut().unwrap().resources().unwrap().native_opened(id).unwrap();
    opening.callback.as_mut().unwrap().resources().unwrap().begin_initialization().unwrap();
    let status=native::prepare_existing(id);
    if setup.mode=="native-close-debt"{native::retained_open_debt();}
    let close=opening.close();let close_code=if close.is_ok(){abi::OK}else{abi::POISONED};
    let mut state=setup.state.lock().unwrap();state.status=status;state.close=close_code;
    if close.is_ok(){
        let mut changed=src;changed.length+=1;state.changed_source_refused=native::closed_receipt(id,changed).is_err();assert!(state.changed_source_refused);
        if setup.mode=="rust-thread-debt"{native::changed_original_rust_thread();}
        let receipt=match native::closed_receipt(id,src){Ok(r)=>r,Err(code)=>{
            state.receipt_status=code;
            let mut callback=opening.callback.take().unwrap();callback.resources().unwrap().pin_failed_close();
            runtime.poisoned.store(true,Ordering::Release);std::mem::forget(callback);state.ready=true;return;
        }};
        state.duplicate_receipt_refused=native::closed_receipt(id,src).is_err();assert!(state.duplicate_receipt_refused);
        let mut callback=opening.callback.take().unwrap();
        state.token_serial=native_reservation::snapshot().unwrap().serial;
        if setup.mode=="file-strong"{state.extra_file=Some(callback.source.file.clone());}
        if setup.mode=="file-weak"{state.extra_weak=Some(Arc::downgrade(&callback.source.file));}
        if setup.mode=="cancel-strong"{state.extra_cancel=Some(callback.cancel.clone());}
        if setup.mode=="host-token-debt"{callback.resources().unwrap().pin_failed_close();runtime.poisoned.store(true,Ordering::Release);}
        // SAFETY: same stable actual Callback, successful original close, same
        // original thread/id. retire() below additionally proves File/token/Weak
        // uniqueness and keeps the actual runtime/module fence through drop.
        let original=unsafe{ClosedOriginal::from_closed_original(Payload{callback,_runtime:runtime},src,id)};
        state.bundle=Some(Bundle{original:Some(original),receipt:Some(receipt),id});
    }
    state.ready=true;drop(state);
    if setup.mode=="worker-panic"{panic!("Expected original provider worker panic after native close");}
}

/// Same natural end boundary, same original roots. Destroy Server/admission
/// first, then uniquely consume the original provider family. No Weak observer
/// or arbitrary reference-count sample is used as a destruction receipt.
pub(crate) fn consume_original_roots<A:Authority+'static,H,S>(provider:crate::playback::session::source::Owner<A>,
    mut admit:Rc<RefCell<H>>,mut server:Rc<RefCell<S>>,safe:bool)->bool{
    #[cfg(feature="external-lifecycle-verification")]if super::opus_qualification::failed(){std::mem::forget((server,admit,provider));return false;}
    // Diagnostic source close debt cannot produce a clean original-root join.
    // Existing Opening.close has already pinned its original callback/runtime.
    if preflight::failed_close(){std::mem::forget((server,admit,provider));return false;}
    if SETUP.get().is_none()&&!entry_split::active()&&!preactivation::active(){drop(server);drop(admit);drop(provider);return safe;}
    if !safe||Rc::get_mut(&mut server).is_none()||Rc::get_mut(&mut admit).is_none(){
        std::mem::forget((server,admit,provider));return false;}
    drop(server);drop(admit);
    let clean=provider.retire_original_family();ROOTS_RETIRED.store(clean,Ordering::Release);entry_split::roots_done(clean);preactivation::roots_done(clean);safe&&clean
}

fn diagnostic_runtime()->Arc<OptionalRuntime>{
    // Only this explicit feature links the matched adapter into this EXE. Its
    // native imports remain loaded by the original process-loader references;
    // there is no unload/swap or startup-policy/header/admission credential.
    Arc::new(OptionalRuntime{api:Some(native::api()),capabilities:Default::default(),
        set_id:"explicit same-link C6 final-lifetime diagnostic".into(),unavailable:String::new(),
        poisoned:AtomicBool::new(false),header_policy:None})
}

fn finish(bundle:&mut Bundle,join:&OriginalJoin)->std::result::Result<(),&'static str>{
    let original=bundle.original.as_mut().ok_or("Original bundle already destroyed")?;
    if !join.owns_original(original){return Err("Original worker did not join cleanly");}
    if !ROOTS_RETIRED.load(Ordering::Acquire){return Err("Original provider roots retained");}
    // SAFETY: only check uniqueness of this same original closed bundle; no
    // context, resource or owner is replaced and no new alias is produced.
    let payload=unsafe{original.original_mut_unchecked()};let callback=&mut payload.callback;
    let snapshot=native_reservation::snapshot().ok_or("Original native token absent")?;
    if snapshot.phase!=native_reservation::Phase::NativeClosed||snapshot.native_id!=0{return Err("Original native token retained");}
    if Arc::get_mut(&mut callback.source.file).is_none(){return Err("Original File strong/Weak owner retained");}
    if !callback.cancel.final_lifetime_exclusive(){return Err("Original cancellation owner retained");}
    if callback.source.transport_cancel.is_some(){return Err("Transport token binding not implemented");}
    // get_mut proves no other strong OR Weak handles can subsequently revive
    // these original owners. No foreign code runs between uniqueness and drop.
    let host=join.retire(bundle.original.take().unwrap()).map_err(|_|"Original join changed")?;
    if native_reservation::snapshot().is_some(){return Err("Original reservation token did not return");}
    let receipt=bundle.receipt.take().ok_or("Original native receipt absent")?;
    if receipt.release(host)!=abi::OK{return Err("Original source Rc6 release refused");}Ok(())
}
fn exclusive(path:&Path)->bool{
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(0).open(path).is_ok()
}
fn exclusive_error(path:&Path)->Option<i32>{
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(0).open(path).err().and_then(|e|e.raw_os_error())
}
fn until(mut f:impl FnMut()->bool){
    let end=std::time::Instant::now()+std::time::Duration::from_secs(20);
    while !f(){assert!(std::time::Instant::now()<end);std::thread::yield_now();}
}
fn original_module_origins()->Vec<serde_json::Value>{
    #[cfg(feature="external-lifecycle-verification")]return kouphonic_ffmpeg_adapter::origins();
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW,GetModuleFileNameW};
    let root=std::env::current_exe().unwrap().parent().unwrap().canonicalize().unwrap();
    ["avutil-60.dll","avcodec-62.dll","avformat-62.dll"].into_iter().map(|name|{
        let wide:Vec<u16>=name.encode_utf16().chain([0]).collect();let handle=unsafe{GetModuleHandleW(wide.as_ptr())};assert!(!handle.is_null());
        let mut path=[0u16;32768];let count=unsafe{GetModuleFileNameW(handle,path.as_mut_ptr(),path.len()as u32)};
        assert!(count>0&&(count as usize)<path.len());let actual=PathBuf::from(String::from_utf16(&path[..count as usize]).unwrap()).canonicalize().unwrap();
        assert_eq!(actual,root.join(name).canonicalize().unwrap());
        serde_json::json!({"name":name,"original_runtime_directory":true,"process_import_retained":true})
    }).collect()
}
fn host_layout()->serde_json::Value{serde_json::json!({
    "Setup_payload":size_of::<Setup>(),"State_inline":size_of::<State>(),"Bundle_inline":size_of::<Bundle>(),
    "Payload_inline":size_of::<Payload>(),"ClosedOriginal_payload_inline":size_of::<ClosedOriginal<Payload>>(),
    "ClosedSource_receipt_inline":size_of::<ClosedSource>(),"OriginalJoin_inline":size_of::<OriginalJoin>(),
    "original_Callback_box_request":size_of::<Callback>(),"no_complete_host_stack_or_process_bound":true})}

/// One actual private-Authority Engine/LibraryWorker, no playback/output job.
/// Native source owns a real generated read-only File and original reservation.
pub fn run(path:&Path,mode:&str)->serde_json::Value{
    assert!(!cfg!(test));assert!(matches!(mode,"clean"|"foreign-join"|"file-strong"|"file-weak"|"cancel-strong"|
        "provider-weak"|"worker-panic"|"native-close-debt"|"host-token-debt"|"source-canceled"|"handle-drop"|"rust-thread-debt"));
    let origins=original_module_origins();
    let setup=Arc::new(Setup{path:path.to_owned(),mode:mode.into(),state:Mutex::new(State{ready:false,status:0,close:0,
        bundle:None,extra_file:None,extra_weak:None,extra_cancel:None,token_serial:0,receipt_status:0,
        changed_source_refused:false,duplicate_receipt_refused:false})});assert!(SETUP.set(setup.clone()).is_ok());
    let installation=std::env::current_exe().unwrap().parent().unwrap().join("host-final-install");
    std::fs::create_dir(&installation).unwrap();let exe=installation.join("Kouphonic.exe");std::fs::write(&exe,b"synthetic installation identity").unwrap();
    let paths=crate::storage::AppPaths::from_executable(&exe).unwrap();let library=crate::worker::LibraryWorker::start(paths).unwrap();
    let mut engine=crate::playback::app_engine::start(library.playback_authority(),diagnostic_runtime()).unwrap();
    until(||setup.state.lock().unwrap().ready);let before=native::view();assert_eq!(before.0,6);
    let held_negative=!exclusive(path);assert!(held_negative);assert_eq!(exclusive_error(path),Some(32));
    let api=native::api();let probe=abi::Source{size:size_of::<abi::Source>()as u32,flags:0,context:std::ptr::null_mut(),length:0,read_at:Some(read_at)};
    let mut probe_id=999;let successor_before=unsafe{api.open.unwrap()(&probe,abi::AUTO,&mut probe_id)};
    assert_ne!(successor_before,abi::OK);assert_eq!(probe_id,0);assert_eq!(native::view(),before);
    let mut foreign_refused=false;
    if mode=="foreign-join"{
        let unrelated=OriginalJoin::join(std::thread::spawn(||true));let mut state=setup.state.lock().unwrap();
        foreign_refused=finish(state.bundle.as_mut().unwrap(),&unrelated).is_err();assert!(foreign_refused);assert_eq!(native::view(),before);
    }
    engine.request_close();until(||engine.finished());assert_eq!(native::view().0,6);
    let finished_without_join_retains_Rc6=true;
    if mode=="handle-drop"{
        drop(engine);let mut library=library;library.shutdown().unwrap();
        return serde_json::json!({"mode":mode,"cfg_test":false,"Rc_before_join":6,"Rc_final":native::view().0,
            "unobserved_original_join_grants_no_receipt":true,"original_File_retained":!exclusive(path),"ordinary_admission":false,
            "module_origins":origins,"host_layout":host_layout(),"adapter_layout":kouphonic_ffmpeg_adapter::reqopt_source_authority_layout(),
            "actual_reads":READS.load(Ordering::Acquire),"actual_completed_IO":IO_COMPLETED.load(Ordering::Acquire),
            "held_File_error":32,"final_File_error":exclusive_error(path),"original_provider_roots_destroyed":ROOTS_RETIRED.load(Ordering::Acquire),
            "external_DLL_ABI_binding":false,"transport_SQL_source_token_binding":false});
    }
    let join=engine.join_original_source().unwrap();let clean_join=join.clean();
    let mut state=setup.state.lock().unwrap();let mut first=None;let mut released=false;
    if let Some(bundle)=state.bundle.as_mut(){let r=finish(bundle,&join);first=r.err();released=r.is_ok();}
    let alias_mode=matches!(mode,"file-strong"|"file-weak"|"cancel-strong");
    if alias_mode{
        assert!(first.is_some()&&!released);assert_eq!(native::view().0,6);assert!(!exclusive(path));
        state.extra_file.take();state.extra_weak.take();state.extra_cancel.take();
        finish(state.bundle.as_mut().unwrap(),&join).unwrap();released=true;
    }
    let final_view=native::view();let final_File=exclusive(path);
    let expected=matches!(mode,"clean"|"foreign-join"|"file-strong"|"file-weak"|"cancel-strong"|"source-canceled");
    assert_eq!(released,expected);assert_eq!(final_view.0,if expected{0}else{6});assert_eq!(final_File,expected);
    let source_status=state.status;let close_status=state.close;let serial=state.token_serial;
    let receipt_status=state.receipt_status;let changed_source_refused=state.changed_source_refused;
    let duplicate_receipt_refused=state.duplicate_receipt_refused;drop(state);
    let successor=if released{
        let api=native::api();let source=abi::Source{size:size_of::<abi::Source>()as u32,flags:0,context:std::ptr::null_mut(),
            length:0,read_at:Some(read_at)};let mut id=0;
        assert_eq!(unsafe{api.open.unwrap()(&source,abi::AUTO,&mut id)},abi::OK);assert!(id>before.2);
        assert_eq!(unsafe{api.close.unwrap()(id)},abi::OK);true
    }else{false};
    let mut library=library;library.shutdown().unwrap();
    serde_json::json!({"mode":mode,"cfg_test":false,"source_status":source_status,"close_status":close_status,
        "module_origins":origins,"host_layout":host_layout(),"adapter_layout":kouphonic_ffmpeg_adapter::reqopt_source_authority_layout(),
        "original_native_id":before.2,"original_native_token_serial":serial,"actual_reads":READS.load(Ordering::Acquire),
        "actual_completed_IO":IO_COMPLETED.load(Ordering::Acquire),"original_worker_thread":ORIGINAL_THREAD.load(Ordering::Acquire),
        "original_worker_join_clean":clean_join,"original_provider_roots_destroyed":ROOTS_RETIRED.load(Ordering::Acquire),
        "receipt_status":receipt_status,"changed_source_refused":changed_source_refused,"duplicate_receipt_refused":duplicate_receipt_refused,
        "held_File_error":32,"final_File_error":exclusive_error(path),"successor_before_release_status":successor_before,
        "finished_without_join_retains_Rc6":finished_without_join_retains_Rc6,"foreign_join_refused":foreign_refused,
        "first_finalization_refusal":first,"Rc_before_join":6,"Rc_final":final_view.0,"actual_File_exclusive_after_final":final_File,
        "same_original_alias_return_recovery":alias_mode,"original_reservation_returned":native_reservation::snapshot().is_none(),
        "successor_after_actual_release":successor,"ordinary_admission":false,"external_DLL_ABI_binding":false,
        "transport_SQL_source_token_binding":false,"module_unloaded":false})
}
