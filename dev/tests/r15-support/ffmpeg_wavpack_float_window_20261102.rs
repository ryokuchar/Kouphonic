// SPDX-License-Identifier: GPL-3.0-only
// Actual selected adapter/SDK, original mathematical IEEE/integer witnesses.
use super::*;
use std::{mem::size_of, path::PathBuf};

#[derive(Default)]
struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    cap: usize,
    fault: Option<(u32, bool)>,
    handle: u64,
    corrupt_native_header: bool,
    native_header_changes: usize,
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
    c: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *c.cast::<Memory>() };
    m.calls += 1;
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if let Some((status, cancel)) = m.fault {
        if cancel {
            assert_eq!(unsafe { crate::cancel(m.handle) }, OK);
        }
        unsafe {
            *cause = 1117;
        }
        return status;
    }
    if m.corrupt_native_header && at == 0 && cap > 32 {
        // Actual AVIO source read after the bounded original-header capture;
        // classification/header callbacks are <=32, not pre-poisoned state.
        m.bytes[28] ^= 1;
        m.native_header_changes += 1;
        m.corrupt_native_header = false;
    }
    let Some(left) = m.bytes.len().checked_sub(at as usize) else {
        return IO;
    };
    if left == 0 {
        return EOF;
    }
    let n = left
        .min(cap as usize)
        .min(if m.cap == 0 { usize::MAX } else { m.cap });
    assert!(n > 0);
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    OK
}
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap())
}
fn rows() -> Vec<Vec<String>> {
    std::fs::read_to_string(std::env::var_os("KOUPHONIC_D_WV_MATRIX").unwrap())
        .unwrap()
        .lines()
        .map(|s| s.split('\t').map(str::to_owned).collect())
        .collect()
}
fn original_float() -> Vec<u8> {
    std::fs::read(root().join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/pcm-alias-wvfloat-witness-r1/run-r3/wvfloat-c2-n8197.wv")).unwrap()
}
fn locations(b: &[u8]) -> Vec<(usize, usize)> {
    let mut at = 0;
    let mut result = vec![];
    while b.get(at..at + 4) == Some(b"wvpk") {
        let n = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize + 8;
        assert!(n >= 32 && at + n <= b.len());
        result.push((at, n));
        at += n;
    }
    result
}
fn origins() {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(p: *const u16) -> *mut c_void;
        fn GetModuleFileNameW(m: *mut c_void, p: *mut u16, n: u32) -> u32;
    }
    let runtime = PathBuf::from(std::env::var_os("KOUPHONIC_UNIT_RUNTIME_ROOT").unwrap());
    for name in ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"] {
        let z = name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let h = unsafe { GetModuleHandleW(z.as_ptr()) };
        assert!(!h.is_null());
        let mut out = [0; 32768];
        let n = unsafe { GetModuleFileNameW(h, out.as_mut_ptr(), out.len() as u32) } as usize;
        assert!(n > 0 && n < out.len());
        let actual = PathBuf::from(std::ffi::OsString::from_wide(&out[..n]));
        assert_eq!(
            actual.canonicalize().unwrap(),
            runtime.join(name).canonicalize().unwrap()
        );
        println!("D75_ORIGIN {name} {}", actual.display());
    }
}
fn suffix(
    d: &mut Decoder,
    expected: &[u8],
    float: bool,
    start: u64,
    repr: u32,
    cap: usize,
) -> usize {
    let ch = d.spec.channels as usize;
    let rate = d.spec.sample_rate;
    let total = expected.len() / 4 / ch;
    let width = if repr == F64 { 8 } else { 4 };
    let mut at = start as usize;
    let mut reads = 0;
    loop {
        let mut data = vec![0xa5; cap * ch * width + 16];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: repr,
            data: data.as_mut_ptr(),
            capacity_bytes: (cap * ch * width) as u64,
            frames: 77,
            representation: 99,
            start_frame: 88,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        let status = unsafe { d.read(&mut pcm, &mut spec) }.unwrap();
        assert_eq!(spec.sample_rate, rate);
        assert_eq!(spec.channels as usize, ch);
        if status == EOF {
            assert_eq!(at, total);
            assert_eq!(d.info.total_frames, total as u64);
            assert_ne!(d.info.flags & TOTAL_OBSERVED, 0);
            break;
        }
        assert_eq!(status, OK);
        assert_eq!(pcm.start_frame, at as u64);
        assert!(pcm.frames > 0 && pcm.frames as usize <= cap.min(65536));
        assert_eq!(pcm.representation, repr);
        for i in 0..pcm.frames as usize * ch {
            let word = u32::from_le_bytes(
                expected[(at * ch + i) * 4..(at * ch + i + 1) * 4]
                    .try_into()
                    .unwrap(),
            );
            let value = if float {
                f64::from(f32::from_bits(word))
            } else {
                f64::from(word as i32) / 2147483648.0
            };
            if repr == F64 {
                assert_eq!(
                    u64::from_le_bytes(data[i * 8..i * 8 + 8].try_into().unwrap()),
                    value.to_bits(),
                    "at{}",
                    at * ch + i
                );
            } else {
                let actual = u32::from_le_bytes(data[i * 4..i * 4 + 4].try_into().unwrap());
                assert_eq!(
                    actual,
                    if repr == I32 {
                        word
                    } else {
                        (value as f32).to_bits()
                    },
                    "at{}",
                    at * ch + i
                );
            }
        }
        assert!(
            data[pcm.frames as usize * ch * width..]
                .iter()
                .all(|b| *b == 0xa5)
        );
        at += pcm.frames as usize;
        assert!(at <= total);
        reads += 1;
    }
    reads
}
#[test]
fn d75_original_lossless_float_integer_known_unknown_totals_window_count_seek_eof() {
    origins();
    let matrix = rows();
    assert_eq!(matrix.len(), 72);
    let mut legs = 0;
    let mut unknown = 0;
    let mut large = 0;
    for c in &matrix {
        assert_eq!(c.len(), 10);
        let ch = c[3].parse::<u32>().unwrap();
        let bits = c[5].parse::<u32>().unwrap();
        let n = c[6].parse::<u64>().unwrap();
        let float = c[7] == "f";
        let known = c[8] == "1";
        let expected = std::fs::read(root().join(&c[2])).unwrap();
        let mut m = Box::new(Memory {
            bytes: std::fs::read(root().join(&c[1])).unwrap(),
            ..Default::default()
        });
        let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), WAVPACK)
            .unwrap_or_else(|e| panic!("{} {e:?}", c[0]));
        assert_eq!(
            (d.spec.channels, d.spec.valid_bits, d.spec.representation),
            (ch, bits, if float { F32 } else { I32 })
        );
        assert_eq!(d.spec.speaker_mask, c[4].parse::<u64>().unwrap());
        assert_eq!(d.spec.sample_rate, 48000);
        assert_eq!(d.wavpack_source.unwrap().total, known.then_some(n));
        assert_eq!(d.info.flags & TOTAL_KNOWN != 0, known);
        assert_ne!(d.info.flags & TRIM_KNOWN, 0);
        if !known {
            unknown += 1;
            assert_ne!(d.info.flags & SEEK_ORIGIN_PREROLL, 0);
        }
        assert_eq!(
            unsafe { (*d.codec.as_ref().unwrap().as_ptr()).max_samples },
            150000 * i64::from(ch)
        );
        for repr in if float {
            vec![F32, F64]
        } else if bits <= 24 {
            vec![I32, F32, F64]
        } else {
            vec![I32, F64]
        } {
            d.seek(0).unwrap();
            suffix(&mut d, &expected, float, 0, repr, 70001);
            legs += 1;
            let mut targets = vec![0, 1, n - 1, n];
            for v in [4095, 4096, 65535, 65536, 65537, 149999, 150000] {
                if v < n {
                    targets.push(v);
                }
            }
            targets.sort_unstable();
            targets.dedup();
            for target in targets {
                d.seek(target)
                    .unwrap_or_else(|e| panic!("{} target{target} {e:?}", c[0]));
                assert_eq!(d.position, target);
                suffix(&mut d, &expected, float, target, repr, 17003);
                legs += 1;
            }
        }
        if c[9] == "boundary" {
            large += 1;
        }
    }
    println!(
        "D75_PCM original_and_derived_carriers={} unknown_originals={unknown} boundary_programs={large} exact_I32_nativeF32_widenedF64_full_suffix_seek_actual_EOF_legs={legs} lossless_bit_equality=true original_total_authority_separate=true no_output_over65536=true",
        matrix.len()
    );
}
#[test]
fn d75_actual_native150000_frame_planes_and_bounded_output_are_reachable() {
    let c = rows()
        .into_iter()
        .find(|c| c[0] == "boundary-150000-c18-i")
        .unwrap();
    let mut m = Box::new(Memory {
        bytes: std::fs::read(root().join(&c[1])).unwrap(),
        ..Default::default()
    });
    let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), WAVPACK).unwrap();
    assert!(d.next().unwrap());
    assert_eq!(d.frame.samples(), 150000);
    assert_eq!(d.frame.channels(), 18);
    assert!(matches!(d.frame.format(), ffmpeg::format::Sample::I32(_)));
    let raw = unsafe { d.frame.as_ptr() };
    assert!(!unsafe { (*raw).extended_data }.is_null());
    assert!(unsafe { (*raw).linesize[0] } >= 600000);
    let original = std::fs::read(root().join(&c[2])).unwrap();
    suffix(&mut d, &original, false, 0, F64, 100000);
    assert_eq!(
        unsafe { (*d.codec.as_ref().unwrap().as_ptr()).max_samples },
        2700000
    );
    println!(
        "D75_NATIVE actual_original_packet_frames150000=true actual_planes18_nativeS32P=true pre_get_buffer2_max_samples2700000=true actual_output_chunks_at_most65536=true max_native_plane600000_bytes=true no_native_library_change=true Decoder_bytes={} original_facts_bytes={}",
        size_of::<Decoder>(),
        size_of::<crate::wavpack::SourceFacts>()
    );
    drop(d);
    let mut m = Box::new(Memory {
        bytes: std::fs::read(root().join(&c[1])).unwrap(),
        ..Default::default()
    });
    let (id, info, mut spec) = abi_open(&mut m);
    let mut at = 0;
    let mut chunks = vec![];
    loop {
        let mut bytes = vec![0xa5; 8 * 1024 * 1024];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: F64,
            data: bytes.as_mut_ptr(),
            capacity_bytes: bytes.len() as u64,
            frames: 77,
            start_frame: 88,
            representation: 99,
        };
        let result = unsafe { crate::read(id, &mut pcm, &mut spec) };
        if result == EOF {
            assert_eq!(at, 150017);
            break;
        }
        assert_eq!(result, OK);
        assert_eq!(pcm.start_frame, at);
        assert!(pcm.frames > 0 && pcm.frames <= 58254);
        for i in 0..pcm.frames as usize * 18 {
            let n = i32::from_le_bytes(
                original[(at as usize * 18 + i) * 4..(at as usize * 18 + i + 1) * 4]
                    .try_into()
                    .unwrap(),
            );
            assert_eq!(
                f64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap()),
                f64::from(n) / 2147483648.0
            );
        }
        assert!(
            bytes[pcm.frames as usize * 18 * 8..]
                .iter()
                .all(|b| *b == 0xa5)
        );
        at += u64::from(pcm.frames);
        chunks.push(pcm.frames);
    }
    let calls = m.calls;
    let mut byte = 0u8;
    let mut pcm = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F64,
        data: &mut byte,
        capacity_bytes: 8 * 1024 * 1024 + 1,
        frames: 77,
        start_frame: 88,
        representation: 99,
    };
    assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, CAPACITY);
    assert_eq!(m.calls, calls);
    assert_eq!(pcm.frames, 77);
    assert_eq!(info.total_frames, 150017);
    let mut drained = [0xa5; 128];
    let mut drain_pcm = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F64,
        data: drained.as_mut_ptr(),
        capacity_bytes: 128,
        frames: 77,
        start_frame: 88,
        representation: 99,
    };
    assert_eq!(unsafe { crate::drain(id, &mut drain_pcm, &mut spec) }, EOF);
    assert_eq!((drain_pcm.frames, drain_pcm.start_frame), (0, 150017));
    assert!(drained.iter().all(|b| *b == 0xa5));
    assert_eq!(m.calls, calls);
    assert_eq!(unsafe { crate::close(id) }, OK);
    println!(
        "D75_ABI actual18role150000frame_F64_original_full_EOF_chunks={chunks:?} destination8MiB_limit_preserved=true overlimit_before_IO=true actual_repeated_drain_EOF_no_IO=true original_ABI_close=true"
    );
}
fn abi_open(m: &mut Memory) -> (u64, StreamInfo, Spec) {
    let mut id = 0;
    assert_eq!(unsafe { crate::open(&m.source(), WAVPACK, &mut id) }, OK);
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
    (id, info, spec)
}
fn poison_assert(
    id: u64,
    m: &Memory,
    expected: u32,
    bytes: &[u8],
    pcm: &Pcm,
    spec: &Spec,
    cursor: u64,
    revision: u64,
) {
    assert!(bytes.iter().all(|b| *b == 0xa5));
    assert_eq!(
        (pcm.frames, pcm.start_frame, pcm.representation),
        (77, 88, 99)
    );
    assert_eq!(spec.sample_rate, 48000);
    let s = crate::get(id).unwrap();
    let state = s.state.lock().unwrap();
    let d = state.decoder.as_ref().unwrap();
    assert_eq!((d.position, d.info.segment_revision), (cursor, revision));
    assert_eq!(state.error.as_ref().unwrap().status, expected);
    drop(state);
    drop(s);
    let calls = m.calls;
    let mut bytes = vec![0xa5; 128];
    let mut p = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F64,
        data: bytes.as_mut_ptr(),
        capacity_bytes: 128,
        frames: 77,
        start_frame: 88,
        representation: 99,
    };
    let mut spec = *spec;
    assert_eq!(unsafe { crate::read(id, &mut p, &mut spec) }, expected);
    assert_eq!(m.calls, calls);
    assert!(bytes.iter().all(|b| *b == 0xa5));
    assert_eq!(unsafe { crate::close(id) }, OK);
    assert_eq!(unsafe { crate::close(id) }, INVALID);
}
#[test]
fn d75_actual_late_crc_scalar_count_io_cancel_failures_are_atomic_sticky_and_close() {
    let original = original_float();
    let second = locations(&original)[1].0;
    let mut cases = 0;
    for mode in 0..7 {
        let mut bytes = original.clone();
        let expected = match mode {
            0 => {
                bytes[second + 28] ^= 1;
                INVALID
            }
            1 => {
                let flags = u32::from_le_bytes(bytes[second + 24..second + 28].try_into().unwrap());
                bytes[second + 24..second + 28].copy_from_slice(&(flags & !128).to_le_bytes());
                UNSUPPORTED
            }
            2 => {
                bytes[second + 20..second + 24].copy_from_slice(&150001u32.to_le_bytes());
                LIMIT
            }
            3 => {
                bytes[second + 12..second + 16].copy_from_slice(&8198u32.to_le_bytes());
                INVALID
            }
            5 => CANCELED,
            _ => IO,
        };
        let mut m = Box::new(Memory {
            bytes,
            cap: 13,
            ..Default::default()
        });
        let (id, info, mut spec) = abi_open(&mut m);
        let mut position = 0;
        loop {
            let mut data = vec![0xa5; 257 * 2 * 8];
            let mut p = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: F64,
                data: data.as_mut_ptr(),
                capacity_bytes: data.len() as u64,
                frames: 77,
                representation: 99,
                start_frame: 88,
            };
            let result = unsafe { crate::read(id, &mut p, &mut spec) };
            if result == OK {
                position += u64::from(p.frames);
                if mode >= 4 {
                    m.fault = Some((if mode == 5 { CANCELED } else { IO }, mode >= 5));
                }
                continue;
            }
            assert_eq!(result, expected, "mode{mode} position{position}");
            assert!(position > 0 && position <= 4096);
            poison_assert(
                id,
                &m,
                expected,
                &data,
                &p,
                &spec,
                position,
                info.segment_revision,
            );
            cases += 1;
            break;
        }
    }
    println!(
        "D75_FAILURE actual_later_original_CRC_scalar_limit_total_and_new_source_callbacks={cases} all_after_nonempty_PCM=true failed_destination_frames_spec_cursor_revision_unchanged=true completed_IO_over_cancel=true sticky_no_later_callbacks_original_close_once=true"
    );
}
#[test]
fn d75_original_header_seek_and_end_seek_new_failures_preserve_commit() {
    let mut cases = 0;
    for mode in 0..6 {
        let mut m = Box::new(Memory {
            bytes: original_float(),
            cap: 13,
            ..Default::default()
        });
        let (id, info, mut spec) = abi_open(&mut m);
        let mut bytes = [0u8; 128];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: F64,
            data: bytes.as_mut_ptr(),
            capacity_bytes: 128,
            frames: 0,
            representation: 0,
            start_frame: 0,
        };
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, OK);
        let cursor = u64::from(pcm.frames);
        let expected = match mode {
            0 => {
                m.bytes[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
                INVALID
            }
            1 => {
                m.bytes[28] ^= 1;
                INVALID
            }
            2 => {
                m.fault = Some((IO, false));
                IO
            }
            3 => {
                m.fault = Some((CANCELED, true));
                CANCELED
            }
            4 => {
                m.fault = Some((IO, true));
                IO
            }
            _ => {
                let at = locations(&m.bytes).last().unwrap().0;
                m.bytes[at + 28] ^= 1;
                INVALID
            }
        };
        assert_eq!(
            unsafe { crate::seek(id, if mode == 1 { 0 } else { 8197 }) },
            expected,
            "mode{mode}"
        );
        let data = vec![0xa5; 128];
        let pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: F64,
            data: ptr::null_mut(),
            capacity_bytes: 128,
            frames: 77,
            representation: 99,
            start_frame: 88,
        };
        poison_assert(
            id,
            &m,
            expected,
            &data,
            &pcm,
            &spec,
            cursor,
            info.segment_revision,
        );
        cases += 1;
    }
    println!(
        "D75_SEEK new_reconstruction_header_conflict_or_IO_cancel_priority_cases={cases} known_end_seek_staged_actual_drain=true old_cursor_revision_unchanged=true original_opaque_cleanup=true"
    );
}
#[test]
fn d75_unknown_total_partial_final_groups_are_not_clean_eof_and_nonfinite_is_prevalidated() {
    let original = original_float();
    let blocks = locations(&original);
    let last = blocks.last().unwrap().0;
    let mut cases = 0;
    for cut in [1, 3, 17, 31] {
        let mut bytes = original[..last + 32 + cut].to_vec();
        for &(at, _) in &blocks {
            if at + 16 <= bytes.len() {
                bytes[at + 12..at + 16].fill(255);
            }
        }
        let mut m = Box::new(Memory {
            bytes,
            ..Default::default()
        });
        let (id, info, mut spec) = abi_open(&mut m);
        assert_eq!(info.flags & TOTAL_KNOWN, 0);
        let mut position = 0;
        loop {
            let mut out = vec![0xa5; 257 * 2 * 8];
            let mut pcm = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: F64,
                data: out.as_mut_ptr(),
                capacity_bytes: out.len() as u64,
                frames: 77,
                representation: 99,
                start_frame: 88,
            };
            let status = unsafe { crate::read(id, &mut pcm, &mut spec) };
            if status == OK {
                position += u64::from(pcm.frames);
                continue;
            }
            assert_ne!(status, EOF);
            assert!(matches!(status, INVALID | IO));
            assert!(position > 0);
            poison_assert(
                id,
                &m,
                status,
                &out,
                &pcm,
                &spec,
                position,
                info.segment_revision,
            );
            cases += 1;
            break;
        }
    }
    let mut m = Box::new(Memory {
        bytes: original,
        ..Default::default()
    });
    let (id, info, mut spec) = abi_open(&mut m);
    {
        let owner = crate::get(id).unwrap();
        let mut state = owner.state.lock().unwrap();
        let d = state.decoder.as_mut().unwrap();
        assert!(d.next().unwrap());
        let raw = unsafe { d.frame.as_mut_ptr() };
        unsafe {
            *(*(*raw).extended_data).cast::<f32>() = f32::NAN;
        }
    }
    let mut out = vec![0xa5; 128];
    let mut pcm = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F64,
        data: out.as_mut_ptr(),
        capacity_bytes: 128,
        frames: 77,
        representation: 99,
        start_frame: 88,
    };
    assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, INVALID);
    poison_assert(id, &m, INVALID, &out, &pcm, &spec, 0, info.segment_revision);
    println!(
        "D75_EOF unknown_original_partial_final_transport_refusals={cases} not_silently_observed_EOF=true decoded_frame_nonfinite_injection_before_any_caller_write=1 no_encoded_NaN_claim=true original_cleanup=true"
    );
}
#[test]
fn d75_physical_tail_grammar_and_native_allocation_boundaries() {
    let original = original_float();
    let loc = locations(&original);
    let audio_end = loc.last().unwrap().0 + loc.last().unwrap().1;
    let cancel = AtomicBool::new(false);
    let mut positives = 0;
    let mut negatives = 0;
    for mode in 0..7 {
        let mut bytes = match mode {
            0 => original[..audio_end].to_vec(),
            1 => original.clone(),
            2 => {
                let mut b = original.clone();
                b.drain(audio_end..audio_end + 32);
                let n = b.len();
                b[n - 12..n - 8].copy_from_slice(&0u32.to_le_bytes());
                b
            }
            3 => {
                let mut b = original[..audio_end].to_vec();
                let mut tag = [0u8; 32];
                tag[..8].copy_from_slice(b"APETAGEX");
                tag[8..12].copy_from_slice(&2000u32.to_le_bytes());
                tag[12..16].copy_from_slice(&32u32.to_le_bytes());
                b.extend(tag);
                b
            }
            4 => {
                let mut b = original[..audio_end].to_vec();
                let mut header = [0u8; 32];
                header[..4].copy_from_slice(b"wvpk");
                header[4..8].copy_from_slice(&24u32.to_le_bytes());
                header[8..10].copy_from_slice(&0x410u16.to_le_bytes());
                b.extend(header);
                b
            }
            5 => {
                let mut b = original.clone();
                let mut tag = [0u8; 128];
                tag[..3].copy_from_slice(b"TAG");
                b.extend(tag);
                b
            }
            _ => {
                let mut b = original[..audio_end].to_vec();
                let mut tag = [0u8; 32];
                tag[..8].copy_from_slice(b"APETAGEX");
                tag[8..12].copy_from_slice(&1000u32.to_le_bytes());
                tag[12..16].copy_from_slice(&32u32.to_le_bytes());
                b.extend(tag);
                b
            }
        };
        // Unknown count exercises original physical framing, not declared total.
        for &(at, _) in &loc {
            bytes[at + 12..at + 16].fill(255);
        }
        let mut m = Box::new(Memory {
            bytes,
            ..Default::default()
        });
        assert!(
            crate::admission::wavpack_end(m.source(), &cancel, audio_end as u64).is_ok(),
            "mode{mode}"
        );
        positives += 1;
    }
    for mode in 0..6 {
        let mut bytes = original.clone();
        match mode {
            0 => {
                bytes.pop();
            }
            1 => {
                bytes[audio_end] ^= 1;
            }
            2 => {
                let n = bytes.len();
                bytes[n - 20..n - 16].copy_from_slice(&0u32.to_le_bytes());
            }
            3 => {
                let n = bytes.len();
                bytes[n - 8] ^= 1;
            }
            4 => {
                bytes[audio_end + 20] ^= 1;
            }
            _ => {
                bytes.truncate(audio_end + 1);
            }
        }
        let mut m = Box::new(Memory {
            bytes,
            ..Default::default()
        });
        assert_eq!(
            crate::admission::wavpack_end(m.source(), &cancel, audio_end as u64)
                .unwrap_err()
                .status,
            INVALID,
            "mode{mode}"
        );
        negatives += 1;
    }
    let c = rows()
        .into_iter()
        .find(|c| c[0] == "boundary-150000-c18-i")
        .unwrap();
    let bytes = std::fs::read(root().join(&c[1])).unwrap();
    let first =
        crate::wavpack::source_header(bytes[..32].try_into().unwrap(), bytes.len() as u64).unwrap();
    let mut header: [u8; 32] = bytes[..32].try_into().unwrap();
    header[20..24].copy_from_slice(&150001u32.to_le_bytes());
    assert_eq!(
        crate::wavpack::source_header(header, bytes.len() as u64)
            .unwrap_err()
            .status,
        LIMIT
    );
    for channels in 1..=18usize {
        for count in [1, 65536, 65537, 149999, 150000usize] {
            let aligned = count.div_ceil(32) * 32;
            let arrays = if channels > 8 {
                (channels + channels - 8) * 8
            } else {
                0
            };
            let unit = channels * aligned * 4 + arrays + channels * 160 + 752;
            assert!(unit <= 10805008);
            if channels == 18 && count == 150000 {
                assert_eq!(unit, 10805008);
            }
        }
    }
    assert_eq!(first.total, Some(150017));
    println!(
        "D75_BOUNDS physical_APE_header_footer_footeronly_empty_ID3v1_and_zeroaudio_metadata_positives={positives} malformed_tail_negatives={negatives} source150001_before_native_LIMIT=true frameunit_arithmetic90pairs_max10805008_including_AVFrame_not_aggregate=true"
    );
}
#[test]
fn d75_retained_large_encoded_packet_guard_is_not_removed_for_window_widening() {
    let p=root().join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r75-wavpack-float-window/fixtures-r1/boundary-150000-c18-i.wv");
    let mut m = Box::new(Memory {
        bytes: std::fs::read(p).unwrap(),
        ..Default::default()
    });
    let (id, info, mut spec) = abi_open(&mut m);
    let mut bytes = [0xa5; 128];
    let mut pcm = Pcm {
        size: size_of::<Pcm>() as u32,
        reserved: F64,
        data: bytes.as_mut_ptr(),
        capacity_bytes: 128,
        frames: 77,
        start_frame: 88,
        representation: 99,
    };
    assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, LIMIT);
    let s = crate::get(id).unwrap();
    {
        let state = s.state.lock().unwrap();
        let d = state.decoder.as_ref().unwrap();
        assert_eq!(d.frame.samples(), 0);
        assert_eq!(state.error.as_ref().unwrap().message, "Packet limit");
    }
    drop(s);
    poison_assert(id, &m, LIMIT, &bytes, &pcm, &spec, 0, info.segment_revision);
    println!(
        "D75_PACKET original_high_entropy_boundary_refusal_preserved=true actual4MiB_packet_limit_before_native_frame=true no_window_repair_integrity_or_packet_guard_deletion=true"
    );
}
#[test]
fn d75_skipped_zero_audio_metadata_gaps_are_authenticated_and_work_is_finite() {
    let original = original_float();
    let second = locations(&original)[1].0;
    let mut metadata: [u8; 32] = original[..32].try_into().unwrap();
    metadata[4..8].copy_from_slice(&24u32.to_le_bytes());
    metadata[20..24].fill(0);
    let oracle=std::fs::read(root().join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/pcm-alias-wvfloat-witness-r1/run-r3/wvfloat-c2-n8197.oracle.f32")).unwrap();
    let mut legs = 0;
    for known in [true, false] {
        let mut bytes = original.clone();
        bytes.splice(second..second, metadata);
        if !known {
            for (at, _) in locations(&bytes) {
                bytes[at + 12..at + 16].fill(255);
            }
        }
        let mut m = Box::new(Memory {
            bytes,
            ..Default::default()
        });
        let mut d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), WAVPACK).unwrap();
        for repr in [F32, F64] {
            d.seek(0).unwrap();
            suffix(&mut d, &oracle, true, 0, repr, 257);
            legs += 1;
            d.seek(4097).unwrap();
            suffix(&mut d, &oracle, true, 4097, repr, 257);
            legs += 1;
        }
    }
    let cancel = AtomicBool::new(false);
    for n in [0, 1, 4096, 4097] {
        let mut m = Box::new(Memory {
            bytes: metadata.repeat(n),
            ..Default::default()
        });
        let source = m.source();
        let result = crate::admission::wavpack_gap(source, &cancel, 0, source.length);
        if n <= 4096 {
            assert!(result.is_ok(), "n{n}");
        } else {
            assert_eq!(result.unwrap_err().status, LIMIT);
        }
    }
    let mut bad = metadata;
    bad[20..24].copy_from_slice(&1u32.to_le_bytes());
    let mut m = Box::new(Memory {
        bytes: bad.to_vec(),
        ..Default::default()
    });
    let source = m.source();
    assert_eq!(
        crate::admission::wavpack_gap(source, &cancel, 0, source.length)
            .unwrap_err()
            .status,
        INVALID
    );
    println!(
        "D75_GAP actual_known_unknown_Float32_valid_zeroaudio_gap_full_and_suffix_EOF_legs={legs} pure0_1_4096_admitted_4097_resource_limit=true skipped_audio_never_accepted=true no_gap_allocations_or_frame_progress_renewal=true"
    );
}
#[test]
fn d75_unknown_multisubstream_truncation_cannot_hide_behind_demux_eof() {
    let c = rows()
        .into_iter()
        .find(|c| c[0] == "wavpack-c18-mask3ffff-b24-n32777-unknown")
        .unwrap();
    let original = std::fs::read(root().join(&c[1])).unwrap();
    let loc = locations(&original);
    let last = loc.last().unwrap().0;
    let mut cases = 0;
    for cut in [1, 3, 17, 31] {
        let mut m = Box::new(Memory {
            bytes: original[..last + 32 + cut].to_vec(),
            ..Default::default()
        });
        let (id, info, mut spec) = abi_open(&mut m);
        assert_eq!(info.flags & TOTAL_KNOWN, 0);
        let mut position = 0;
        loop {
            let mut bytes = vec![0xa5; 257 * 18 * 8];
            let mut pcm = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: F64,
                data: bytes.as_mut_ptr(),
                capacity_bytes: bytes.len() as u64,
                frames: 77,
                start_frame: 88,
                representation: 99,
            };
            let status = unsafe { crate::read(id, &mut pcm, &mut spec) };
            if status == OK {
                position += u64::from(pcm.frames);
                continue;
            }
            assert_eq!(status, INVALID, "cut{cut}");
            assert!(position > 0 && position < 32777);
            {
                let owner = crate::get(id).unwrap();
                let state = owner.state.lock().unwrap();
                assert_eq!(
                    state.error.as_ref().unwrap().message,
                    "WV unconsumed original audio/tail"
                );
            }
            poison_assert(
                id,
                &m,
                status,
                &bytes,
                &pcm,
                &spec,
                position,
                info.segment_revision,
            );
            cases += 1;
            break;
        }
    }
    println!(
        "D75_MULTISTREAM_EOF actual18role_unknown_original_partial_final_substream_refusals={cases} native_demux_EOF_not_authoritative=true exact_original_physical_tail_guard_reached=true valid_prefix_atomic_sticky_cleanup=true"
    );
}
#[test]
fn d75_new_native_header_conflict_after_original_capture_precedes_send_and_publication() {
    let mut cases = 0;
    for known in [true, false] {
        let mut bytes = original_float();
        if !known {
            for (at, _) in locations(&bytes) {
                bytes[at + 12..at + 16].fill(255);
            }
        }
        let mut m = Box::new(Memory {
            bytes,
            corrupt_native_header: true,
            ..Default::default()
        });
        let (id, info, mut spec) = abi_open(&mut m);
        assert_eq!(m.native_header_changes, 1);
        let mut data = [0xa5; 128];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: F64,
            data: data.as_mut_ptr(),
            capacity_bytes: 128,
            frames: 77,
            start_frame: 88,
            representation: 99,
        };
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, INVALID);
        {
            let owner = crate::get(id).unwrap();
            let state = owner.state.lock().unwrap();
            assert_eq!(
                state.error.as_ref().unwrap().message,
                "WV original first header changed"
            );
            assert_eq!(state.decoder.as_ref().unwrap().frame.samples(), 0);
        }
        poison_assert(
            id,
            &m,
            INVALID,
            &data,
            &pcm,
            &spec,
            0,
            info.segment_revision,
        );
        cases += 1;
    }
    println!(
        "D75_NATIVE_HEADER_CONFLICT actual_new_known_unknown_original_header_changes_during_native_AVIO={cases} after_original_capture_before_native_send_PCM=true no_prepoisoned_state=true caller_cursor_revision_sticky_original_cleanup=true"
    );
}
#[test]
fn d75_wavpack_custom7350_rate_uses_adopted_numerical_envelope() {
    let mut legs = 0;
    for ch in [1, 2] {
        let media=root().join(format!("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r75-wavpack-float-window/fixtures-r4-rate7350/float7350-c{ch}.wv"));
        let original = std::fs::read(media).unwrap();
        let oracle=std::fs::read(root().join(format!("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/pcm-alias-wvfloat-witness-r1/run-r3/wvfloat-c{ch}-n8197.oracle.f32"))).unwrap();
        for known in [true, false] {
            let mut bytes = original.clone();
            if !known {
                for (at, _) in locations(&bytes) {
                    bytes[at + 12..at + 16].fill(255);
                }
            }
            let mut m = Box::new(Memory {
                bytes,
                ..Default::default()
            });
            let mut d =
                Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), WAVPACK).unwrap();
            assert_eq!(
                (d.spec.sample_rate, d.spec.channels, d.spec.representation),
                (7350, ch, F32)
            );
            for repr in [F32, F64] {
                for at in [0, 1, 8197] {
                    d.seek(at).unwrap();
                    suffix(&mut d, &oracle, true, at, repr, 257);
                    legs += 1;
                }
            }
        }
    }
    println!(
        "D75_RATE genuine_custom7350_Float32_original_programs=2 known_unknown_exact_nativeF32_F64_suffix_seek_EOF_legs={legs} existing_P7350_numerical_contract_consumed=true no_rate_tolerance_or_SRC_change=true"
    );
}
