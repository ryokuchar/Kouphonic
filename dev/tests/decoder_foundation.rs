//! Focused standalone decode tests. All media is original synthetic project data.
use kouphonic_decoder_core::*;
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Stats {
    calls: usize,
    largest: usize,
    fail_at: Option<u64>,
    cancel_at: Option<u64>,
}
struct MemorySource {
    bytes: Vec<u8>,
    stats: Arc<Mutex<Stats>>,
}
impl AdmittedSource for MemorySource {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"synthetic-admitted-object-v1".to_vec(),
            size: self.bytes.len() as u64,
            modification_ns: 42,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(
        &mut self,
        offset: u64,
        dst: &mut [u8],
        cancel: &Cancellation,
    ) -> io::Result<()> {
        let mut s = self.stats.lock().unwrap();
        s.calls += 1;
        s.largest = s.largest.max(dst.len());
        if s.cancel_at.is_some_and(|at| offset >= at) {
            cancel.request();
            return Err(io::Error::other("injected cancel completion"));
        }
        if s.fail_at.is_some_and(|at| offset >= at) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected original read failure",
            ));
        }
        cancel.check()?;
        let source = self
            .bytes
            .get(offset as usize..offset as usize + dst.len())
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        dst.copy_from_slice(source);
        Ok(())
    }
}
fn root() -> PathBuf {
    PathBuf::from(
        std::env::var_os("KOUPHONIC_DECODER_FOUNDATION_FIXTURES")
            .expect("explicit immutable fixture root is required"),
    )
}
fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(root().join(name)).unwrap()
}
fn segment() -> Segment {
    Segment {
        source_generation: 2,
        decode_generation: 3,
        track_segment: 4,
        handoff_ticket: Some(5),
    }
}
fn source(bytes: Vec<u8>) -> (Box<dyn AdmittedSource>, Arc<Mutex<Stats>>) {
    let stats = Arc::new(Mutex::new(Stats::default()));
    (
        Box::new(MemorySource {
            bytes,
            stats: stats.clone(),
        }),
        stats,
    )
}
fn open_data(bytes: Vec<u8>) -> Decoder {
    Decoder::open(source(bytes).0, Cancellation::default(), segment()).unwrap()
}
fn open(name: &str) -> Decoder {
    open_data(bytes(name))
}
fn expected_i32(name: &str) -> Vec<i32> {
    bytes(&format!("{name}.i32"))
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| i32::from_le_bytes(*b))
        .collect()
}
fn drain_i32(d: &mut Decoder, expected: &[i32], first: u64) -> End {
    let c = d.spec().channels;
    let mut storage = vec![0x12345678; 257 * c + 8];
    let mut at = first as usize * c;
    loop {
        let old = d.position();
        match d
            .read(d.segment(), Output::I32(&mut storage[..257 * c]))
            .unwrap()
        {
            Read::Chunk(chunk) => {
                assert_eq!(chunk.start_frame, old);
                assert_eq!(chunk.segment, d.segment());
                assert!(chunk.frames > 0 && chunk.frames <= 257);
                let n = chunk.frames * c;
                assert_eq!(&storage[..n], &expected[at..at + n], "sample offset {at}");
                at += n;
                assert!(storage[257 * c..].iter().all(|v| *v == 0x12345678));
            }
            Read::End(end) => {
                assert_eq!(at, expected.len());
                assert_eq!(end.observed_frames as usize * c, expected.len());
                return end;
            }
        }
    }
}

