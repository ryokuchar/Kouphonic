//! GPL-3.0-only. Synthetic Opus gain qualification; no device or production API changes.
//! Dedicated headless ABI consumer. Admits runtime before spawning a worker.
//! Synthetic files only; no device or application integration.
use kouphonic_ffmpeg_abi::*;
use kouphonic_ffmpeg_host::StartupGate;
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
        fault: 0,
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
        let mut info = sized_info();
        let mut spec = sized_spec();
        let status = unsafe { (api.stream_info.unwrap())(id, &mut info, &mut spec) };
        if status != OK {
            return Err(error(api, id, status));
        }
        if info.codec != CODEC_OPUS || info.container != OGG || spec.representation != F32 {
            return Err("Expected admitted Ogg Opus F32".into());
        }
        let initial_flags = info.flags;
        let requested: u32 = args.get(3).map_or(0, |s| s.parse().unwrap());
        let (pcm, spec) = read_all(api, id, requested, 0)?;
        let width = if requested == F64 { 8 } else { 4 };
        let frames = pcm.len() / (spec.channels as usize * width);
        if frames != 32777 {
            return Err(format!("Synthetic frame count {frames}"));
        }
        let mut seeks = Vec::new();
        for target in [0, 1, 73, 312, 960, frames / 2, frames - 1, frames] {
            let status = unsafe { (api.seek.unwrap())(id, target as u64) };
            if status != OK {
                return Err(error(api, id, status));
            }
            let (suffix, _) = read_all(api, id, requested, target as u64)?;
            if suffix != pcm[target * spec.channels as usize * width..] {
                return Err(format!("Seek sample mismatch at {target}"));
            }
            seeks.push(target);
        }
        assert_eq!(
            unsafe { (api.stream_info.unwrap())(id, &mut info, &mut sized_spec()) },
            OK
        );
        assert_eq!(info.total_frames, frames as u64);
        assert!(info.flags & (TOTAL_OBSERVED | TRIM_KNOWN) == (TOTAL_OBSERVED | TRIM_KNOWN));
        assert_eq!(
            unsafe { (api.seek.unwrap())(id, frames as u64 + 1) },
            INVALID
        );
        let path = std::path::Path::new(&args[2]);
        let root = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .parent()
            .unwrap()
            .to_path_buf();
        if path.parent() != Some(root.as_path()) {
            return Err("Dump outside installation root".into());
        }
        use std::io::Write;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| e.to_string())?
            .write_all(&pcm)
            .map_err(|e| e.to_string())?;
        let mut caps = Capabilities {
            size: size_of::<Capabilities>() as u32,
            ..Capabilities::default()
        };
        assert_eq!(unsafe { (api.capabilities.unwrap())(&mut caps) }, OK);
        Ok(
            serde_json::json!({"frames":frames,"channels":spec.channels,"sample_rate":spec.sample_rate,
            "native_representation":spec.representation,"requested_representation":requested,
            "container":info.container,"codec":info.codec,"stream_index":info.stream_index,
            "stream_count":info.stream_count,"initial_flags":initial_flags,"terminal_flags":info.flags,
            "seeks":seeks,"past_end_rejected":true,"pcm_sha256":kouphonic_ffmpeg_host::hash(&pcm)?,
            "avcodec_version":caps.avcodec_version,"avformat_version":caps.avformat_version,
            "avutil_version":caps.avutil_version,"production_codecs":caps.production_codecs}),
        )
    })();
    assert_eq!(unsafe { (api.close.unwrap())(id) }, OK);
    result
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let installation = match unsafe { StartupGate::begin() }.and_then(|g| g.load()) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let api = installation.api;
    let result = std::thread::spawn(move || run(api, &args)).join().unwrap();
    match result {
        Ok(value) => println!(
            "{}",
            serde_json::json!({"result":value,"set_id":installation.set_id,"origins":installation.origins})
        ),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    }
}
