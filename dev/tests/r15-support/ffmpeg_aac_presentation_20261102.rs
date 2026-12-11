// GPL-3.0-only. Real AAC packets; independent FAAD coded PCM and arithmetic edits.
use super::*;
use std::{collections::BTreeSet, path::PathBuf};
struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    fail_at: usize,
    cancel_at: usize,
    cancel: Arc<AtomicBool>,
}
unsafe extern "C" fn source_read(
    context: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *context.cast::<Memory>() };
    m.calls += 1;
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if m.calls == m.fail_at {
        unsafe {
            *cause = 1117;
        }
        return IO;
    }
    if m.calls == m.cancel_at {
        m.cancel.store(true, Ordering::Release);
        return CANCELED;
    }
    let at = at as usize;
    if at >= m.bytes.len() {
        return EOF;
    }
    let n = (m.bytes.len() - at).min(cap as usize);
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at), out, n);
        *actual = n as u32;
    }
    OK
}
impl Memory {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            calls: 0,
            fail_at: usize::MAX,
            cancel_at: usize::MAX,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(source_read),
            length: self.bytes.len() as u64,
        }
    }
    fn open(&mut self) -> Decoder {
        Decoder::new(self.source(), self.cancel.clone(), MP4).unwrap()
    }
}
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_AAC_PRESENTATION").unwrap())
}
fn suffix(
    d: &mut Decoder,
    expected: &[f32],
    prefix: u64,
    target: u64,
    repr: u32,
    oracle_origin: u64,
) {
    let ch = d.spec.channels as usize;
    let mut cursor = target;
    loop {
        let mut out = vec![0x5a_u64; 257 * ch];
        let mut p = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: repr,
            data: out.as_mut_ptr().cast(),
            capacity_bytes: (257 * ch * if repr == F64 { 8 } else { 4 }) as u64,
            frames: 0xfeed,
            representation: 0xbeef,
            start_frame: u64::MAX,
        };
        let mut spec = Spec::default();
        let status = unsafe { d.read(&mut p, &mut spec) }
            .unwrap_or_else(|e| panic!("target{target} cursor{cursor} prefix{prefix}: {e:?}"));
        assert_eq!(p.start_frame, cursor);
        assert_eq!(spec.sample_rate, d.spec.sample_rate);
        assert_eq!(spec.channels, d.spec.channels);
        assert_eq!(spec.speaker_mask, d.spec.speaker_mask);
        assert_eq!(spec.representation, F32);
        assert_eq!(spec.valid_bits, 32);
        if status == EOF {
            assert_eq!(p.frames, 0);
            break;
        }
        assert_eq!(status, OK);
        assert!(p.frames > 0);
        if cursor < prefix {
            assert!(cursor + u64::from(p.frames) <= prefix);
        }
        for i in 0..p.frames as usize * ch {
            let actual = unsafe {
                if repr == F64 {
                    ptr::read_unaligned(out.as_ptr().cast::<u8>().add(i * 8).cast::<f64>())
                } else {
                    f64::from(ptr::read_unaligned(
                        out.as_ptr().cast::<u8>().add(i * 4).cast::<f32>(),
                    ))
                }
            };
            let want = f64::from(expected[(cursor - oracle_origin) as usize * ch + i]);
            assert!(
                actual.is_finite() && (actual - want).abs() <= 4e-5,
                "frame{} channel{} actual{actual} expected{want}",
                cursor + i as u64 / ch as u64,
                i % ch
            );
            if cursor + i as u64 / (ch as u64) < prefix {
                assert_eq!(actual.to_bits(), 0);
            }
        }
        cursor += u64::from(p.frames);
    }
    assert_eq!((cursor - oracle_origin) as usize * ch, expected.len());
    assert_eq!(d.position, cursor);
    assert_eq!(
        d.info.flags & (TOTAL_KNOWN | TRIM_KNOWN),
        TOTAL_KNOWN | TRIM_KNOWN
    );
}
#[test]
fn d13_real_integral_aac_silence_media_precision_count_seek_eof() {
    let root = root();
    let mut constructors = 0;
    let mut legs = 0;
    for line in std::fs::read_to_string(root.join("cases.tsv"))
        .unwrap()
        .lines()
    {
        let columns: Vec<_> = line.split('\t').collect();
        let number = |i: usize| columns[i].parse::<u64>().unwrap();
        let ch = number(2) as usize;
        let rate = number(3) as u32;
        let prefix = number(4);
        let total = number(7);
        let encoded = std::fs::read(root.join(columns[0])).unwrap();
        let expected: Vec<f32> = std::fs::read(root.join(columns[1]))
            .unwrap()
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let targets: BTreeSet<_> = [
            0,
            1,
            prefix.saturating_sub(1),
            prefix,
            prefix + 1,
            1023,
            1024,
            total - 1,
            total,
        ]
        .into_iter()
        .filter(|&p| p <= total)
        .collect();
        for repr in [F32, F64] {
            for target in targets.iter().copied() {
                let mut m = Memory::new(encoded.clone());
                let mut d = m.open();
                constructors += 1;
                assert_eq!(
                    (d.spec.channels, d.spec.sample_rate, d.spec.speaker_mask),
                    (ch as u32, rate, if ch == 1 { 4 } else { 3 })
                );
                assert_eq!(d.info.total_frames, total);
                assert_eq!(d.seek(target).unwrap(), OK, "{} target{target}", columns[0]);
                assert_eq!(d.info.segment_revision, 2);
                suffix(&mut d, &expected, prefix, target, repr, 0);
                legs += 1;
            }
        }
        println!("D13_ACTUAL {} full/suffix EOF pass", columns[0]);
    }
    println!(
        "D13_REAL fresh_source_owners={constructors} native_initializations={} F32_F64_suffix_EOF_legs={legs} independent_FAAD_tolerance_unchanged=0.00004",
        constructors * 2
    );
}

