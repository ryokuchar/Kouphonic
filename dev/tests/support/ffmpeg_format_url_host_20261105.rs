// GPL-3.0-only. Real host retirement + opt-in candidate DLL, no endpoint.
use super::*;
use std::ptr;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::mpsc,
    thread::JoinHandle,
};
use windows_sys::Win32::System::{LibraryLoader::*, Threading::*};
type Verify = unsafe extern "C" fn(u32, u64, u64, u64, u32, *mut u64, u32) -> u32;
struct Candidate {
    api: abi::Api,
    capabilities: abi::Capabilities,
    verify: Verify,
    url_verify: unsafe extern "C" fn(u64,*mut u64,u32)->u32,
    url_control: unsafe extern "C" fn(u32,u64,u32)->u32,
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
    let url_verify=unsafe{std::mem::transmute(GetProcAddress(module,c"kp_s1a_verify_format_url_v1".as_ptr().cast()).unwrap())};
    let url_control=unsafe{std::mem::transmute(GetProcAddress(module,c"kp_s1a_url_control_v1".as_ptr().cast()).unwrap())};
    Candidate { api, capabilities, verify, url_verify, url_control }
}
// Unwind-safe fixture: release, close sender, join original close thread, clear
// DLL handle references, then close the owned events. No detached native owner.
struct HeldClose {
    entered: OwnedHandle,
    release: OwnedHandle,
    sender: Option<mpsc::Sender<Session>>,
    worker: Option<JoinHandle<Option<(Session, Result<()>)>>>,
    verify: Verify,
    id: u64,
}
impl HeldClose {
    fn new(c: &Candidate, s: Session, fail_credit: bool, site: u32) -> Self {
        let entered = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        let release = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        assert!(!entered.is_null() && !release.is_null());
        let entered = unsafe { OwnedHandle::from_raw_handle(entered) };
        let release = unsafe { OwnedHandle::from_raw_handle(release) };
        let (tx, rx) = mpsc::channel::<Session>();
        let worker = std::thread::spawn(move || {
            rx.recv().ok().map(|mut s| {
                let result = s.close();
                (s, result)
            })
        });
        let fixture = Self {
            entered,
            release,
            sender: Some(tx),
            worker: Some(worker),
            verify: c.verify,
            id: s.id,
        };
        assert_eq!(
            unsafe {
                (c.verify)(
                    31,
                    s.id,
                    fixture.entered.as_raw_handle() as usize as u64,
                    fixture.release.as_raw_handle() as usize as u64,
                    (site<<8) | if fail_credit { 2 } else { 0 },
                    ptr::null_mut(),
                    0,
                )
            },
            abi::OK
        );
        if let Err(error) = fixture.sender.as_ref().unwrap().send(s) {
            unsafe {
                SetEvent(fixture.release.as_raw_handle());
            }
            drop(error.0);
            panic!("original close owner exited before handoff");
        }
        fixture
    }
    fn wait(&self) {
        assert_eq!(
            unsafe { WaitForSingleObject(self.entered.as_raw_handle(), 10000) },
            0
        );
    }
    fn finish(mut self) -> (Session, Result<()>) {
        unsafe {
            SetEvent(self.release.as_raw_handle());
        }
        drop(self.sender.take());
        self.worker.take().unwrap().join().unwrap().unwrap()
    }
}
impl Drop for HeldClose {
    fn drop(&mut self) {
        drop(self.sender.take());
        unsafe {
            SetEvent(self.release.as_raw_handle());
        }
        if let Some(worker) = self.worker.take() {
            if let Ok(Some((s, _))) = worker.join() {
                drop(s);
            }
        }
        unsafe {
            (self.verify)(2, self.id, 0, 0, 0, ptr::null_mut(), 0);
        }
    }
}




