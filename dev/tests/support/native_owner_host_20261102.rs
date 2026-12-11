//! Original host phase/cleanup controls. Fake ABI, generated read-only sources.
use super::*;
use native_reservation::{Gate, HostLayout, Kind, Phase, Reservation};
use std::cell::Cell;
use std::{fs::OpenOptions, io::Write, sync::Weak};

thread_local! {
    static INITIALIZATION_FAILURE: Cell<bool> = const { Cell::new(false) };
    static REVISION: Cell<u64> = const { Cell::new(1) };
    static CLOSES: Cell<usize> = const { Cell::new(0) };
}
fn source() -> io::FileSource {
    let serial = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("local-private/verification/tests/native-owner-host-controls")
        .join(format!("{}-{serial}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("original.bin");
    let mut original = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    original.write_all(b"generated-owner-fixture").unwrap();
    original.sync_all().unwrap();
    drop(original);
    let observation = import_source::identify(&path).unwrap();
    let file = Arc::new(import_source::open_verified_overlapped(&observation).unwrap());
    io::FileSource::new(file, observation, None).unwrap()
}
fn runtime(api: abi::Api) -> Arc<OptionalRuntime> {
    Arc::new(OptionalRuntime {
        #[cfg(not(feature="native-owner-hooks"))]
        admitted_codecs: ACCEPTED_MASK,
        api: Some(api),
        capabilities: abi::Capabilities {
            production_codecs: ACCEPTED_MASK,
            ..Default::default()
        },
        set_id: "fake original-owner control".into(),
        unavailable: String::new(),
        poisoned: AtomicBool::new(false),
        header_policy: None,
    })
}
#[cfg(not(feature = "native-owner-hooks"))]
pub(super) fn is_fake_api(api: &abi::Api) -> bool {
    let fake_open: unsafe extern "C" fn(*const abi::Source, u32, *mut u64) -> u32 = open;
    let fake_close: unsafe extern "C" fn(u64) -> u32 = close;
    api.open.is_some_and(|entry| std::ptr::fn_addr_eq(entry, fake_open))
        && api.close.is_some_and(|entry| std::ptr::fn_addr_eq(entry, fake_close))
}

unsafe extern "C" fn open(source: *const abi::Source, _: u32, id: *mut u64) -> u32 {
    let snapshot = native_reservation::snapshot().unwrap();
    assert_eq!(snapshot.phase, Phase::Provisional);
    assert!(snapshot.quote.callback_allocated);
    assert!(!snapshot.quote.native_owner_acquired);
    assert!(!unsafe { (*source).context }.is_null());
    unsafe {
        *id = 714;
    }
    abi::OK
}
fn spec() -> abi::Spec {
    abi::Spec {
        size: size_of::<abi::Spec>() as u32,
        sample_rate: 48000,
        channels: 2,
        representation: abi::I32,
        valid_bits: 16,
        speaker_mask: 3,
        reserved: 0,
    }
}
unsafe extern "C" fn info(_: u64, info: *mut abi::StreamInfo, output: *mut abi::Spec) -> u32 {
    assert!(matches!(
        native_reservation::snapshot().unwrap().phase,
        Phase::Initializing | Phase::Reading | Phase::OriginSeek | Phase::IndexedSeek
    ));
    if INITIALIZATION_FAILURE.with(Cell::get) {
        return abi::INVALID;
    }
    unsafe {
        *info = abi::StreamInfo {
            size: size_of::<abi::StreamInfo>() as u32,
            container: abi::FLAC,
            codec: abi::CODEC_FLAC,
            stream_count: 1,
            timebase_num: 1,
            timebase_den: 48000,
            segment_revision: REVISION.with(Cell::get),
            ..Default::default()
        };
        *output = spec();
    }
    abi::OK
}
unsafe extern "C" fn read(_: u64, pcm: *mut abi::Pcm, output: *mut abi::Spec) -> u32 {
    assert_eq!(
        native_reservation::snapshot().unwrap().phase,
        Phase::Reading
    );
    unsafe {
        let pcm = &mut *pcm;
        assert!(pcm.capacity_bytes >= 16);
        std::slice::from_raw_parts_mut(pcm.data.cast::<i32>(), 4)
            .copy_from_slice(&[65536, -65536, 131072, -131072]);
        pcm.frames = 2;
        pcm.representation = abi::I32;
        pcm.start_frame = 0;
        *output = spec();
    }
    abi::OK
}
unsafe extern "C" fn seek(_: u64, target: u64) -> u32 {
    assert_eq!(
        native_reservation::snapshot().unwrap().phase,
        if target == 0 {
            Phase::OriginSeek
        } else {
            Phase::IndexedSeek
        }
    );
    REVISION.with(|v| v.set(v.get() + 1));
    abi::OK
}
unsafe extern "C" fn close(_: u64) -> u32 {
    assert_eq!(
        native_reservation::snapshot().unwrap().phase,
        Phase::Closing
    );
    CLOSES.with(|v| v.set(v.get() + 1));
    abi::OK
}
unsafe extern "C" fn last_error(_: u64, _: *mut abi::ErrorInfo, _: *mut u8, _: u32) -> u32 {
    abi::OK
}
#[test]
#[ignore = "Run in an isolated process because this control uses the global native reservation"]
fn actual_host_open_read_seek_and_initialization_error_hold_one_original_phase_owner() {
    let api = abi::Api {
        open: Some(open),
        stream_info: Some(info),
        read: Some(read),
        seek: Some(seek),
        close: Some(close),
        last_error: Some(last_error),
        ..Default::default()
    };
    let runtime = runtime(api);
    let mut session = Session::open(
        runtime.clone(),
        source(),
        decode::Cancellation::default(),
        OptionalFormat::NativeFlac,
        None,
    )
    .unwrap();
    let selected = native_reservation::snapshot().unwrap();
    assert_eq!(selected.phase, Phase::Selected);
    let mut pcm = [0i32; 4];
    unsafe {
        session
            .read(pcm.as_mut_ptr().cast(), size_of_val(&pcm), 2)
            .unwrap();
    }
    assert_eq!(pcm, [65536, -65536, 131072, -131072]);
    assert_eq!(
        native_reservation::snapshot().unwrap().serial,
        selected.serial
    );
    session.seek(0).unwrap();
    session.seek(2).unwrap();
    assert_eq!(
        native_reservation::snapshot().unwrap().phase,
        Phase::Selected
    );
    session.close().unwrap();
    assert!(native_reservation::snapshot().is_none());
    assert_eq!(CLOSES.with(Cell::get), 1);
    INITIALIZATION_FAILURE.with(|v| v.set(true));
    let error = Session::open(
        runtime.clone(),
        source(),
        decode::Cancellation::default(),
        OptionalFormat::NativeFlac,
        None,
    )
    .err()
    .unwrap();
    INITIALIZATION_FAILURE.with(|v| v.set(false));
    assert_eq!(error.diagnostic.cause, Cause::Malformed);
    assert_eq!(CLOSES.with(Cell::get), 2);
    assert!(native_reservation::snapshot().is_none());
    assert!(runtime.available());
}

static UNWIND_GATE: Gate = Gate::new();
static FAILED_CLOSE_GATE: Gate = Gate::new();
unsafe extern "C" fn local_close(_: u64) -> u32 {
    abi::OK
}
unsafe extern "C" fn failed_close(_: u64) -> u32 {
    abi::INTERNAL
}
fn opening(gate: &'static Gate, api: abi::Api) -> (Opening, Weak<std::fs::File>) {
    let source = source();
    let file = Arc::downgrade(&source.file);
    let mut resource = Reservation::for_control(
        gate,
        Kind::Flac,
        HostLayout {
            callback_box_bytes: size_of::<Callback>(),
            source_owned_path_bytes: 0,
        },
    )
    .unwrap();
    resource.callback_allocated().unwrap();
    resource.native_opened(715).unwrap();
    (
        Opening {
            runtime: runtime(api),
            api,
            id: 715,
            callback: Some(Box::new(Callback {
                source,
                cancel: decode::Cancellation::default(),
                origin: Default::default(),
                adts_capture: None,
                pce_capture: None,
                fault: None,
                resources: Some(resource),
            })),
        },
        file,
    )
}
#[test]
fn original_opening_unwind_closes_before_callback_source_and_token_drop() {
    let api = abi::Api {
        close: Some(local_close),
        ..Default::default()
    };
    let (opening, original_file) = opening(&UNWIND_GATE, api);
    let result = catch_unwind(AssertUnwindSafe(move || {
        let _original = opening;
        panic!("injected host setup unwind after lazy native acquisition");
    }));
    assert!(result.is_err());
    assert!(original_file.upgrade().is_none());
    assert!(UNWIND_GATE.snapshot().is_none());
}
#[test]
fn uncertain_opening_close_pins_original_callback_source_and_token_without_slot_reuse() {
    let api = abi::Api {
        close: Some(failed_close),
        ..Default::default()
    };
    let (mut opening, original_file) = opening(&FAILED_CLOSE_GATE, api);
    let runtime = opening.runtime.clone();
    assert!(opening.close().is_err());
    drop(opening);
    assert_eq!(FAILED_CLOSE_GATE.snapshot().unwrap().phase, Phase::Poisoned);
    assert!(!runtime.available());
    assert!(original_file.upgrade().is_some());
    assert!(
        Reservation::for_control(
            &FAILED_CLOSE_GATE,
            Kind::Flac,
            HostLayout {
                callback_box_bytes: 1,
                source_owned_path_bytes: 0
            }
        )
        .is_err()
    );
}
