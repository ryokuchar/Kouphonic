// GPL-3.0-only. Actual host methods with fixed fake ABI outcomes; no endpoint.
use super::*;
thread_local! {
    static STATUS: std::cell::Cell<u32> = const { std::cell::Cell::new(abi::OK) };
    static CLOSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PANIC_DIAGNOSTIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub(super) fn before_diagnostic() {
    PANIC_DIAGNOSTIC.with(|p| {
        if p.replace(false) {
            panic!("injected projection panic after pin");
        }
    });
}
unsafe extern "C" fn close(_: u64) -> u32 {
    CLOSES.with(|c| c.set(c.get() + 1));
    STATUS.with(|s| s.get())
}
unsafe extern "C" fn error(_: u64, out: *mut abi::ErrorInfo, _: *mut u8, _: u32) -> u32 {
    unsafe {
        (*out).status = abi::POISONED;
        (*out).native_code = -73;
    }
    abi::OK
}
fn callback(gate: &'static native_reservation::Gate) -> Box<Callback> {
    let root = std::path::PathBuf::from(std::env::var_os("KOUPHONIC_S1A_WORK").unwrap());
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("host-close-source.bin");
    if !path.exists() {
        std::fs::write(&path, b"generated host close fixture").unwrap();
    }
    let observation = import_source::identify(&path).unwrap();
    let file = Arc::new(import_source::open_verified_overlapped(&observation).unwrap());
    let mut resources = native_reservation::Reservation::for_control(
        gate,
        native_reservation::Kind::Flac,
        native_reservation::HostLayout {
            callback_box_bytes: size_of::<Callback>(),
            source_owned_path_bytes: 0,
        },
    )
    .unwrap();
    resources.callback_allocated().unwrap();
    resources.native_opened(73).unwrap();
    Box::new(Callback {
        source: io::FileSource::new(file, observation, None).unwrap(),
        cancel: decode::Cancellation::default(),
        origin: header_gain::Origin::enabled().unwrap(),
        adts_capture: None,
        pce_capture: None,
        fault: None,
        resources: Some(resources),
    })
}
fn session(gate: &'static native_reservation::Gate) -> Session {
    Session {
        runtime: OptionalRuntime::unavailable("test"),
        api: abi::Api {
            close: Some(close),
            last_error: Some(error),
            ..Default::default()
        },
        id: 73,
        callback: Some(callback(gate)),
        facts: OptionalFacts {
            seek_supported: false,
            container: abi::FLAC,
            codec: abi::CODEC_FLAC,
            profile: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            native: pcm::NativeSample::F32,
            rate: 48000,
            mask: 3,
            exact_total: None,
            trim_known: false,
            timebase: pcm::Rational::new(1, 48000).unwrap(),
        },
        revision: 1,
        integrity: 0,
        observed: None,
        trim_known: false,
        header_gain: None,
        close_status: abi::OK,
        close_error: None,
    }
}
#[test]
#[ignore = "Isolated fake ABI close control; requires a fresh KOUPHONIC_S1A_WORK directory"]
fn s1a_host_failed_close_is_pinned_before_projection_unwind_and_drop_never_retries() {
    let gate = Box::leak(Box::new(native_reservation::Gate::new()));
    let mut s = session(gate);
    STATUS.with(|v| v.set(abi::POISONED));
    CLOSES.with(|v| v.set(0));
    PANIC_DIAGNOSTIC.with(|v| v.set(true));
    assert!(catch_unwind(AssertUnwindSafe(|| s.close())).is_err());
    assert_eq!(s.close_status, abi::POISONED);
    assert!(s.runtime.poisoned.load(Ordering::Acquire));
    assert_eq!(
        gate.snapshot().unwrap().phase,
        native_reservation::Phase::Poisoned
    );
    assert!(s.callback.is_some());
    drop(s);
    assert_eq!(CLOSES.with(|v| v.get()), 1);
    assert!(gate.snapshot().is_some());
}
#[test]
#[ignore = "Isolated fake ABI close control; requires a fresh KOUPHONIC_S1A_WORK directory"]
fn s1a_host_original_close_failure_is_sticky_and_normal_close_releases_original_grant() {
    let gate = Box::leak(Box::new(native_reservation::Gate::new()));
    let mut s = session(gate);
    STATUS.with(|v| v.set(abi::POISONED));
    CLOSES.with(|v| v.set(0));
    let original = s.close().unwrap_err();
    let duplicate = s.close().unwrap_err();
    assert_eq!(duplicate.fault, original.fault);
    assert_eq!(duplicate.diagnostic.detail, original.diagnostic.detail);
    drop(s);
    assert_eq!(CLOSES.with(|v| v.get()), 1);
    assert!(gate.snapshot().is_some());
    let gate = Box::leak(Box::new(native_reservation::Gate::new()));
    let mut s = session(gate);
    STATUS.with(|v| v.set(abi::OK));
    CLOSES.with(|v| v.set(0));
    // This fake ABI fixture has no ordinary host receipt. Exercise the native
    // acknowledgement and observe that the callback still owns its grant.
    s.close_native().unwrap();
    assert_eq!(s.id, 0);
    assert!(s.callback.is_some());
    assert_eq!(
        gate.snapshot().unwrap().phase,
        native_reservation::Phase::NativeClosed
    );
    s.close().unwrap();
    assert!(s.callback.is_none());
    assert!(gate.snapshot().is_none());
    s.close().unwrap();
    drop(s);
    assert_eq!(CLOSES.with(|v| v.get()), 1);
}
#[test]
#[ignore = "Isolated fake ABI close control; requires a fresh KOUPHONIC_S1A_WORK directory"]
fn s1a_host_opening_close_failure_pins_original_callback_once() {
    let gate = Box::leak(Box::new(native_reservation::Gate::new()));
    let mut o = Opening {
        runtime: OptionalRuntime::unavailable("test"),
        api: abi::Api {
            close: Some(close),
            ..Default::default()
        },
        id: 73,
        callback: Some(callback(gate)),
    };
    STATUS.with(|v| v.set(abi::POISONED));
    CLOSES.with(|v| v.set(0));
    assert!(o.close().is_err());
    assert_eq!(o.id, 0);
    assert!(o.callback.is_none());
    drop(o);
    assert_eq!(CLOSES.with(|v| v.get()), 1);
    assert_eq!(
        gate.snapshot().unwrap().phase,
        native_reservation::Phase::Poisoned
    );
}
#[test]
fn s1a_host_geometry_keeps_process_static_and_component_grant_separate() {
    let g = native_reservation::OwnerGeometry::s1a_r15_typed_owner944();
    assert_eq!(g.rust_session_backing(), 0);
    assert_eq!(g.io_reconstruction_peak(), 1888);
    assert_eq!(g.adapter_static_controls(), 1520);
    assert_eq!(g.typed_source_grant(), Some(34656));
    assert!(g.selected_mov_only() && g.matched_r3_fixed_controls() && g.wv_all_seeks_reconstruct());
    println!(
        "S1A_HOST_LAYOUT Gate={} Callback={} Session={} static_adapter=1520 typed_source_grant=34656",
        size_of::<native_reservation::Gate>(),
        size_of::<Callback>(),
        size_of::<Session>()
    );
}

#[test]
#[ignore = "Isolated fake ABI close control; requires a fresh KOUPHONIC_S1A_WORK directory"]
fn s1a_host_native_ok_then_host_ledger_failure_preserves_error_without_second_close() {
    let gate = Box::leak(Box::new(native_reservation::Gate::new()));
    let mut s = session(gate);
    STATUS.with(|v| v.set(abi::OK));
    CLOSES.with(|v| v.set(0));
    native_reservation::S1A_FAIL_NATIVE_CLOSED.with(|v| v.set(true));
    let original = s.close().unwrap_err();
    assert_eq!(s.id, 0);
    assert_eq!(s.close_status, abi::POISONED);
    assert!(s.callback.is_some());
    assert_eq!(
        gate.snapshot().unwrap().phase,
        native_reservation::Phase::Poisoned
    );
    let duplicate = s.close().unwrap_err();
    assert_eq!(duplicate.fault, original.fault);
    assert_eq!(duplicate.diagnostic.detail, original.diagnostic.detail);
    drop(s);
    assert_eq!(CLOSES.with(|v| v.get()), 1);
    assert!(gate.snapshot().is_some());
}
