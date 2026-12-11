//! P1a diagnostic consumer of the reusable host/ABI crates. No player/UI/audio.
use kouphonic_ffmpeg_abi::*;
use kouphonic_ffmpeg_host::{StartupGate, pe};
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
};

struct Held {
    entered: std::sync::mpsc::SyncSender<()>,
    release: std::sync::mpsc::Receiver<()>,
}
struct Bytes {
    data: Vec<u8>,
    reads: u32,
    fault: u32,
    api: Api,
    id: u64,
    observed_busy: bool,
    held: Option<Held>,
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
        let b = unsafe { &mut *context.cast::<Bytes>() };
        unsafe {
            *actual = 0;
            *cause = 0;
        }
        b.reads += 1;
        if b.id != 0 {
            b.observed_busy = unsafe { (b.api.close.unwrap())(b.id) } == BUSY;
        }
        if b.fault == 1 {
            unsafe {
                *cause = 0x1122334455667788;
            }
            return IO;
        }
        if b.fault == 2 {
            let _ = unsafe { (b.api.cancel.unwrap())(b.id) };
            return CANCELED;
        }
        if b.fault == 3 {
            panic!("Injected host callback panic");
        }
        if let Some(held) = &b.held {
            held.entered.send(()).unwrap();
            held.release.recv().unwrap();
            return CANCELED;
        }
        let offset = offset as usize;
        if offset >= b.data.len() {
            return EOF;
        }
        let n = (b.data.len() - offset).min(cap as usize).min(37);
        unsafe {
            ptr::copy_nonoverlapping(b.data.as_ptr().add(offset), out, n);
            *actual = n as u32;
        }
        OK
    }))
    .unwrap_or(IO)
}
fn wav() -> Vec<u8> {
    let mut b = Vec::new();
    let frames = 137u32;
    let bytes = frames * 4;
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + bytes).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&48000u32.to_le_bytes());
    b.extend_from_slice(&192000u32.to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&bytes.to_le_bytes());
    for i in 0..frames {
        let l = (i as i16 * 173).wrapping_sub(16000);
        let r = (i as i16 * 97).wrapping_neg().wrapping_add(14000);
        b.extend_from_slice(&l.to_le_bytes());
        b.extend_from_slice(&r.to_le_bytes());
    }
    b
}
unsafe fn exercise(api: Api, mode: &str) {
    let mut caps = Capabilities {
        size: size_of::<Capabilities>() as u32,
        ..Default::default()
    };
    assert_eq!(unsafe { (api.capabilities.unwrap())(&mut caps) }, OK);
    assert_eq!(caps.production_codecs, 0);
    assert!(caps.av_sha_size > 0 && caps.av_sha_size <= 65536);
    println!("EXPORTED_DATA av_sha_size={}", caps.av_sha_size);
    let fault = match mode {
        "io" => 1,
        "cancel" => 2,
        "callback-panic" => 3,
        _ => 0,
    };
    let mut bytes = Box::new(Bytes {
        data: wav(),
        reads: 0,
        fault,
        api,
        id: 0,
        observed_busy: false,
        held: None,
    });
    let src = Source {
        size: size_of::<Source>() as u32,
        flags: 0,
        context: (&mut *bytes as *mut Bytes).cast(),
        read_at: Some(read_at),
        length: bytes.data.len() as u64,
    };
    let mut id = 0;
    assert_eq!(
        unsafe { (api.open.unwrap())(&src, 999, &mut id) },
        UNSUPPORTED
    );
    assert_eq!(id, 0);
    assert_eq!(unsafe { (api.open.unwrap())(&src, WAV, &mut id) }, OK);
    bytes.id = id;
    let mut other = 0;
    assert_eq!(unsafe { (api.open.unwrap())(&src, WAV, &mut other) }, BUSY);
    let mut out = [0xabu8; 4096];
    let mut pcm = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: 0,
        data: out.as_mut_ptr(),
        capacity_bytes: 1,
        frames: 123,
        representation: 999,
        start_frame: 999,
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    assert_eq!(
        unsafe { (api.read.unwrap())(id, &mut pcm, &mut spec) },
        CAPACITY
    );
    assert_eq!(bytes.reads, 0);
    assert!(out.iter().all(|v| *v == 0xab));
    assert_eq!(unsafe { (api.seek.unwrap())(id, 1) }, UNSUPPORTED);
    assert_eq!(bytes.reads, 0);
    pcm.capacity_bytes = 128;
    let mut count = 0u64;
    loop {
        let status = unsafe { (api.read.unwrap())(id, &mut pcm, &mut spec) };
        if fault != 0 {
            assert_eq!(status, if fault == 2 { CANCELED } else { IO });
            let mut e = ErrorInfo {
                size: size_of::<ErrorInfo>() as u32,
                ..Default::default()
            };
            let mut message = [0u8; 128];
            assert_eq!(
                unsafe { (api.last_error.unwrap())(id, &mut e, message.as_mut_ptr(), 128) },
                OK
            );
            assert_eq!(e.status, status);
            if fault == 1 {
                assert_eq!(e.source_cause, 0x1122334455667788);
            }
            let prior = bytes.reads;
            assert_eq!(
                unsafe { (api.read.unwrap())(id, &mut pcm, &mut spec) },
                status
            );
            assert_eq!(bytes.reads, prior);
            break;
        }
        if status == EOF {
            break;
        }
        if status != OK {
            let mut e = ErrorInfo {
                size: size_of::<ErrorInfo>() as u32,
                ..Default::default()
            };
            let mut msg = [0u8; 128];
            let _ = unsafe { (api.last_error.unwrap())(id, &mut e, msg.as_mut_ptr(), 128) };
            eprintln!(
                "Read status {status}; {}",
                String::from_utf8_lossy(&msg[..(e.required_text_bytes as usize).min(128)])
            );
        }
        assert_eq!(status, OK);
        assert_eq!(pcm.start_frame, count);
        assert_eq!(pcm.representation, I32);
        assert_eq!(spec.sample_rate, 48000);
        assert_eq!(spec.channels, 2);
        assert_eq!(spec.speaker_mask, 3);
        assert_eq!(spec.valid_bits, 16);
        for i in 0..pcm.frames as usize {
            let j = (count as usize + i) as i16;
            let l = (j * 173).wrapping_sub(16000);
            let r = (j * 97).wrapping_neg().wrapping_add(14000);
            assert_eq!(
                i32::from_ne_bytes(out[i * 8..i * 8 + 4].try_into().unwrap()),
                i32::from(l) << 16
            );
            assert_eq!(
                i32::from_ne_bytes(out[i * 8 + 4..i * 8 + 8].try_into().unwrap()),
                i32::from(r) << 16
            );
        }
        count += u64::from(pcm.frames);
    }
    if fault == 0 {
        assert_eq!(count, 137);
        assert_eq!(
            unsafe { (api.drain.unwrap())(id, &mut pcm, &mut spec) },
            EOF
        );
    }
    assert!(bytes.observed_busy);
    assert_eq!(unsafe { (api.close.unwrap())(id) }, OK);
    let prior = bytes.reads;
    assert_eq!(unsafe { (api.cancel.unwrap())(id) }, INVALID);
    assert_eq!(bytes.reads, prior);
    println!(
        "ABI exercise passed: {mode}; frames={count}; reads={}",
        bytes.reads
    );
}
fn held_read(api: Api) {
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(0);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(0);
    let (id_tx, id_rx) = std::sync::mpsc::sync_channel(0);
    let owner = std::thread::spawn(move || {
        let mut bytes = Box::new(Bytes {
            data: wav(),
            reads: 0,
            fault: 0,
            api,
            id: 0,
            observed_busy: false,
            held: Some(Held {
                entered: entered_tx,
                release: release_rx,
            }),
        });
        let src = Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (&mut *bytes as *mut Bytes).cast(),
            read_at: Some(read_at),
            length: bytes.data.len() as u64,
        };
        let mut id = 0;
        assert_eq!(unsafe { (api.open.unwrap())(&src, WAV, &mut id) }, OK);
        bytes.id = id;
        id_tx.send(id).unwrap();
        let mut output = [0u8; 128];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: 0,
            data: output.as_mut_ptr(),
            capacity_bytes: 128,
            frames: 0,
            representation: 0,
            start_frame: 0,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        assert_eq!(
            unsafe { (api.read.unwrap())(id, &mut pcm, &mut spec) },
            CANCELED
        );
        assert_eq!(unsafe { (api.close.unwrap())(id) }, OK);
        assert!(bytes.observed_busy);
        assert_eq!(bytes.reads, 1);
    });
    let id = id_rx.recv().unwrap();
    entered_rx.recv().unwrap();
    assert_eq!(unsafe { (api.cancel.unwrap())(id) }, OK);
    assert_eq!(unsafe { (api.close.unwrap())(id) }, BUSY);
    release_tx.send(()).unwrap();
    owner.join().unwrap();
    assert_eq!(unsafe { (api.cancel.unwrap())(id) }, INVALID);
    println!("HELD_READ_CANCELED_COMPLETED_CLOSED_ORIGINAL_OWNER_JOINED");
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--inspect") {
        let bytes = std::fs::read(&args[2]).unwrap();
        println!(
            "{}",
            serde_json::to_string(&pe::inspect(&bytes).unwrap()).unwrap()
        );
        return;
    }
    // This branch is the real first-startup host contract; no worker/UI/COM
    // starts before it. Test-only preloads deliberately violate it to prove refusal.
    #[cfg(feature = "verification")]
    if args.get(1).map(String::as_str) == Some("--preload") {
        use std::os::windows::ffi::OsStrExt;
        let p = std::fs::canonicalize(&args[2]).unwrap();
        let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
        let h = unsafe {
            windows_sys::Win32::System::LibraryLoader::LoadLibraryExW(
                w.as_ptr(),
                ptr::null_mut(),
                windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR
                    | windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        assert!(!h.is_null());
    }
    let gate = unsafe { StartupGate::begin() };
    #[cfg(feature = "verification")]
    let fixture = args.iter().any(|a| a == "--fixture");
    let result = gate.and_then(|g| {
        #[cfg(feature = "verification")]
        if fixture {
            return g.load_fixture();
        }
        g.load()
    });
    match result {
        Ok(installation) => {
            println!("AVAILABLE {}", installation.set_id);
            for p in &installation.origins {
                println!("ORIGIN {}", p.display());
            }
            if let Some(i) = args.iter().position(|a| a == "--exercise") {
                unsafe {
                    exercise(
                        installation.api,
                        args.get(i + 1).map(String::as_str).unwrap_or("pcm"),
                    )
                };
            }
            if args.iter().any(|a| a == "--held-read") {
                held_read(installation.api);
            }
        }
        Err(reason) => println!("UNAVAILABLE {reason}"),
    }
    #[cfg(feature = "verification")]
    if args.iter().any(|a| a == "--assert-pinned") {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        let m = if fixture {
            kouphonic_ffmpeg_host::fixture_approved().unwrap()
        } else {
            kouphonic_ffmpeg_host::approved().unwrap()
        };
        let root = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(if fixture {
                "native/fixture"
            } else {
                "native/ffmpeg"
            });
        for n in &m.nodes {
            let w: Vec<u16> = std::ffi::OsStr::new(&n.name)
                .encode_wide()
                .chain(Some(0))
                .collect();
            assert!(!unsafe { GetModuleHandleW(w.as_ptr()) }.is_null());
            let error = std::fs::OpenOptions::new()
                .write(true)
                .open(root.join(&n.name))
                .unwrap_err();
            assert_eq!(error.raw_os_error(), Some(32));
            println!("PINNED_AND_LOCKED {}", n.name);
        }
    }
    #[cfg(feature = "verification")]
    if args.iter().any(|a| a == "--assert-leaf-pinned") {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        assert!(!unsafe { GetModuleHandleW(windows_sys::w!("fixture_leaf.dll")) }.is_null());
        assert!(unsafe { GetModuleHandleW(windows_sys::w!("fixture_node.dll")) }.is_null());
        assert!(unsafe { GetModuleHandleW(windows_sys::w!("fixture_adapter.dll")) }.is_null());
        println!("PARTIAL_LEAF_REFERENCE_PINNED");
    }
    assert!(unsafe { StartupGate::begin() }.is_err());
    // The executable has no dependency on an optional set for this independent
    // branch. Actual Symphonia/import/converter integration is a later stage.
    println!("INDEPENDENT_HOST_OK; repair requires process restart");
}
