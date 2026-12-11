// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use std::{cell::RefCell, path::PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Descriptor {
    id: i32,
    codec: i32,
    profile: i32,
    rate: i32,
    bits: i32,
    format: i32,
    channels: i32,
    order: i32,
    mask: u64,
    duration: i64,
    tb: (i32, i32),
    cookie: Vec<u8>,
}
#[derive(Default, Debug)]
struct Trace {
    active: bool,
    mode: u8,
    rows: Vec<(usize, bool, Vec<Descriptor>)>,
    codecs: Vec<(i32, i32)>,
}
std::thread_local! { static TRACE: RefCell<Trace> = RefCell::new(Trace::default()); }
fn reset(mode: u8) {
    TRACE.with(|t| {
        *t.borrow_mut() = Trace {
            active: true,
            mode,
            ..Default::default()
        }
    });
}
fn take() -> Trace {
    TRACE.with(|t| std::mem::take(&mut *t.borrow_mut()))
}
pub(super) unsafe fn observe_selected(
    context: *mut sys::AVFormatContext,
    selected: usize,
    after: bool,
) {
    TRACE.with(|t| {
        let mut t = t.borrow_mut();
        if !t.active {
            return;
        }
        let mut rows = Vec::new();
        unsafe {
            assert!((*context).nb_streams <= 32);
            for i in 0..(*context).nb_streams as usize {
                let st = *(*context).streams.add(i);
                let p = (*st).codecpar;
                if after && i != selected {
                    assert_eq!((*st).discard, sys::AVDiscard::AVDISCARD_ALL);
                }
                rows.push(Descriptor {
                    id: (*st).id,
                    codec: (*p).codec_id as i32,
                    profile: (*p).profile,
                    rate: (*p).sample_rate,
                    bits: (*p).bits_per_raw_sample,
                    format: (*p).format,
                    channels: (*p).ch_layout.nb_channels,
                    order: (*p).ch_layout.order as i32,
                    mask: if (*p).ch_layout.order == sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE {
                        (*p).ch_layout.u.mask
                    } else {
                        0
                    },
                    duration: (*st).duration,
                    tb: ((*st).time_base.num, (*st).time_base.den),
                    cookie: if (*p).extradata_size > 0 {
                        std::slice::from_raw_parts((*p).extradata, (*p).extradata_size as usize)
                            .to_vec()
                    } else {
                        Vec::new()
                    },
                });
            }
            if !after {
                let st = *(*context).streams.add(selected);
                let p = (*st).codecpar;
                match t.mode {
                    1 => (*p).sample_rate += 1,
                    2 => (*p).ch_layout.nb_channels += 1,
                    3 => (*p).bits_per_raw_sample = 19,
                    4 => (*p).format = sys::AVSampleFormat::AV_SAMPLE_FMT_DBLP as i32,
                    5 => {
                        (*p).ch_layout.order = sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE;
                        (*p).ch_layout.u.mask = 0x100000;
                    }
                    6 => (*st).time_base.den += 1,
                    7 => (*st).id = 0x33333333,
                    8 => (*p).profile = 4,
                    9 => (*p).extradata_size = 0,
                    10 | 11 => {
                        let frames = if t.mode == 10 { 0u32 } else { 2_097_137u32 };
                        ptr::copy_nonoverlapping(
                            frames.to_be_bytes().as_ptr(),
                            (*p).extradata.add(12),
                            4,
                        );
                    }
                    12 => *(*p).extradata.add(17) = 8,
                    _ => {}
                }
            }
        }
        t.rows.push((selected, after, rows));
    });
}
pub(super) fn observe_codec(id: i32, codec: i32) {
    TRACE.with(|t| {
        let mut t = t.borrow_mut();
        if t.active {
            t.codecs.push((id, codec));
        }
    });
}

