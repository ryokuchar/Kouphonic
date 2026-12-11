//! Isolated ordinary ABI2 ADTS consumer. Generated fixtures; no audio/GUI.
use kouphonic_ffmpeg_abi::*;
use kouphonic_ffmpeg_host::StartupGate;
use std::{ffi::c_void, fs::File, os::windows::fs::FileExt};

struct Lease {
    file: File,
    length: u64,
    next: u64,
    epochs: u64,
    calls: u64,
    eof_calls: u64,
    allow_origin: bool,
    short: u32,
    fault_at: u64,
    mode: String,
    api: Api,
    id: u64,
}
unsafe extern "C" fn read_at(
    c: *mut c_void,
    offset: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let l = unsafe { &mut *c.cast::<Lease>() };
        unsafe {
            *actual = 0;
            *cause = 0;
        }
        l.calls += 1;
        assert!(cap > 0 && cap <= 32768 && offset <= l.length);
        if offset == 0 {
            assert!(l.allow_origin, "Unauthorized source rewind");
            l.allow_origin = false;
            l.next = 0;
            l.epochs += 1;
        }
        assert_eq!(offset, l.next, "Duplicate, rewind or skipped source byte");
        if offset >= l.fault_at {
            if l.mode == "io-cancel" {
                assert_eq!(unsafe { l.api.cancel.unwrap()(l.id) }, OK);
            }
            unsafe {
                *cause = 0x11223344;
            }
            return if l.mode == "cancel" { CANCELED } else { IO };
        }
        let bytes = unsafe { std::slice::from_raw_parts_mut(out, cap.min(l.short) as usize) };
        match l.file.seek_read(bytes, offset) {
            Ok(0) => {
                l.eof_calls += 1;
                EOF
            }
            Ok(n) => {
                unsafe {
                    *actual = n as u32;
                }
                l.next += n as u64;
                OK
            }
            Err(_) => IO,
        }
    }))
    .unwrap_or(IO)
}
fn spec() -> Spec {
    Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    }
}
fn info() -> StreamInfo {
    StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..Default::default()
    }
}
fn diagnostic(api: Api, id: u64, status: u32) -> serde_json::Value {
    let mut e = ErrorInfo {
        size: size_of::<ErrorInfo>() as u32,
        ..Default::default()
    };
    let mut text = [0u8; 4096];
    assert_eq!(
        unsafe { api.last_error.unwrap()(id, &mut e, text.as_mut_ptr(), 4096) },
        OK
    );
    serde_json::json!({"status":status,"native":e.native_code,"cause":e.source_cause,"text":String::from_utf8_lossy(&text[..(e.required_text_bytes as usize).min(4096)])})
}
fn read_all(api: Api, id: u64, repr: u32, capacity: usize, origin: u64) -> Result<Vec<u8>, u32> {
    let width = if repr == F64 { 8 } else { 4 };
    let mut storage = vec![0xa5; capacity * 2 * width + 16];
    let mut out = Vec::new();
    let mut next = origin;
    let mut steps = 0;
    loop {
        steps += 1;
        assert!(steps < 3_000_000);
        storage.fill(0xa5);
        let mut p = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: repr,
            data: storage.as_mut_ptr(),
            capacity_bytes: (capacity * 2 * width) as u64,
            frames: 0,
            representation: 0,
            start_frame: 0,
        };
        let status = unsafe { api.read.unwrap()(id, &mut p, &mut spec()) };
        assert!(storage[capacity * 2 * width..].iter().all(|b| *b == 0xa5));
        if status != OK && status != EOF {
            assert!(storage.iter().all(|b| *b == 0xa5));
            return Err(status);
        }
        assert_eq!(p.start_frame, next);
        assert_eq!(p.representation, repr);
        if status == EOF {
            assert_eq!(p.frames, 0);
            break;
        }
        assert!(p.frames > 0 && p.frames as usize <= capacity);
        next += u64::from(p.frames);
        out.extend_from_slice(&storage[..p.frames as usize * 2 * width]);
        assert!(out.len() <= 40 * 1024 * 1024);
    }
    Ok(out)
}
fn run(api: Api, args: Vec<String>) -> serde_json::Value {
    let file = File::open(&args[1]).unwrap();
    let length = file.metadata().unwrap().len();
    let repr: u32 = args[3].parse().unwrap();
    let capacity: usize = args[4].parse().unwrap();
    let mode = args.get(5).map_or("positive", String::as_str);
    let short: u32 = args.get(6).map_or(257, |s| s.parse().unwrap());
    let fault_at = args.get(7).map_or(u64::MAX, |s| s.parse().unwrap());
    let mut lease = Box::new(Lease {
        file,
        length,
        next: 0,
        epochs: 0,
        calls: 0,
        eof_calls: 0,
        allow_origin: true,
        short,
        fault_at,
        mode: mode.into(),
        api,
        id: 0,
    });
    let source = Source {
        size: size_of::<Source>() as u32,
        flags: 0,
        context: (&mut *lease as *mut Lease).cast(),
        read_at: Some(read_at),
        length,
    };
    let mut id = 0;
    assert_eq!(unsafe { api.open.unwrap()(&source, AUTO, &mut id) }, OK);
    lease.id = id;
    let mut other = 0;
    assert_eq!(
        unsafe { api.open.unwrap()(&source, AUTO, &mut other) },
        BUSY
    );
    let mut initial = info();
    let mut native = spec();
    let mut status = unsafe { api.stream_info.unwrap()(id, &mut initial, &mut native) };
    let mut result = serde_json::json!({});
    if status == OK {
        assert_eq!(
            (
                initial.container,
                initial.codec,
                initial.stream_index,
                initial.stream_count
            ),
            (ADTS, CODEC_AAC_LC, 0, 1)
        );
        assert_eq!(initial.flags & (TOTAL_KNOWN | TRIM_KNOWN), 0);
        assert_eq!(initial.total_frames, 0);
        assert_eq!(
            (native.representation, native.channels, native.speaker_mask),
            (F32, 2, 3)
        );
        assert!(matches!(native.sample_rate, 44100 | 48000));
        assert_eq!((initial.timebase_num, initial.timebase_den), (1, 28224000));
        if mode == "pre-cancel" {
            assert_eq!(unsafe { api.cancel.unwrap()(id) }, OK);
        }
        if mode == "seek-progress" {
            lease.allow_origin = true;
            let target = 2_000_001;
            assert_eq!(unsafe { api.seek.unwrap()(id, target) }, OK);
            let suffix = read_all(api, id, repr, capacity, target).unwrap();
            let reference =
                std::fs::read(args.get(8).expect("Sequential oracle required")).unwrap();
            let width = if repr == F64 { 8 } else { 4 };
            assert_eq!(suffix, reference[target as usize * 2 * width..]);
            assert!(
                lease.calls > 65536,
                "Must cross the former total request cap"
            );
            assert_eq!(unsafe { api.close.unwrap()(id) }, OK);
            return serde_json::json!({"status":OK,"exact_suffix":true,"source_calls":lease.calls,"target":target,"closed":true,"source_coverage_serial":true});
        }
        let decoded = read_all(api, id, repr, capacity, 0);
        match decoded {
            Err(e) => status = e,
            Ok(pcm) => {
                let width = if repr == F64 { 8 } else { 4 };
                let frames = pcm.len() / 2 / width;
                let mut final_info = info();
                assert_eq!(
                    unsafe { api.stream_info.unwrap()(id, &mut final_info, &mut spec()) },
                    OK
                );
                assert_eq!(
                    final_info.flags & (TOTAL_KNOWN | TOTAL_OBSERVED | TRIM_KNOWN),
                    TOTAL_KNOWN | TOTAL_OBSERVED
                );
                assert_eq!(final_info.total_frames, frames as u64);
                assert!(lease.eof_calls >= 1);
                let mut seeks = Vec::new();
                let targets = if frames > 2_000_000 {
                    vec![0, 1024, 1_999_999, 2_000_000, 2_000_001, frames - 1, frames]
                } else {
                    vec![
                        0,
                        1,
                        1023.min(frames),
                        1024.min(frames),
                        1025.min(frames),
                        frames / 2,
                        frames - 1,
                        frames,
                        1,
                    ]
                };
                for target in targets {
                    let before = final_info.segment_revision;
                    lease.allow_origin = true;
                    assert_eq!(unsafe { api.seek.unwrap()(id, target as u64) }, OK);
                    let suffix = read_all(api, id, repr, capacity, target as u64).unwrap();
                    assert_eq!(
                        suffix,
                        pcm[target * 2 * width..],
                        "Exact seek suffix {target}"
                    );
                    assert_eq!(
                        unsafe { api.stream_info.unwrap()(id, &mut final_info, &mut spec()) },
                        OK
                    );
                    assert!(final_info.segment_revision > before);
                    assert_eq!(final_info.flags & TRIM_KNOWN, 0);
                    seeks.push(target);
                }
                assert_eq!(lease.epochs, 1 + seeks.len() as u64);
                let before = lease.calls;
                assert_eq!(unsafe { api.seek.unwrap()(id, frames as u64 + 1) }, INVALID);
                assert_eq!(lease.calls, before);
                std::fs::write(&args[2], &pcm).unwrap();
                result = serde_json::json!({"status":OK,"rate":native.sample_rate,"frames":frames,"native":F32,"representation":repr,"trim_known":false,"initial_total_known":false,"final_flags":final_info.flags,"seeks":seeks,"sha256":kouphonic_ffmpeg_host::hash(&pcm).unwrap()});
            }
        }
    }
    if status == CAPACITY {
        assert!(capacity * 2 * if repr == F64 { 8 } else { 4 } < 64);
        result = serde_json::json!({"status":status,"capacity_refusal":true,"nonsticky_parameter_refusal":true});
    } else if status != OK {
        let d = diagnostic(api, id, status);
        let calls = lease.calls;
        assert_eq!(read_all(api, id, repr, capacity, 0).unwrap_err(), status);
        assert_eq!(lease.calls, calls);
        assert_eq!(unsafe { api.seek.unwrap()(id, 0) }, status);
        assert_eq!(lease.calls, calls);
        result =
            serde_json::json!({"status":status,"error":d,"sticky":true,"sentinel_unchanged":true});
    }
    assert_eq!(unsafe { api.close.unwrap()(id) }, OK);
    assert_eq!(unsafe { api.close.unwrap()(id) }, INVALID);
    result["closed"] = true.into();
    result["source_calls"] = lease.calls.into();
    result["physical_eof_calls"] = lease.eof_calls.into();
    result["origin_epochs"] = lease.epochs.into();
    result["source_coverage_serial"] = true.into();
    result
}
fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let installation = match unsafe { StartupGate::begin() }.and_then(|g| g.load()) {
        Ok(i) => i,
        Err(e) => {
            println!("{}", serde_json::json!({"available":false,"reason":e}));
            return;
        }
    };
    eprintln!(
        "CANDIDATE_PROVENANCE {}",
        serde_json::json!({"set":installation.set_id,"origins":installation.origins})
    );
    let api = installation.api;
    let result = std::thread::spawn(move || run(api, args)).join().unwrap();
    println!(
        "{}",
        serde_json::json!({"result":result,"original_worker_joined":true})
    );
}
