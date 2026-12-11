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
fn stats(c: &Candidate, id: u64) -> [u64; 24] {
    let mut out = [0; 24];
    assert_eq!(
        unsafe { (c.verify)(0, id, 0, 0, 0, out.as_mut_ptr(), 24) },
        abi::OK
    );
    assert_eq!(out[0], 2);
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
        native_reservation::Kind::Mp4,
        native_reservation::HostLayout {
            callback_box_bytes: size_of::<Callback>(),
            source_owned_path_bytes: path_bytes,
        },
        native_reservation::OwnerGeometry::s1_frame_r2_root416(),
    )
    .unwrap();
    let runtime = Arc::new(OptionalRuntime {
        #[cfg(not(feature="native-owner-hooks"))]
        admitted_codecs: ACCEPTED_MASK,
        api: Some(c.api),
        capabilities: c.capabilities,
        set_id: "Frame R2 explicit verification fixture".into(),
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
        unsafe { c.api.open.unwrap()(&source, abi::MP4, &mut opening.id) },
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
                    if fail_credit { 6 } else { 4 },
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
fn frame_root_real_host_post_native_free_pre_credit_retirement_and_refusal() {
    let c = candidate();
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_ROOT").unwrap());
    let packet=root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r77-alac-aac-remaining");
    let table: serde_json::Value =
        serde_json::from_slice(&std::fs::read(packet.join("ALAC_FIXTURES.json")).unwrap()).unwrap();
    let case = table["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "alac-c3-b32-n8197")
        .unwrap();
    for key in ["media", "oracle"] {
        let row = &case[key];
        let bytes = std::fs::read(root.join(row["path"].as_str().unwrap())).unwrap();
        assert_eq!(bytes.len() as u64, row["bytes"].as_u64().unwrap());
        assert_eq!(
            kouphonic_ffmpeg_host::hash(&bytes).unwrap(),
            row["sha256"].as_str().unwrap()
        );
    }
    let path = root.join(case["media"]["path"].as_str().unwrap());
    let oracle = std::fs::read(root.join(case["oracle"]["path"].as_str().unwrap())).unwrap();
    let gate = Box::leak(Box::new(native_reservation::Gate::new()));
    let (mut s, weak) = session(&c, gate, &path);
    let id = s.id;
    assert_eq!(
        (s.facts.rate, s.facts.mask, s.facts.exact_total),
        (48000, 7, Some(8197))
    );
    let first_revision = s.revision;
    s.seek(4097).unwrap();
    assert_eq!(s.revision, first_revision + 1);
    let mut frames = 4097;
    let mut output = [0i32; 3072];
    let mut calls = 0;
    loop {
        let p = unsafe { s.read(output.as_mut_ptr().cast(), size_of_val(&output), 0) }.unwrap();
        calls += 1;
        assert!(calls < 32);
        assert_eq!(p.start_frame, frames);
        assert_eq!(p.representation, abi::I32);
        if p.frames == 0 {
            break;
        }
        let samples = p.frames as usize * 3;
        let actual =
            unsafe { std::slice::from_raw_parts(output.as_ptr().cast::<u8>(), samples * 4) };
        let start = frames as usize * 12;
        assert_eq!(actual, &oracle[start..start + samples * 4]);
        frames += u64::from(p.frames);
    }
    assert_eq!(frames, 8197);
    assert_eq!(s.observed, Some(8197));
    assert_eq!(stats(&c, id)[6], 1); // Indexed path: no replacement Io.
    let serial = gate.snapshot().unwrap().serial;
    assert_eq!(
        gate.snapshot().unwrap().quote.typed_source_grant_bytes,
        Some(34656)
    );
    let roots = gate.snapshot().unwrap().quote.adapter_frame_roots.unwrap();
    assert_eq!(
        (roots.grant_requested(), roots.phase_requested()),
        (832, 416)
    );
    assert_eq!(
        gate.snapshot()
            .unwrap()
            .quote
            .frames
            .legacy_parts()
            .unwrap()
            .residual_wrappers,
        104
    );
    assert_eq!(
        gate.snapshot().unwrap().quote.adapter_process_static_bytes,
        1616
    );
    let held = HeldClose::new(&c, s, false);
    held.wait();
    let at_free = stats(&c, id);
    assert_eq!(
        (
            at_free[2], at_free[3], at_free[4], at_free[7], at_free[8], at_free[9]
        ),
        (0, 0, 0, 1, 1, 0)
    );
    assert_eq!(
        (at_free[16], at_free[17], at_free[18], at_free[14]),
        (416, 1, 0, 1616)
    );
    assert_eq!(
        gate.snapshot().unwrap().phase,
        native_reservation::Phase::Closing
    );
    assert_eq!(gate.snapshot().unwrap().serial, serial);
    assert!(weak.upgrade().is_some());
    let (s, result) = held.finish();
    result.unwrap();
    assert_eq!(s.id, 0);
    assert!(s.callback.is_none());
    assert!(gate.snapshot().is_none());
    assert!(weak.upgrade().is_none());
    drop(s);
    let retired = stats(&c, id);
    assert_eq!(
        (retired[2], retired[3], retired[4], retired[8]),
        (0, 0, 0, 1)
    );
    assert_eq!((retired[16], retired[17], retired[18]), (0, 0, 0));
    let gate = Box::leak(Box::new(native_reservation::Gate::new()));
    let (s, weak) = session(&c, gate, &path);
    let id = s.id;
    let serial = gate.snapshot().unwrap().serial;
    let held = HeldClose::new(&c, s, true);
    held.wait();
    let at_free = stats(&c, id);
    assert_eq!(
        (
            at_free[2],
            at_free[3],
            at_free[4],
            at_free[16],
            at_free[17],
            at_free[18],
            at_free[8]
        ),
        (0, 0, 0, 416, 1, 0, 1)
    );
    assert_eq!(
        gate.snapshot().unwrap().phase,
        native_reservation::Phase::Closing
    );
    assert!(weak.upgrade().is_some());
    let (mut s, result) = held.finish();
    let error = result.unwrap_err();
    assert_eq!(s.close_status, abi::POISONED);
    assert!(s.callback.is_some());
    assert_eq!(
        gate.snapshot().unwrap().phase,
        native_reservation::Phase::Poisoned
    );
    assert_eq!(gate.snapshot().unwrap().serial, serial);
    let failed = stats(&c, id);
    assert_eq!(
        (
            failed[2], failed[3], failed[4], failed[7], failed[8], failed[9], failed[13],
            failed[14]
        ),
        (0, 0, 0, 1, 1, 0, 10, 1616)
    );
    assert_eq!((failed[16], failed[17], failed[18]), (416, 1, 0));
    let duplicate = s.close().unwrap_err();
    assert_eq!(duplicate.diagnostic.detail, error.diagnostic.detail);
    assert_eq!(unsafe { c.api.close.unwrap()(id) }, abi::POISONED);
    assert_eq!(stats(&c, id)[8], 1);
    assert!(s.runtime.safe_admission().is_err());
    drop(s);
    assert!(weak.upgrade().is_some());
    assert_eq!(
        gate.snapshot().unwrap().phase,
        native_reservation::Phase::Poisoned
    );
    assert_eq!(stats(&c, id)[8], 1);
    println!(
        "FRAME_ROOT_HOST_JOIN normal_original_close_joined=true native_Frame_post_free_count=1 Rust_bytes_count_pending_zero=true host_original_token_released_after_Frame_credit=true failed_credit_after_real_Frame_free=true failed_Frame_charged_bytes=416 host_original_token_and_file_retained=true duplicate_and_Drop_no_second_dealloc=true"
    );
    println!(
        "FRAME_ROOT_HOST_ALAC fixture=alac-c3-b32-n8197 seek=4097 total=8197 checked_suffix_frames=4100 exact_original_I32_samples=12300 actual_EOF=true original_observed_total=8197 indexed_Io_peak_count=1 revision_increment=1 original_oracle_unchanged=true"
    );
}
