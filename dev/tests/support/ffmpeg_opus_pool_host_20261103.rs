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
fn stats(c: &Candidate, id: u64) -> [u64; 176] {
    let mut out = [0; 176];
    assert_eq!(
        unsafe { (c.verify)(0, id, 0, 0, 0, out.as_mut_ptr(), 176) },
        abi::OK
    );
    assert_eq!(out[0], 11);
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
        native_reservation::OwnerGeometry::s1_opus_pool_r1(),
    )
    .unwrap();
    let runtime = Arc::new(OptionalRuntime {
        #[cfg(not(feature="native-owner-hooks"))]
        admitted_codecs: ACCEPTED_MASK,
        api: Some(c.api),
        capabilities: c.capabilities,
        set_id: "Selected Opus pool repair explicit verification fixture".into(),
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
    fn new(c: &Candidate, s: Session, fail_credit: bool) -> Self {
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
                    16384 | if fail_credit { 2 } else { 0 },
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

// The final refused close deliberately pins this original process-global slot.
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn opus_pool_repair_host_post_data_free_original_owner() {
    let c = candidate();
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let path=root.join("dev/target/playback-generalization-20261102-r1/decoder-d09-qualification-fixtures-r1/reference-r4/encoded-c3-n32777-q960-canonical.opus");
    for fail in [false, true] {
        let gate = Box::leak(Box::new(native_reservation::Gate::new()));
        let (mut s, weak) = session(&c, gate, &path);
        let id = s.id;
        let serial = gate.snapshot().unwrap().serial;
        assert_eq!(
            gate.snapshot()
                .unwrap()
                .quote
                .adapter_opus_pool_grant_bytes_v1,
            Some(737376)
        );
        assert_eq!(
            gate.snapshot().unwrap().quote.adapter_process_static_bytes,
            3392
        );
        let mut data = [0f32; 3 * 64];
        let pcm =
            unsafe { s.read(data.as_mut_ptr().cast(), std::mem::size_of_val(&data), abi::F32) }.unwrap();
        assert_eq!(
            (pcm.frames, pcm.start_frame, pcm.representation),
            (64, 0, abi::F32)
        );
        let before = stats(&c, id);
        assert_eq!(
            (
                before[152],
                before[153],
                before[154],
                before[155],
                before[156],
                before[157],
                before[158]
            ),
            (69168, 2, 0, 1, 0, 1, 0)
        );
        assert_eq!(
            (before[64], before[65], before[88], before[89]),
            (864, 1, 240, 1)
        );
        let held = HeldClose::new(&c, s, fail);
        held.wait();
        let at = stats(&c, id);
        // Original codec parent, all common children, format/AVIO and typed Rust Io
        // have retired. The original adapter Frame still owns the final pool ref.
        assert_eq!((at[2], at[3], at[4]), (0, 0, 0));
        assert_eq!((at[16], at[17], at[18]), (416, 1, 0));
        for col in [24, 32, 40, 56, 64, 72, 80, 88] {
            assert_eq!(
                (at[col], at[col + 1], at[col + 2]),
                (0, 0, 0),
                "retired family column {col}"
            );
        }
        for i in 0..4 {
            let col = 104 + 12 * i;
            assert_eq!((at[col], at[col + 1], at[col + 2]), (0, 0, 0));
        }
        assert_eq!(at[96], 0); // containing binding finalized after parent destructor.
        assert_eq!((at[7], at[8], at[9]), (1, 1, 0));
        assert_eq!((at[152], at[153], at[154]), (69168, 2, 0));
        assert_eq!((at[163], at[164], at[165]), (48, 1, 0));
        assert_eq!((at[166], at[167], at[168]), (69120, 1, 0));
        assert_eq!((at[155], at[156], at[157], at[158]), (1, 0, 1, 0));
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
            assert_eq!((done[152], done[153], done[154]), (0, 0, 0));
            assert_eq!((done[156], done[158]), (1, 1));
        } else {
            let error = result.unwrap_err();
            assert_eq!(s.close_status, abi::POISONED);
            assert!(
                error
                    .diagnostic
                    .detail
                    .contains("Opus pool credit invariant")
            );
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
            assert_eq!((pinned[152], pinned[153], pinned[154]), (69120, 1, 0));
            assert_eq!((pinned[163], pinned[164], pinned[165]), (0, 0, 0));
            assert_eq!((pinned[166], pinned[167], pinned[168]), (69120, 1, 0));
            assert_eq!(
                (
                    pinned[155],
                    pinned[156],
                    pinned[157],
                    pinned[158],
                    pinned[8],
                    pinned[13]
                ),
                (1, 1, 1, 1, 1, 10)
            );
            assert_eq!(
                (
                    pinned[2], pinned[3], pinned[4], pinned[16], pinned[17], pinned[18]
                ),
                (0, 0, 0, 0, 0, 0)
            );
            for col in [24, 32, 40, 56, 64, 72, 80, 88] {
                assert_eq!((pinned[col], pinned[col + 1], pinned[col + 2]), (0, 0, 0));
            }
            for i in 0..4 {
                let col = 104 + 12 * i;
                assert_eq!((pinned[col], pinned[col + 1], pinned[col + 2]), (0, 0, 0));
            }
            assert_eq!(unsafe { c.api.close.unwrap()(id) }, abi::POISONED);
            assert_eq!(stats(&c, id), pinned);
        }
    }
    println!(
        "OPUS_POOL_HOST_JOIN actual_data_free_before_credit=true original_parent_and_common_Format_AVIO_Rust_retired=true output_Frame_retains_pool=true original_token_file_retained_at_hold=true success_releases_after_credit_and_original_join=true refused_credit_sole69120_pins_original_owner=true duplicate_close_Drop_no_second_free=true"
    );
}
