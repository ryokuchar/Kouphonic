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
    private_verify: unsafe extern "C" fn(u64,*mut u64,u32)->u32,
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
    let private_verify=unsafe{std::mem::transmute(GetProcAddress(module,c"kp_s1a_verify_format_private_v1".as_ptr().cast()).unwrap())};
    Candidate { api, capabilities, verify, private_verify }
}
fn stats(c:&Candidate,id:u64)->[u64;64]{let mut out=[0;64];assert_eq!(unsafe{(c.private_verify)(id,out.as_mut_ptr(),64)},abi::OK);assert_eq!(&out[..3],&[1,64,id]);assert_eq!(&out[32..40],&[106984,176,110504,1072,121249,48,106,0]);assert_eq!(&out[35..37],&current_host_physical_geometry());out}
fn session(
    c: &Candidate,
    gate: &'static native_reservation::Gate,
    path: &std::path::Path,
    kind:u32,
) -> (Session, std::sync::Weak<std::fs::File>) {
    let observation = import_source::identify(path).unwrap();
    let file = Arc::new(import_source::open_verified_overlapped(&observation).unwrap());
    let weak = Arc::downgrade(&file);
    let path_bytes = observation.path.capacity()
        + observation.path_bytes.capacity()
        + observation.path_key.capacity();
    let resources = native_reservation::Reservation::for_geometry_control(
        gate,
        match kind{abi::FLAC=>native_reservation::Kind::Flac,abi::MP4=>native_reservation::Kind::Mp4,abi::WAVPACK=>native_reservation::Kind::WavPack,_=>unreachable!()},
        native_reservation::HostLayout {
            callback_box_bytes: size_of::<Callback>(),
            source_owned_path_bytes: path_bytes,
        },
        native_reservation::OwnerGeometry::s1_format_url_r1(),
    )
    .unwrap();
    let runtime = Arc::new(OptionalRuntime {
        #[cfg(not(feature="native-owner-hooks"))]
        admitted_codecs: ACCEPTED_MASK,
        api: Some(c.api),
        capabilities: c.capabilities,
        set_id: "Selected FLAC FramePool ownership explicit verification fixture".into(),
        unavailable: String::new(),
        poisoned: AtomicBool::new(false),
        header_policy: None,
    });
    let mut opening = Opening {
        runtime: runtime.clone(),
        api: c.api,
        id: 0,
        callback: Some(Box::new(Callback {
            source: io::FileSource::new(file, observation, None).unwrap(),
            cancel: decode::Cancellation::default(),
            origin: Default::default(),
            adts_capture: None,
            pce_capture: None,
            fault: None,
            resources: Some(resources),
        })),
    };
    opening
        .callback
        .as_mut()
        .unwrap()
        .resources()
        .unwrap()
        .callback_allocated()
        .unwrap();
    let source = abi::Source {
        size: size_of::<abi::Source>() as u32,
        flags: 0,
        context: (&mut **opening.callback.as_mut().unwrap() as *mut Callback).cast(),
        read_at: Some(read_at),
        length: opening.callback.as_ref().unwrap().source.observation.size,
    };
    assert_eq!(
        unsafe { c.api.open.unwrap()(&source, kind, &mut opening.id) },
        abi::OK
    );
    let id = opening.id;
    opening
        .callback
        .as_mut()
        .unwrap()
        .resources()
        .unwrap()
        .native_opened(id)
        .unwrap();
    opening
        .callback
        .as_mut()
        .unwrap()
        .resources()
        .unwrap()
        .begin_initialization()
        .unwrap();
    let mut i = abi::StreamInfo {
        size: size_of::<abi::StreamInfo>() as u32,
        ..Default::default()
    };
    let mut s = abi::Spec {
        size: size_of::<abi::Spec>() as u32,
        ..Default::default()
    };
    assert_eq!(
        unsafe { c.api.stream_info.unwrap()(id, &mut i, &mut s) },
        abi::OK
    );
    opening.callback.as_ref().unwrap().check().unwrap();
    let facts = OptionalFacts::from_abi(i, s, &runtime).unwrap();
    opening
        .callback
        .as_mut()
        .unwrap()
        .resources()
        .unwrap()
        .selected(facts.codec, facts.mask.count_ones() as usize, 4)
        .unwrap();
    let channels=facts.mask.count_ones()as usize;assert!((1..=8).contains(&channels));
    let mut data=[0i32;16*8];let mut pcm=abi::Pcm{size:size_of::<abi::Pcm>()as u32,reserved:0,data:data.as_mut_ptr().cast(),capacity_bytes:(16*channels*4)as u64,frames:0,representation:0,start_frame:0};
    assert_eq!(unsafe{c.api.read.unwrap()(id,&mut pcm,&mut s)},abi::OK);assert_eq!((pcm.frames,pcm.start_frame,pcm.representation),(16,0,abi::I32));
    let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    if kind==abi::WAVPACK{assert_eq!(channels,2);for n in 0..16{for ch in 0..2{assert_eq!(data[2*n+ch],(((n*193+ch*997+137)%60001)as i32-30000)*65536);}}}
    else{let oracle=std::fs::read(root.join(if kind==abi::FLAC{"dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.i32"}else{"dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r77-alac-aac-remaining/alac-fixtures-r1/alac-c3-b32-n8197.i32"})).unwrap();for i in 0..16*channels{assert_eq!(data[i],i32::from_le_bytes(oracle[4*i..4*i+4].try_into().unwrap()));}}
    let callback = opening.callback.take();
    opening.id = 0;
    (
        Session {
            runtime,
            api: c.api,
            id,
            callback,
            facts,
            revision: i.segment_revision,
            integrity: i.integrity_status,
            observed: None,
            trim_known: facts.trim_known,
            header_gain: None,
            close_status: abi::OK,
            close_error: None,
        },
        weak,
    )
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


#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn format_private_host_original_file_token_and_actual_root_free_credit_join(){
 let c=candidate();let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
 let which=std::env::var("KOUPHONIC_FORMAT_PRIVATE_KIND").unwrap();let(kind,bytes,path)=match which.as_str(){
 "flac"=>(abi::FLAC,80u64,"dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.flac"),
 "mov"=>(abi::MP4,568u64,"dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r77-alac-aac-remaining/alac-fixtures-r1/alac-c3-b32-n8197.m4a"),
 "wavpack"=>(abi::WAVPACK,160u64,"dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/wavpack16.wv"),_=>panic!("Explicit format-private kind required")};
 for fail in [false,true]{
  let gate=Box::leak(Box::new(native_reservation::Gate::new()));let(s,weak)=session(&c,gate,&root.join(path),kind);let id=s.id;let serial=gate.snapshot().unwrap().serial;let quote=gate.snapshot().unwrap().quote;
  assert_eq!(quote.adapter_format_private_grant_bytes_v1,Some(bytes as usize));assert_eq!(quote.adapter_process_static_bytes,110504);assert_eq!(&stats(&c,id)[3..6],&[bytes,1,0]);
  let held=HeldClose::new(&c,s,fail,106);held.wait();let at=stats(&c,id);
  assert_eq!(&at[3..8],&[bytes,1,0,2,bytes]);assert_eq!(&at[12..20],&[1,0,0,0,0,0,0,0]);assert_eq!(&at[20..23],&[632,1,0]);assert_eq!((at[24],at[25]),(1,0));assert_eq!(&at[26..29],&[208,2,0]);assert_eq!(&at[40..43],&[0,0,0]);
  assert!(weak.upgrade().is_some());assert_eq!(gate.snapshot().unwrap().phase,native_reservation::Phase::Closing);
  let(mut s,result)=held.finish();
  if !fail{result.unwrap();assert_eq!(s.id,0);assert!(weak.upgrade().is_none());assert!(gate.snapshot().is_none());let done=stats(&c,id);assert_eq!(&done[3..8],&[0,0,0,0,0]);assert_eq!(&done[12..20],&[1,1,0,0,0,0,0,0]);assert_eq!(&done[20..32],&[0;12]);}
  else{let error=result.unwrap_err();assert!(error.diagnostic.detail.contains("Format private credit invariant"));assert_eq!(s.close_status,abi::POISONED);assert_eq!(s.close().unwrap_err().diagnostic.detail,error.diagnostic.detail);assert_eq!(gate.snapshot().unwrap().serial,serial);assert_eq!(gate.snapshot().unwrap().phase,native_reservation::Phase::Poisoned);assert!(weak.upgrade().is_some());drop(s);assert!(weak.upgrade().is_some());let p=stats(&c,id);assert_eq!(&p[3..8],&[bytes,1,0,3,bytes]);assert_eq!(&p[12..20],&[1,1,0,0,0,1,1,1]);assert_eq!(&p[20..32],&[0;12]);assert_eq!(unsafe{c.api.close.unwrap()(id)},abi::POISONED);assert_eq!(stats(&c,id),p);}
 }
 println!("FORMAT_PRIVATE_HOST kind={which} retained_while_after_actual_root_free_before_credit_hold=true success_release_observed_after_original_worker_join=true release_instant_not_localized=true refusal_pins_exact_request_and_prevents_repeat_free=true no_endpoint=true");
}

// Normal-product witness rows and cfg(test) root totals have separate build identities.
fn current_host_physical_geometry() -> [u64; 2] {
    let test=crate::application::Application::eq_requested_resource_accounting();
    assert_eq!(test["layout_graph"],"test");
    let path=std::env::var_os("KOUPHONIC_NORMAL91_LAYOUT").expect("Frozen normal91 anchor path");
    let normal:serde_json::Value=serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(normal["application"]["layout_graph"],"normal");
    let gate=std::mem::size_of::<native_reservation::Gate>() as u64;
    assert_eq!(normal["optional_native_owner"]["static_ledger_bytes"],gate);
    let witness=[gate,normal["application"]["root_used_bytes"].as_u64().unwrap()];
    assert_eq!(witness,[1072,121249]);
    println!("PHYSICAL_HOST_LAYOUT {}",serde_json::json!({"test":test,"normal":normal["application"],"test_gate":gate}));
    witness
}