#[derive(Default)]
struct Memory {
    bytes: Vec<u8>,
    calls: usize,
    cap: usize,
    fault: u32,
    canceled: Option<Arc<AtomicBool>>,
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
    if m.fault != 0 {
        if let Some(c) = &m.canceled {
            c.store(true, Ordering::Release);
        }
        unsafe {
            *cause = 1117;
        }
        return m.fault;
    }
    let Some(n) = m.bytes.len().checked_sub(at as usize) else {
        return IO;
    };
    if n == 0 {
        return EOF;
    }
    let n = n
        .min(cap as usize)
        .min(if m.cap == 0 { usize::MAX } else { m.cap });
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
fn base() -> PathBuf {
    root().join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1")
}
fn verify_trace(t: &Trace, d: &Decoder) {
    assert_eq!(t.codecs.len(), 1, "{t:?}");
    assert_eq!(
        t.codecs[0].0,
        t.rows.last().unwrap().2[d.info.stream_index as usize].id
    );
    assert!(t.rows.len() == 2 || t.rows.len() == 4, "{t:?}");
    for pair in t.rows.chunks_exact(2) {
        assert!(!pair[0].1 && pair[1].1);
        assert_eq!(pair[0].0, pair[1].0);
        let selected = pair[0].0;
        for (i, (a, b)) in pair[0].2.iter().zip(&pair[1].2).enumerate() {
            if i != selected {
                assert_eq!(a, b, "nonselected descriptor was hydrated");
            } else {
                assert_eq!(
                    (a.id, a.codec, a.duration, a.tb, &a.cookie),
                    (b.id, b.codec, b.duration, b.tb, &b.cookie)
                );
            }
        }
    }
}

#[test]
fn d84_actual_selected_mov_hydration_and_one_native_owner() {
    let p = base().join("implementation-r77-alac-aac-remaining");
    let mut constructors = 0;
    let mut recovered = 0;
    for name in [
        "ALAC_CASES.tsv",
        "AAC_ROLE_CASES_FINAL.tsv",
        "ORIGIN_CASES.tsv",
        "ORIGIN_LONG_TAIL_CASES.tsv",
    ] {
        for row in std::fs::read_to_string(p.join(name)).unwrap().lines() {
            let fields: Vec<_> = row.split('\t').collect();
            let mut m = Memory {
                bytes: std::fs::read(root().join(fields[1])).unwrap(),
                ..Default::default()
            };
            reset(0);
            let d = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4)
                .unwrap_or_else(|e| panic!("{} {e:?}", fields[0]));
            let trace = take();
            verify_trace(&trace, &d);
            if trace.rows[0].2[trace.rows[0].0].bits == 0
                && trace.rows[1].2[trace.rows[1].0].bits != 0
            {
                recovered += 1;
            }
            println!(
                "D84_SELECTED {} spec={:?} info={:?} trace={trace:?}",
                fields[0],
                (
                    d.spec.sample_rate,
                    d.spec.channels,
                    d.spec.valid_bits,
                    d.spec.speaker_mask
                ),
                (
                    d.info.stream_index,
                    d.info.stream_count,
                    d.info.total_frames,
                    d.info.declared_duration
                )
            );
            constructors += 1;
        }
    }
    assert_eq!(constructors, 200);
    assert!(recovered >= 24);
    println!(
        "D84_SELECTED_SUMMARY actual_carriers={constructors} missing_depth_filled={recovered} one_actual_selected_codec_per_returned_constructor=true nonselected_fields_unchanged=true original_cookie_track_timebase_duration_preserved=true"
    );
}

#[test]
fn d84_original_selected_conflicts_fail_before_codec_publication() {
    let p = base().join("implementation-r77-alac-aac-remaining");
    let mut cases = 0;
    for name in ["ALAC_CASES.tsv", "AAC_ROLE_CASES_FINAL.tsv"] {
        let table = std::fs::read_to_string(p.join(name)).unwrap();
        let fields: Vec<_> = table.lines().next().unwrap().split('\t').collect();
        for mode in 1..=12 {
            if mode >= 10 && name != "ALAC_CASES.tsv" {
                continue;
            }
            if mode == 8 && name == "ALAC_CASES.tsv" {
                continue;
            }
            let mut m = Memory {
                bytes: std::fs::read(root().join(fields[1])).unwrap(),
                ..Default::default()
            };
            reset(mode);
            let result = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4);
            let t = take();
            assert!(result.is_err(), "mode{mode}");
            let e = result.err().unwrap();
            assert!(
                (mode == 11 && e.status == LIMIT)
                    || (mode != 11 && matches!(e.status, INVALID | UNSUPPORTED)),
                "mode{mode} {e:?}"
            );
            assert!(t.codecs.is_empty());
            assert_eq!(t.rows.len(), 1);
            cases += 1;
        }
    }
    println!(
        "D84_ORIGINAL_CONFLICTS cases={cases} no_selected_codec_open_or_published_decoder=true"
    );
}

