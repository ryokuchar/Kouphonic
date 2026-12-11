// SPDX-License-Identifier: GPL-3.0-only
// Genuine clock/width programs; exact original mathematical integers, no rate relabeling.
use super::*;
use std::path::PathBuf;
#[derive(Default)]
struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    max_read: u32,
    max_end: u64,
    fault: u32,
    cancel: bool,
    handle: u64,
}
unsafe extern "C" fn read(
    c: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *c.cast::<Memory>() };
    m.calls += 1;
    m.max_read = m.max_read.max(cap);
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if m.fault != 0 {
        if m.cancel {
            assert_eq!(unsafe { crate::cancel(m.handle) }, OK);
        }
        unsafe {
            *cause = 1117;
        }
        return m.fault;
    }
    let Some(left) = m.bytes.len().checked_sub(at as usize) else {
        return IO;
    };
    if left == 0 {
        return EOF;
    }
    let n = left.min(cap as usize);
    m.max_end = m.max_end.max(at + n as u64);
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    OK
}
impl Memory {
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(read),
            length: self.bytes.len() as u64,
        }
    }
}
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap())
}
fn packet() -> PathBuf {
    root().join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r86-flac-rate")
}
fn cases() -> Vec<Vec<String>> {
    std::fs::read_to_string(packet().join("CASES.tsv"))
        .unwrap()
        .lines()
        .map(|l| l.split('\t').map(str::to_owned).collect())
        .collect()
}
fn native_origins() {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetModuleFileNameW(module: *mut c_void, path: *mut u16, size: u32) -> u32;
    }
    let expected = PathBuf::from(std::env::var_os("KOUPHONIC_UNIT_RUNTIME_ROOT").unwrap());
    for name in ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"] {
        let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
        let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
        assert!(!module.is_null());
        let mut path = [0u16; 32768];
        let n =
            unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
        assert!(n > 0 && n < path.len());
        let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..n]));
        assert_eq!(
            std::fs::canonicalize(&path).unwrap(),
            std::fs::canonicalize(expected.join(name)).unwrap()
        );
        println!("D86_ACTUAL_LOADED_ORIGIN {name} {}", path.display());
    }
}
fn source(c: &[String]) -> Memory {
    Memory {
        bytes: std::fs::read(root().join(&c[1])).unwrap(),
        ..Default::default()
    }
}
fn suffix(d: &mut Decoder, gold: &[u8], target: u64, repr: u32) -> usize {
    let ch = d.spec.channels as usize;
    let total = gold.len() / 4 / ch;
    let mut at = target as usize;
    let mut steps = 0;
    loop {
        let width = if repr == F64 { 8 } else { 4 };
        let mut bytes = vec![0xa5; 257 * ch * width + 16];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: repr,
            data: bytes.as_mut_ptr(),
            capacity_bytes: (257 * ch * width) as u64,
            frames: 77,
            start_frame: 88,
            representation: 99,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        let status = unsafe { d.read(&mut pcm, &mut spec) }
            .unwrap_or_else(|e| panic!("target{target} at{at} {e:?}"));
        assert_eq!(pcm.start_frame, at as u64);
        if status == EOF {
            assert_eq!(at, total);
            assert_eq!(d.info.total_frames, total as u64);
            assert!(d.at_demux_eof());
            assert_ne!(d.info.flags & TOTAL_OBSERVED, 0);
            break;
        }
        assert_eq!(status, OK);
        assert!(pcm.frames > 0 && pcm.frames <= 257);
        assert_eq!(
            (
                spec.sample_rate,
                spec.channels,
                spec.valid_bits,
                spec.speaker_mask
            ),
            (
                d.spec.sample_rate,
                d.spec.channels,
                d.spec.valid_bits,
                d.spec.speaker_mask
            )
        );
        for i in 0..pcm.frames as usize * ch {
            let expected = i32::from_le_bytes(
                gold[(at * ch + i) * 4..(at * ch + i + 1) * 4]
                    .try_into()
                    .unwrap(),
            );
            if repr == I32 {
                assert_eq!(
                    i32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()),
                    expected
                );
            } else {
                assert_eq!(
                    f64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap()).to_bits(),
                    (f64::from(expected) / 2147483648.0).to_bits()
                );
            }
        }
        assert!(
            bytes[pcm.frames as usize * ch * width..]
                .iter()
                .all(|b| *b == 0xa5)
        );
        at += pcm.frames as usize;
        assert!(at <= total);
        steps += 1;
        assert!(steps < 10000);
    }
    steps
}
fn abi_open(m: &mut Memory) -> (u64, Spec) {
    let mut id = 0;
    assert_eq!(unsafe { crate::open(&m.source(), FLAC, &mut id) }, OK);
    m.handle = id;
    let mut info = StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..Default::default()
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    assert_eq!(unsafe { crate::stream_info(id, &mut info, &mut spec) }, OK);
    assert_eq!(info.codec, CODEC_FLAC);
    (id, spec)
}
fn pcm(bytes: &mut [u8], ch: usize) -> Pcm {
    assert!(bytes.len() >= ch * 8);
    Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F64,
        data: bytes.as_mut_ptr(),
        capacity_bytes: bytes.len() as u64,
        frames: 77,
        start_frame: 88,
        representation: 99,
    }
}
fn sticky(id: u64, m: &Memory, spec: &mut Spec, status: u32, position: u64, revision: u64) {
    let calls = m.calls;
    let mut bytes = vec![0xa5; 32 * spec.channels as usize * 8];
    let mut p = pcm(&mut bytes, spec.channels as usize);
    for _ in 0..2 {
        assert_eq!(unsafe { crate::read(id, &mut p, spec) }, status);
        assert_eq!((p.frames, p.start_frame, p.representation), (77, 88, 99));
        assert!(bytes.iter().all(|b| *b == 0xa5));
    }
    assert_eq!(unsafe { crate::seek(id, 0) }, status);
    assert_eq!(m.calls, calls);
    {
        let owner = crate::get(id).unwrap();
        let locked = owner.state.lock().unwrap();
        let d = locked.decoder.as_ref().unwrap();
        assert_eq!((d.position, d.info.segment_revision), (position, revision));
    }
    let mut error = ErrorInfo {
        size: size_of::<ErrorInfo>() as u32,
        ..Default::default()
    };
    let mut text = [0; 256];
    assert_eq!(
        unsafe { crate::last_error(id, &mut error, text.as_mut_ptr(), 256) },
        OK
    );
    assert_eq!(error.status, status);
    if status == IO || status == CANCELED {
        assert_eq!(error.source_cause, 1117);
    }
    assert_eq!(unsafe { crate::close(id) }, OK);
    assert!(crate::get(id).is_err());
}

