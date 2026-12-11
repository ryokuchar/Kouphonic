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
    Candidate {
        api,
        capabilities,
        verify,
    }
}
fn stats(c: &Candidate, id: u64) -> [u64; 1088] {
    let mut out = [0; 1088];
    assert_eq!(
        unsafe { (c.verify)(0, id, 0, 0, 0, out.as_mut_ptr(), 1088) },
        abi::OK
    );
    assert_eq!(out[0], 41);
    out
}
fn session(
    c: &Candidate,
    gate: &'static native_reservation::Gate,
    path: &std::path::Path,
) -> (Session, std::sync::Weak<std::fs::File>) {
    let observation = import_source::identify(path).unwrap();
    let file = Arc::new(import_source::open_verified_overlapped(&observation).unwrap());
    let weak = Arc::downgrade(&file);
    let path_bytes = observation.path.capacity()
        + observation.path_bytes.capacity()
        + observation.path_key.capacity();
    let resources = native_reservation::Reservation::for_geometry_control(
        gate,
        native_reservation::Kind::Flac,
        native_reservation::HostLayout {
            callback_box_bytes: size_of::<Callback>(),
            source_owned_path_bytes: path_bytes,
        },
        native_reservation::OwnerGeometry::s1_flac_framepool_r1(),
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
        unsafe { c.api.open.unwrap()(&source, abi::FLAC, &mut opening.id) },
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
    // Reach the ordinary FLAC output FramePool through actual PCM decoding.
    let mut data=[0i32;16];let mut pcm=abi::Pcm{size:size_of::<abi::Pcm>()as u32,reserved:0,data:data.as_mut_ptr().cast(),capacity_bytes:64,frames:0,representation:0,start_frame:0};
    assert_eq!(unsafe{c.api.read.unwrap()(id,&mut pcm,&mut s)},abi::OK);
    assert_eq!((pcm.frames,pcm.start_frame,pcm.representation,s.channels),(16,0,abi::I32,1));
    let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());let oracle=std::fs::read(root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.i32")).unwrap();
    for i in 0..16{assert_eq!(data[i],i32::from_le_bytes(oracle[4*i..4*i+4].try_into().unwrap()));}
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
    fn new(c: &Candidate, s: Session, fail_credit: bool, _site: u32) -> Self {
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
                    27,
                    s.id,
                    fixture.entered.as_raw_handle() as usize as u64,
                    fixture.release.as_raw_handle() as usize as u64,
                    if fail_credit { 2 } else { 0 },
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
fn flac_framepool_host_original_file_token_and_actual_free_credit_join() {
    let c=candidate();
    let root=std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let path=root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate/fixtures-r3/flac-r7350-c1-b16.flac");
    for fail in [false,true] {
        let gate=Box::leak(Box::new(native_reservation::Gate::new()));
        let (s,weak)=session(&c,gate,&path); let id=s.id;
        let serial=gate.snapshot().unwrap().serial;
        assert_eq!(gate.snapshot().unwrap().quote.adapter_flac_framepool_grant_bytes_v1,Some(432));
        assert_eq!(gate.snapshot().unwrap().quote.adapter_process_static_bytes,52912);
        let before=stats(&c,id); assert_eq!(&before[1056..1059],&[216,1,0]);
        let held=HeldClose::new(&c,s,fail,0); held.wait();
        let at=stats(&c,id);
        assert_eq!(&at[1056..1059],&[216,1,0]);assert_eq!(&at[864..867],&[0,0,0]);assert_eq!(&at[928..931],&[0,0,0]);
        assert_eq!(at[1060],before[1060]);
        assert_eq!(&at[1067..1080],&[216,2,432,280,49952,52912,832,110769,40,64,104,48,24]);
        assert_eq!((at[7],at[8],at[9]),(1,1,0));
        assert_eq!(gate.snapshot().unwrap().phase,native_reservation::Phase::Closing);
        assert!(weak.upgrade().is_some());
        let (mut s,result)=held.finish();
        if !fail {
            result.unwrap(); assert_eq!(s.id,0); assert!(weak.upgrade().is_none());
            assert!(gate.snapshot().is_none()); assert_eq!(&stats(&c,id)[1056..1059],&[0,0,0]);
        } else {
            let error=result.unwrap_err(); assert!(error.diagnostic.detail.contains("FLAC FramePool credit invariant"));
            assert_eq!(s.close_status,abi::POISONED);
            assert_eq!(s.close().unwrap_err().diagnostic.detail,error.diagnostic.detail);
            assert_eq!(gate.snapshot().unwrap().serial,serial);
            assert_eq!(gate.snapshot().unwrap().phase,native_reservation::Phase::Poisoned);
            assert!(weak.upgrade().is_some()); drop(s); assert!(weak.upgrade().is_some());
            let p=stats(&c,id); assert_eq!(&p[1056..1059],&[216,1,0]);
            assert_eq!(p[1060],before[1060]+1); assert_eq!(p[1065],1);
            for k in [2,16,24,32,40,56,64,72,80,88,152,176,200,216,219,232,280,296,312,318,344,360,369,400,416,448,480,544,576,608,611,614,672,704,736,768,800,832,864,928,992,1024] {
                assert_eq!(&p[k..k+3],&[0,0,0],"column={k}");
            }
            for i in 0..4 {let k=104+12*i;assert_eq!(&p[k..k+3],&[0,0,0]);}
            assert_eq!(unsafe{c.api.close.unwrap()(id)},abi::POISONED);assert_eq!(stats(&c,id),p);
        }
    }
    println!("FLAC_FRAMEPOOL_HOST actual_refstruct_free_before216_credit=true immutable_footer=true original_file_token_kept_until_credit_close_original_worker_join=true refused_sole216_pins_without_second_free=true");
}

