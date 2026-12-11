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
    default_verify: unsafe extern "C" fn(u64,*mut u64,u32)->u32,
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
    let default_verify=unsafe{std::mem::transmute(GetProcAddress(module,c"kp_s1a_verify_format_default_v1".as_ptr().cast()).unwrap())};
    Candidate { api, capabilities, verify, default_verify }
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



fn stats(c:&Candidate,id:u64)->[u64;48]{let mut a=[0;48];assert_eq!(unsafe{(c.default_verify)(id,a.as_mut_ptr(),48)},abi::OK);assert_eq!(&a[..3],&[1,48,id]);assert_eq!(&a[27..35],&[106984,200,110504,1072,121249,3,152,108]);a}
fn original_session(c:&Candidate,path:&std::path::Path,kind:u32)->(Session,std::sync::Weak<std::fs::File>){
 let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
 let graph:kouphonic_ffmpeg_host::Manifest=serde_json::from_slice(&std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103/native-format-url-binding-r1/binding/GRAPH.json")).unwrap()).unwrap();
 let policy=header_gain::runtime_policy(&graph,c.capabilities).unwrap();
 let observation=import_source::identify(path).unwrap();let file=Arc::new(import_source::open_verified_overlapped(&observation).unwrap());let weak=Arc::downgrade(&file);
 let runtime=Arc::new(OptionalRuntime{
        #[cfg(not(feature="native-owner-hooks"))]
        admitted_codecs: ACCEPTED_MASK,api:Some(c.api),capabilities:c.capabilities,set_id:"Explicit verification graph; exact ordinary policy91 geometry".into(),unavailable:String::new(),poisoned:AtomicBool::new(false),header_policy:Some(policy)});
 let source=io::FileSource::new(file,observation,None).unwrap();
 let session=Session::open(runtime,source,decode::Cancellation::default(),match kind{abi::FLAC=>OptionalFormat::NativeFlac,abi::MP4=>OptionalFormat::Mp4Audio,abi::WAVPACK=>OptionalFormat::WavPack,_=>unreachable!()},None).unwrap();(session,weak)
}
fn control(kind:u32,path:&str){
 let c=candidate();let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());let path=root.join(path);
 use std::os::windows::fs::OpenOptionsExt;
 for fail in [false,true]{
  assert!(native_reservation::snapshot().is_none());let(s,weak)=original_session(&c,&path,kind);let id=s.id;let before=native_reservation::snapshot().unwrap();let initial=stats(&c,id);assert_eq!(&initial[3..10],&[3,1,0,3,2,0,1]);assert_eq!(before.quote.adapter_format_default_grant_bytes_v1,Some(3));assert_eq!(before.quote.adapter_process_static_bytes,110504);
  let runtime=s.runtime.clone();let held=HeldClose::new(&c,s,fail,108);held.wait();let at=stats(&c,id);assert_eq!(&at[3..10],&[3,1,0,3,2,1,1]);assert_eq!(&at[10..15],&initial[10..15]);assert_eq!(&at[14..21],&[1,1,0,0,0,0,0]);assert_eq!(&at[21..24],&[632,1,0]);
  let closing=native_reservation::snapshot().unwrap();assert_eq!(closing.phase,native_reservation::Phase::Closing);assert_eq!((closing.serial,closing.native_id),(before.serial,id));assert!(weak.upgrade().is_some());assert!(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).is_err());
  let busy=native_reservation::Reservation::reserve(native_reservation::Kind::Flac,native_reservation::HostLayout{callback_box_bytes:size_of::<Callback>(),source_owned_path_bytes:0},native_reservation::OwnerGeometry::s1_format_url_r1());assert!(matches!(busy,Err(native_reservation::Error::Busy)));
  let(mut s,result)=held.finish();let done=stats(&c,id);
  if !fail{
   result.unwrap();assert_eq!(s.id,0);assert!(weak.upgrade().is_none());assert!(native_reservation::snapshot().is_none());assert!(!runtime.poisoned.load(Ordering::Acquire));assert_eq!(&done[3..10],&[0,0,0,0,0,1,1]);assert_eq!(done[13],0);assert_eq!(&done[14..21],&[1,1,0,1,0,0,0]);assert_eq!(&done[21..27],&[0;6]);
   drop(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap());
   let next=native_reservation::Reservation::reserve(native_reservation::Kind::Flac,native_reservation::HostLayout{callback_box_bytes:size_of::<Callback>(),source_owned_path_bytes:0},native_reservation::OwnerGeometry::s1_format_url_r1()).unwrap();assert!(native_reservation::snapshot().unwrap().serial>before.serial);drop(next);
  }else{
   let error=result.unwrap_err();assert!(error.diagnostic.detail.contains("Format default credit invariant"));assert_eq!(s.close_status,abi::POISONED);assert_eq!(s.close().unwrap_err().diagnostic.detail,error.diagnostic.detail);assert!(runtime.poisoned.load(Ordering::Acquire));let pinned=native_reservation::snapshot().unwrap();assert_eq!((pinned.serial,pinned.phase),(before.serial,native_reservation::Phase::Poisoned));assert!(weak.upgrade().is_some());drop(s);assert!(weak.upgrade().is_some());assert!(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).is_err());assert_eq!(&done[3..10],&[3,1,0,4,3,1,1]);assert_eq!(done[13],initial[13]);assert_eq!(&done[14..21],&[1,1,0,1,0,1,1]);assert_eq!(&done[21..27],&[0;6]);assert_eq!(unsafe{c.api.close.unwrap()(id)},abi::POISONED);assert_eq!(stats(&c,id),done);
   let retry=native_reservation::Reservation::reserve(native_reservation::Kind::Flac,native_reservation::HostLayout{callback_box_bytes:size_of::<Callback>(),source_owned_path_bytes:0},native_reservation::OwnerGeometry::s1_format_url_r1());assert!(retry.is_err());
  }
  println!("FORMAT_DEFAULT_HOST kind={kind} refused_credit={fail} actual_original_child_free_before_credit=true original_File_token_retained_while_blocked=true original_worker_joined=true post_join_observation=true exact_release_instant_unproved=true debt_bytes={} frees={} parents={}",done[3],done[15],done[17]);
 }
}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn format_default_host_FLAC_original_File_token_worker(){control(abi::FLAC,"dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.flac")}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn format_default_host_ALAC_original_File_token_worker(){control(abi::MP4,"dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r77-alac-aac-remaining/alac-fixtures-r1/alac-c3-b32-n8197.m4a")}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn format_default_host_WavPack_original_File_token_worker(){control(abi::WAVPACK,"dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/wavpack16.wv")}