#[test]
fn d86_baseline_genuine_low_rate_sources_refused_before_frame_reads() {
    let mut count = 0;
    for c in cases()
        .iter()
        .filter(|c| c[9] == "1" && c[4].parse::<u32>().unwrap() < 8000)
    {
        let mut m = source(c);
        let e = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), FLAC)
            .err()
            .expect("original R14 8000 floor");
        assert_eq!(e.status, UNSUPPORTED);
        assert!(m.max_end <= 42);
        count += 1;
    }
    assert_eq!(count, 22);
    println!(
        "D86_BASELINE genuine_encoded_carriers22_refused_Unsupported_before_frame_reads_or_PCM=true original_R14_production_predicates=true"
    );
}

#[test]
fn d86_candidate_exact_native_precision_md5_layout_count_suffix_seek_eof() {
    native_origins();
    assert_eq!(
        (
            size_of::<Decoder>(),
            size_of::<Io>(),
            size_of::<crate::State>(),
            size_of::<crate::Session>()
        ),
        (1264, 928, 1336, 1360)
    );
    let mut count = 0;
    let mut legs = 0;
    for c in cases().iter().filter(|c| c[9] == "1") {
        let gold = std::fs::read(root().join(&c[2])).unwrap();
        let n = c[8].parse::<u64>().unwrap();
        for repr in [I32, F64] {
            let mut m = source(c);
            let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), FLAC)
                .unwrap_or_else(|e| panic!("{} {e:?}", c[0]));
            assert_eq!(
                (
                    d.spec.sample_rate,
                    d.spec.channels,
                    d.spec.valid_bits,
                    d.spec.speaker_mask,
                    d.spec.representation
                ),
                (
                    c[4].parse().unwrap(),
                    c[5].parse().unwrap(),
                    c[6].parse().unwrap(),
                    c[7].parse().unwrap(),
                    I32
                )
            );
            assert_eq!(
                (d.info.timebase_num, d.info.timebase_den),
                (1, d.spec.sample_rate)
            );
            assert_eq!(d.info.total_frames, n);
            assert_eq!(d.integrity_status(), INTEGRITY_INCOMPLETE);
            suffix(&mut d, &gold, 0, repr);
            assert_eq!(d.integrity_status(), INTEGRITY_VERIFIED);
            legs += 1;
            for at in [0, 1, 4095, 4096, n - 1, n] {
                d.seek(at).unwrap();
                suffix(&mut d, &gold, at, repr);
                assert_ne!(d.integrity_status(), INTEGRITY_MISMATCH);
                legs += 1;
            }
            assert!(m.max_read <= 32768);
        }
        count += 1;
    }
    assert_eq!((count, legs), (34, 476));
    println!(
        "D86_NATIVE genuine_carriers34_exact_I32_F64_full_suffix_seek_count_EOF_legs476=true original_MD5_verified_before_seek=true original_native_validbits16_24_32_and_roles1_2_3_4_6_8=true no_F32_roundtrip=true"
    );
}

