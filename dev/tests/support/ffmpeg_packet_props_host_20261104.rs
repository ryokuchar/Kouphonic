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
fn stats(c: &Candidate, id: u64) -> [u64; 544] {
    let mut out = [0; 544];
    assert_eq!(
        unsafe { (c.verify)(0, id, 0, 0, 0, out.as_mut_ptr(), 544) },
        abi::OK
    );
    assert_eq!(out[0], 27);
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
        native_reservation::OwnerGeometry::s1_packet_props_r1(),
    )
    .unwrap();
    let runtime = Arc::new(OptionalRuntime {
        #[cfg(not(feature="native-owner-hooks"))]
        admitted_codecs: ACCEPTED_MASK,
        api: Some(c.api),
        capabilities: c.capabilities,
        set_id: "Selected Ogg control/private explicit verification fixture".into(),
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
                    1,
                    s.id,
                    fixture.entered.as_raw_handle() as usize as u64,
                    fixture.release.as_raw_handle() as usize as u64,
                    (if site == 29 { 2147483648 } else { 1 }) | if fail_credit { 2 } else { 0 },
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

fn run(site: u32) {
    let c = candidate();
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let path=root.join("dev/target/playback-generalization-20261102-r1/decoder-d09-qualification-fixtures-r1/reference-r4/encoded-c3-n32777-q960-canonical.opus");
    for fail in [false, true] {
        let gate = Box::leak(Box::new(native_reservation::Gate::new()));
        let (s, weak) = session(&c, gate, &path);
        let id = s.id;
        let serial = gate.snapshot().unwrap().serial;
        let bytes = if site == 29 { 24 } else { 74 };
        let col = if site == 29 { 448 } else { 480 };
        assert_eq!(
            gate.snapshot()
                .unwrap()
                .quote
                .adapter_ogg_control_grant_bytes_v1,
            Some(222263)
        );
        assert_eq!(
            gate.snapshot().unwrap().quote.adapter_process_static_bytes,
            15328
        );
        assert_eq!(
            unsafe { (c.verify)(6, id, 0, 0, 0, ptr::null_mut(), 0) },
            abi::OK
        );
        assert_eq!(
            unsafe { (c.verify)(9, id, 0, 0, 0, ptr::null_mut(), 0) },
            abi::OK
        );
        assert_eq!(
            unsafe {
                (c.verify)(
                    8,
                    id,
                    0,
                    0,
                    if site == 30 { 2 } else { 1 },
                    ptr::null_mut(),
                    0,
                )
            },
            abi::OK
        );
        let before = stats(&c, id);
        assert!(before[500] > 0 && before[501] > 0);
        let held = HeldClose::new(&c, s, fail, site);
        held.wait();
        let at = stats(&c, id);
        assert_eq!(&at[col..col + 3], &[bytes, 1, 0]);
        assert_eq!(
            &at[489..499],
            &[10, 64, 74, 10, 11, 2, 1628, 1648, 13584, 222263]
        );
        assert_eq!(at[col + 4], before[col + 4]);
        for k in [
            2, 24, 32, 40, 56, 64, 72, 80, 152, 176, 200, 216, 219, 232, 296, 312, 318, 344, 360,
            369, 400, 416,
        ] {
            assert_eq!(&at[k..k + 3], &[0, 0, 0]);
        }
        assert_eq!(&at[448..451], &[24, 1, 0]);
        assert_eq!(
            &at[520..528],
            &[1744, 24, 72, 13584, 15328, 222263, 23040, 1628]
        );
        assert_eq!(
            &at[514..518],
            if site == 29 {
                &[0, 0, 0, 0]
            } else if site == 30 {
                &[1, 0, 0, 1]
            } else {
                &[1, 0, 1, 0]
            }
        );

        if site == 29 {
            assert_eq!(&at[480..483], &[0, 0, 0]);
        }
        assert_eq!(&at[16..19], &[416, 1, 0]);
        assert_eq!(&at[248..257], &before[248..257]);
        assert_eq!(&at[248..257], &[0;9]); // Bufferless property-only copy retains no encoded backing/ref.
        assert_eq!((at[7], at[8], at[9]), (1, 1, 0));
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
            assert!(weak.upgrade().is_none());
            assert!(gate.snapshot().is_none());
            assert_eq!(&stats(&c, id)[312..315], &[0, 0, 0]);
            assert_eq!(&stats(&c, id)[318..321], &[0, 0, 0]);
            assert_eq!(&stats(&c, id)[360..363], &[0, 0, 0]);
            assert_eq!(&stats(&c, id)[369..372], &[0, 0, 0]);
        } else {
            let error = result.unwrap_err();
            assert!(error.diagnostic.detail.contains(if site == 29 {
                "Packet properties credit invariant"
            } else {
                "Packet skip credit invariant"
            }));
            assert_eq!(s.close_status, abi::POISONED);
            assert_eq!(
                s.close().unwrap_err().diagnostic.detail,
                error.diagnostic.detail
            );
            assert!(s.runtime.safe_admission().is_err());
            assert_eq!(gate.snapshot().unwrap().serial, serial);
            assert_eq!(
                gate.snapshot().unwrap().phase,
                native_reservation::Phase::Poisoned
            );
            assert!(weak.upgrade().is_some());
            drop(s);
            assert!(weak.upgrade().is_some());
            let p = stats(&c, id);
            assert_eq!(&p[col..col + 3], &[bytes, 1, 0]);
            let other = if site == 29 { 480 } else { 448 };
            assert_eq!(&p[other..other + 3], &[0, 0, 0]);
            assert_eq!(p[col + 4], before[col + 4] + 1);
            assert_eq!(&p[514..518], &[0, 0, 0, 0]);
            assert_eq!(&p[296..299], &[0, 0, 0]);
            for k in [312, 318, 344, 400, 416, 448] {
                if k == col {
                    continue;
                }
                assert_eq!(&p[k..k + 3], &[0, 0, 0]);
            }
            assert_eq!(&p[248..257], &[0; 9]);
            assert_eq!(&p[280..283], &[0, 0, 0]);
            assert_eq!(p[267], 0);
            for k in [
                2, 16, 24, 32, 40, 56, 64, 72, 80, 88, 152, 176, 200, 216, 219, 232,
            ] {
                assert_eq!(&p[k..k + 3], &[0, 0, 0]);
            }
            for i in 0..4 {
                let k = 104 + 12 * i;
                assert_eq!(&p[k..k + 3], &[0, 0, 0]);
            }
            assert_eq!(unsafe { c.api.close.unwrap()(id) }, abi::POISONED);
            assert_eq!(stats(&c, id), p);
        }
    }
    println!(
        "PACKET_PROPS_HOST actual_{}_free_pre_credit_after_format_and_Io_retirement_file_token_held=true all_other_admitted_owners_retired_at_close=true release_after_credit_close_join_or_sole{}_pin=true no_second_free=true",
        if site == 29 { "array" } else { "payload" },
        if site == 29 { 24 } else { 74 }
    );
}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn packet_props_host_free_payload() {
    run(28);
}

#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn packet_props_host_free_array() {
    run(29);
}

#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn packet_props_host_remove() {
    run(30);
}