#[test]
fn d13_huge_silence_seek_is_arithmetic_without_pcm_history_or_source_renewal() {
    let prefix = 1_000_000_003u64;
    let encoded = std::fs::read(root().join("large-prefix-c2-r48000.m4a")).unwrap();
    let original: Vec<f32> = std::fs::read(root().join("c2-r48000-v0-z0-s0-t0-e0.expected.f32"))
        .unwrap()
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    for target in [prefix - 1, prefix, prefix + 1024, prefix + 10240] {
        for repr in [F32, F64] {
            let mut m = Memory::new(encoded.clone());
            let mut d = m.open();
            let initial_calls = m.calls;
            assert_eq!(d.seek(target).unwrap(), OK);
            if target <= prefix {
                assert_eq!((d.frame.samples(), d.offset), (0, 0));
                assert_eq!(
                    m.calls,
                    initial_calls * 2,
                    "synthetic positioning renewed source work"
                );
            }
            let mut expected = Vec::new();
            if target < prefix {
                expected.extend([0.0f32; 2]);
            }
            expected.extend_from_slice(&original[(target.saturating_sub(prefix) as usize) * 2..]);
            suffix(&mut d, &expected, prefix, target, repr, target);
        }
    }
    println!(
        "D13_HUGE_PREFIX exact_zero_frames=1000000003 independent_encoded_media_frames=10240 suffix_EOF_legs=8 no_prefix_PCM_history=true"
    );
}

