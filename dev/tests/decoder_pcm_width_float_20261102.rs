// GPL-3.0-only. Original mathematical integer/IEEE witnesses, no decoder oracle.
// Generated source PCM is CC0; no private music, file materialization or device.
use super::*;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

#[path = "support/pcm_fixture.rs"]
mod pcm_fixture;
use pcm_fixture::{aiff, chunk, float_bytes, ieee, integer_bytes, integers};

#[path = "decoder_aiff_ssnd_view_20261102.rs"]
mod ssnd_view;

#[derive(Default)]
struct Trace {
    reads: Mutex<Vec<(u64, usize)>>,
    drops: AtomicUsize,
    mode: AtomicU8,
    alternate: Mutex<Option<Vec<u8>>>,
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
            object_key: b"d10-d14-original-generated-PCM".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
        self.trace.reads.lock().unwrap().push((at, dst.len()));
        assert!(dst.len() <= MAX_READ_BYTES);
        match self.trace.mode.load(Ordering::SeqCst) {
            1 => return Err(io::Error::from_raw_os_error(5)),
            2 => {
                c.request();
                return c.check();
            }
            3 => {
                c.request();
                return Err(io::Error::from_raw_os_error(5));
            }
            _ => {}
        }
        c.check()?;
        let alternative = self.trace.alternate.lock().unwrap();
        let bytes = alternative.as_ref().unwrap_or(self.bytes.as_ref());
        dst.copy_from_slice(
            bytes
                .get(at as usize..at as usize + dst.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
fn input(bytes: &[u8]) -> Box<dyn AdmittedSource> {
    Box::new(Memory {
        bytes: Arc::new(bytes.to_vec()),
        trace: Arc::default(),
    })
}
fn segment() -> Segment {
    Segment {
        source_generation: 13,
        decode_generation: 7,
        track_segment: 19,
        handoff_ticket: Some(23),
    }
}
fn wave(
    payload: &[u8],
    stored: u16,
    valid: u16,
    channels: u16,
    float: bool,
    rf64: bool,
) -> Vec<u8> {
    let align = channels * (stored / 8);
    let mut fmt = 0xfffeu16.to_le_bytes().to_vec();
    fmt.extend(channels.to_le_bytes());
    fmt.extend(48000u32.to_le_bytes());
    fmt.extend((48000 * u32::from(align)).to_le_bytes());
    fmt.extend(align.to_le_bytes());
    fmt.extend(stored.to_le_bytes());
    fmt.extend(22u16.to_le_bytes());
    fmt.extend(valid.to_le_bytes());
    fmt.extend((if channels == 1 { 4u32 } else { 3u32 }).to_le_bytes());
    fmt.extend((if float { 3u16 } else { 1u16 }).to_le_bytes());
    fmt.extend([0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    let mut body = b"WAVE".to_vec();
    if rf64 {
        let mut ds = 0u64.to_le_bytes().to_vec();
        ds.extend((payload.len() as u64).to_le_bytes());
        ds.extend((payload.len() as u64 / u64::from(align)).to_le_bytes());
        ds.extend(0u32.to_le_bytes());
        body.extend(chunk(b"ds64", &ds, true));
    }
    body.extend(chunk(b"fmt ", &fmt, true));
    let mut data = chunk(b"data", payload, true);
    if rf64 {
        data[4..8].fill(255);
    }
    body.extend(data);
    let mut out = if rf64 {
        b"RF64".to_vec()
    } else {
        b"RIFF".to_vec()
    };
    out.extend(if rf64 { u32::MAX } else { body.len() as u32 }.to_le_bytes());
    out.extend(body);
    if rf64 {
        let size = out.len() as u64 - 8;
        out[20..28].copy_from_slice(&size.to_le_bytes());
    }
    out
}
fn native_storage(d: &Decoder) -> u16 {
    let (params, native) = match &d.inner {
        Inner::Expanded(e) => (&e.params, e.decoder.as_ref().unwrap().last_decoded()),
        Inner::Pcm(p) => (&p.params, p.decoder.as_ref().unwrap().last_decoded()),
    };
    let width = match native {
        GenericAudioBufferRef::U8(_) | GenericAudioBufferRef::S8(_) => 8,
        GenericAudioBufferRef::S16(_) => 16,
        GenericAudioBufferRef::S24(_) => 24,
        GenericAudioBufferRef::S32(_) | GenericAudioBufferRef::F32(_) => 32,
        GenericAudioBufferRef::F64(_) => 64,
        _ => panic!("Unexpected actual native kind"),
    };
    assert_eq!(params.bits_per_sample, Some(width));
    assert_eq!(params.bits_per_coded_sample, Some(width));
    width as u16
}
fn integer_suffix(d: &mut Decoder, original: &[i32], start: usize, floating: bool, name: &str) {
    let ch = d.spec().channels;
    let mut at = start;
    let mut ints = [0x5a5a5a5a; 514];
    let mut floats = [-9876.5; 514];
    for _ in 0..100 {
        let result = if floating {
            d.read_precision(
                d.segment(),
                if matches!(
                    d.spec().native,
                    NativeEncoding::Integer {
                        valid_bits: 25..=32,
                        ..
                    }
                ) {
                    Precision::Adaptive
                } else {
                    Precision::ForceF64
                },
                Output::F64(&mut floats[..257 * ch]),
            )
        } else {
            d.read(d.segment(), Output::I32(&mut ints[..257 * ch]))
        };
        match result.unwrap_or_else(|e| panic!("{name} sample-frame {at} {e:?}")) {
            Read::Chunk(c) => {
                assert_eq!(c.start_frame, at as u64);
                assert!((1..=257).contains(&c.frames));
                for i in 0..c.frames * ch {
                    if floating {
                        assert_eq!(
                            floats[i],
                            f64::from(original[at * ch + i]) / 2147483648.0,
                            "{name} frame {at} scalar {i}"
                        );
                    } else {
                        assert_eq!(
                            ints[i],
                            original[at * ch + i],
                            "{name} frame {at} scalar {i}"
                        );
                    }
                }
                at += c.frames;
            }
            Read::End(e) => {
                assert_eq!(at * ch, original.len(), "{name}");
                assert_eq!(e.observed_frames, at as u64);
                return;
            }
        }
    }
    panic!("Finite fixture missing EOF");
}
fn integer_case(
    bytes: Vec<u8>,
    original: &[i32],
    stored: u16,
    valid: u16,
    channels: usize,
    signed: bool,
    name: &str,
) {
    let probe = crate::probe(input(&bytes), Cancellation::default()).unwrap();
    let mut d = Decoder::open(input(&bytes), Cancellation::default(), segment()).unwrap();
    assert_eq!(d.spec(), &probe.stream);
    assert_eq!(d.spec().sample_rate, 48000);
    assert_eq!(d.spec().channels, channels);
    assert_eq!(d.spec().channel_mask, if channels == 1 { 4 } else { 3 });
    assert_eq!(
        d.spec().declared_frames,
        Some((original.len() / channels) as u64)
    );
    assert_eq!(d.spec().trim, Trim::NoDelayOrPadding);
    assert_eq!(
        d.spec().native,
        NativeEncoding::Integer {
            signed,
            container_bits: stored as u8,
            valid_bits: valid as u8
        }
    );
    assert_eq!(
        Precision::Adaptive.select(d.spec().native),
        if valid > 24 {
            Representation::F64
        } else {
            Representation::F32
        }
    );
    if valid > 24 {
        let work = d.work();
        let mut out = [-1234.5f32; 2];
        assert!(matches!(
            d.read_precision(
                d.segment(),
                Precision::Adaptive,
                Output::F32(&mut out[..channels])
            ),
            Err(Error::WrongOutput)
        ));
        assert!(out.iter().all(|&v| v == -1234.5));
        assert_eq!(d.position(), 0);
        assert_eq!(d.work(), work);
    }
    integer_suffix(&mut d, original, 0, false, name);
    assert_eq!(native_storage(&d), stored);
    let total = original.len() / channels;
    for target in [0, 1, 1151.min(total), 1152.min(total), total - 1, total] {
        let before = d.work();
        let old = d.segment();
        let receipt = d
            .seek(old, target as u64, old.decode_generation + 1)
            .unwrap();
        assert_eq!(receipt.requested_frame, target as u64);
        if d.spec().container == Container::Aiff {
            assert!(d.work().source_view_bytes - before.source_view_bytes <= AIFF_SEEK_READ_BYTES);
        }
        integer_suffix(&mut d, original, target, true, name);
    }
    let old = d.segment();
    d.seek(old, 0, old.decode_generation + 1).unwrap();
    let mut at = 0;
    loop {
        match d
            .with_native(d.segment(), 257, |i| {
                assert_eq!(i.native, d_native(stored, valid, signed));
                let NativePcm::I32(p) = i.samples else {
                    panic!("Canonical original integers required")
                };
                assert_eq!(
                    p,
                    &original[at * channels..(at + i.chunk.frames) * channels]
                );
                i.chunk.frames
            })
            .unwrap()
        {
            NativeRead::Chunk { value, .. } => at += value,
            NativeRead::End(e) => {
                assert_eq!(at, total);
                assert_eq!(e.observed_frames, total as u64);
                break;
            }
        }
    }
    assert!(d.native_scratch.capacity() <= MAX_OUTPUT_FRAMES * 8);
    assert!(d.work().largest_source_read <= MAX_READ_BYTES);
}
fn d_native(stored: u16, valid: u16, signed: bool) -> NativeEncoding {
    NativeEncoding::Integer {
        signed,
        container_bits: stored as u8,
        valid_bits: valid as u8,
    }
}
#[test]
fn d10_all_stored_valid_widths_original_integer_f64_native_borrow_seek_eof() {
    let mut cases = 0;
    let mut padded = 0;
    for frames in [37, 4099] {
        for ch in [1, 2] {
            for stored in [8u16, 16, 24, 32] {
                for valid in 1..=stored {
                    let original = integers(valid, frames, ch);
                    for padding in [false, true] {
                        if padding && valid == stored {
                            continue;
                        }
                        let payload =
                            integer_bytes(&original, stored, valid, true, stored == 8, padding);
                        for rf64 in [false, true] {
                            let name = format!(
                                "wave-rf{rf64}-s{stored}-v{valid}-c{ch}-n{frames}-padding{padding}"
                            );
                            integer_case(
                                wave(&payload, stored, valid, ch as u16, false, rf64),
                                &original,
                                stored,
                                valid,
                                ch,
                                stored != 8,
                                &name,
                            );
                            cases += 1;
                            padded += usize::from(padding);
                        }
                    }
                }
            }
            for valid in 1u16..=32 {
                let stored = valid.div_ceil(8) * 8;
                let original = integers(valid, frames, ch);
                for padding in [false, true] {
                    if padding && valid == stored {
                        continue;
                    }
                    for tag in [None, Some(b"NONE"), Some(b"sowt")] {
                        let payload = integer_bytes(
                            &original,
                            stored,
                            valid,
                            tag == Some(b"sowt"),
                            false,
                            padding,
                        );
                        let name = format!(
                            "aiff-tag{tag:?}-s{stored}-v{valid}-c{ch}-n{frames}-padding{padding}"
                        );
                        integer_case(
                            aiff(&payload, valid, ch as u16, frames as u32, tag),
                            &original,
                            stored,
                            valid,
                            ch,
                            true,
                            &name,
                        );
                        cases += 1;
                        padded += usize::from(padding);
                    }
                }
            }
        }
    }
    assert_eq!((cases, padded), (1968, 944));
    println!(
        "D10_INTEGER cases={cases} explicitly_nonconformant_padding_tolerance={padded} complete_or_suffix_eof_legs={} complete_native_borrow_eof_legs={cases} independent_original_math=true",
        cases * 7
    );
}

fn float_suffix(d: &mut Decoder, original: &[f64], start: usize, policy: Precision) {
    let ch = d.spec().channels;
    let mut at = start;
    let mut wide = [-9876.5f64; 514];
    let mut single = [-9876.5f32; 514];
    for _ in 0..100 {
        let repr = policy.select(d.spec().native);
        let result = if repr == Representation::F64 {
            d.read_precision(d.segment(), policy, Output::F64(&mut wide[..257 * ch]))
        } else {
            d.read_precision(d.segment(), policy, Output::F32(&mut single[..257 * ch]))
        };
        match result.unwrap() {
            Read::Chunk(c) => {
                assert_eq!(c.start_frame, at as u64);
                for i in 0..c.frames * ch {
                    let actual = if repr == Representation::F64 {
                        wide[i]
                    } else {
                        f64::from(single[i])
                    };
                    assert_eq!(actual.to_bits(), original[at * ch + i].to_bits());
                }
                at += c.frames;
            }
            Read::End(e) => {
                assert_eq!(at * ch, original.len());
                assert_eq!(e.observed_frames, at as u64);
                return;
            }
        }
    }
    panic!("Finite float fixture missing EOF");
}
#[test]
fn d14_aifc_and_wave_ieee_first_destination_native_borrow_count_seek_eof() {
    let mut cases = 0;
    for bits in [32, 64] {
        for ch in [1, 2] {
            for frames in [37, 4099] {
                let original = (0..frames * ch).map(|n| ieee(bits, n)).collect::<Vec<_>>();
                for carrier in 0..3 {
                    let bytes = if carrier == 0 {
                        aiff(
                            &float_bytes(&original, bits, false),
                            bits,
                            ch as u16,
                            frames as u32,
                            Some(if bits == 32 { b"fl32" } else { b"fl64" }),
                        )
                    } else {
                        wave(
                            &float_bytes(&original, bits, true),
                            bits,
                            bits,
                            ch as u16,
                            true,
                            carrier == 2,
                        )
                    };
                    let p = crate::probe(input(&bytes), Cancellation::default()).unwrap();
                    let mut d =
                        Decoder::open(input(&bytes), Cancellation::default(), segment()).unwrap();
                    assert_eq!(d.spec(), &p.stream);
                    assert_eq!(
                        d.spec().native,
                        if bits == 32 {
                            NativeEncoding::F32
                        } else {
                            NativeEncoding::F64
                        }
                    );
                    assert_eq!(d.spec().declared_frames, Some(frames as u64));
                    assert_eq!(d.spec().channels, ch);
                    float_suffix(&mut d, &original, 0, Precision::Adaptive);
                    assert_eq!(native_storage(&d), bits);
                    for target in [0, 1, 1151.min(frames), 1152.min(frames), frames - 1, frames] {
                        let before = d.work();
                        let old = d.segment();
                        d.seek(old, target as u64, old.decode_generation + 1)
                            .unwrap();
                        if carrier == 0 {
                            assert!(
                                d.work().source_view_bytes - before.source_view_bytes
                                    <= AIFF_SEEK_READ_BYTES
                            );
                        }
                        float_suffix(&mut d, &original, target, Precision::ForceF64);
                    }
                    let old = d.segment();
                    d.seek(old, 0, old.decode_generation + 1).unwrap();
                    let mut at = 0;
                    loop {
                        match d
                            .with_native(d.segment(), 257, |i| {
                                assert_eq!(i.chunk.start_frame, at as u64);
                                match i.samples {
                                    NativePcm::F32(planes) => {
                                        assert_eq!(bits, 32);
                                        for n in 0..i.chunk.frames {
                                            for (c, p) in planes.iter().enumerate() {
                                                assert_eq!(
                                                    f64::from(p[n]).to_bits(),
                                                    original[(at + n) * ch + c].to_bits()
                                                );
                                            }
                                        }
                                    }
                                    NativePcm::F64(planes) => {
                                        assert_eq!(bits, 64);
                                        for n in 0..i.chunk.frames {
                                            for (c, p) in planes.iter().enumerate() {
                                                assert_eq!(
                                                    p[n].to_bits(),
                                                    original[(at + n) * ch + c].to_bits()
                                                );
                                            }
                                        }
                                    }
                                    _ => panic!("Original IEEE kind required"),
                                };
                                i.chunk.frames
                            })
                            .unwrap()
                        {
                            NativeRead::Chunk { value, .. } => at += value,
                            NativeRead::End(e) => {
                                assert_eq!(at, frames);
                                assert_eq!(e.observed_frames, frames as u64);
                                break;
                            }
                        }
                    }
                    assert!(d.native_scratch.is_empty());
                    assert!(d.work().largest_source_read <= MAX_READ_BYTES);
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 24);
    println!(
        "D14_FLOAT cases={cases} complete_or_suffix_eof_legs={} complete_native_borrow_eof_legs={cases} original_ieee_bits=true",
        cases * 7
    );
}

#[test]
fn d14_nonfinite_whole_selected_span_prevalidated_before_destination_or_consumer() {
    let mut cases = 0;
    for bits in [32, 64] {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for carrier in 0..3 {
                let original = [1.25, -0.0, bad, 0.5];
                let bytes = if carrier == 0 {
                    aiff(
                        &float_bytes(&original, bits, false),
                        bits,
                        2,
                        2,
                        Some(if bits == 32 { b"fl32" } else { b"fl64" }),
                    )
                } else {
                    wave(
                        &float_bytes(&original, bits, true),
                        bits,
                        bits,
                        2,
                        true,
                        carrier == 2,
                    )
                };
                for borrow in [false, true] {
                    for policy in [Precision::Adaptive, Precision::ForceF64] {
                        let trace = Arc::new(Trace::default());
                        let src = Memory {
                            bytes: Arc::new(bytes.clone()),
                            trace: trace.clone(),
                        };
                        let mut d =
                            Decoder::open(Box::new(src), Cancellation::default(), segment())
                                .unwrap();
                        let old = d.segment();
                        let mut out64 = [-9876.5; 4];
                        let mut out32 = [-9876.5f32; 4];
                        let mut calls = 0;
                        let error = if borrow {
                            d.with_native(old, 2, |_| {
                                calls += 1;
                            })
                            .err()
                            .unwrap()
                        } else if policy.select(d.spec().native) == Representation::F64 {
                            d.read_precision(old, policy, Output::F64(&mut out64))
                                .err()
                                .unwrap()
                        } else {
                            d.read_precision(old, policy, Output::F32(&mut out32))
                                .err()
                                .unwrap()
                        };
                        assert!(
                            matches!(error, Error::Invalid("nonfinite source PCM")),
                            "{error:?}"
                        );
                        assert_eq!(calls, 0);
                        assert_eq!(out64, [-9876.5; 4]);
                        assert_eq!(out32, [-9876.5; 4]);
                        assert_eq!(d.position(), 0);
                        assert_eq!(d.segment(), old);
                        let reads = trace.reads.lock().unwrap().len();
                        assert!(matches!(
                            d.read_precision(old, Precision::ForceF64, Output::F64(&mut out64)),
                            Err(Error::Failed)
                        ));
                        assert!(matches!(
                            d.seek(old, 0, old.decode_generation + 1),
                            Err(Error::Failed)
                        ));
                        assert_eq!(trace.reads.lock().unwrap().len(), reads);
                        drop(d);
                        assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 72);
    println!("D14_NONFINITE unchanged_destination_or_uninvoked_consumer_sticky_controls={cases}");
}

#[test]
fn d10_d14_malformed_descriptors_physical_counts_and_partial_frames_remain_refused() {
    let mut cases = Vec::new();
    for rf64 in [false, true] {
        let good = wave(&[0; 12], 24, 20, 2, false, rf64);
        let f = good.windows(4).position(|w| w == b"fmt ").unwrap() + 8;
        for (offset, value) in [(18, 0u16), (18, 25), (14, 20), (12, 5), (0, 2)] {
            let mut b = good.clone();
            b[f + offset..f + offset + 2].copy_from_slice(&value.to_le_bytes());
            cases.push(b);
        }
        let mut b = good.clone();
        b[f + 8] ^= 1;
        cases.push(b);
        let mut b = good.clone();
        b.pop();
        cases.push(b);
        if rf64 {
            let mut b = good.clone();
            b[36..44].copy_from_slice(&3u64.to_le_bytes());
            cases.push(b);
        }
    }
    for tag in [
        None,
        Some(b"NONE"),
        Some(b"sowt"),
        Some(b"fl32"),
        Some(b"fl64"),
    ] {
        let bits = if tag == Some(b"fl64") { 64 } else { 32 };
        let good = aiff(&vec![0; usize::from(bits / 8) * 2], bits, 1, 2, tag);
        let f = good.windows(4).position(|w| w == b"COMM").unwrap() + 8;
        for (offset, value) in [(6, 0u16), (6, if bits == 64 { 32 } else { 64 }), (0, 0)] {
            let mut b = good.clone();
            b[f + offset..f + offset + 2].copy_from_slice(&value.to_be_bytes());
            cases.push(b);
        }
        let mut b = good.clone();
        b[f + 2..f + 6].copy_from_slice(&3u32.to_be_bytes());
        cases.push(b);
        let mut b = good.clone();
        b.pop();
        cases.push(b);
    }
    for bytes in &cases {
        assert!(crate::probe(input(bytes), Cancellation::default()).is_err());
        assert!(Decoder::open(input(bytes), Cancellation::default(), segment()).is_err());
    }
    assert_eq!(cases.len(), 40);
    println!(
        "D10_D14_MALFORMED probe_and_playback_constructor_pairs={}",
        cases.len()
    );
}

#[test]
fn d10_d14_original_io_cancel_changed_descriptor_retirement_and_stale_fences() {
    let mut controls = 0;
    for bits in [20, 64] {
        let good = if bits == 20 {
            aiff(
                &integer_bytes(&integers(20, 4099, 2), 24, 20, false, false, false),
                20,
                2,
                4099,
                None,
            )
        } else {
            aiff(
                &float_bytes(
                    &(0..8198).map(|n| ieee(64, n)).collect::<Vec<_>>(),
                    64,
                    false,
                ),
                64,
                2,
                4099,
                Some(b"fl64"),
            )
        };
        for mode in 1..=4 {
            let trace = Arc::new(Trace::default());
            let cancel = Cancellation::default();
            let mut d = Decoder::open(
                Box::new(Memory {
                    bytes: Arc::new(good.clone()),
                    trace: trace.clone(),
                }),
                cancel,
                segment(),
            )
            .unwrap();
            let old = d.segment();
            let before = d.position();
            if mode == 4 {
                let mut changed = good.clone();
                let at = changed.windows(4).position(|w| w == b"COMM").unwrap() + 14;
                changed[at..at + 2]
                    .copy_from_slice(&(if bits == 20 { 19u16 } else { 32u16 }).to_be_bytes());
                *trace.alternate.lock().unwrap() = Some(changed);
            } else {
                trace.mode.store(mode, Ordering::SeqCst);
            }
            let error = d.seek(old, 2000, old.decode_generation + 1).unwrap_err();
            assert!(
                match mode {
                    1 | 3 => matches!(error,Error::Io(ref e) if e.raw_os_error()==Some(5)),
                    2 => matches!(error, Error::Canceled),
                    _ => matches!(
                        error,
                        Error::ConfigurationChanged | Error::Unsupported(_) | Error::Invalid(_)
                    ),
                },
                "mode{mode} {error:?}"
            );
            assert_eq!(d.position(), before);
            assert_eq!(d.segment(), old);
            let reads = trace.reads.lock().unwrap().len();
            let mut out = [-9876.5; 4];
            assert!(matches!(
                d.read_precision(old, Precision::ForceF64, Output::F64(&mut out)),
                Err(Error::Failed)
            ));
            assert_eq!(out, [-9876.5; 4]);
            assert!(matches!(
                d.seek(old, 0, old.decode_generation + 1),
                Err(Error::Failed)
            ));
            assert_eq!(trace.reads.lock().unwrap().len(), reads);
            drop(d);
            assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
            controls += 1;
        }
        let trace = Arc::new(Trace::default());
        let mut d = Decoder::open(
            Box::new(Memory {
                bytes: Arc::new(good),
                trace: trace.clone(),
            }),
            Cancellation::default(),
            segment(),
        )
        .unwrap();
        let reads = trace.reads.lock().unwrap().len();
        let mut old = d.segment();
        old.decode_generation -= 1;
        let mut out = [-9876.5; 4];
        assert!(matches!(
            d.read_precision(old, Precision::ForceF64, Output::F64(&mut out)),
            Err(Error::StaleGeneration)
        ));
        assert!(matches!(
            d.with_native(d.segment(), MAX_OUTPUT_FRAMES + 1, |_| ()),
            Err(Error::WrongOutput)
        ));
        assert_eq!(out, [-9876.5; 4]);
        assert_eq!(trace.reads.lock().unwrap().len(), reads);
        controls += 1;
    }
    assert_eq!(controls, 10);
    println!(
        "D10_D14_ORIGINAL_OWNER fault_cancel_priority_descriptor_retirement_or_stale_controls={controls}"
    );
}

struct VirtualFloat {
    header: Vec<u8>,
    total: u64,
    calls: Arc<Mutex<Vec<(u64, usize)>>>,
}
fn virtual_value(frame: u64, channel: usize) -> f64 {
    f64::from_bits(0x3ff0000000000000 + frame % 1_000_003 + channel as u64 * 1_000_019)
}
impl AdmittedSource for VirtualFloat {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"d14-original-virtual-stereo64".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.header.len() as u64 + self.total * 16
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], c: &Cancellation) -> io::Result<()> {
        c.check()?;
        assert!(out.len() <= MAX_READ_BYTES);
        self.calls.lock().unwrap().push((at, out.len()));
        for (i, dst) in out.iter_mut().enumerate() {
            let pos = at + i as u64;
            *dst = if pos < self.header.len() as u64 {
                self.header[pos as usize]
            } else {
                let audio = pos - self.header.len() as u64;
                virtual_value(audio / 16, (audio % 16 / 8) as usize).to_be_bytes()
                    [(audio % 8) as usize]
            };
        }
        Ok(())
    }
}
fn virtual_float(total: u64) -> (VirtualFloat, Arc<Mutex<Vec<(u64, usize)>>>) {
    let mut header = aiff(&[], 64, 2, total as u32, Some(b"fl64"));
    let extent = header.len() as u64 + total * 16;
    header[4..8].copy_from_slice(&((extent - 8) as u32).to_be_bytes());
    let ssnd = header.windows(4).position(|w| w == b"SSND").unwrap();
    header[ssnd + 4..ssnd + 8].copy_from_slice(&((8 + total * 16) as u32).to_be_bytes());
    let calls = Arc::new(Mutex::new(Vec::new()));
    (
        VirtualFloat {
            header,
            total,
            calls: calls.clone(),
        },
        calls,
    )
}
#[test]
fn d14_stereo64_late_seek_one_packet_and_exact_packet_read_budget() {
    let total = 10_000_001;
    let (source, calls) = virtual_float(total);
    let mut d = Decoder::open(Box::new(source), Cancellation::default(), segment()).unwrap();
    let mut maximum = 0;
    for target in [0, 1, 1152, 9_000_001, total - 1, total] {
        let before = d.work();
        let old = d.segment();
        let call_count = calls.lock().unwrap().len();
        d.seek(old, target, old.decode_generation + 1).unwrap();
        let work = d.work().source_view_bytes - before.source_view_bytes;
        assert!(work <= AIFF_SEEK_READ_BYTES);
        maximum = maximum.max(work);
        assert_eq!(d.work().packets - before.packets, 1);
        assert!(
            calls.lock().unwrap()[call_count..]
                .iter()
                .all(|(_, n)| *n <= 18432)
        );
        let mut pcm = [-9876.5; 2];
        match d
            .read_precision(d.segment(), Precision::Adaptive, Output::F64(&mut pcm))
            .unwrap()
        {
            Read::Chunk(c) => {
                assert!(target < total);
                assert_eq!(c.start_frame, target);
                assert_eq!(c.frames, 1);
                for (ch, v) in pcm.iter().enumerate() {
                    assert_eq!(v.to_bits(), virtual_value(target, ch).to_bits());
                }
            }
            Read::End(e) => {
                assert_eq!(target, total);
                assert_eq!(e.observed_frames, total);
                assert_eq!(pcm, [-9876.5; 2]);
            }
        }
    }
    // Exercise the same actual maximum-packet reader used by position_aiff,
    // isolating its read capacity after bounded header parsing. This is a
    // component budget-boundary control, not a second public seek API.
    for budget in [18431, 18432, 18433] {
        let (source, calls) = virtual_float(total);
        let mut d = Expanded::open(Box::new(source), Cancellation::default(), segment()).unwrap();
        let at = calls.lock().unwrap().len();
        d.meter.lock().unwrap().remaining = budget;
        let result = d.position_aiff(9_000_001);
        if budget < 18432 {
            assert!(matches!(
                result,
                Err(Error::Limit("source operation read budget"))
            ));
            assert_eq!(calls.lock().unwrap().len(), at);
            assert_eq!(d.cursor, 0);
        } else {
            assert_eq!(result.unwrap(), 9_000_000);
            assert_eq!(
                calls.lock().unwrap()[at..]
                    .iter()
                    .map(|(_, n)| n)
                    .sum::<usize>(),
                18432
            );
        }
    }
    println!(
        "D14_STEREO64 virtual_frames={total} public_seek_positions=6 max_actual_seek_source_bytes={maximum} max_original_packet_bytes=18432 packet_capacity_boundary_controls=3 no_whole_track_pcm=true"
    );
}

#[path = "decoder_aifc_aliases_20261102.rs"]
mod aliases;