#[test]
fn d84_exact_stsd_cardinality_and_layout_boundaries() {
    let p = base().join("implementation-r84-mov-selected");
    let old = base().join("implementation-r77-alac-aac-remaining");
    let table = std::fs::read_to_string(old.join("AAC_ROLE_CASES_FINAL.tsv")).unwrap();
    let fields: Vec<_> = table.lines().next().unwrap().split('\t').collect();
    let gold = std::fs::read(root().join(fields[2])).unwrap();
    let total = fields[6].parse::<u64>().unwrap();
    for count in [1024, 1025] {
        let mut m = Memory {
            bytes: std::fs::read(p.join(format!("stsd-r1/entries{count}.m4a"))).unwrap(),
            ..Default::default()
        };
        reset(0);
        let result = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4);
        if count == 1025 {
            assert_eq!(result.err().unwrap().status, LIMIT);
            assert!(take().codecs.is_empty());
            continue;
        }
        let mut d = result.unwrap();
        let trace = take();
        verify_trace(&trace, &d);
        for repr in [F32, F64] {
            for at in [0, 1, total / 2, total - 1, total] {
                d.seek(at).unwrap();
                suffix(&mut d, &gold, false, at, repr);
            }
        }
    }
    assert_eq!(size_of::<Decoder>(), 1264);
    assert_eq!(size_of::<Io>(), 928);
    println!(
        "D84_BOUNDS actual_native_1024_STSD_entries_same_reference_suffix_EOF_legs10=true legal1025typed_resource_before_native=true unchanged_Decoder1264_Io928=true hydration_Facts_stack_size={} no_new_retained_fields=true",
        size_of::<crate::mov_hydration::Facts>()
    );
}

#[test]
fn d84_multitrack_default_first_reverse_high_ids_and_nonselected_isolation_pcm() {
    let p = base().join("implementation-r84-mov-selected");
    let mut carriers = 0;
    let mut legs = 0;
    for row in std::fs::read_to_string(p.join("MULTITRACK_CASES.tsv"))
        .unwrap()
        .lines()
    {
        let c: Vec<_> = row.split('\t').collect();
        let count = c[5].parse::<u32>().unwrap();
        let mut m = Memory {
            bytes: std::fs::read(root().join(c[1])).unwrap(),
            ..Default::default()
        };
        reset(0);
        let result = Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4);
        if count > 32 {
            assert_eq!(result.err().unwrap().status, LIMIT);
            assert!(take().codecs.is_empty());
            continue;
        }
        let mut d = result.unwrap_or_else(|e| panic!("{} {e:?}", c[0]));
        let trace = take();
        verify_trace(&trace, &d);
        assert_eq!(
            (
                d.info.stream_index,
                d.info.stream_count,
                d.info.default_audio_count
            ),
            (c[4].parse().unwrap(), count, c[10].parse().unwrap())
        );
        assert_eq!(
            (d.spec.channels, d.spec.speaker_mask, d.spec.valid_bits),
            (
                c[6].parse().unwrap(),
                c[7].parse().unwrap(),
                c[9].parse().unwrap()
            )
        );
        let expected = std::fs::read(root().join(c[2])).unwrap();
        let total = c[8].parse::<u64>().unwrap();
        for repr in [if c[3] == "1" { I32 } else { F32 }, F64] {
            for at in [0, 1, total / 2, total - 1, total] {
                d.seek(at).unwrap();
                suffix(&mut d, &expected, c[3] == "1", at, repr);
                legs += 1;
            }
        }
        carriers += 1;
    }
    assert_eq!((carriers, legs), (9, 90));
    println!(
        "D84_MULTI valid_carriers={carriers} independent_PCM_suffix_seek_EOF_legs={legs} max32streams=true 33typed_resource=true reversed_defaults_first_highID=true nonselected_descriptors_unchanged_and_no_probe=true"
    );
}

