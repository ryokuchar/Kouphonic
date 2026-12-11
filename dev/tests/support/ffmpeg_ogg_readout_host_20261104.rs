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
fn stats(c: &Candidate, id: u64) -> [u64; 360] {
    let mut out = [0; 360];
    assert_eq!(
        unsafe { (c.verify)(0, id, 0, 0, 0, out.as_mut_ptr(), 360) },
        abi::OK
    );
    assert_eq!(out[0], 20);
    out
}

fn initialize(
    c: &Candidate,
    gate: &'static native_reservation::Gate,
    path: &std::path::Path,
    entered: u64,
    release: u64,
    fail: bool,
    tx: mpsc::Sender<(u64, std::sync::Weak<std::fs::File>)>,
) -> (u32, u32, String) {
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
        native_reservation::OwnerGeometry::s1_ogg_readout_r1(),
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

    assert_eq!(
        unsafe {
            (c.verify)(
                1,
                opening.id,
                entered,
                release,
                67108864 | if fail { 2 } else { 0 },
                ptr::null_mut(),
                0,
            )
        },
        abi::OK
    );
    tx.send((opening.id, weak)).unwrap();
    let mut i = abi::StreamInfo {
        size: size_of::<abi::StreamInfo>() as u32,
        ..Default::default()
    };
    let mut spec = abi::Spec {
        size: size_of::<abi::Spec>() as u32,
        ..Default::default()
    };
    let status = unsafe { c.api.stream_info.unwrap()(opening.id, &mut i, &mut spec) };
    let diagnostic = Session::native_error(c.api, opening.id, status).text;
    let close = if opening.close().is_ok() {
        abi::OK
    } else {
        abi::POISONED
    };
    drop(opening);
    (status, close, diagnostic)
}
struct HeldInit {
    entered: OwnedHandle,
    release: OwnedHandle,
    worker: Option<JoinHandle<(u32, u32, String)>>,
    verify: Verify,
    id: u64,
}
impl HeldInit {
    fn start(
        c: &Candidate,
        gate: &'static native_reservation::Gate,
        path: std::path::PathBuf,
        fail: bool,
    ) -> (Self, std::sync::Weak<std::fs::File>) {
        let entered = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        let release = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        assert!(!entered.is_null() && !release.is_null());
        let entered = unsafe { OwnedHandle::from_raw_handle(entered) };
        let release = unsafe { OwnedHandle::from_raw_handle(release) };
        let e = entered.as_raw_handle() as usize as u64;
        let r = release.as_raw_handle() as usize as u64;
        let api = c.api;
        let capabilities = c.capabilities;
        let verify = c.verify;
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            initialize(
                &Candidate {
                    api,
                    capabilities,
                    verify,
                },
                gate,
                &path,
                e,
                r,
                fail,
                tx,
            )
        });
        let mut held = Self {
            entered,
            release,
            worker: Some(worker),
            verify,
            id: 0,
        };
        let (id, weak) = rx.recv().unwrap();
        held.id = id;
        (held, weak)
    }
    fn wait(&self) {
        assert_eq!(
            unsafe { WaitForSingleObject(self.entered.as_raw_handle(), 10000) },
            0
        );
    }
    fn finish(mut self) -> (u32, u32, String) {
        unsafe {
            SetEvent(self.release.as_raw_handle());
        }
        self.worker.take().unwrap().join().unwrap()
    }
}
impl Drop for HeldInit {
    fn drop(&mut self) {
        unsafe {
            SetEvent(self.release.as_raw_handle());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        unsafe {
            (self.verify)(2, self.id, 0, 0, 0, ptr::null_mut(), 0);
        }
    }
}
#[test]
#[ignore = "Requires the exact staged S1A diagnostic DLL graph and fixture inputs"]
fn ogg_readout_host_joined_initialization_free_credit_retention() {
    let c = candidate();
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let path=root.join("dev/target/playback-generalization-20261102-r1/decoder-d09-qualification-fixtures-r1/reference-r4/encoded-c3-n32777-q960-canonical.opus");
    for fail in [false, true] {
        let gate = Box::leak(Box::new(native_reservation::Gate::new()));
        let (held, weak) = HeldInit::start(&c, gate, path.clone(), fail);
        held.wait();
        let id = held.id;
        let at = stats(&c, id);
        assert_eq!(&at[344..347], &[24, 1, 0]);
        assert_eq!(&at[347..350], &[1, 0, 0]);
        assert_eq!(&at[350..355], &[65025, 1, 65081, 288, 9448]);
        assert_eq!(&at[312..315], &[40, 1, 0]);
        assert_eq!(&at[296..299], &[65371, 1, 0]);
        assert_eq!(&at[56..59], &[632, 1, 0]);
        assert_eq!(at[7], 1);
        assert!(weak.upgrade().is_some());
        let before = gate.snapshot().unwrap();
        assert_eq!(before.phase, native_reservation::Phase::Initializing);
        assert_eq!(before.quote.adapter_process_static_bytes, 9448);
        assert_eq!(before.quote.adapter_ogg_control_grant_bytes_v1, Some(65081));
        let serial = before.serial;
        let (status, close, diag) = held.finish();
        let final_stats = stats(&c, id);
        assert_eq!(final_stats[348], 1);
        assert_eq!(
            unsafe { c.api.close.unwrap()(id) },
            if fail { abi::POISONED } else { abi::OK }
        );
        assert_eq!(stats(&c, id), final_stats);
        if fail {
            assert_eq!((status, close), (abi::POISONED, abi::POISONED));
            assert!(diag.contains("Ogg readout credit invariant"));
            assert_eq!(&final_stats[344..347], &[24, 1, 0]);
            for k in [
                2, 16, 24, 32, 40, 56, 64, 72, 80, 88, 152, 176, 200, 216, 219, 232, 248, 251, 254,
                280, 296, 312, 318,
            ] {
                assert_eq!(&final_stats[k..k + 3], &[0, 0, 0], "sole readout: col{k}");
            }
            let g = gate.snapshot().unwrap();
            assert_eq!(g.serial, serial);
            assert_eq!(g.phase, native_reservation::Phase::Poisoned);
            assert!(weak.upgrade().is_some());
        } else {
            assert_eq!((status, close), (abi::OK, abi::OK));
            assert_eq!(&final_stats[344..347], &[0, 0, 0]);
            assert!(gate.snapshot().is_none());
            assert!(weak.upgrade().is_none());
        }
    }
    println!(
        "OGG_READOUT_HOST actual_open_page_free_pre_credit_file_token_format632_root40_assembly65371_held=true original_initialization_close_worker_joined=true success_release_or_sole24_pin=true no_second_free=true"
    );
}