#[test]
fn exact_integer_wave_native_profiles_and_side_layout() {
    for bits in [8, 16, 24, 32] {
        for c in [1, 2, 6] {
            let name = format!("wave-{bits}-{c}.bin");
            let mut d = open(&name);
            assert_eq!(
                d.spec().native,
                NativeEncoding::Integer {
                    signed: bits != 8,
                    container_bits: bits,
                    valid_bits: bits
                }
            );
            assert_eq!(
                d.spec().channel_mask,
                match c {
                    1 => 4,
                    2 => 3,
                    _ => 0x60f,
                }
            );
            assert_eq!(d.spec().declared_frames, Some(4386));
            assert_eq!(
                drain_i32(&mut d, &expected_i32(&name), 0).verification,
                Verification::Unavailable
            );
        }
    }
}
#[test]
fn exact_flac_precision_multichannel_known_and_unknown_totals() {
    for (bits, c) in [(4, 1), (8, 2), (12, 1), (16, 2), (24, 6), (32, 8)] {
        for unknown in [false, true] {
            let name = format!(
                "flac-{bits}-{c}-{}.wav",
                if unknown { "unknown" } else { "known" }
            );
            let mut d = open(&name);
            assert_eq!(d.spec().container, Container::Flac);
            assert_eq!(
                d.spec().declared_frames,
                if unknown { None } else { Some(4386) }
            );
            assert_eq!(
                drain_i32(&mut d, &expected_i32(&name), 0).verification,
                Verification::Verified
            );
        }
    }
}
#[test]
fn exact_float32_float64_no_integer_or_f32_narrowing() {
    for bits in [32, 64] {
        for c in [1, 2, 8] {
            let name = format!("float-{bits}-{c}.flac");
            let mut d = open(&name);
            let oracle = bytes(&format!("{name}.f{bits}"));
            let mut at = 0;
            let mut f32out = vec![0.0f32; 127 * c];
            let mut f64out = vec![0.0f64; 127 * c];
            loop {
                let result = if bits == 32 {
                    d.read(d.segment(), Output::F32(&mut f32out))
                } else {
                    d.read(d.segment(), Output::F64(&mut f64out))
                }
                .unwrap();
                match result {
                    Read::End(_) => break,
                    Read::Chunk(chunk) => {
                        let actual: Vec<u8> = if bits == 32 {
                            f32out[..chunk.frames * c]
                                .iter()
                                .flat_map(|s| s.to_le_bytes())
                                .collect()
                        } else {
                            f64out[..chunk.frames * c]
                                .iter()
                                .flat_map(|s| s.to_le_bytes())
                                .collect()
                        };
                        assert_eq!(actual, &oracle[at..at + actual.len()]);
                        at += actual.len();
                    }
                }
            }
            assert_eq!(at, oracle.len());
            if bits == 64 {
                assert!(oracle.as_chunks::<8>().0.iter().any(|b| {
                    let v = f64::from_le_bytes(*b);
                    f64::from(v as f32) != v
                }));
            }
        }
    }
}
#[test]
fn valid24_in32_nonzero_padding_and_rf64_extent() {
    for name in ["padded24-wave", "padded24-rf64"] {
        let mut d = open(name);
        assert_eq!(
            d.spec().native,
            NativeEncoding::Integer {
                signed: true,
                container_bits: 32,
                valid_bits: 24
            }
        );
        if name.ends_with("rf64") {
            assert_eq!(d.spec().container, Container::Rf64);
        }
        drain_i32(&mut d, &expected_i32(name), 0);
    }
}
#[test]
fn empty_short_and_packet_edge_wave_eof_is_repeatable() {
    for n in [0, 1, 1151, 1152, 1153] {
        let name = format!("short-{n}");
        let mut d = open(&name);
        let end = drain_i32(&mut d, &expected_i32(&name), 0);
        let work = d.work();
        let mut dst = [0; 1];
        assert_eq!(
            d.read(d.segment(), Output::I32(&mut dst)).unwrap(),
            Read::End(end)
        );
        assert_eq!(d.work(), work);
    }
    assert!(matches!(
        Decoder::open(source(vec![]).0, Cancellation::default(), segment()),
        Err(Error::Invalid(_))
    ));
}
#[test]
fn accurate_repeated_seek_discard_suffix_and_generation_fences() {
    for name in [
        "wave-32-2.bin",
        "flac-32-8-known.wav",
        "flac-16-2-unknown.wav",
        "padded24-rf64",
    ] {
        let oracle = expected_i32(name);
        let mut d = open(name);
        for target in [
            0, 1, 15, 16, 17, 272, 273, 274, 1151, 1152, 1153, 4368, 4369, 4385, 4386, 0,
        ] {
            let old = d.segment();
            let receipt = d
                .seek(old, target, old.decode_generation + 1)
                .unwrap_or_else(|e| panic!("{name} seek {target}: {e:?}"));
            assert_eq!(d.position(), target);
            assert!(receipt.anchor_frame <= target);
            assert_eq!(receipt.discarded_frames, target - receipt.anchor_frame);
            let work = d.work();
            let mut out = vec![0; d.spec().channels];
            assert!(matches!(
                d.read(old, Output::I32(&mut out)),
                Err(Error::StaleGeneration)
            ));
            assert_eq!(work, d.work());
            let end = drain_i32(&mut d, &oracle, target);
            if target != 0 {
                assert_eq!(end.verification, Verification::NotWholeStreamAfterSeek);
            }
        }
    }
}
#[test]
fn float64_seek_matches_absolute_oracle_bits() {
    let name = "float-64-2.flac";
    let oracle = bytes(&format!("{name}.f64"));
    let mut d = open(name);
    for target in [0, 1151, 1152, 1153, 4385, 4386] {
        let seg = d.segment();
        d.seek(seg, target, seg.decode_generation + 1).unwrap();
        let mut out = [0f64; 2];
        match d.read(d.segment(), Output::F64(&mut out)).unwrap() {
            Read::Chunk(c) => {
                assert_eq!(c.start_frame, target);
                assert_eq!(
                    out.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(),
                    oracle[target as usize * 16..target as usize * 16 + 16]
                );
            }
            Read::End(_) => assert_eq!(target, 4386),
        }
    }
}
#[test]
fn cancellation_before_open_buffered_read_and_during_source_completion() {
    let cancel = Cancellation::default();
    cancel.request();
    assert!(matches!(
        Decoder::open(source(bytes("wave-16-1.bin")).0, cancel, segment()),
        Err(Error::Canceled)
    ));
    let cancel = Cancellation::default();
    let mut d = Decoder::open(source(bytes("wave-16-1.bin")).0, cancel.clone(), segment()).unwrap();
    cancel.request();
    let before = d.work();
    let mut out = [99; 1];
    assert!(matches!(
        d.read(d.segment(), Output::I32(&mut out)),
        Err(Error::Canceled)
    ));
    assert_eq!(out, [99]);
    assert_eq!(before, d.work());
    let (src, stats) = source(bytes("flac-32-8-known.wav"));
    let cancel = Cancellation::default();
    let mut d = Decoder::open(src, cancel.clone(), segment()).unwrap();
    stats.lock().unwrap().cancel_at = Some(0);
    let mut out = [0; 8];
    let mut witnessed = false;
    for _ in 0..4387 {
        match d.read(d.segment(), Output::I32(&mut out)) {
            Err(Error::Canceled) => {
                witnessed = true;
                break;
            }
            Ok(Read::Chunk(_)) => (),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(witnessed && cancel.is_requested());
}
#[test]
fn original_io_failure_sticky_and_never_becomes_eof() {
    let (src, stats) = source(bytes("flac-32-8-known.wav"));
    let mut d = Decoder::open(src, Cancellation::default(), segment()).unwrap();
    stats.lock().unwrap().fail_at = Some(0);
    let mut out = [0; 8];
    let mut failed = false;
    for _ in 0..4387 {
        match d.read(d.segment(), Output::I32(&mut out)) {
            Err(Error::Io(e)) => {
                assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
                assert_eq!(e.to_string(), "injected original read failure");
                failed = true;
                break;
            }
            Ok(Read::Chunk(_)) => (),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(failed);
    let before = stats.lock().unwrap().calls;
    assert!(matches!(
        d.read(d.segment(), Output::I32(&mut out)),
        Err(Error::Failed)
    ));
    assert!(matches!(d.seek(d.segment(), 0, 99), Err(Error::Failed)));
    assert_eq!(before, stats.lock().unwrap().calls);
}
#[test]
fn short_truncated_and_crc_damage_never_successfully_end() {
    for name in [
        "wave-16-1.bin",
        "padded24-rf64",
        "flac-16-2-known.wav",
        "flac-16-2-unknown.wav",
    ] {
        for remove in [1, 2, 17, 120] {
            let mut b = bytes(name);
            b.truncate(b.len() - remove);
            if let Ok(mut d) = Decoder::open(source(b).0, Cancellation::default(), segment()) {
                let mut out = vec![0; 257 * d.spec().channels];
                let mut error = false;
                for _ in 0..10000 {
                    match d.read(d.segment(), Output::I32(&mut out)) {
                        Err(_) => {
                            error = true;
                            break;
                        }
                        Ok(Read::End(_)) => panic!("truncated {name} ended successfully"),
                        _ => (),
                    }
                }
                assert!(error);
            }
        }
    }
    let mut b = bytes("flac-24-6-known.wav");
    let middle = b.len() / 2;
    b[middle] ^= 0x40;
    let mut d = open_data(b);
    let mut out = [0; 6];
    let mut failed = false;
    for _ in 0..5000 {
        match d.read(d.segment(), Output::I32(&mut out)) {
            Err(_) => {
                failed = true;
                break;
            }
            Ok(Read::End(_)) => panic!("CRC damage ended"),
            _ => (),
        }
    }
    assert!(failed);
}
#[test]
fn strict_wave_masks_partial_frames_multiple_data_and_count_conflicts() {
    let original = bytes("wave-16-6.bin");
    for mask in [0u32, 3, 0x3f | 0x600, 0x8000003f] {
        let mut b = original.clone();
        b[40..44].copy_from_slice(&mask.to_le_bytes());
        assert!(matches!(
            Decoder::open(source(b).0, Cancellation::default(), segment()),
            Err(Error::Unsupported(_))
        ));
    }
    let mut partial = bytes("wave-16-2.bin");
    partial.pop();
    let length = partial.len() as u32 - 8;
    partial[4..8].copy_from_slice(&length.to_le_bytes());
    assert!(Decoder::open(source(partial).0, Cancellation::default(), segment()).is_err());
    let mut multiple = bytes("wave-16-2.bin");
    multiple.extend_from_slice(b"data\0\0\0\0");
    let length = multiple.len() as u32 - 8;
    multiple[4..8].copy_from_slice(&length.to_le_bytes());
    assert!(matches!(
        Decoder::open(source(multiple).0, Cancellation::default(), segment()),
        Err(Error::Unsupported(_))
    ));
    let mut contradictory = bytes("padded24-rf64");
    contradictory[36..44].copy_from_slice(&999u64.to_le_bytes());
    assert!(matches!(
        Decoder::open(source(contradictory).0, Cancellation::default(), segment()),
        Err(Error::Invalid(_))
    ));
}
#[test]
fn bounded_output_read_and_wrong_shape_do_not_advance() {
    let (src, stats) = source(bytes("flac-32-8-known.wav"));
    let mut d = Decoder::open(src, Cancellation::default(), segment()).unwrap();
    let before = d.work();
    let mut oversized = vec![7; (MAX_OUTPUT_FRAMES + 1) * 8];
    assert!(matches!(
        d.read(d.segment(), Output::I32(&mut oversized)),
        Err(Error::WrongOutput)
    ));
    assert!(oversized.iter().all(|v| *v == 7));
    let mut wrong = [0f32; 8];
    assert!(matches!(
        d.read(d.segment(), Output::F32(&mut wrong)),
        Err(Error::WrongOutput)
    ));
    assert_eq!(before, d.work());
    assert!(matches!(
        d.seek(d.segment(), 4387, 99),
        Err(Error::SeekOutOfRange)
    ));
    assert_eq!(before, d.work());
    drain_i32(&mut d, &expected_i32("flac-32-8-known.wav"), 0);
    assert!(stats.lock().unwrap().largest <= MAX_READ_BYTES);
    assert!(d.work().largest_source_read <= MAX_READ_BYTES);
}
#[test]
fn content_not_extension_and_unsupported_content() {
    assert_eq!(
        open("flac-16-2-known.wav").spec().container,
        Container::Flac
    );
    assert_eq!(open("float-64-2.flac").spec().container, Container::Wave);
    assert!(matches!(
        Decoder::open(
            source(b"OggSunsupported".to_vec()).0,
            Cancellation::default(),
            segment()
        ),
        Err(Error::Unsupported(_))
    ));
}
#[test]
fn historical_exact_false_boundary_source_against_independent_oracle() {
    let name = "crc-zero-prefix-false-header.flac";
    let mut d = open(name);
    let oracle: Vec<i32> = bytes("crc-zero-prefix-false-header.f32")
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| {
            let v = f32::from_le_bytes(*b);
            (f64::from(v) * 2147483648.0) as i32
        })
        .collect();
    drain_i32(&mut d, &oracle, 0);
}
#[test]
fn checked_rational_conversion_and_overflow() {
    assert_eq!(
        Rational {
            numerator: 1,
            denominator: 1000
        }
        .ticks_to_frames(1, 44100)
        .unwrap(),
        44
    );
    assert_eq!(
        Rational {
            numerator: 1,
            denominator: 44100
        }
        .ticks_to_frames(123456, 44100)
        .unwrap(),
        123456
    );
    assert!(matches!(
        Rational {
            numerator: u32::MAX,
            denominator: 1
        }
        .ticks_to_frames(u64::MAX, u32::MAX),
        Err(Error::Limit(_))
    ));
    assert!(
        Rational {
            numerator: 1,
            denominator: 0
        }
        .ticks_to_frames(1, 48000)
        .is_err()
    );
}

#[test]
fn technical_probe_matches_decode_and_never_admits_metadata_as_source() {
    for name in ["flac-16-2-known.wav", "float-64-2.flac", "padded24-rf64"] {
        let p = probe(source(bytes(name)).0, Cancellation::default()).unwrap();
        let d = open(name);
        assert_eq!(&p.stream, d.spec());
        assert_eq!(&p.identity, d.identity());
        assert_eq!(p.text_metadata, MetadataAvailability::NotProvidedByDecoder);
    }
}

#[test]
fn flac_metadata_mask_conflict_and_header_budget_fail_before_decode() {
    let base = bytes("flac-16-2-known.wav");
    let make = |mask: &str| {
        let mut comment = Vec::new();
        comment.extend_from_slice(&0u32.to_le_bytes());
        comment.extend_from_slice(&1u32.to_le_bytes());
        let value = format!("WAVEFORMATEXTENSIBLE_CHANNEL_MASK={mask}");
        comment.extend_from_slice(&(value.len() as u32).to_le_bytes());
        comment.extend_from_slice(value.as_bytes());
        let mut b = base[..42].to_vec();
        b[4] = 0;
        b.push(132);
        let len = (comment.len() as u32).to_be_bytes();
        b.extend_from_slice(&len[1..]);
        b.extend_from_slice(&comment);
        b.extend_from_slice(&base[42..]);
        b
    };
    assert!(Decoder::open(source(make("0x3")).0, Cancellation::default(), segment()).is_ok());
    assert!(matches!(
        Decoder::open(source(make("0x4")).0, Cancellation::default(), segment()),
        Err(Error::Unsupported(_))
    ));
    let mut huge = base[..42].to_vec();
    huge[4] = 0;
    huge.extend_from_slice(&[129, 4, 0, 0]);
    huge.resize(42 + 4 + 256 * 1024, 0);
    huge.extend_from_slice(&base[42..]);
    assert!(matches!(
        Decoder::open(source(huge).0, Cancellation::default(), segment()),
        Err(Error::Limit(_))
    ));
}

#[test]
fn flac_configuration_change_fails_visibly_without_pcm_publication() {
    let mut b = bytes("flac-16-2-known.wav");
    // The first packet's explicit sample-width tag contradicts STREAMINFO.
    // Admission succeeds; the independent packet configuration guard refuses.
    b[45] = 0x1c;
    let mut d = open_data(b);
    let mut dst = [777; 2];
    assert!(d.read(d.segment(), Output::I32(&mut dst)).is_err());
    assert_eq!(dst, [777; 2]);
    assert_eq!(d.position(), 0);
}

#[test]
fn oversized_encoded_input_stops_at_read_budget_and_remains_failed() {
    let base = bytes("flac-16-2-known.wav");
    let mut b = base[..42].to_vec();
    // Valid first frame header followed by an unterminated/corrupt body.
    b.extend_from_slice(&base[42..52]);
    b.resize(MAX_PACKET_BYTES + 512 * 1024, 0);
    let (src, stats) = source(b);
    let mut d = Decoder::open(src, Cancellation::default(), segment()).unwrap();
    let mut dst = [0; 2];
    assert!(d.read(d.segment(), Output::I32(&mut dst)).is_err());
    assert!(
        d.work().source_view_bytes
            <= MAX_PACKET_BYTES as u64 + MAX_HEADER_BYTES + 2 * MAX_READ_BYTES as u64
    );
    assert!(stats.lock().unwrap().largest <= MAX_READ_BYTES);
    let before = d.work();
    assert!(matches!(
        d.read(d.segment(), Output::I32(&mut dst)),
        Err(Error::Failed)
    ));
    assert_eq!(before, d.work());
}

#[test]
fn nonfinite_float_refused_without_a_chunk_or_position_advance() {
    let mut b = bytes("float-64-2.flac");
    b[68..76].copy_from_slice(&f64::NAN.to_le_bytes());
    let mut d = open_data(b);
    let mut dst = [0.0; 2];
    assert!(matches!(
        d.read(d.segment(), Output::F64(&mut dst)),
        Err(Error::Invalid(_))
    ));
    assert_eq!(d.position(), 0);
}

#[test]
fn rf64_sparse_64bit_size_and_late_sample_position_without_track_buffering() {
    struct Sparse {
        header: Vec<u8>,
        frames: u64,
        stats: Arc<Mutex<Stats>>,
    }
    impl AdmittedSource for Sparse {
        fn identity(&self) -> SourceIdentity {
            SourceIdentity {
                object_key: b"sparse-64bit-fixture".to_vec(),
                size: self.byte_len(),
                modification_ns: 0,
            }
        }
        fn byte_len(&self) -> u64 {
            104 + self.frames * 8
        }
        fn read_exact_at(
            &mut self,
            offset: u64,
            dst: &mut [u8],
            cancel: &Cancellation,
        ) -> io::Result<()> {
            cancel.check()?;
            let mut stats = self.stats.lock().unwrap();
            stats.calls += 1;
            stats.largest = stats.largest.max(dst.len());
            if offset + dst.len() as u64 > self.byte_len() {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
            }
            for (i, byte) in dst.iter_mut().enumerate() {
                let pos = offset + i as u64;
                *byte = if pos < 104 {
                    self.header[pos as usize]
                } else {
                    let sample = (pos - 104) / 4;
                    let frame = sample / 2;
                    let channel = sample % 2;
                    let value = ((frame % 65536) as i32) << 8;
                    let value = if channel == 0 { value } else { -value };
                    let value = value | 0xa5;
                    value.to_le_bytes()[((pos - 104) % 4) as usize]
                };
            }
            Ok(())
        }
    }
    let frames = (1u64 << 32) + 3;
    let len = 104 + frames * 8;
    let mut header = bytes("padded24-rf64")[..104].to_vec();
    header[20..28].copy_from_slice(&(len - 8).to_le_bytes());
    header[28..36].copy_from_slice(&(frames * 8).to_le_bytes());
    header[36..44].copy_from_slice(&frames.to_le_bytes());
    let stats = Arc::new(Mutex::new(Stats::default()));
    let src = Sparse {
        header,
        frames,
        stats: stats.clone(),
    };
    let mut d = Decoder::open(Box::new(src), Cancellation::default(), segment()).unwrap();
    assert_eq!(d.spec().declared_frames, Some(frames));
    for target in [(1u64 << 32) - 1, 1u64 << 32, frames - 1, frames] {
        let seg = d.segment();
        d.seek(seg, target, seg.decode_generation + 1).unwrap();
        let mut dst = [0; 2];
        match d.read(d.segment(), Output::I32(&mut dst)).unwrap() {
            Read::Chunk(c) => {
                let v = ((target % 65536) as i32) << 8;
                assert_eq!(c.start_frame, target);
                assert_eq!(dst, [v, -v]);
            }
            Read::End(e) => {
                assert_eq!(target, frames);
                assert_eq!(e.observed_frames, frames);
            }
        }
    }
    assert!(d.work().source_view_bytes < 128 * 1024);
    assert!(stats.lock().unwrap().largest <= MAX_READ_BYTES);
}

#[test]
fn empty_flac_refused_and_missing_md5_remain_honest() {
    let mut b = bytes("flac-16-2-unknown.wav");
    b[26..42].fill(0);
    let empty = b[..42].to_vec();
    // The pinned demuxer requires a first FLAC frame. A header-only source is
    // refused; do not manufacture clean EOF by catching UnexpectedEof.
    assert!(matches!(
        Decoder::open(source(empty).0, Cancellation::default(), segment()),
        Err(Error::Backend(_))
    ));
    let mut d = open_data(b);
    assert_eq!(d.spec().declared_frames, None);
    assert_eq!(d.observed_total(), None);
    let end = drain_i32(&mut d, &expected_i32("flac-16-2-unknown.wav"), 0);
    assert_eq!(end.verification, Verification::Unavailable);
    assert_eq!(d.observed_total(), Some(4386));
}

#[test]
fn sample_timebase_44100_and_96000_seek_retains_exact_frames() {
    for rate in [44100u32, 96000] {
        let name = "wave-32-2.bin";
        let mut b = bytes(name);
        b[24..28].copy_from_slice(&rate.to_le_bytes());
        b[28..32].copy_from_slice(&(rate * 8).to_le_bytes());
        let mut d = open_data(b);
        assert_eq!(d.spec().sample_rate, rate);
        assert_eq!(
            d.spec().time_base,
            Rational {
                numerator: 1,
                denominator: rate
            }
        );
        let seg = d.segment();
        d.seek(seg, 1152, seg.decode_generation + 1).unwrap();
        drain_i32(&mut d, &expected_i32(name), 1152);
        let name = "flac-16-2-known.wav";
        let mut b = bytes(name);
        let word = u64::from_be_bytes(b[18..26].try_into().unwrap());
        b[18..26].copy_from_slice(
            &((word & ((1u64 << 44) - 1)) | (u64::from(rate) << 44)).to_be_bytes(),
        );
        let mut d = open_data(b);
        assert_eq!(d.spec().sample_rate, rate);
        let seg = d.segment();
        d.seek(seg, 273, seg.decode_generation + 1).unwrap();
        drain_i32(&mut d, &expected_i32(name), 273);
    }
}

#[test]
fn identity_extent_mismatch_is_refused_before_any_read() {
    struct Mismatch;
    impl AdmittedSource for Mismatch {
        fn identity(&self) -> SourceIdentity {
            SourceIdentity {
                object_key: vec![1],
                size: 4,
                modification_ns: 0,
            }
        }
        fn byte_len(&self) -> u64 {
            5
        }
        fn read_exact_at(&mut self, _: u64, _: &mut [u8], _: &Cancellation) -> io::Result<()> {
            panic!("admission must reject before I/O")
        }
    }
    assert!(matches!(
        Decoder::open(Box::new(Mismatch), Cancellation::default(), segment()),
        Err(Error::Invalid(_))
    ));
}