#[test]
fn d86_candidate_original_rate_width_and_physical_constraints_retained() {
    let mut negative = 0;
    for c in cases().iter().filter(|c| c[9] == "0") {
        let mut m = source(c);
        assert_eq!(
            Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), FLAC)
                .err()
                .unwrap()
                .status,
            UNSUPPORTED
        );
        negative += 1;
    }
    let c = cases()
        .into_iter()
        .find(|c| c[0] == "flac-r7350-c1-b24")
        .unwrap();
    for mode in 0..3 {
        let mut m = source(&c);
        if mode < 2 {
            let mut v = u64::from_be_bytes(m.bytes[18..26].try_into().unwrap());
            if mode == 0 {
                v &= (1u64 << 44) - 1;
            } else {
                v = (v & !(31u64 << 36)) | (2u64 << 36);
            }
            m.bytes[18..26].copy_from_slice(&v.to_be_bytes());
        } else {
            m.bytes.truncate(41);
        }
        let e = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), FLAC)
            .err()
            .unwrap();
        assert_eq!(e.status, if mode < 2 { UNSUPPORTED } else { INVALID });
    }
    let c = cases()
        .into_iter()
        .find(|c| c[0] == "flac-r7350-c1-b32")
        .unwrap();
    let mut m = source(&c);
    let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), FLAC).unwrap();
    let calls = m.calls;
    let mut bytes = [0xa5; 128];
    let mut p = pcm(&mut bytes, 1);
    p.reserved = F32;
    let mut s = d.spec;
    assert_eq!(unsafe { d.read(&mut p, &mut s) }.unwrap(), UNSUPPORTED);
    assert_eq!(m.calls, calls);
    assert_eq!(d.position, 0);
    assert!(bytes.iter().all(|b| *b == 0xa5));
    assert_eq!(negative, 2);
    println!(
        "D86_NEGATIVE genuine7349_384001_Unsupported=true original_zero_rate_depth3_truncated_STREAMINFO_checks_retained=true native32_to_F32_refused_before_IO_or_publication=true"
    );
}

