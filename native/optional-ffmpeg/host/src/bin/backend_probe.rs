//! Dedicated headless ABI consumer. Admits runtime before spawning a worker.
//! Synthetic files only; no device or application integration.
use kouphonic_ffmpeg_abi::*;
use kouphonic_ffmpeg_host::{StartupGate, pe};
use std::{
    ffi::c_void,
    fs::File,
    os::windows::fs::FileExt,
    panic::{AssertUnwindSafe, catch_unwind},
};
struct Lease {
    file: File,
    length: u64,
    reads: u64,
    fault: u32,
}
unsafe extern "C" fn read_at(
    context: *mut c_void,
    offset: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        let lease = unsafe { &mut *context.cast::<Lease>() };
        unsafe {
            *actual = 0;
            *cause = 0;
        }
        lease.reads += 1;
        if cap > 32768 || offset > lease.length {
            return INVALID;
        }
        if lease.fault != 0 {
            unsafe {
                *cause = 0x11223344;
            }
            return lease.fault;
        }
        let bytes = unsafe { std::slice::from_raw_parts_mut(out, cap.min(257) as usize) };
        match lease.file.seek_read(bytes, offset) {
            Ok(0) => EOF,
            Ok(n) => {
                unsafe {
                    *actual = n as u32;
                }
                OK
            }
            Err(e) => {
                unsafe {
                    *cause = e.raw_os_error().unwrap_or(0) as u64;
                }
                IO
            }
        }
    }))
    .unwrap_or(IO)
}
fn sized_spec() -> Spec {
    Spec {
        size: size_of::<Spec>() as u32,
        ..Spec::default()
    }
}
fn sized_info() -> StreamInfo {
    StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..StreamInfo::default()
    }
}
fn error(api: Api, id: u64, status: u32) -> String {
    let mut e = ErrorInfo {
        size: size_of::<ErrorInfo>() as u32,
        ..ErrorInfo::default()
    };
    let mut text = [0; 4096];
    unsafe {
        (api.last_error.unwrap())(id, &mut e, text.as_mut_ptr(), 4096);
    }
    format!(
        "status={status} native={} cause={} integrity={} {}",
        e.native_code,
        e.source_cause,
        e.integrity_status,
        String::from_utf8_lossy(&text[..e.required_text_bytes as usize])
    )
}
fn read_all(api: Api, id: u64, requested: u32, origin: u64) -> Result<(Vec<u8>, Spec), String> {
    let mut result = Vec::new();
    let mut storage = [0xa5; 2032]; // Deliberately partial frames/native packet splits.
    let mut spec = sized_spec();
    let mut cursor = origin;
    loop {
        let mut p = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: requested,
            data: storage.as_mut_ptr(),
            capacity_bytes: storage.len() as u64,
            frames: 0,
            representation: 0,
            start_frame: 0,
        };
        let status = unsafe { (api.read.unwrap())(id, &mut p, &mut spec) };
        if status != OK && status != EOF {
            return Err(error(api, id, status));
        }
        if p.start_frame != cursor {
            return Err("Noncontiguous presentation origin".into());
        }
        if status == EOF {
            if p.frames != 0 {
                return Err("EOF carries frames".into());
            }
            break;
        }
        if p.frames == 0 {
            return Err("Empty success".into());
        }
        cursor += u64::from(p.frames);
        let width = if p.representation == F64 { 8 } else { 4 };
        result.extend_from_slice(&storage[..p.frames as usize * spec.channels as usize * width]);
        if result.len() > 16 * 1024 * 1024 {
            return Err("Harness PCM limit".into());
        }
    }
    Ok((result, spec))
}
fn run(api: Api, args: &[String]) -> Result<serde_json::Value, String> {
    let file = File::open(&args[1]).map_err(|e| e.to_string())?;
    let length = file.metadata().map_err(|e| e.to_string())?.len();
    let mut lease = Box::new(Lease {
        file,
        length,
        reads: 0,
        fault: args.get(4).map_or(0, |s| s.parse().unwrap()),
    });
    let source = Source {
        size: size_of::<Source>() as u32,
        flags: 0,
        context: (&mut *lease as *mut Lease).cast(),
        read_at: Some(read_at),
        length,
    };
    let mut id = 0;
    let status = unsafe { (api.open.unwrap())(&source, AUTO, &mut id) };
    if status != OK {
        return Err(format!("Open {status}"));
    }
    let result = (|| {
        if args.get(3).is_some_and(|s| s == "cancel") {
            assert_eq!(unsafe { (api.cancel.unwrap())(id) }, OK);
        }
        let mut info = sized_info();
        let mut spec = sized_spec();
        let status = unsafe { (api.stream_info.unwrap())(id, &mut info, &mut spec) };
        if status != OK {
            return Err(error(api, id, status));
        }
        let initial_flags = info.flags;
        let initial_total_frames = info.total_frames;
        let requested = args.get(2).map_or(0, |s| s.parse::<u32>().unwrap());
        let control = args.get(3).map_or("marker", String::as_str);
        if matches!(
            control,
            "partial-cancel" | "partial-close" | "partial-seek" | "drain-finalize"
        ) {
            let mut data = [0u8; 64];
            let mut pcm = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: 0,
                data: data.as_mut_ptr(),
                capacity_bytes: 64,
                frames: 0,
                representation: 0,
                start_frame: 0,
            };
            assert_eq!(
                unsafe { (api.drain.unwrap())(id, &mut pcm, &mut spec) },
                INVALID
            );
            assert_eq!(unsafe { (api.read.unwrap())(id, &mut pcm, &mut spec) }, OK);
            assert!(pcm.frames > 0);
            let initial_frames = pcm.frames;
            assert_eq!(
                unsafe { (api.stream_info.unwrap())(id, &mut info, &mut spec) },
                OK
            );
            assert!(matches!(
                info.integrity_status,
                INTEGRITY_INCOMPLETE | INTEGRITY_ABSENT
            ));
            if control == "partial-cancel" {
                assert_eq!(unsafe { (api.cancel.unwrap())(id) }, OK);
                assert_eq!(
                    unsafe { (api.read.unwrap())(id, &mut pcm, &mut spec) },
                    CANCELED
                );
                let message = error(api, id, CANCELED);
                assert!(message.contains("integrity=2") || message.contains("integrity=1"));
                assert_eq!(
                    unsafe { (api.read.unwrap())(id, &mut pcm, &mut spec) },
                    CANCELED
                );
                return Ok(
                    serde_json::json!({"control":control,"initial_frames":initial_frames,"error":message,"worker_returned":true}),
                );
            }
            if control == "partial-seek" {
                assert_eq!(unsafe { (api.seek.unwrap())(id, 1) }, OK);
                let (suffix, after) = read_all(api, id, 0, 1)?;
                let expected = std::fs::read(args.get(5).ok_or("Missing oracle")?)
                    .map_err(|e| e.to_string())?;
                assert_eq!(suffix, expected[after.channels as usize * 4..]);
                assert_eq!(
                    unsafe { (api.stream_info.unwrap())(id, &mut info, &mut spec) },
                    OK
                );
                assert!(matches!(
                    info.integrity_status,
                    INTEGRITY_INCOMPLETE | INTEGRITY_ABSENT
                ));
            }
            if control == "drain-finalize" {
                // Once demux EOF becomes visible, use the explicit drain slot
                // for all remaining buffered output and terminal verification.
                let mut cursor = u64::from(initial_frames);
                loop {
                    let status = unsafe { (api.drain.unwrap())(id, &mut pcm, &mut spec) };
                    let status = if status == INVALID {
                        unsafe { (api.read.unwrap())(id, &mut pcm, &mut spec) }
                    } else {
                        status
                    };
                    if status == EOF {
                        break;
                    }
                    if status != OK {
                        return Err(error(api, id, status));
                    }
                    assert_eq!(pcm.start_frame, cursor);
                    cursor += u64::from(pcm.frames);
                }
                assert_eq!(
                    unsafe { (api.stream_info.unwrap())(id, &mut info, &mut spec) },
                    OK
                );
                assert_eq!(info.total_frames, cursor);
            }
            return Ok(
                serde_json::json!({"control":control,"initial_frames":initial_frames,"integrity_status":info.integrity_status,"worker_returned":true}),
            );
        }
        if control == "sticky-md5" {
            let first = read_all(api, id, requested, 0).err().unwrap();
            assert!(first.contains("integrity=4"));
            let reads = lease.reads;
            let mut data = [0xa5u8; 64];
            let mut pcm = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: 0,
                data: data.as_mut_ptr(),
                capacity_bytes: 64,
                frames: 77,
                representation: 0,
                start_frame: 0,
            };
            assert_eq!(
                unsafe { (api.read.unwrap())(id, &mut pcm, &mut spec) },
                INVALID
            );
            assert_eq!(unsafe { (api.seek.unwrap())(id, 0) }, INVALID);
            assert_eq!(unsafe { (api.cancel.unwrap())(id) }, OK);
            assert_eq!(
                unsafe { (api.drain.unwrap())(id, &mut pcm, &mut spec) },
                INVALID
            );
            assert_eq!(pcm.frames, 77);
            assert!(data.iter().all(|v| *v == 0xa5));
            assert_eq!(reads, lease.reads);
            return Ok(
                serde_json::json!({"control":control,"error":first,"sticky_without_more_io":true}),
            );
        }
        let (pcm, spec) = read_all(api, id, requested, 0)?;
        let repr = if requested == 0 {
            spec.representation
        } else {
            requested
        };
        let width = if repr == F64 { 8 } else { 4 };
        let frames = pcm.len() / (spec.channels as usize * width);
        let mode = args.get(3).map_or("marker", String::as_str);
        if mode == "oracle" {
            let expected =
                std::fs::read(args.get(5).ok_or("Missing oracle")?).map_err(|e| e.to_string())?;
            if pcm != expected {
                return Err("Independent complete PCM oracle mismatch".into());
            }
        }
        if mode == "marker" || mode == "wide" {
            let expected = if info.codec == CODEC_PCM { 257 } else { 32768 };
            assert_eq!(frames, expected);
            for n in 0..frames {
                for ch in 0..spec.channels as usize {
                    let marker = ((n * 193 + ch * 997 + 137) % 60001) as i32 - 30000;
                    let integer = if mode == "wide" {
                        wide(n, ch, spec.valid_bits)
                    } else if spec.valid_bits == 8 {
                        (marker >> 8) << 24
                    } else {
                        marker << 16
                    };
                    let offset = (n * spec.channels as usize + ch) * width;
                    if repr == I32 {
                        assert_eq!(
                            i32::from_ne_bytes(pcm[offset..offset + 4].try_into().unwrap()),
                            integer,
                            "PCM at {n}/{ch}"
                        );
                    } else {
                        let actual = if repr == F64 {
                            f64::from_ne_bytes(pcm[offset..offset + 8].try_into().unwrap())
                        } else {
                            f64::from(f32::from_ne_bytes(
                                pcm[offset..offset + 4].try_into().unwrap(),
                            ))
                        };
                        assert_eq!(actual, f64::from(integer) / 2147483648.0, "PCM at {n}/{ch}");
                    }
                }
            }
        }
        assert_eq!(
            unsafe { (api.stream_info.unwrap())(id, &mut info, &mut sized_spec()) },
            OK
        );
        let initial_integrity = info.integrity_status;
        let mut seeks = 0;
        for target in [
            0,
            1.min(frames),
            if frames > 73 { 73 } else { 2.min(frames) },
            frames / 2,
            frames.saturating_sub(1),
            frames,
        ] {
            let status = unsafe { (api.seek.unwrap())(id, target as u64) };
            if status != OK {
                return Err(error(api, id, status));
            }
            let (suffix, _) = read_all(api, id, requested, target as u64)?;
            if suffix != pcm[target * spec.channels as usize * width..] {
                return Err(format!("Seek sample mismatch at {target}"));
            }
            seeks += 1;
        }
        assert_eq!(
            unsafe { (api.stream_info.unwrap())(id, &mut info, &mut sized_spec()) },
            OK
        );
        assert_eq!(info.total_frames, frames as u64);
        assert!(info.flags & TOTAL_OBSERVED != 0);
        assert_eq!(
            unsafe { (api.seek.unwrap())(id, frames as u64 + 1) },
            INVALID
        );
        if mode == "dump" {
            use std::io::Write;
            let path = std::path::Path::new(args.get(5).ok_or("Missing dump path")?);
            let root = std::env::current_exe()
                .map_err(|e| e.to_string())?
                .parent()
                .unwrap()
                .to_path_buf();
            if path.parent() != Some(root.as_path()) {
                return Err("Dump must be below owned installation root".into());
            }
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| e.to_string())?
                .write_all(&pcm)
                .map_err(|e| e.to_string())?;
        }
        let mut caps = Capabilities {
            size: size_of::<Capabilities>() as u32,
            ..Capabilities::default()
        };
        assert_eq!(unsafe { (api.capabilities.unwrap())(&mut caps) }, OK);
        Ok(
            serde_json::json!({"frames":frames,"channels":spec.channels,"valid_bits":spec.valid_bits,"native_representation":spec.representation,"output_representation":repr,"container":info.container,"codec":info.codec,"stream_index":info.stream_index,"streams":info.stream_count,"flags":info.flags,"initial_flags":initial_flags,"initial_total_frames":initial_total_frames,"segment_revision":info.segment_revision,"exact_seek_controls":seeks,"pcm_sha256":kouphonic_ffmpeg_host::hash(&pcm).unwrap(),"data_probe":caps.av_sha_size,"production_codecs":caps.production_codecs,"boundary_codecs":caps.boundary_codecs,"reads":lease.reads,"integrity_status":info.integrity_status,"initial_integrity_status":initial_integrity}),
        )
    })();
    assert_eq!(unsafe { (api.close.unwrap())(id) }, OK);
    result
}
fn wide(n: usize, ch: usize, bits: u32) -> i32 {
    let x = (n as u32)
        .wrapping_mul(1664525)
        .wrapping_add((ch as u32).wrapping_mul(1013904223))
        .wrapping_add(0x9386a5d7);
    (x as i32 >> (32 - bits)) << (32 - bits)
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|s| s == "--inspect") {
        println!(
            "{}",
            serde_json::to_string(&pe::inspect(&std::fs::read(&args[2]).unwrap()).unwrap())
                .unwrap()
        );
        return;
    }
    let installation = match unsafe { StartupGate::begin() }.and_then(|g| g.load()) {
        Ok(v) => v,
        Err(e) => {
            println!(
                "{}",
                serde_json::json!({"available":false,"error":e,"independent_host_branch":true})
            );
            return;
        }
    };
    let manifest = kouphonic_ffmpeg_host::approved().unwrap();
    let mut names = std::collections::BTreeSet::new();
    let origins: Vec<_> = installation.origins.iter().map(|origin| {
        let name=origin.file_name().unwrap().to_str().unwrap();
        assert!(names.insert(name.to_owned()));
        let node=manifest.nodes.iter().find(|n|n.name==name).unwrap();
        let bytes=std::fs::read(origin).unwrap();
        assert_eq!(bytes.len() as u64,node.bytes);
        assert_eq!(kouphonic_ffmpeg_host::hash(&bytes).unwrap(),node.sha256);
        serde_json::json!({"name":name,"origin":origin,"bytes":bytes.len(),"sha256":node.sha256})
    }).collect();
    assert_eq!(
        names,
        manifest.nodes.iter().map(|n| n.name.clone()).collect()
    );
    eprintln!(
        "COMBINED_PROVENANCE {}",
        serde_json::json!({"set":installation.set_id,"origins":origins})
    );
    let api = installation.api;
    let result = std::thread::spawn(move || run(api, &args)).join().unwrap();
    match result {
        Ok(v) => println!("{}", v),
        Err(e) => {
            println!("{}", serde_json::json!({"decode_error":e,"closed":true}));
            std::process::exit(2);
        }
    }
}