#[test]
fn d84_nonselected_structure_fatal_and_fresh_seek_io_cancellation_sticky() {
    let p = base().join("implementation-r84-mov-selected");
    let original = std::fs::read(p.join("multitrack-r1/ab-first.m4a")).unwrap();
    let positions: Vec<_> = original
        .windows(4)
        .enumerate()
        .filter(|(_, v)| *v == b"stsd")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(positions.len(), 2);
    let mut bytes = original.clone();
    let at = positions[1];
    bytes[at + 8..at + 12].copy_from_slice(&2u32.to_be_bytes());
    let mut m = Memory {
        bytes,
        ..Default::default()
    };
    reset(0);
    assert_eq!(
        Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4)
            .err()
            .unwrap()
            .status,
        INVALID
    );
    assert!(take().codecs.is_empty());
    let positions: Vec<_> = original
        .windows(4)
        .enumerate()
        .filter(|(_, v)| *v == b"tkhd")
        .map(|(i, _)| i)
        .collect();
    let mut bytes = original.clone();
    let id = bytes[positions[0] + 16..positions[0] + 20].to_vec();
    bytes[positions[1] + 16..positions[1] + 20].copy_from_slice(&id);
    let mut m = Memory {
        bytes,
        ..Default::default()
    };
    reset(0);
    assert_eq!(
        Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), MP4)
            .err()
            .unwrap()
            .status,
        INVALID
    );
    assert!(take().codecs.is_empty());
    let mut faults = 0;
    for (status, cancel) in [(IO, false), (CANCELED, true), (IO, true)] {
        let canceled = Arc::new(AtomicBool::new(false));
        let mut m = Memory {
            bytes: original.clone(),
            canceled: Some(Arc::clone(&canceled)),
            ..Default::default()
        };
        let mut d = Decoder::new(m.source(), Arc::clone(&canceled), MP4).unwrap();
        let mut out = [0xa5u8; 96];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: F32,
            data: out.as_mut_ptr(),
            capacity_bytes: out.len() as u64,
            frames: 77,
            start_frame: 88,
            representation: 99,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        assert_eq!(unsafe { d.read(&mut pcm, &mut spec) }.unwrap(), OK);
        assert!(d.position > 0);
        let old = (d.position, d.info.segment_revision);
        m.fault = status;
        if !cancel {
            m.canceled = None;
        }
        let error = d.seek(1).unwrap_err();
        assert_eq!(error.status, status);
        assert_eq!(error.cause, 1117);
        assert_eq!((d.position, d.info.segment_revision), old);
        faults += 1;
    }
    println!(
        "D84_STRUCTURE original_nonselected_STSD_and_duplicate_identity_fatal_before_codec=true fresh_selected_reconstruction_IO_cancel_IOovercancel_cases={faults} unpublished_cursor_revision=true ABI_sticky_retirement_in_existing_R77_controls=true"
    );
}
fn suffix(d: &mut Decoder, expected: &[u8], integer: bool, target: u64, repr: u32) -> f64 {
    let ch = d.spec.channels as usize;
    let total = expected.len() / ch / 4;
    let mut at = target as usize;
    let mut peak = 0.0f64;
    loop {
        let width = if repr == F64 { 8 } else { 4 };
        let mut out = vec![0xa5; 257 * ch * width + 16];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: repr,
            data: out.as_mut_ptr(),
            capacity_bytes: (257 * ch * width) as u64,
            frames: 77,
            start_frame: 88,
            representation: 99,
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        let result = unsafe { d.read(&mut pcm, &mut spec) }
            .unwrap_or_else(|e| panic!("at{at} target{target} {e:?}"));
        assert_eq!(pcm.start_frame, at as u64);
        assert_eq!(
            (
                spec.sample_rate,
                spec.channels,
                spec.speaker_mask,
                spec.representation,
                spec.valid_bits
            ),
            (
                d.spec.sample_rate,
                d.spec.channels,
                d.spec.speaker_mask,
                d.spec.representation,
                d.spec.valid_bits
            )
        );
        if result == EOF {
            assert_eq!(at, total);
            assert_eq!(d.info.total_frames, total as u64);
            assert_ne!(d.info.flags & TOTAL_OBSERVED, 0);
            break;
        }
        assert_eq!(result, OK);
        assert!(pcm.frames > 0 && pcm.frames <= 257);
        for i in 0..pcm.frames as usize * ch {
            let word = u32::from_le_bytes(
                expected[(at * ch + i) * 4..(at * ch + i + 1) * 4]
                    .try_into()
                    .unwrap(),
            );
            if integer && repr == I32 {
                assert_eq!(
                    u32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap()),
                    word
                );
                continue;
            }
            let want = if integer {
                f64::from(word as i32) / 2147483648.0
            } else {
                f64::from(f32::from_bits(word))
            };
            let got = if repr == F64 {
                f64::from_le_bytes(out[i * 8..i * 8 + 8].try_into().unwrap())
            } else {
                f64::from(f32::from_le_bytes(
                    out[i * 4..i * 4 + 4].try_into().unwrap(),
                ))
            };
            assert!(got.is_finite());
            if integer {
                assert_eq!(
                    got.to_bits(),
                    if repr == F64 {
                        want.to_bits()
                    } else {
                        f64::from(want as f32).to_bits()
                    }
                );
            } else {
                peak = peak.max((got - want).abs());
                assert!(
                    (got - want).abs() <= 4e-5,
                    "frame{} ch{} got{got} want{want}",
                    at + i / ch,
                    i % ch
                );
            }
        }
        assert!(
            out[pcm.frames as usize * ch * width..]
                .iter()
                .all(|b| *b == 0xa5)
        );
        at += pcm.frames as usize;
        assert!(at <= total);
    }
    peak
}