#[test]
fn d86_candidate_crc8_crc16_md5_and_late_failure_publication_sticky() {
    let c = cases()
        .into_iter()
        .find(|c| c[0] == "flac-r7350-c2-b24")
        .unwrap();
    let rows = std::fs::read_to_string(packet().join("FRAMES.tsv")).unwrap();
    let frame: Vec<_> = rows
        .lines()
        .find(|l| l.starts_with(&(c[0].clone() + "\t1\t")))
        .unwrap()
        .split('\t')
        .collect();
    let at = frame[2].parse::<usize>().unwrap();
    let size = frame[3].parse::<usize>().unwrap();
    let header = frame[4].parse::<usize>().unwrap();
    for mode in 0..3 {
        let mut m = source(&c);
        match mode {
            0 => m.bytes[at + header - 1] ^= 1,
            1 => m.bytes[at + size - 1] ^= 1,
            _ => m.bytes[26] ^= 1,
        }
        let (id, mut spec) = abi_open(&mut m);
        let mut previous = 0;
        let mut accepted = 0;
        for _ in 0..10000 {
            let mut bytes = vec![0xa5; 257 * spec.channels as usize * 8];
            let mut p = pcm(&mut bytes, spec.channels as usize);
            let oldspec = spec;
            let status = unsafe { crate::read(id, &mut p, &mut spec) };
            if status == OK {
                assert!(p.frames > 0);
                accepted += p.frames as u64;
                previous = accepted;
                continue;
            }
            assert_eq!(status, INVALID, "mode{mode}");
            assert_eq!((p.frames, p.start_frame, p.representation), (77, 88, 99));
            assert!(bytes.iter().all(|b| *b == 0xa5));
            assert_eq!(
                (spec.sample_rate, spec.speaker_mask),
                (oldspec.sample_rate, oldspec.speaker_mask)
            );
            break;
        }
        assert!(accepted > 0);
        if mode == 2 {
            assert_eq!(accepted, 8197);
        }
        let revision = {
            let owner = crate::get(id).unwrap();
            let lock = owner.state.lock().unwrap();
            let d = lock.decoder.as_ref().unwrap();
            if mode == 2 {
                assert_eq!(d.integrity_status(), INTEGRITY_MISMATCH);
            }
            d.info.segment_revision
        };
        sticky(id, &m, &mut spec, INVALID, previous, revision);
    }
    println!(
        "D86_INTEGRITY original_valid_first_PCM_then_second_headerCRC8_footerCRC16_failure_and_terminal_MD5_mismatch3=true unchanged_caller_bytes_frames_spec_cursor_revision_sticky_no_callbacks_original_close=true no_crc_or_MD5_gate_removed=true"
    );
}

#[test]
fn d86_candidate_unknown_total_absent_md5_and_actual_seek_faults() {
    let c = cases()
        .into_iter()
        .find(|c| c[0] == "flac-r7350-c2-b24")
        .unwrap();
    let gold = std::fs::read(root().join(&c[2])).unwrap();
    for mode in 0..2 {
        let mut m = source(&c);
        if mode == 0 {
            let v = u64::from_be_bytes(m.bytes[18..26].try_into().unwrap()) & !((1u64 << 36) - 1);
            m.bytes[18..26].copy_from_slice(&v.to_be_bytes());
        } else {
            m.bytes[26..42].fill(0);
        }
        let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), FLAC).unwrap();
        if mode == 0 {
            assert_eq!(d.info.flags & TOTAL_KNOWN, 0);
        }
        suffix(&mut d, &gold, 0, F64);
        assert_eq!(
            d.integrity_status(),
            if mode == 0 {
                INTEGRITY_VERIFIED
            } else {
                INTEGRITY_ABSENT
            }
        );
    }
    for (status, cancel) in [(IO, false), (CANCELED, true), (IO, true)] {
        let mut m = source(&c);
        let (id, mut spec) = abi_open(&mut m);
        let mut bytes = vec![0; 32 * spec.channels as usize * 8];
        let mut p = pcm(&mut bytes, spec.channels as usize);
        assert_eq!(unsafe { crate::read(id, &mut p, &mut spec) }, OK);
        let position = p.frames as u64;
        let revision = {
            let owner = crate::get(id).unwrap();
            let lock = owner.state.lock().unwrap();
            lock.decoder.as_ref().unwrap().info.segment_revision
        };
        m.fault = status;
        m.cancel = cancel;
        assert_eq!(unsafe { crate::seek(id, 8197) }, status);
        sticky(id, &m, &mut spec, status, position, revision);
    }
    println!(
        "D86_SOURCE unknown_total_and_absent_MD5_distinct_exact_EOF2=true actual_new_seek_IO_cancel_IOovercancel_after_PCM3=true unchanged_publication_sticky_no_more_IO_original_close=true"
    );
}
