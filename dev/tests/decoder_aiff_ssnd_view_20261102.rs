// GPL-3.0-only. Contiguous SSND view, original mathematical PCM and read traces.
use super::*;
use std::io::Write;
#[path = "decoder_container_order_20261102.rs"]
mod container_order;

fn rewrite(bytes: &[u8], prefix: usize, suffix: usize, block: u32) -> (Vec<u8>, usize, usize) {
    let at = bytes.windows(4).position(|w| w == b"SSND").unwrap();
    let size = be32(&bytes[at + 4..]) as usize;
    let payload = &bytes[at + 16..at + 8 + size];
    let mut body = (prefix as u32).to_be_bytes().to_vec();
    body.extend(block.to_be_bytes());
    body.resize(8 + prefix, 0xff);
    body.extend(payload);
    body.resize(body.len() + suffix, 0xee);
    let mut out = bytes[..at].to_vec();
    out.extend(chunk(b"SSND", &body, false));
    let extent = out.len() as u32 - 8;
    out[4..8].copy_from_slice(&extent.to_be_bytes());
    (out, at + 16 + prefix, at + 16 + prefix + payload.len())
}
fn profile(index: usize, ch: usize, frames: usize) -> (Vec<u8>, Vec<f64>) {
    let (bits, tag) = match index {
        0 => (20, None),
        1 => (32, None),
        2 => (16, Some(b"NONE")),
        3 => (24, Some(b"sowt")),
        4 => (32, Some(b"fl32")),
        _ => (64, Some(b"fl64")),
    };
    if index < 4 {
        let original = integers(bits, frames, ch);
        let payload = integer_bytes(
            &original,
            bits.div_ceil(8) * 8,
            bits,
            index == 3,
            false,
            false,
        );
        (
            aiff(&payload, bits, ch as u16, frames as u32, tag),
            original
                .into_iter()
                .map(|x| f64::from(x) / 2147483648.0)
                .collect(),
        )
    } else {
        let original = (0..frames * ch).map(|n| ieee(bits, n)).collect::<Vec<_>>();
        (
            aiff(
                &float_bytes(&original, bits, false),
                bits,
                ch as u16,
                frames as u32,
                tag,
            ),
            original,
        )
    }
}
fn no_padding(trace: &Trace, start: usize, end: usize, ssnd: usize, chunk_end: usize) {
    for &(at, n) in trace.reads.lock().unwrap().iter() {
        let a = at as usize;
        let b = a + n;
        assert!(n <= MAX_READ_BYTES);
        assert!(
            b <= ssnd + 16 || a >= start,
            "prefix was read: {a}..{b}, PCM {start}..{end}"
        );
        assert!(
            b <= end || a >= chunk_end,
            "suffix was read: {a}..{b}, PCM {start}..{end}"
        );
    }
}
fn borrow_suffix(d: &mut Decoder, original: &[f64]) {
    let ch = d.spec().channels;
    let mut at = 0;
    loop {
        match d
            .with_native(d.segment(), 257, |i| {
                assert_eq!(i.chunk.start_frame, at as u64);
                for n in 0..i.chunk.frames {
                    for c in 0..ch {
                        let actual = match &i.samples {
                            NativePcm::I32(p) => f64::from(p[n * ch + c]) / 2147483648.0,
                            NativePcm::F32(p) => f64::from(p[c][n]),
                            NativePcm::F64(p) => p[c][n],
                        };
                        assert_eq!(actual.to_bits(), original[(at + n) * ch + c].to_bits());
                    }
                }
                i.chunk.frames
            })
            .unwrap()
        {
            NativeRead::Chunk { value, .. } => at += value,
            NativeRead::End(e) => {
                assert_eq!(at * ch, original.len());
                assert_eq!(e.observed_frames, at as u64);
                break;
            }
        }
    }
}
#[test]
fn d14_ssnd_original_contiguous_pcm_padding_descriptor_seek_and_eof() {
    let mut cases = 0;
    let mut exports = 0;
    for index in 0..6 {
        for ch in [1, 2] {
            for frames in [37, 4099] {
                let (plain, original) = profile(index, ch, frames);
                for block in [0, 1, 3, 512, 4096, u32::MAX] {
                    for (prefix, suffix) in [(0, 0), (1, 1), (513, 17), (262145, 1025)] {
                        if block == 0 && suffix != 0 {
                            continue;
                        }
                        let (bytes, start, end) = rewrite(&plain, prefix, suffix, block);
                        let ssnd = bytes.windows(4).position(|w| w == b"SSND").unwrap();
                        let physical_end = ssnd + 8 + be32(&bytes[ssnd + 4..]) as usize;
                        let trace = Arc::new(Trace::default());
                        let p = crate::probe(
                            Box::new(Memory {
                                bytes: Arc::new(bytes.clone()),
                                trace: trace.clone(),
                            }),
                            Cancellation::default(),
                        )
                        .unwrap();
                        let mut d = Decoder::open(
                            Box::new(Memory {
                                bytes: Arc::new(bytes.clone()),
                                trace: trace.clone(),
                            }),
                            Cancellation::default(),
                            segment(),
                        )
                        .unwrap();
                        assert_eq!(d.spec(), &p.stream);
                        assert_eq!(d.spec().declared_frames, Some(frames as u64));
                        let Inner::Expanded(e) = &d.inner else {
                            panic!("Original AIFF owner required")
                        };
                        let committed = e.aiff_view.unwrap();
                        assert!(committed.present);
                        assert_eq!(committed.sound_data_origin, ssnd as u64 + 16);
                        assert_eq!(committed.offset, prefix as u64);
                        assert_eq!(committed.block_size, block);
                        assert_eq!(committed.physical_bytes, (physical_end - ssnd - 16) as u64);
                        assert_eq!(committed.pcm_bytes, (end - start) as u64);
                        float_suffix(&mut d, &original, 0, Precision::ForceF64);
                        for target in [0, 1, 1151.min(frames), 1152.min(frames), frames - 1, frames]
                        {
                            let old = d.segment();
                            d.seek(old, target as u64, old.decode_generation + 1)
                                .unwrap();
                            let Inner::Expanded(e) = &d.inner else {
                                unreachable!()
                            };
                            assert_eq!(e.aiff_view, Some(committed));
                            float_suffix(&mut d, &original, target, Precision::ForceF64);
                        }
                        let old = d.segment();
                        d.seek(old, 0, old.decode_generation + 1).unwrap();
                        borrow_suffix(&mut d, &original);
                        no_padding(&trace, start, end, ssnd, physical_end);
                        drop(d);
                        assert_eq!(trace.drops.load(Ordering::SeqCst), 2);
                        if ch == 2
                            && frames == 4099
                            && block == 512
                            && prefix == 513
                            && suffix == 17
                        {
                            if let Some(root) =
                                std::env::var_os("KOUPHONIC_D_SSND_REFERENCE_EXPORT")
                            {
                                let root = std::path::PathBuf::from(root);
                                std::fs::create_dir_all(&root).unwrap();
                                let name = format!("ssnd-profile-{index}");
                                std::fs::OpenOptions::new()
                                    .create_new(true)
                                    .write(true)
                                    .open(root.join(format!("{name}.aiff")))
                                    .unwrap()
                                    .write_all(&bytes)
                                    .unwrap();
                                let expected = original
                                    .iter()
                                    .flat_map(|v| v.to_le_bytes())
                                    .collect::<Vec<_>>();
                                std::fs::OpenOptions::new()
                                    .create_new(true)
                                    .write(true)
                                    .open(root.join(format!("{name}.original.f64")))
                                    .unwrap()
                                    .write_all(&expected)
                                    .unwrap();
                                writeln!(
                                    std::fs::OpenOptions::new()
                                        .create(true)
                                        .append(true)
                                        .open(root.join("cases.tsv"))
                                        .unwrap(),
                                    "{name}\t{ch}\t{frames}"
                                )
                                .unwrap();
                                exports += 1;
                            }
                        }
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 504);
    if std::env::var_os("KOUPHONIC_D_SSND_REFERENCE_EXPORT").is_some() {
        assert_eq!(exports, 6);
    }
    println!(
        "D14_SSND cases={cases} complete_or_suffix_eof_legs={} complete_native_borrow_eof_legs={cases} no_prefix_suffix_reads=true descriptor_bytes={} committed_option_bytes={} reference_carriers_exported={exports}",
        cases * 7,
        std::mem::size_of::<AiffView>(),
        std::mem::size_of::<Option<AiffView>>()
    );
}
#[test]
fn d14_ssnd_empty_absent_or_present_original_finalize_seek_zero_eof() {
    let mut cases = 0;
    for index in 0..6 {
        for ch in [1, 2] {
            for form in 0..3 {
                let (plain, _) = profile(index, ch, 0);
                let at = plain.windows(4).position(|w| w == b"SSND").unwrap();
                let bytes = match form {
                    0 => {
                        let mut b = plain[..at].to_vec();
                        let size = b.len() as u32 - 8;
                        b[4..8].copy_from_slice(&size.to_be_bytes());
                        b
                    }
                    1 => plain,
                    _ => rewrite(&plain, 11, 1025, 512).0,
                };
                let trace = Arc::new(Trace::default());
                let mut d = Decoder::open(
                    Box::new(Memory {
                        bytes: Arc::new(bytes.clone()),
                        trace: trace.clone(),
                    }),
                    Cancellation::default(),
                    segment(),
                )
                .unwrap();
                let p = crate::probe(input(&bytes), Cancellation::default()).unwrap();
                assert_eq!(d.spec(), &p.stream);
                assert_eq!(d.spec().declared_frames, Some(0));
                assert_eq!(d.spec().channels, ch);
                let Inner::Expanded(e) = &d.inner else {
                    unreachable!()
                };
                assert_eq!(e.aiff_view.unwrap().present, form != 0);
                let mut pcm = [-9876.5; 2];
                let mut invoked = 0;
                for _ in 0..2 {
                    assert!(matches!(
                        d.read_precision(
                            d.segment(),
                            Precision::ForceF64,
                            Output::F64(&mut pcm[..ch])
                        ),
                        Ok(Read::End(End {
                            observed_frames: 0,
                            ..
                        }))
                    ));
                    assert!(matches!(
                        d.with_native(d.segment(), 1, |_| {
                            invoked += 1;
                        }),
                        Ok(NativeRead::End(End {
                            observed_frames: 0,
                            ..
                        }))
                    ));
                    assert_eq!(pcm, [-9876.5; 2]);
                    assert_eq!(invoked, 0);
                    let old = d.segment();
                    let before = d.work().packets;
                    d.seek(old, 0, old.decode_generation + 1).unwrap();
                    assert_eq!(d.work().packets, before);
                }
                let old = d.segment();
                assert!(matches!(
                    d.seek(old, 1, old.decode_generation + 1),
                    Err(Error::SeekOutOfRange)
                ));
                assert_eq!(d.position(), 0);
                assert_eq!(d.segment(), old);
                if form == 2 {
                    let ssnd = bytes.windows(4).position(|w| w == b"SSND").unwrap();
                    no_padding(
                        &trace,
                        ssnd + 16 + 11,
                        ssnd + 16 + 11,
                        ssnd,
                        ssnd + 8 + be32(&bytes[ssnd + 4..]) as usize,
                    );
                }
                assert_eq!(d.work().packets, 0);
                drop(d);
                assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 36);
    println!(
        "D14_SSND_EMPTY original_codec_finalize_seek0_actual_eof_controls={cases} fabricated_pcm_reads=0"
    );
}
#[test]
fn d14_ssnd_same_size_equal_spec_offset_or_physical_descriptor_change_is_sticky() {
    let mut cases = 0;
    for index in [0, 5] {
        for mode in 0..3 {
            let (plain, original) = profile(index, 2, 4099);
            let (bytes, _, _) = rewrite(&plain, 8, 8, 512);
            let at = bytes.windows(4).position(|w| w == b"SSND").unwrap();
            let trace = Arc::new(Trace::default());
            let mut d = Decoder::open(
                Box::new(Memory {
                    bytes: Arc::new(bytes.clone()),
                    trace: trace.clone(),
                }),
                Cancellation::default(),
                segment(),
            )
            .unwrap();
            let mut first = [-9876.5; 2];
            assert!(matches!(
                d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut first)),
                Ok(Read::Chunk(_))
            ));
            assert_eq!(first, [original[0], original[1]]);
            let mut changed = bytes.clone();
            match mode {
                0 => changed[at + 8..at + 12].copy_from_slice(&9u32.to_be_bytes()),
                1 => changed[at + 12..at + 16].copy_from_slice(&3u32.to_be_bytes()),
                _ => {
                    let body = &bytes[at + 24..at + 8 + be32(&bytes[at + 4..]) as usize];
                    let mut sound = vec![0; 8];
                    sound[4..8].copy_from_slice(&512u32.to_be_bytes());
                    sound.extend(body);
                    changed.truncate(at);
                    changed.extend(chunk(b"ANNO", &[], false));
                    changed.extend(chunk(b"SSND", &sound, false));
                }
            }
            assert_eq!(changed.len(), bytes.len());
            let changed_probe = crate::probe(input(&changed), Cancellation::default()).unwrap();
            assert_eq!(&changed_probe.stream, d.spec());
            *trace.alternate.lock().unwrap() = Some(changed);
            let old = d.segment();
            let position = d.position();
            let packets = d.work().packets;
            assert!(matches!(
                d.seek(old, 2000, old.decode_generation + 1),
                Err(Error::ConfigurationChanged)
            ));
            assert_eq!(d.position(), position);
            assert_eq!(d.segment(), old);
            assert_eq!(d.work().packets, packets);
            let reads = trace.reads.lock().unwrap().len();
            let mut pcm = [-9876.5; 2];
            assert!(matches!(
                d.read_precision(old, Precision::ForceF64, Output::F64(&mut pcm)),
                Err(Error::Failed)
            ));
            assert!(matches!(
                d.with_native(old, 1, |_| panic!("No failed consumer")),
                Err(Error::Failed)
            ));
            assert!(matches!(
                d.seek(old, 0, old.decode_generation + 1),
                Err(Error::Failed)
            ));
            assert_eq!(pcm, [-9876.5; 2]);
            assert_eq!(trace.reads.lock().unwrap().len(), reads);
            drop(d);
            assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
            cases += 1;
        }
    }
    assert_eq!(cases, 6);
    println!("D14_SSND_EQUAL_SPEC descriptor_change_sticky_original_owner_controls={cases}");
}
#[test]
fn d14_ssnd_physical_offset_count_duplicate_and_empty_bounds() {
    let (plain, _) = profile(0, 2, 37);
    let (good, _, _) = rewrite(&plain, 8, 8, 512);
    let at = good.windows(4).position(|w| w == b"SSND").unwrap();
    let mut cases = Vec::new();
    let mut b = good.clone();
    let physical = be32(&b[at + 4..]) - 8;
    b[at + 8..at + 12].copy_from_slice(&(physical + 1).to_be_bytes());
    cases.push(b);
    let mut b = good.clone();
    b[at + 8..at + 12].copy_from_slice(&u32::MAX.to_be_bytes());
    cases.push(b);
    let mut b = good.clone();
    b[at + 8..at + 12].copy_from_slice(&17u32.to_be_bytes());
    cases.push(b); // PCM is now one byte beyond its physical remainder.
    let mut b = good.clone();
    b[at + 12..at + 16].fill(0);
    cases.push(b); // Explicit existing block0 exact-count policy.
    let mut b = good.clone();
    b.extend(&good[at..]);
    let size = b.len() as u32 - 8;
    b[4..8].copy_from_slice(&size.to_be_bytes());
    cases.push(b);
    let mut b = good.clone();
    b.pop();
    cases.push(b);
    let mut b = good[..at].to_vec();
    let size = b.len() as u32 - 8;
    b[4..8].copy_from_slice(&size.to_be_bytes());
    cases.push(b); // Nonempty requires SSND.
    let (empty, _) = profile(5, 2, 0);
    let e = empty.windows(4).position(|w| w == b"SSND").unwrap();
    let mut b = empty;
    b[e + 8..e + 12].copy_from_slice(&1u32.to_be_bytes());
    cases.push(b);
    for b in &cases {
        assert!(crate::probe(input(b), Cancellation::default()).is_err());
        assert!(Decoder::open(input(b), Cancellation::default(), segment()).is_err());
    }
    assert_eq!(cases.len(), 8);
    println!(
        "D14_SSND_BOUNDS rejected_probe_playback_pairs={}",
        cases.len()
    );
}

struct VirtualSound {
    header: Vec<u8>,
    start: u64,
    end: u64,
    length: u64,
    calls: Arc<Mutex<Vec<(u64, usize)>>>,
}
impl AdmittedSource for VirtualSound {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"d14-large-opaque-original-SSND".to_vec(),
            size: self.length,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.length
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], c: &Cancellation) -> io::Result<()> {
        c.check()?;
        self.calls.lock().unwrap().push((at, out.len()));
        assert!(out.len() <= MAX_READ_BYTES);
        for (i, b) in out.iter_mut().enumerate() {
            let p = at + i as u64;
            *b = if p < self.header.len() as u64 {
                self.header[p as usize]
            } else {
                assert!(
                    (self.start..self.end).contains(&p),
                    "Opaque SSND padding read"
                );
                let n = p - self.start;
                virtual_value(n / 16, (n % 16 / 8) as usize).to_be_bytes()[(n % 8) as usize]
            };
        }
        Ok(())
    }
}
#[test]
fn d14_ssnd_virtual_large_prefix_suffix_are_never_materialized_or_read() {
    let prefix = 268435457u32;
    let suffix = 134217729u32;
    let pcm = 37 * 16;
    let mut header = aiff(&[], 64, 2, 37, Some(b"fl64"));
    let at = header.windows(4).position(|w| w == b"SSND").unwrap();
    let size = 8 + prefix + pcm + suffix;
    header[at + 4..at + 8].copy_from_slice(&size.to_be_bytes());
    header[at + 8..at + 12].copy_from_slice(&prefix.to_be_bytes());
    header[at + 12..at + 16].copy_from_slice(&3u32.to_be_bytes());
    let length = at as u64 + 8 + u64::from(size) + u64::from(size & 1);
    header[4..8].copy_from_slice(&((length - 8) as u32).to_be_bytes());
    let start = at as u64 + 16 + u64::from(prefix);
    let end = start + u64::from(pcm);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut d = Decoder::open(
        Box::new(VirtualSound {
            header,
            start,
            end,
            length,
            calls: calls.clone(),
        }),
        Cancellation::default(),
        segment(),
    )
    .unwrap();
    let expected = (0..37)
        .flat_map(|n| [virtual_value(n, 0), virtual_value(n, 1)])
        .collect::<Vec<_>>();
    float_suffix(&mut d, &expected, 0, Precision::Adaptive);
    for target in [0, 1, 36, 37] {
        let old = d.segment();
        d.seek(old, target, old.decode_generation + 1).unwrap();
        float_suffix(&mut d, &expected, target as usize, Precision::Adaptive);
    }
    assert!(d.work().source_view_bytes < 8192);
    assert!(calls.lock().unwrap().iter().all(|(_, n)| *n <= 592));
    println!(
        "D14_SSND_VIRTUAL original_physical_bytes={length} opaque_prefix={prefix} opaque_suffix={suffix} actual_source_bytes={} complete_or_suffix_eof_legs=5",
        d.work().source_view_bytes
    );
}
