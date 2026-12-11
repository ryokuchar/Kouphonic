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
fn stats(c: &Candidate, id: u64) -> [u64; 152] {
    let mut out = [0; 152];
    assert_eq!(
        unsafe { (c.verify)(0, id, 0, 0, 0, out.as_mut_ptr(), 152) },
        abi::OK
    );
    assert_eq!(out[0], 10);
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
        native_reservation::Kind::Ogg,
        native_reservation::HostLayout {
            callback_box_bytes: size_of::<Callback>(),
            source_owned_path_bytes: path_bytes,
        },
        native_reservation::OwnerGeometry::s1_common_children_r1_roots728(),
    )
    .unwrap();
    let runtime = Arc::new(OptionalRuntime {
        #[cfg(not(feature="native-owner-hooks"))]
        admitted_codecs: ACCEPTED_MASK,
        api: Some(c.api),
        capabilities: c.capabilities,
        set_id: "Selected native Opus state R1 explicit verification fixture".into(),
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
        unsafe { c.api.open.unwrap()(&source, abi::OGG, &mut opening.id) },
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
    fn new(c: &Candidate, s: Session, fail_credit: bool, site:u32) -> Self {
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
                    1,
                    s.id,
                    fixture.entered.as_raw_handle() as usize as u64,
                    fixture.release.as_raw_handle() as usize as u64,
                    (1u32<<(site+8)) | if fail_credit {2}else{0},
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

// Each joined family control runs in its own original test process: its last
// refused close deliberately pins the process-global native slot.
fn run_child_host(site:u32) {
    let c = candidate();
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let path=root.join("dev/research/decoder-expanded-ffmpeg-runtime-20261018-r1/fixtures-qualified-r2/opus-ogg.opus");
    for fail in [false, true] {
        let gate = Box::leak(Box::new(native_reservation::Gate::new()));
        let (s, weak) = session(&c, gate, &path);
        let id = s.id;
        let serial = gate.snapshot().unwrap().serial;
        assert_eq!(
            gate.snapshot()
                .unwrap()
                .quote
                .adapter_common_frame_packet_grants_bytes_v1,
            Some([416,104,104,104])
        );
        assert_eq!(
            gate.snapshot().unwrap().quote.adapter_process_static_bytes,
            2880
        );
        let column=104+12*(site as usize-2);let request=if site==2{416}else{104};
        let before = stats(&c, id);
        assert_eq!((before[column], before[column+1], before[column+2]), (request, 1, 0));
        let held = HeldClose::new(&c, s, fail, site);
        held.wait();
        let at_free = stats(&c, id);
        assert_eq!((at_free[88],at_free[89],at_free[90]),(240,1,0));
        for (i,oldsite) in [2u32,3,4,5].iter().enumerate(){let col=104+12*i;let retired=if site==2{false}else{*oldsite==2||*oldsite==3};assert_eq!(at_free[col+1],u64::from(!retired));}
        assert_eq!((at_free[72],at_free[73],at_free[74]),(0,0,0));
        assert_eq!((at_free[80],at_free[81],at_free[82]),(56,1,0));
        assert_eq!((at_free[64],at_free[65],at_free[66]),(864,1,0));
        assert_eq!((at_free[56],at_free[57],at_free[58]),(592,1,0));
        assert_eq!((at_free[40], at_free[41], at_free[42]), (98074, 1, 0));
        assert_eq!(
            (
                at_free[2],
                at_free[3],
                at_free[4],
                at_free[16],
                at_free[17],
                at_free[18]
            ),
            (944, 1, 0, 416, 1, 0)
        );
        assert_eq!(
            (at_free[column], at_free[column+1], at_free[column+2], at_free[8]),
            (request, 1, 0, 1)
        );
        assert_eq!((at_free[24], at_free[25], at_free[26]), (0, 0, 0));
        assert_eq!((at_free[32], at_free[33], at_free[34]), (296, 1, 0));
        assert_eq!(gate.snapshot().unwrap().serial, serial);
        assert_eq!(
            gate.snapshot().unwrap().phase,
            native_reservation::Phase::Closing
        );
        assert!(weak.upgrade().is_some());
        let (mut s, result) = held.finish();
        if !fail {
            result.unwrap();
            assert_eq!(s.id, 0);
            assert!(s.callback.is_none());
            assert!(weak.upgrade().is_none());
            assert!(gate.snapshot().is_none());
            let done = stats(&c, id);
            assert_eq!((done[column], done[column+1], done[column+2]), (0, 0, 0));
        } else {
            let error = result.unwrap_err();
            assert_eq!(s.close_status, abi::POISONED);
            assert_eq!(
                s.close().unwrap_err().diagnostic.detail,
                error.diagnostic.detail
            );
            assert_eq!(unsafe { c.api.close.unwrap()(id) }, abi::POISONED);
            assert!(s.runtime.safe_admission().is_err());
            assert_eq!(gate.snapshot().unwrap().serial, serial);
            assert_eq!(
                gate.snapshot().unwrap().phase,
                native_reservation::Phase::Poisoned
            );
            assert!(weak.upgrade().is_some());
            drop(s);
            assert!(weak.upgrade().is_some());
            let pinned = stats(&c, id);
            assert_eq!((pinned[88],pinned[89],pinned[90]),(0,0,0));
            for i in 0..4{let col=104+12*i;assert_eq!(pinned[col+1],u64::from(col==column));assert_eq!(pinned[col+7],1);}
            assert_eq!((pinned[80],pinned[81],pinned[82]),(0,0,0));
            assert_eq!((pinned[64],pinned[65],pinned[66]),(0,0,0));
            assert_eq!((pinned[56],pinned[57],pinned[58]),(0,0,0));
            assert_eq!((pinned[40], pinned[41], pinned[42]), (0, 0, 0));
            assert_eq!((pinned[32], pinned[33], pinned[34]), (0, 0, 0));
            assert_eq!(
                (
                    pinned[2], pinned[3], pinned[4], pinned[16], pinned[17], pinned[18],
                    pinned[24], pinned[25], pinned[26]
                ),
                (0, 0, 0, 0, 0, 0, 0, 0, 0)
            );
            assert_eq!(
                (pinned[column], pinned[column+1], pinned[column+2], pinned[8], pinned[13]),
                (request, 1, 0, 1, 10)
            );
        }
    }
    println!(
        "COMMON_CHILD_HOST_JOIN actual_native_Frame_or_Packet_free_returned_before_credit=true Codec_Control_Format_Buffer_Context_Rust_Frame_live_at_hold=true original_token_file_retained=true successful_credit_releases_after_join=true refused_credit_sole_target_Frame416_or_Packet104_pins_original_owner=true duplicate_Drop_no_second_free=true"
    );
}

#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"] fn common_children_frame_host_post_free_original_owner(){run_child_host(2);}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"] fn common_children_packet_host_post_free_original_owner(){run_child_host(5);}
