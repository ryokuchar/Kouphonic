// GPL-3.0-only. Private adapter checks; fixtures are original generated media.
use super::*;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    time::Instant,
};
struct FileSource {
    file: File,
    calls: u64,
    bytes: u64,
    cancel_at: u64,
    fail_at: u64,
    cancel: Arc<AtomicBool>,
}
unsafe extern "C" fn source_read(
    ctx: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let s = unsafe { &mut *ctx.cast::<FileSource>() };
    s.calls += 1;
    assert!(cap <= 32768);
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if s.calls == s.fail_at {
        unsafe {
            *cause = 1234;
        }
        return IO;
    }
    if s.calls == s.cancel_at {
        s.cancel.store(true, Ordering::Release);
        return CANCELED;
    }
    if s.file.seek(SeekFrom::Start(at)).is_err() {
        return IO;
    }
    match s
        .file
        .read(unsafe { std::slice::from_raw_parts_mut(out, cap as usize) })
    {
        Ok(0) => EOF,
        Ok(n) => {
            s.bytes += n as u64;
            unsafe {
                *actual = n as u32;
            }
            OK
        }
        Err(_) => IO,
    }
}
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_LATE_FIXTURES").expect("explicit fixture admission"))
}
fn open(file: &str, kind: u32) -> (Decoder, Box<FileSource>) {
    let file = File::open(root().join(file)).unwrap();
    let length = file.metadata().unwrap().len();
    let mut s = Box::new(FileSource {
        file,
        calls: 0,
        bytes: 0,
        cancel_at: u64::MAX,
        fail_at: u64::MAX,
        cancel: Arc::new(AtomicBool::new(false)),
    });
    let source = Source {
        size: size_of::<Source>() as u32,
        flags: 0,
        context: (&mut *s as *mut FileSource).cast(),
        read_at: Some(source_read),
        length,
    };
    (Decoder::new(source, s.cancel.clone(), kind).unwrap(), s)
}
fn read(d: &mut Decoder) -> (u32, Vec<f32>, u64) {
    let mut out = vec![0f32; 512];
    let mut spec = Spec::default();
    let mut pcm = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F32,
        data: out.as_mut_ptr().cast(),
        capacity_bytes: (out.len() * 4) as u64,
        frames: 0,
        representation: 0,
        start_frame: 0,
    };
    let status = unsafe { d.read(&mut pcm, &mut spec) }.unwrap();
    assert!(matches!(status, OK | EOF));
    assert_eq!(spec.channels, 2);
    out.truncate(pcm.frames as usize * 2);
    (status, out, pcm.start_frame)
}
#[test]
fn native_long_progress_slices_exact_windows_eof_and_indexed_controls() {
    for (name, file, kind, rate) in [
        ("flac", "flac.flac", FLAC, 44100u64),
        ("flac96", "flac96.flac", FLAC, 96000),
        ("aac", "aac.m4a", MP4, 44100),
        ("adts", "adts.aac", ADTS, 44100),
        ("opus", "opus.opus", OGG, 48000),
        ("alac", "alac.m4a", MP4, 8000),
        ("wavpack", "wavpack.wv", WAVPACK, 8000),
    ] {
        let (mut d, s) = open(file, kind);
        let targets = [
            0,
            1999999,
            2000000,
            2000001,
            rate * 300,
            rate * 600,
            rate * 1800,
        ];
        let mut refs: BTreeMap<u64, Vec<f32>> =
            targets.into_iter().map(|t| (t, Vec::new())).collect();
        let mut tail = Vec::new();
        loop {
            let (status, v, start) = read(&mut d);
            for (&t, w) in &mut refs {
                let a = start.max(t);
                let b = (start + v.len() as u64 / 2).min(t + 256);
                if a < b {
                    w.extend_from_slice(&v[(a - start) as usize * 2..(b - start) as usize * 2]);
                }
            }
            if !v.is_empty() {
                tail = v[v.len() - 2..].to_vec();
            }
            if status == EOF {
                break;
            }
        }
        let total = d.position;
        assert!(total > rate * 1800);
        for &t in &targets {
            let oracle_root = if name == "opus" {
                root().join("opus-libopus-oracle")
            } else {
                root()
            };
            let raw = std::fs::read(oracle_root.join(format!("{name}-{t}.f32"))).unwrap();
            let oracle: Vec<f32> = raw
                .chunks_exact(4)
                .map(|x| f32::from_le_bytes(x.try_into().unwrap()))
                .collect();
            assert_eq!(oracle.len(), 512);
            let error = refs[&t]
                .iter()
                .zip(&oracle)
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            assert!(error <= 1e-4, "{name} independent sequential error {error}");
        }
        for t in targets
            .into_iter()
            .chain([total, total - 1, 0, rate * 1800])
        {
            let clock = Instant::now();
            let bytes = s.bytes;
            let calls = s.calls;
            let revision = d.info.segment_revision;
            assert_eq!(d.seek(t).unwrap(), OK, "{name} {t}");
            assert_eq!(d.info.segment_revision, revision + 1);
            assert_eq!(d.position, t);
            let elapsed = clock.elapsed();
            let mut samples = Vec::new();
            while samples.len() < 512 {
                let (status, v, start) = read(&mut d);
                assert_eq!(start, t + samples.len() as u64 / 2);
                samples.extend(v);
                if status == EOF {
                    break;
                }
            }
            samples.truncate(512);
            if let Some(reference) = refs.get(&t) {
                assert_eq!(&samples, reference, "{name} exact seek/sequential {t}");
            }
            if t == total {
                assert!(samples.is_empty());
            }
            if t == total - 1 {
                assert_eq!(samples, tail);
            }
            if name.starts_with("flac") && t > 0 {
                assert_eq!(d.integrity_status(), INTEGRITY_INCOMPLETE);
            }
            println!(
                "native-late {name} frame={t} seconds={:.6} bytes={} requests={}",
                elapsed.as_secs_f64(),
                s.bytes - bytes,
                s.calls - calls
            );
        }
        drop(d);
        drop(s);
    }
}
#[test]
fn native_late_cancel_and_source_failure_preserve_error_priority() {
    for changed in [false, true] {
        let (mut d, mut s) = open("flac.flac", FLAC);
        let _ = read(&mut d);
        let revision = d.info.segment_revision;
        if changed {
            s.fail_at = s.calls + 40;
        } else {
            s.cancel_at = s.calls + 40;
        }
        let clock = Instant::now();
        let fault = d.seek(44100 * 1800).unwrap_err();
        assert_eq!(fault.status, if changed { IO } else { CANCELED });
        if changed {
            assert_eq!(fault.cause, 1234);
        }
        assert_eq!(d.info.segment_revision, revision);
        println!(
            "native-failure changed={changed} seconds={:.6}",
            clock.elapsed().as_secs_f64()
        );
        drop(d);
        drop(s);
    }
}

#[test]
fn native_final_commit_cancel_is_sticky_at_abi_and_exposes_no_pcm() {
    let (d, s) = open("flac.flac", FLAC);
    let source = d.io.source;
    drop(d);
    let mut id = 0;
    assert_eq!(unsafe { crate::open(&source, FLAC, &mut id) }, OK);
    let mut out = [f32::NAN; 512];
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        ..Spec::default()
    };
    let mut pcm = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F32,
        data: out.as_mut_ptr().cast(),
        capacity_bytes: 2048,
        frames: 0,
        representation: 0,
        start_frame: 0,
    };
    assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, OK);
    CANCEL_SEEK_COMMIT.set(true);
    assert_eq!(unsafe { crate::seek(id, 0) }, CANCELED);
    out.fill(f32::NAN);
    let calls = s.calls;
    assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, CANCELED);
    assert!(out.iter().all(|x| x.is_nan()));
    assert_eq!(s.calls, calls);
    assert_eq!(unsafe { crate::seek(id, 0) }, CANCELED);
    assert_eq!(unsafe { crate::close(id) }, OK);
    drop(s);
}
