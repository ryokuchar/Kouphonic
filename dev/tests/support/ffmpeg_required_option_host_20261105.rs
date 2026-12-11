// GPL-3.0-only. Real host retirement + opt-in candidate DLL, no endpoint.
use super::*;
use std::ptr;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    thread::JoinHandle,
};
use windows_sys::Win32::System::{LibraryLoader::*, Threading::*};
type Verify = unsafe extern "C" fn(u32, u64, u64, u64, u32, *mut u64, u32) -> u32;
struct Candidate {
    api: abi::Api,
    capabilities: abi::Capabilities,
    verify: Verify,
    option: unsafe extern "C" fn(u32,u32,*mut u64,u32)->i32,
}
fn candidate() -> Candidate {
    let stage = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_RUNTIME").unwrap());
    let graph_path =
        std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_VERIFY_GRAPH").unwrap());
    let graph: kouphonic_ffmpeg_host::Manifest =
        serde_json::from_slice(&std::fs::read(graph_path).unwrap()).unwrap();
    assert_eq!(graph.nodes.len(), 4);
    kouphonic_ffmpeg_host::graph(&graph).unwrap();
    for node in &graph.nodes {
        let bytes = std::fs::read(stage.join(&node.name)).unwrap();
        assert_eq!(bytes.len() as u64, node.bytes);
        assert_eq!(kouphonic_ffmpeg_host::hash(&bytes).unwrap(), node.sha256);
    }
    use std::os::windows::ffi::OsStrExt;
    let path = stage.join("kouphonic_ffmpeg_adapter.dll");
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let module = unsafe {
        LoadLibraryExW(
            wide.as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    assert!(!module.is_null());
    // Match production's process-lifetime module pin. No unload after a failed
    // close; the original runner joins this process at its normal exit.
    let entry: abi::GetApi = unsafe {
        std::mem::transmute(GetProcAddress(module, c"kp_ffmpeg_get_api".as_ptr().cast()).unwrap())
    };
    let verify: Verify = unsafe {
        std::mem::transmute(GetProcAddress(module, c"kp_s1a_verify".as_ptr().cast()).unwrap())
    };
    let mut api = abi::Api::default();
    assert_eq!(
        unsafe { entry(2, size_of::<abi::Api>() as u32, &mut api) },
        abi::OK
    );
    assert!(api.complete());
    let mut capabilities = abi::Capabilities {
        size: size_of::<abi::Capabilities>() as u32,
        ..Default::default()
    };
    assert_eq!(
        unsafe { api.capabilities.unwrap()(&mut capabilities) },
        abi::OK
    );
    assert_eq!(capabilities.production_codecs, 31);
    for node in &graph.nodes {
        let name: Vec<_> = node.name.encode_utf16().chain(Some(0)).collect();
        let handle = unsafe { GetModuleHandleW(name.as_ptr()) };
        assert!(!handle.is_null());
        let mut path = [0u16; 32768];
        let n =
            unsafe { GetModuleFileNameW(handle, path.as_mut_ptr(), path.len() as u32) } as usize;
        use std::os::windows::ffi::OsStringExt;
        let actual = std::path::PathBuf::from(std::ffi::OsString::from_wide(&path[..n]));
        assert_eq!(
            actual.canonicalize().unwrap(),
            stage.join(&node.name).canonicalize().unwrap()
        );
        println!(
            "S1A_CLOSEOUT_LOADED {} {} {}",
            node.name,
            node.sha256,
            actual.display()
        );
    }
    let name: Vec<_>="avformat-62.dll".encode_utf16().chain(Some(0)).collect();
    let native=unsafe{GetModuleHandleW(name.as_ptr())};assert!(!native.is_null());
    let option=unsafe{std::mem::transmute(GetProcAddress(native,c"kp_required_option_control_v1".as_ptr().cast()).unwrap())};
    Candidate { api, capabilities, verify, option }
}

use std::sync::atomic::{AtomicU64,AtomicUsize,Ordering::SeqCst};
static REAL_CLOSE: AtomicUsize=AtomicUsize::new(0);
static ENTERED:AtomicUsize=AtomicUsize::new(0);
static RELEASE:AtomicUsize=AtomicUsize::new(0);
static CLOSE_ID:AtomicU64=AtomicU64::new(0);
static CLOSE_CALLS:AtomicUsize=AtomicUsize::new(0);
unsafe extern "C" fn held_original_close(id:u64)->u32{
 CLOSE_ID.store(id,SeqCst);CLOSE_CALLS.fetch_add(1,SeqCst);
 if unsafe{SetEvent(ENTERED.load(SeqCst)as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(SeqCst)as *mut _,u32::MAX)}!=0{return abi::INTERNAL;}
 let close:unsafe extern "C" fn(u64)->u32=unsafe{std::mem::transmute(REAL_CLOSE.load(SeqCst))};unsafe{close(id)}
}
struct JoinedOpen{entered:OwnedHandle,release:OwnedHandle,worker:Option<JoinHandle<Result<Session>>>}
impl Drop for JoinedOpen{fn drop(&mut self){unsafe{SetEvent(self.release.as_raw_handle());}if let Some(w)=self.worker.take(){let _=w.join();}ENTERED.store(0,SeqCst);RELEASE.store(0,SeqCst);}}
fn option(c:&Candidate)->[u64;16]{let mut a=[0;16];assert_eq!(unsafe{(c.option)(0,0,a.as_mut_ptr(),16)},0);a}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn required_option_copy_host_actual_AAC_reopen_error_original_File_token_retirement(){
 let c=candidate();let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
 let path=root.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-mov-index-r3/fixtures/aac-duration-two-discarded.m4a");
 let graph:kouphonic_ffmpeg_host::Manifest=serde_json::from_slice(&std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-required-option-binding-r1/binding/GRAPH.json")).unwrap()).unwrap();
 let policy=header_gain::runtime_policy(&graph,c.capabilities).unwrap();
 assert!(native_reservation::snapshot().is_none());
 let obs=import_source::identify(&path).unwrap();let file=Arc::new(import_source::open_verified_overlapped(&obs).unwrap());let weak=Arc::downgrade(&file);let source=io::FileSource::new(file,obs,None).unwrap();
 let entered=unsafe{CreateEventW(ptr::null(),1,0,ptr::null())};let release=unsafe{CreateEventW(ptr::null(),1,0,ptr::null())};assert!(!entered.is_null()&&!release.is_null());
 let entered=unsafe{OwnedHandle::from_raw_handle(entered)};let release=unsafe{OwnedHandle::from_raw_handle(release)};
 ENTERED.store(entered.as_raw_handle()as usize,SeqCst);RELEASE.store(release.as_raw_handle()as usize,SeqCst);REAL_CLOSE.store(c.api.close.unwrap()as usize,SeqCst);CLOSE_CALLS.store(0,SeqCst);CLOSE_ID.store(0,SeqCst);
 assert_eq!(unsafe{(c.option)(1,1,ptr::null_mut(),0)},0);
 let mut api=c.api;api.close=Some(held_original_close);
 let runtime=Arc::new(OptionalRuntime{
        #[cfg(not(feature="native-owner-hooks"))]
        admitted_codecs: ACCEPTED_MASK,api:Some(api),capabilities:c.capabilities,set_id:"Explicit diagnostic native derivative with exact ordinary policy89 geometry".into(),unavailable:String::new(),poisoned:AtomicBool::new(false),header_policy:Some(policy)});
 let check_runtime=runtime.clone();
 let worker=std::thread::spawn(move||Session::open(runtime,source,decode::Cancellation::default(),OptionalFormat::Mp4Audio,None));
 let mut held=JoinedOpen{entered,release,worker:Some(worker)};
 assert_eq!(unsafe{WaitForSingleObject(held.entered.as_raw_handle(),30000)},0,"Actual host error close entry must be reached");
 let id=CLOSE_ID.load(SeqCst);assert_ne!(id,0);assert_eq!(CLOSE_CALLS.load(SeqCst),1);
 let at=native_reservation::snapshot().unwrap();assert_eq!(at.native_id,id);assert_eq!(at.phase,native_reservation::Phase::Closing);assert_eq!(at.quote.adapter_process_static_bytes,110504);
 assert!(weak.upgrade().is_some());
 let busy=native_reservation::Reservation::reserve(native_reservation::Kind::Mp4,native_reservation::HostLayout{callback_box_bytes:size_of::<Callback>(),source_owned_path_bytes:0},native_reservation::OwnerGeometry::s1_format_url_r1());assert!(matches!(busy,Err(native_reservation::Error::Busy)));
 use std::os::windows::fs::OpenOptionsExt;
 assert!(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).is_err(),"Original File is still physically open");
 let a=option(&c);assert_eq!(&a[..5],&[16,1,2,1,1]);assert_eq!(a[5]as i64,-12);assert_eq!((a[6],a[7]),(1,0));assert_ne!(a[9]&128,0);assert_eq!(a[10],1,"Only first ordinary constructor continued; failed required copy did not");assert_eq!(a[11],0);
 let diagnostic=Session::native_error(c.api,id,abi::LIMIT);assert_eq!(diagnostic.native_code,-12);assert!(diagnostic.text.contains("FFmpeg operation failed"),"{:?}",diagnostic.text);
 unsafe{SetEvent(held.release.as_raw_handle());}
 let result=held.worker.take().unwrap().join().unwrap();let error=match result{Err(e)=>e,Ok(mut s)=>{s.close().unwrap();panic!("Required-option copy failure published a Session")}};
 assert!(error.diagnostic.detail.contains("-12"),"{}",error.diagnostic.detail);assert!(native_reservation::snapshot().is_none());assert!(weak.upgrade().is_none());assert!(!check_runtime.poisoned.load(Ordering::Acquire));assert_eq!(CLOSE_CALLS.load(SeqCst),1);
 let exclusive=std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();drop(exclusive);
 assert_eq!(unsafe{c.api.close.unwrap()(id)},abi::OK);
 let next=native_reservation::Reservation::reserve(native_reservation::Kind::Mp4,native_reservation::HostLayout{callback_box_bytes:size_of::<Callback>(),source_owned_path_bytes:0},native_reservation::OwnerGeometry::s1_format_url_r1()).unwrap();let after=native_reservation::snapshot().unwrap();assert!(after.serial>at.serial);drop(next);
 println!("REQUIRED_OPTION_HOST genuine_copy_ENOMEM_at_actual_serialized_AAC_reopen=true no_Session_publication=true original_File_and_token_retained_at_real_host_error_close_entry=true competing_reservation_Busy=true original_native_close_called_once=true File_exclusive_reopen_and_token_release_observed_after_original_worker_join=true release_instant_not_localized=true metadata_plan_untouched=true");
}