fn native_open(m: &mut Memory) -> (u64, u32) {
    let source = m.source();
    let mut id = 0;
    assert_eq!(unsafe { crate::open(&source, MP4, &mut id) }, OK);
    let mut info = StreamInfo {
        size: size_of::<StreamInfo>() as u32,
        ..Default::default()
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    let status = unsafe { crate::stream_info(id, &mut info, &mut spec) };
    (id, status)
}
fn public_position(id: u64) -> (u64, u64) {
    let s = crate::get(id).unwrap();
    let state = s.state.lock().unwrap();
    let d = state.decoder.as_ref().unwrap();
    (d.position, d.info.segment_revision)
}
fn abi_read(id: u64) -> (u32, Pcm, Vec<u64>) {
    let mut out = vec![0xa5a5_a5a5_a5a5_a5a5u64; 512];
    let mut p = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F64,
        data: out.as_mut_ptr().cast(),
        capacity_bytes: 4096,
        frames: 77,
        representation: 99,
        start_frame: 88,
    };
    let mut spec = Spec {
        size: size_of::<Spec>() as u32,
        ..Default::default()
    };
    let status = unsafe { crate::read(id, &mut p, &mut spec) };
    if status != OK && status != EOF {
        assert_eq!(
            (
                spec.sample_rate,
                spec.channels,
                spec.representation,
                spec.valid_bits,
                spec.speaker_mask
            ),
            (0, 0, 0, 0, 0)
        );
    }
    (status, p, out)
}
fn assert_failed(id: u64, m: &Memory, status: u32, position: (u64, u64)) {
    let calls = m.calls;
    for _ in 0..2 {
        let (s, p, out) = abi_read(id);
        assert_eq!(s, status);
        assert_eq!((p.frames, p.representation, p.start_frame), (77, 99, 88));
        assert!(out.iter().all(|&x| x == 0xa5a5_a5a5_a5a5_a5a5));
        assert_eq!(unsafe { crate::seek(id, 0) }, status);
        assert_eq!(m.calls, calls);
        assert_eq!(public_position(id), position);
    }
}
#[test]
fn d13_native_failure_atomic_silence_media_seek_end_and_sticky_retirement() {
    let valid = std::fs::read(root().join("c2-r48000-v1-z1024-s1024-t1023-e1.m4a")).unwrap();
    for mode in 0..8 {
        let name = if mode == 0 {
            "media-invalid-second-packet.m4a"
        } else if mode == 7 {
            "media-declared-one-past-coded.m4a"
        } else {
            ""
        };
        let mut m = Memory::new(if name.is_empty() {
            valid.clone()
        } else {
            std::fs::read(root().join(name)).unwrap()
        });
        let (id, status) = native_open(&mut m);
        assert_eq!(
            status, OK,
            "mode{mode} failed before actual presentation boundary"
        );
        let calls = m.calls;
        let (status, p, out) = abi_read(id);
        assert_eq!(status, OK);
        assert_eq!((p.frames, p.start_frame), (256, 0));
        assert!(out.iter().all(|&x| x == 0));
        assert_eq!(m.calls, calls, "synthetic silence performed source reads");
        match mode {
            0 | 1 => {
                while public_position(id).0 < 1024 {
                    assert_eq!(abi_read(id).0, OK);
                }
                if mode == 1 {
                    assert_eq!(unsafe { crate::cancel(id) }, OK);
                }
                let expected = if mode == 0 { IO } else { CANCELED };
                loop {
                    let before = public_position(id);
                    let (status, p, out) = abi_read(id);
                    if mode == 0 && status == OK {
                        continue;
                    }
                    assert_eq!(status, expected, "mode{mode}");
                    assert_eq!((p.frames, p.representation, p.start_frame), (77, 99, 88));
                    assert!(out.iter().all(|&x| x == 0xa5a5_a5a5_a5a5_a5a5));
                    assert_failed(id, &m, expected, before);
                    break;
                }
            }
            2 | 3 | 4 | 6 => {
                let before = public_position(id);
                let target = if mode == 2 {
                    513
                } else if mode == 6 {
                    let s = crate::get(id).unwrap();
                    let state = s.state.lock().unwrap();
                    state.decoder.as_ref().unwrap().info.total_frames
                } else {
                    1025
                };
                if mode == 2 || mode == 3 {
                    m.fail_at = m.calls + 1;
                }
                if mode == 4 {
                    CANCEL_SEEK_COMMIT.set(true);
                }
                if mode == 6 {
                    CANCEL_AAC_END_COMMIT.set(true);
                }
                let expected = if mode == 2 || mode == 3 { IO } else { CANCELED };
                assert_eq!(unsafe { crate::seek(id, target) }, expected, "mode{mode}");
                assert_eq!(public_position(id), before);
                assert_failed(id, &m, expected, before);
            }
            5 => {
                let total = {
                    let s = crate::get(id).unwrap();
                    let state = s.state.lock().unwrap();
                    state.decoder.as_ref().unwrap().info.total_frames
                };
                while public_position(id).0 < total {
                    assert_eq!(abi_read(id).0, OK);
                }
                let before = public_position(id);
                CANCEL_AAC_END_COMMIT.set(true);
                let (status, p, out) = abi_read(id);
                assert_eq!(status, CANCELED);
                assert_eq!((p.frames, p.representation, p.start_frame), (77, 99, 88));
                assert!(out.iter().all(|&x| x == 0xa5a5_a5a5_a5a5_a5a5));
                assert_failed(id, &m, CANCELED, before);
            }
            _ => loop {
                let before = public_position(id);
                let (status, p, out) = abi_read(id);
                if status == OK {
                    continue;
                }
                assert_eq!(status, INVALID);
                assert_eq!((p.frames, p.representation, p.start_frame), (77, 99, 88));
                assert!(out.iter().all(|&x| x == 0xa5a5_a5a5_a5a5_a5a5));
                assert_failed(id, &m, INVALID, before);
                break;
            },
        }
        {
            let s = crate::get(id).unwrap();
            let state = s.state.lock().unwrap();
            let error = state.error.as_ref().unwrap();
            if mode == 0 {
                assert!(error.native < 0);
                assert_eq!(error.cause, 0);
            }
            if mode == 2 || mode == 3 {
                assert_eq!((error.native, error.cause), (0, 1117));
            }
            println!(
                "D13_TYPED_FAILURE mode{mode} status={} native={} source_cause={}",
                error.status, error.native, error.cause
            );
        }
        assert_eq!(unsafe { crate::close(id) }, OK);
        assert_eq!(unsafe { crate::close(id) }, INVALID);
        println!(
            "D13_ATOMIC mode{mode} unchanged_failed_bytes_frames_cursor_revision=true sticky_no_after_failure_callbacks=true original_close=true"
        );
    }
    println!(
        "D13_CONTROL_LAYOUT Decoder={} AacOption={} Track_Edit={:?} no_duration_scaled_allocation=true",
        size_of::<Decoder>(),
        size_of::<Option<crate::mp4_presentation::Aac>>(),
        crate::admission::presentation_control_layout()
    );
}
#[test]
fn d13_legal_fractional_and_zero_media_native_observation() {
    let mut m = Memory::new(std::fs::read(root().join("legal-fractional-prefix.m4a")).unwrap());
    let (id, status) = native_open(&mut m);
    assert_eq!(status, UNSUPPORTED);
    assert_eq!(unsafe { crate::close(id) }, OK);
    let mut m = Memory::new(std::fs::read(root().join("zero-media-interval.m4a")).unwrap());
    let (id, status) = native_open(&mut m);
    assert_eq!(status, OK);
    let mut ended = false;
    for _ in 0..16 {
        let (status, p, _) = abi_read(id);
        if status != OK {
            assert_eq!(status, EOF);
            assert_eq!(public_position(id), (1024, 1));
            assert_eq!(p.frames, 0);
            ended = true;
            println!(
                "D13_ZERO_MEDIA observed_native_status={status} cursor={:?} failed_frames={}",
                public_position(id),
                p.frames
            );
            break;
        }
    }
    assert!(ended);
    assert_eq!(unsafe { crate::close(id) }, OK);
}