fn stats(c:&Candidate,id:u64)->[u64;48]{let mut a=[0;48];assert_eq!(unsafe{(c.url_verify)(id,a.as_mut_ptr(),48)},abi::OK);assert_eq!(&a[..3],&[1,48,id]);assert_eq!(&a[27..35],&[106984,200,110504,1072,121249,1,152,109]);assert_eq!(a[47],24);a}
fn runtime(c:&Candidate,api:abi::Api)->Arc<OptionalRuntime>{
 let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
 let graph:kouphonic_ffmpeg_host::Manifest=serde_json::from_slice(&std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-format-url-binding-r1/binding/GRAPH.json")).unwrap()).unwrap();
 let policy=header_gain::runtime_policy(&graph,c.capabilities).unwrap();
 Arc::new(OptionalRuntime{
        #[cfg(not(feature="native-owner-hooks"))]
        admitted_codecs: ACCEPTED_MASK,api:Some(api),capabilities:c.capabilities,set_id:"Explicit verification graph with ordinary policy91 geometry".into(),unavailable:String::new(),poisoned:AtomicBool::new(false),header_policy:Some(policy)})
}
fn source(path:&std::path::Path)->(io::FileSource,std::sync::Weak<std::fs::File>){let observation=import_source::identify(path).unwrap();let file=Arc::new(import_source::open_verified_overlapped(&observation).unwrap());let weak=Arc::downgrade(&file);(io::FileSource::new(file,observation,None).unwrap(),weak)}
fn reserve()->std::result::Result<native_reservation::Reservation<'static>,native_reservation::Error>{native_reservation::Reservation::reserve(native_reservation::Kind::Flac,native_reservation::HostLayout{callback_box_bytes:size_of::<Callback>(),source_owned_path_bytes:0},native_reservation::OwnerGeometry::s1_format_url_r1())}
fn original_session(c:&Candidate,path:&std::path::Path,kind:u32)->(Session,std::sync::Weak<std::fs::File>){let(src,weak)=source(path);let s=Session::open(runtime(c,c.api),src,decode::Cancellation::default(),match kind{abi::FLAC=>OptionalFormat::NativeFlac,abi::MP4=>OptionalFormat::Mp4Audio,abi::WAVPACK=>OptionalFormat::WavPack,_=>unreachable!()},None).unwrap();(s,weak)}
fn control(kind:u32,path:&str){
 let c=candidate();let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());let path=root.join(path);use std::os::windows::fs::OpenOptionsExt;
 for fail in[false,true]{assert!(native_reservation::snapshot().is_none());let(s,weak)=original_session(&c,&path,kind);let id=s.id;let before=native_reservation::snapshot().unwrap();let initial=stats(&c,id);assert_eq!(&initial[3..10],&[1,1,0,3,2,0,1]);assert_eq!(before.quote.adapter_format_url_grant_bytes_v1,Some(1));assert_eq!(before.quote.adapter_process_static_bytes,110504);let rt=s.runtime.clone();
  let held=HeldClose::new(&c,s,fail,109);held.wait();let at=stats(&c,id);assert_eq!(&at[3..10],&[1,1,0,3,2,1,1]);assert_eq!(&at[10..15],&initial[10..15]);assert_eq!(&at[14..21],&[1,1,0,0,0,0,0]);assert_eq!(&at[21..27],&[632,1,0,0,0,0]);assert_eq!(&at[35..40],&[0,0,0,1,0]);
  let closing=native_reservation::snapshot().unwrap();assert_eq!((closing.serial,closing.native_id,closing.phase),(before.serial,id,native_reservation::Phase::Closing));assert!(weak.upgrade().is_some());assert!(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).is_err());assert!(matches!(reserve(),Err(native_reservation::Error::Busy)));
  let(mut s,result)=held.finish();let done=stats(&c,id);
  if !fail{result.unwrap();assert_eq!(s.id,0);assert!(weak.upgrade().is_none());assert!(native_reservation::snapshot().is_none());assert!(!rt.poisoned.load(Ordering::Acquire));assert_eq!(&done[3..10],&[0,0,0,0,0,1,1]);assert_eq!((done[13],done[15],done[17]),(0,1,1));assert_eq!(&done[21..27],&[0;6]);drop(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap());let next=reserve().unwrap();assert!(native_reservation::snapshot().unwrap().serial>before.serial);drop(next);}
  else{let error=result.unwrap_err();assert!(error.diagnostic.detail.contains("Format URL credit invariant"));assert_eq!(s.close().unwrap_err().diagnostic.detail,error.diagnostic.detail);assert!(rt.poisoned.load(Ordering::Acquire));let pinned=native_reservation::snapshot().unwrap();assert_eq!((pinned.serial,pinned.phase),(before.serial,native_reservation::Phase::Poisoned));drop(s);assert!(weak.upgrade().is_some());assert!(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).is_err());assert_eq!(&done[3..10],&[1,1,0,4,3,1,1]);assert_eq!(done[13],initial[13]);assert_eq!((done[15],done[17],done[19],done[20]),(1,1,1,1));assert_eq!(&done[21..27],&[0;6]);assert_eq!(unsafe{c.api.close.unwrap()(id)},abi::POISONED);assert_eq!(stats(&c,id),done);assert!(reserve().is_err());}
  println!("FORMAT_URL_HOST kind={kind} refused_credit={fail} original_URL_free_before_credit=true default_and_Packets_already_freed=true original_File_token_retained_while_blocked=true original_worker_joined=true post_join_observation=true release_instant_unproved=true retained_URL_bytes={}",done[3]);
 }
}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn format_url_host_FLAC_original_File_token_worker(){control(abi::FLAC,"dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.flac")}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn format_url_host_ALAC_original_File_token_worker(){control(abi::MP4,"dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r77-alac-aac-remaining/alac-fixtures-r1/alac-c3-b32-n8197.m4a")}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn format_url_host_WavPack_original_File_token_worker(){control(abi::WAVPACK,"dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/wavpack16.wv")}

