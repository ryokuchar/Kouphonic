// SPDX-License-Identifier: GPL-3.0-only
// Exact original integer role oracles through the actual adapter/SDK.
use super::*;
use std::{
    mem::size_of,
    path::{Path, PathBuf},
};

#[derive(Default)]
struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    failure: Option<u64>,
    canceled_on_failure: bool,
    handle: u64,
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
unsafe extern "C" fn read(
    context: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *context.cast::<Memory>() };
    m.calls += 1;
    if m.failure.is_some_and(|from| at >= from) {
        if m.canceled_on_failure {
            assert_eq!(unsafe { crate::cancel(m.handle) }, OK);
        }
        unsafe {
            *actual = 0;
            *cause = 1117;
        }
        return IO;
    }
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    let Some(left) = m.bytes.len().checked_sub(at as usize) else {
        return IO;
    };
    if left == 0 {
        return EOF;
    }
    let n = left.min(cap as usize);
    if n == 0 {
        return IO;
    }
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    OK
}
fn workspace() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap())
}
fn absolute(path: &str) -> PathBuf {
    workspace().join(path)
}
fn origins() {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(n: *const u16) -> *mut c_void;
        fn GetModuleFileNameW(m: *mut c_void, p: *mut u16, n: u32) -> u32;
    }
    let root = PathBuf::from(std::env::var_os("KOUPHONIC_UNIT_RUNTIME_ROOT").unwrap());
    for name in ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"] {
        let wide = name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let m = unsafe { GetModuleHandleW(wide.as_ptr()) };
        assert!(!m.is_null());
        let mut p = [0u16; 32768];
        let n = unsafe { GetModuleFileNameW(m, p.as_mut_ptr(), p.len() as u32) } as usize;
        assert!(n > 0 && n < p.len());
        let actual = PathBuf::from(std::ffi::OsString::from_wide(&p[..n]));
        assert_eq!(
            actual.canonicalize().unwrap(),
            root.join(name).canonicalize().unwrap()
        );
        println!("D45_ORIGIN {name} {}", actual.display());
    }
}
fn oracle(path: &Path) -> Vec<i32> {
    std::fs::read(path)
        .unwrap()
        .chunks_exact(4)
        .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
        .collect()
}
fn suffix(d: &mut Decoder, expected: &[i32], start: u64, repr: u32) {
    let ch = d.spec.channels as usize;
    let total = expected.len() / ch;
    let mut at = start as usize;
    loop {
        let mut out = vec![0x4242424242424242u64; 257 * ch];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: repr,
            data: out.as_mut_ptr().cast(),
            capacity_bytes: (257 * ch * if repr == F64 { 8 } else { 4 }) as u64,
            frames: 77,
            representation: 99,
            start_frame: 88,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        let status = unsafe { d.read(&mut pcm, &mut spec) }.unwrap();
        if status == EOF {
            assert_eq!(at, total);
            assert_eq!(d.info.total_frames, total as u64);
            assert_ne!(d.info.flags & TOTAL_OBSERVED, 0);
            break;
        }
        assert_eq!(status, OK);
        assert_eq!(pcm.start_frame, at as u64);
        assert!((1..=257).contains(&pcm.frames));
        assert_eq!(pcm.representation, repr);
        for i in 0..pcm.frames as usize * ch {
            let n = expected[at * ch + i];
            unsafe {
                match repr {
                    I32 => assert_eq!(*out.as_ptr().cast::<i32>().add(i), n, "at {}", at * ch + i),
                    F32 => assert_eq!(
                        (*out.as_ptr().cast::<f32>().add(i)).to_bits(),
                        ((f64::from(n) / 2147483648.0) as f32).to_bits()
                    ),
                    F64 => assert_eq!(f64::from_bits(out[i]), f64::from(n) / 2147483648.0),
                    _ => panic!(),
                }
            }
        }
        at += pcm.frames as usize;
        assert!(at <= total);
    }
}
#[test]
fn d45_all_known_alac_wavpack_roles_integer_precision_count_seek_eof() {
    origins();
    let rows =
        std::fs::read_to_string(std::env::var_os("KOUPHONIC_D_LAYOUT_MATRIX").unwrap()).unwrap();
    let mut cases = 0;
    let mut legs = 0;
    for row in rows.lines() {
        let cols = row.split('\t').collect::<Vec<_>>();
        assert_eq!(cols.len(), 8);
        let bits = cols[4].parse::<u32>().unwrap();
        let ch = cols[2].parse::<u32>().unwrap();
        let mask = cols[3].parse::<u64>().unwrap();
        let frames = cols[5].parse::<u64>().unwrap();
        let mut m = Box::new(Memory {
            bytes: std::fs::read(absolute(cols[6])).unwrap(),
            calls: 0,
            ..Default::default()
        });
        let expected = oracle(&absolute(cols[7]));
        let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), AUTO)
            .unwrap_or_else(|e| panic!("{} {e:?}", cols[0]));
        assert_eq!(
            (
                d.spec.channels,
                d.spec.speaker_mask,
                d.spec.valid_bits,
                d.spec.representation
            ),
            (ch, mask, bits, I32)
        );
        assert_eq!(d.spec.sample_rate, 48000);
        assert_eq!(expected.len() as u64, frames * u64::from(ch));
        assert_eq!(d.info.total_frames, frames);
        assert_ne!(d.info.flags & TOTAL_KNOWN, 0);
        for repr in [I32, F64, F32] {
            if repr == F32 && bits > 24 {
                continue;
            }
            d.seek(0).unwrap();
            suffix(&mut d, &expected, 0, repr);
            legs += 1;
            let mut targets = vec![0, 1, 17, frames - 1, frames];
            for boundary in [4095, 4096, 23999, 24000, 24001] {
                if boundary < frames {
                    targets.push(boundary);
                }
            }
            targets.sort_unstable();
            targets.dedup();
            for target in targets {
                d.seek(target)
                    .unwrap_or_else(|e| panic!("{} target{target} {e:?}", cols[0]));
                suffix(&mut d, &expected, target, repr);
                legs += 1;
            }
        }
        drop(d);
        cases += 1;
    }
    assert_eq!(cases, 154);
    println!(
        "D45_LAYOUT carriers={cases} exact_original_I32_F32_F64_full_suffix_EOF_legs={legs} ALAC16_24_C3through8_WV8_16_24_32_C3through18=true"
    );
    println!(
        "D45_LAYOUT_TYPES decoder={} Io={} packet_token={} optional_token={}",
        size_of::<Decoder>(),
        size_of::<Io>(),
        size_of::<crate::admission::WavpackPacket>(),
        size_of::<Option<crate::admission::WavpackPacket>>()
    );
}

#[path = "ffmpeg_known_layout_failures_20261102.rs"]
mod failures;

#[path = "ffmpeg_wavpack_allocation_facts_20261102.rs"]
mod allocation_facts;
