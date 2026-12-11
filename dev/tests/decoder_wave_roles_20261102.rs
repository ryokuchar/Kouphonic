// GPL-3.0-only. Original integer/IEEE mathematical role witnesses, CC0 PCM.
// Exercises the actual pinned PCM decoder through public decode/borrow/seek.
use super::*;
#[path = "decoder_wave_compat_20261102.rs"]
mod compatible;
#[path = "decoder_rf64_table_20261102.rs"]
mod rf64_table;
use std::io;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Default)]
struct Trace {
    reads: AtomicUsize,
    drops: AtomicUsize,
}
struct Memory {
    bytes: Arc<Vec<u8>>,
    trace: Arc<Trace>,
}
impl Drop for Memory {
    fn drop(&mut self) {
        self.trace.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl AdmittedSource for Memory {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"D11-explicit-WAVE-roles".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
        self.trace.reads.fetch_add(1, Ordering::SeqCst);
        c.check()?;
        assert!(dst.len() <= MAX_READ_BYTES);
        dst.copy_from_slice(
            self.bytes
                .get(at as usize..at as usize + dst.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
fn input(bytes: &[u8], trace: &Arc<Trace>) -> Box<dyn AdmittedSource> {
    Box::new(Memory {
        bytes: Arc::new(bytes.to_vec()),
        trace: trace.clone(),
    })
}
fn segment() -> Segment {
    Segment {
        source_generation: 71,
        decode_generation: 31,
        track_segment: 17,
        handoff_ticket: Some(5),
    }
}
#[derive(Clone, Copy, Debug)]
enum Kind {
    Int(u16, u16),
    F32,
    F64,
}
impl Kind {
    fn bits(self) -> u16 {
        match self {
            Self::Int(b, _) => b,
            Self::F32 => 32,
            Self::F64 => 64,
        }
    }
    fn scalar(self, frame: usize, role: u32) -> f64 {
        match self {
            Self::Int(_, valid) => f64::from(self.integer(frame, role, valid)) / 2147483648.0,
            // Exactly representable, independent nonconstant values per role/time.
            _ => ((frame * 37 + role as usize * 103) % 1021) as f64 / 1024.0 - 0.5,
        }
    }
    fn integer(self, frame: usize, role: u32, valid: u16) -> i32 {
        let value = match frame % 11 {
            0 => -(1i64 << (valid - 1)),
            1 => (1i64 << (valid - 1)) - 1,
            2 => 0,
            3 => 1,
            4 => -1,
            _ => {
                ((frame as i64 * 7919 + i64::from(role) * 104729) % (1i64 << valid))
                    - (1i64 << (valid - 1))
            }
        };
        (value << (32 - valid)) as i32
    }
}
fn wave(kind: Kind, mask: u32, frames: usize, rf64: bool) -> Vec<u8> {
    let channels = mask.count_ones() as u16;
    let bits = kind.bits();
    let align = channels * (bits / 8);
    let mut fmt = 0xfffeu16.to_le_bytes().to_vec();
    fmt.extend(channels.to_le_bytes());
    fmt.extend(48000u32.to_le_bytes());
    fmt.extend((48000 * u32::from(align)).to_le_bytes());
    fmt.extend(align.to_le_bytes());
    fmt.extend(bits.to_le_bytes());
    fmt.extend(22u16.to_le_bytes());
    fmt.extend(
        match kind {
            Kind::Int(_, v) => v,
            _ => bits,
        }
        .to_le_bytes(),
    );
    fmt.extend(mask.to_le_bytes());
    fmt.extend(
        match kind {
            Kind::Int(..) => 1u16,
            _ => 3u16,
        }
        .to_le_bytes(),
    );
    fmt.extend([0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    let mut data = Vec::new();
    for frame in 0..frames {
        for role in 0..18 {
            if mask & (1 << role) != 0 {
                match kind {
                    Kind::Int(b, v) => {
                        let word = kind.integer(frame, role, v);
                        if b == 8 {
                            data.push(((word >> 24) + 128) as u8);
                        } else {
                            data.extend_from_slice(
                                &(word >> (32 - b)).to_le_bytes()[..usize::from(b / 8)],
                            );
                        }
                    }
                    Kind::F32 => data.extend((kind.scalar(frame, role) as f32).to_le_bytes()),
                    Kind::F64 => data.extend(kind.scalar(frame, role).to_le_bytes()),
                }
            }
        }
    }
    let mut out = if rf64 {
        b"RF64\xff\xff\xff\xffWAVE".to_vec()
    } else {
        b"RIFF\0\0\0\0WAVE".to_vec()
    };
    if rf64 {
        out.extend(b"ds64");
        out.extend(28u32.to_le_bytes());
        out.extend(0u64.to_le_bytes());
        out.extend((data.len() as u64).to_le_bytes());
        out.extend((frames as u64).to_le_bytes());
        out.extend(0u32.to_le_bytes());
    }
    out.extend(b"fmt ");
    out.extend(40u32.to_le_bytes());
    out.extend(fmt);
    out.extend(b"data");
    out.extend(if rf64 { u32::MAX } else { data.len() as u32 }.to_le_bytes());
    out.extend(data);
    if out.len() % 2 != 0 {
        out.push(0);
    }
    let length = out.len() as u64 - 8;
    if rf64 {
        out[20..28].copy_from_slice(&length.to_le_bytes());
    } else {
        out[4..8].copy_from_slice(&(length as u32).to_le_bytes());
    }
    out
}
fn check_value(kind: Kind, frame: usize, role: u32, value: f64, narrowed: bool) {
    let expected = kind.scalar(frame, role);
    assert_eq!(
        value,
        if narrowed {
            f64::from(expected as f32)
        } else {
            expected
        },
        "frame={frame} role={role} kind={kind:?}"
    );
}
fn exercise(bytes: &[u8], mask: u32, kind: Kind, frames: usize) -> usize {
    let channels = mask.count_ones() as usize;
    let roles: Vec<_> = (0..18).filter(|r| mask & (1 << r) != 0).collect();
    let mut legs = 0;
    for target in [0, 1, 1151, 1152, frames.saturating_sub(1), frames]
        .into_iter()
        .filter(|&t| t <= frames)
    {
        for mode in 0..3 {
            let trace = Arc::default();
            let mut d =
                Decoder::open(input(bytes, &trace), Cancellation::default(), segment()).unwrap();
            assert_eq!(d.spec().channel_mask, mask);
            assert_eq!(d.spec().channels, channels);
            assert_eq!(d.spec().declared_frames, Some(frames as u64));
            let receipt = d.seek(d.segment(), target as u64, 32).unwrap_or_else(|e| {
                panic!("seek mask={mask:x} kind={kind:?} target={target} mode={mode} error={e:?}")
            });
            assert_eq!(receipt.requested_frame, target as u64);
            let mut at = target;
            loop {
                if mode == 0 {
                    let read = d
                        .with_native(d.segment(), 4096, |input| {
                            assert_eq!(input.chunk.start_frame, at as u64);
                            assert!(input.chunk.frames <= MAX_NATIVE_SAMPLES / channels);
                            match input.samples {
                                NativePcm::I32(v) => {
                                    assert_eq!(v.len(), input.chunk.frames * channels);
                                    for (i, &word) in v.iter().enumerate() {
                                        check_value(
                                            kind,
                                            at + i / channels,
                                            roles[i % channels],
                                            f64::from(word) / 2147483648.0,
                                            false,
                                        );
                                    }
                                }
                                NativePcm::F32(p) => {
                                    assert_eq!(p.len(), channels);
                                    for (c, plane) in p.iter().enumerate() {
                                        for (i, &v) in plane.iter().enumerate() {
                                            check_value(
                                                kind,
                                                at + i,
                                                roles[c],
                                                f64::from(v),
                                                false,
                                            );
                                        }
                                    }
                                }
                                NativePcm::F64(p) => {
                                    assert_eq!(p.len(), channels);
                                    for (c, plane) in p.iter().enumerate() {
                                        for (i, &v) in plane.iter().enumerate() {
                                            check_value(kind, at + i, roles[c], v, false);
                                        }
                                    }
                                }
                            }
                        })
                        .unwrap();
                    match read {
                        NativeRead::Chunk { chunk, .. } => at += chunk.frames,
                        NativeRead::End(end) => {
                            assert_eq!(end.observed_frames, frames as u64);
                            break;
                        }
                    }
                } else {
                    let policy = if mode == 1 {
                        Precision::Adaptive
                    } else {
                        Precision::ForceF64
                    };
                    let mut f32s = vec![-9876.5; 73 * channels];
                    let mut f64s = vec![-9876.5; 73 * channels];
                    let narrow = policy.select(d.spec().native) == Representation::F32;
                    let result = d
                        .read_precision(
                            d.segment(),
                            policy,
                            if narrow {
                                Output::F32(&mut f32s)
                            } else {
                                Output::F64(&mut f64s)
                            },
                        )
                        .unwrap();
                    match result {
                        Read::Chunk(c) => {
                            assert_eq!(c.start_frame, at as u64);
                            for i in 0..c.frames * channels {
                                check_value(
                                    kind,
                                    at + i / channels,
                                    roles[i % channels],
                                    if narrow { f64::from(f32s[i]) } else { f64s[i] },
                                    narrow,
                                );
                            }
                            assert!(f32s[c.frames * channels..].iter().all(|&v| v == -9876.5));
                            assert!(f64s[c.frames * channels..].iter().all(|&v| v == -9876.5));
                            at += c.frames;
                        }
                        Read::End(e) => {
                            assert_eq!(e.observed_frames, frames as u64);
                            break;
                        }
                    }
                }
            }
            assert_eq!(at, frames);
            assert_eq!(d.position(), frames as u64);
            drop(d);
            assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
            legs += 1;
        }
    }
    legs
}
#[test]
fn d26_wave18_pcm_roles_precision_count_seek_eof() {
    let mut carriers = 0;
    let mut legs = 0;
    for rf64 in [false, true] {
        for kind in [
            Kind::Int(8, 8),
            Kind::Int(16, 16),
            Kind::Int(24, 20),
            Kind::Int(24, 24),
            Kind::Int(32, 24),
            Kind::Int(32, 32),
            Kind::F32,
            Kind::F64,
        ] {
            legs += exercise(&wave(kind, 0x3ffff, 2501, rf64), 0x3ffff, kind, 2501);
            carriers += 1;
        }
    }
    // Every named role alone, plus dense widths9..17 and a sparse height/back/side map.
    for mask in (0..18)
        .map(|r| 1 << r)
        .chain((9..18).map(|c| (1 << c) - 1))
        .chain([0x29215])
    {
        let kind = Kind::Int(16, 16);
        legs += exercise(&wave(kind, mask, 37, false), mask, kind, 37);
        carriers += 1;
    }
    println!(
        "D26_WAVE carriers={carriers} mathematical_native_and_float_suffix_eof_legs={legs} all18_roles=true"
    );
}
#[test]
fn d26_wave18_malformed_masks_and_destination_atomicity() {
    let good = wave(Kind::Int(32, 32), 0x3ffff, 37, false);
    for (at, word) in [
        (40, 0u32),
        (40, 0x1ffff),
        (40, 0x7ffff),
        (40, 1 << 31),
        (28, 48000 * 71),
    ] {
        let mut bad = good.clone();
        bad[at..at + 4].copy_from_slice(&word.to_le_bytes());
        assert!(
            Decoder::open(
                input(&bad, &Arc::default()),
                Cancellation::default(),
                segment()
            )
            .is_err()
        );
        assert!(probe(input(&bad, &Arc::default()), Cancellation::default()).is_err());
    }
    // Classic WAVE cannot supply positioned18 semantics by channel count.
    let mut classic = good.clone();
    classic[20..22].copy_from_slice(&1u16.to_le_bytes());
    assert!(matches!(
        Decoder::open(
            input(&classic, &Arc::default()),
            Cancellation::default(),
            segment()
        ),
        Err(Error::Unsupported(_))
    ));
    let trace = Arc::default();
    let mut d = Decoder::open(input(&good, &trace), Cancellation::default(), segment()).unwrap();
    for len in [0, 17, 4096 * 18 + 18] {
        let before = trace.reads.load(Ordering::SeqCst);
        let mut dst = vec![-9876.5; len];
        assert!(matches!(
            d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst)),
            Err(Error::WrongOutput)
        ));
        assert_eq!(dst, vec![-9876.5; len]);
        assert_eq!(d.position(), 0);
        assert_eq!(trace.reads.load(Ordering::SeqCst), before);
    }
    for capacity in [0, 4097] {
        let before = trace.reads.load(Ordering::SeqCst);
        assert!(matches!(
            d.with_native(d.segment(), capacity, |_| panic!(
                "invalid capacity callback"
            )),
            Err(Error::WrongOutput)
        ));
        assert_eq!(trace.reads.load(Ordering::SeqCst), before);
        assert_eq!(d.position(), 0);
    }
    let mut i32s = vec![0; 18];
    assert!(matches!(
        d.read(d.segment(), Output::I32(&mut i32s)),
        Ok(Read::Chunk(_))
    ));
    assert_eq!(i32s, vec![i32::MIN; 18]);
    let b = resources::native_borrow_resource_bound(18).unwrap();
    assert_eq!(b.maximum_frames, 1820);
    assert_eq!(b.integer_backing_bytes, 131072);
    assert_eq!(b.plane_table_bytes, 288);
    assert!(resources::native_borrow_resource_bound(0).is_none());
    assert!(resources::native_borrow_resource_bound(19).is_none());
}
#[test]
fn d26_wave18_nonfinite_atomic_sticky_no_callback() {
    for kind in [Kind::F32, Kind::F64] {
        for native in [false, true] {
            let mut bytes = wave(kind, 0x3ffff, 37, false);
            let scalar = usize::from(kind.bits() / 8);
            let at = 68 + 17 * scalar;
            if scalar == 4 {
                bytes[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
            } else {
                bytes[at..at + 8].copy_from_slice(&f64::INFINITY.to_le_bytes());
            }
            let trace = Arc::default();
            let mut d =
                Decoder::open(input(&bytes, &trace), Cancellation::default(), segment()).unwrap();
            let mut dst = vec![-9876.5; 37 * 18];
            let failure = if native {
                d.with_native(d.segment(), 4096, |_| panic!("nonfinite callback"))
                    .map(|_| ())
            } else {
                d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst))
                    .map(|_| ())
            };
            assert!(matches!(
                failure,
                Err(Error::Invalid("nonfinite source PCM"))
            ));
            assert_eq!(dst, vec![-9876.5; 37 * 18]);
            assert_eq!(d.position(), 0);
            let calls = trace.reads.load(Ordering::SeqCst);
            assert!(matches!(
                d.with_native(d.segment(), 4096, |_| panic!("sticky callback")),
                Err(Error::Failed)
            ));
            assert_eq!(trace.reads.load(Ordering::SeqCst), calls);
            drop(d);
            assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
        }
    }
}