use std::sync::atomic::{AtomicU64,AtomicUsize,AtomicU32,Ordering::SeqCst};
static REAL_OPEN:AtomicUsize=AtomicUsize::new(0);static REAL_CLOSE:AtomicUsize=AtomicUsize::new(0);static URL_CONTROL:AtomicUsize=AtomicUsize::new(0);static MODE:AtomicU32=AtomicU32::new(0);static ENTERED:AtomicUsize=AtomicUsize::new(0);static RELEASE:AtomicUsize=AtomicUsize::new(0);static CLOSE_ID:AtomicU64=AtomicU64::new(0);static CLOSE_CALLS:AtomicUsize=AtomicUsize::new(0);
unsafe extern "C" fn armed_open(src:*const abi::Source,kind:u32,out:*mut u64)->u32{let f:unsafe extern "C" fn(*const abi::Source,u32,*mut u64)->u32=unsafe{std::mem::transmute(REAL_OPEN.load(SeqCst))};let rc=unsafe{f(src,kind,out)};if rc!=abi::OK{return rc;}let control:unsafe extern "C" fn(u32,u64,u32)->u32=unsafe{std::mem::transmute(URL_CONTROL.load(SeqCst))};unsafe{control(1,*out,MODE.load(SeqCst))}}
unsafe extern "C" fn held_error_close(id:u64)->u32{CLOSE_ID.store(id,SeqCst);CLOSE_CALLS.fetch_add(1,SeqCst);if unsafe{SetEvent(ENTERED.load(SeqCst)as *mut _)}==0||unsafe{WaitForSingleObject(RELEASE.load(SeqCst)as *mut _,u32::MAX)}!=0{return abi::INTERNAL;}let f:unsafe extern "C" fn(u64)->u32=unsafe{std::mem::transmute(REAL_CLOSE.load(SeqCst))};unsafe{f(id)}}
struct JoinedOpen{entered:OwnedHandle,release:OwnedHandle,worker:Option<JoinHandle<Result<Session>>>}
impl Drop for JoinedOpen{fn drop(&mut self){unsafe{SetEvent(self.release.as_raw_handle());}if let Some(w)=self.worker.take(){let _=w.join();}ENTERED.store(0,SeqCst);RELEASE.store(0,SeqCst);}}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn format_url_host_initialization_fault_original_File_token_worker(){
 let mode=std::env::var("KOUPHONIC_URL_ERROR_MODE").unwrap().parse::<u32>().unwrap();assert!((1..=5).contains(&mode));let c=candidate();assert!(native_reservation::snapshot().is_none());let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());let path=root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.flac");let(src,weak)=source(&path);
 let entered=unsafe{CreateEventW(ptr::null(),1,0,ptr::null())};let release=unsafe{CreateEventW(ptr::null(),1,0,ptr::null())};assert!(!entered.is_null()&&!release.is_null());let entered=unsafe{OwnedHandle::from_raw_handle(entered)};let release=unsafe{OwnedHandle::from_raw_handle(release)};
 ENTERED.store(entered.as_raw_handle()as usize,SeqCst);RELEASE.store(release.as_raw_handle()as usize,SeqCst);REAL_OPEN.store(c.api.open.unwrap()as usize,SeqCst);REAL_CLOSE.store(c.api.close.unwrap()as usize,SeqCst);URL_CONTROL.store(c.url_control as usize,SeqCst);MODE.store(mode,SeqCst);CLOSE_ID.store(0,SeqCst);CLOSE_CALLS.store(0,SeqCst);
 let mut api=c.api;api.open=Some(armed_open);api.close=Some(held_error_close);let rt=runtime(&c,api);let check_rt=rt.clone();let worker=std::thread::spawn(move||Session::open(rt,src,decode::Cancellation::default(),OptionalFormat::NativeFlac,None));let mut held=JoinedOpen{entered,release,worker:Some(worker)};
 assert_eq!(unsafe{WaitForSingleObject(held.entered.as_raw_handle(),30000)},0);let id=CLOSE_ID.load(SeqCst);assert_ne!(id,0);assert_eq!(CLOSE_CALLS.load(SeqCst),1);let at=stats(&c,id);let closing=native_reservation::snapshot().unwrap();assert_eq!((closing.native_id,closing.phase),(id,native_reservation::Phase::Closing));assert_eq!(closing.quote.adapter_process_static_bytes,110504);assert!(weak.upgrade().is_some());use std::os::windows::fs::OpenOptionsExt;assert!(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).is_err());assert!(matches!(reserve(),Err(native_reservation::Error::Busy)));
 let status=if mode==5{abi::POISONED}else{abi::LIMIT};let diagnostic=Session::native_error(c.api,id,status);assert_eq!(diagnostic.native_code,if mode<=2{-12}else{0});let text=match mode{1|2=>"FFmpeg operation failed",3=>"Format URL constructor exhausted",4=>"Format URL work exhausted",_=>"Format URL return capability"};assert!(diagnostic.text.contains(text),"{:?}",diagnostic);assert_eq!((at[40],at[41]),(mode as u64,1));
 if mode==1{assert_eq!(&at[3..10],&[0,0,0,0,0,0,1]);assert_eq!((at[13],at[15],at[16],at[17]),(0,0,1,1));}
 if mode==2{assert_eq!(&at[3..10],&[1,1,1,4,3,0,1]);assert_eq!((at[13],at[15],at[16],at[17],at[19]),(0,0,1,1,1));}
 if mode==3||mode==4{assert_eq!(&at[3..8],&[0,0,0,0,0]);assert_eq!((at[10],at[11],at[13],at[14],at[15],at[17]),(0,0,0,0,0,0));}
 if mode==5{assert_eq!(&at[3..10],&[0,0,0,0,0,1,0]);assert_eq!((at[13],at[15],at[17],at[42]),(0,1,1,0));}
 unsafe{SetEvent(held.release.as_raw_handle());}let result=held.worker.take().unwrap().join().unwrap();let error=match result{Err(e)=>e,Ok(mut s)=>{s.close().unwrap();panic!("Injected URL failure published a Session")}};assert!(error.diagnostic.detail.contains(text),"{}",error.diagnostic.detail);assert_eq!(CLOSE_CALLS.load(SeqCst),1);
 if matches!(mode,1|3|4){assert!(!check_rt.poisoned.load(Ordering::Acquire));assert!(native_reservation::snapshot().is_none());assert!(weak.upgrade().is_none());drop(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap());let next=reserve().unwrap();assert!(native_reservation::snapshot().unwrap().serial>closing.serial);drop(next);}
 else{assert!(check_rt.poisoned.load(Ordering::Acquire));let p=native_reservation::snapshot().unwrap();assert_eq!((p.serial,p.phase),(closing.serial,native_reservation::Phase::Poisoned));assert!(weak.upgrade().is_some());assert!(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).is_err());assert!(reserve().is_err());let done=stats(&c,id);assert_eq!(done,at);assert_eq!(unsafe{c.api.close.unwrap()(id)},abi::POISONED);assert_eq!(stats(&c,id),done);}
 println!("FORMAT_URL_OPEN_HOST mode={mode} original_primary_native={} no_Session_publication=true original_File_token_retained_at_host_error_close_entry=true original_worker_joined=true post_join_observation=true original_native_error_close_calls=1 release_instant_unproved=true retained_URL_bytes={}",diagnostic.native_code,at[3]);
}
