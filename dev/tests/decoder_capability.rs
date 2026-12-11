// GPL-3.0-only. Maintained copy of the r3 capability tests; historical source stays sealed.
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
    ranges: Vec<(u64, usize)>,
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
        s.ranges.push((offset, dst.len()));
        s.largest = s.largest.max(dst.len());
        if s.cancel_at.is_some_and(|at| offset >= at) {
            cancel.request();
            return cancel.check();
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
fn strict_wave_masks_partial_frames_multiple_data_and_count_conflicts() {
    let original = bytes("wave-16-6.bin");
    for mask in [0u32, 3, 0x8000003f] {
        let mut b = original.clone();
        b[40..44].copy_from_slice(&mask.to_le_bytes());
        assert!(matches!(
            Decoder::open(source(b).0, Cancellation::default(), segment()),
            Err(Error::Unsupported(_))
        ), "invalid mask {mask:#010x} was admitted");
    }
    let mut with_excess_positions = original;
    with_excess_positions[40..44].copy_from_slice(&(0x3fu32 | 0x600).to_le_bytes());
    let mut decoder = open_data(with_excess_positions);
    assert_eq!(decoder.spec().channel_mask, 0x3f);
    drain_i32(&mut decoder, &expected_i32("wave-16-6.bin"), 0);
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

#[test]
fn accurate_repeated_seek_discard_suffix_and_generation_fences() {
    for name in ["wave-32-2.bin", "padded24-rf64"] {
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
    let (src, stats) = source(bytes("wave-32-6.bin"));
    let cancel = Cancellation::default();
    let mut d = Decoder::open(src, cancel.clone(), segment()).unwrap();
    stats.lock().unwrap().cancel_at = Some(0);
    let mut out = [0; 6];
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
    let (src, stats) = source(bytes("wave-32-6.bin"));
    let mut d = Decoder::open(src, Cancellation::default(), segment()).unwrap();
    stats.lock().unwrap().fail_at = Some(0);
    let mut out = [0; 6];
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
fn bounded_output_read_and_wrong_shape_do_not_advance() {
    let (src, stats) = source(bytes("wave-32-6.bin"));
    let mut d = Decoder::open(src, Cancellation::default(), segment()).unwrap();
    let before = d.work();
    let mut oversized = vec![7; (MAX_OUTPUT_FRAMES + 1) * 6];
    assert!(matches!(
        d.read(d.segment(), Output::I32(&mut oversized)),
        Err(Error::WrongOutput)
    ));
    assert!(oversized.iter().all(|v| *v == 7));
    let mut wrong = [0f32; 6];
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
    drain_i32(&mut d, &expected_i32("wave-32-6.bin"), 0);
    assert!(stats.lock().unwrap().largest <= MAX_READ_BYTES);
    assert!(d.work().largest_source_read <= MAX_READ_BYTES);
}

struct HeaderOnlySource {
    inner: Box<dyn AdmittedSource>,
    dropped: Arc<std::sync::atomic::AtomicUsize>,
}
impl AdmittedSource for HeaderOnlySource {
    fn identity(&self) -> SourceIdentity {
        self.inner.identity()
    }
    fn byte_len(&self) -> u64 {
        self.inner.byte_len()
    }
    fn read_exact_at(
        &mut self,
        offset: u64,
        dst: &mut [u8],
        cancel: &Cancellation,
    ) -> io::Result<()> {
        assert!(
            offset + dst.len() as u64 <= 42,
            "unqualified FLAC touched encoded audio"
        );
        self.inner.read_exact_at(offset, dst, cancel)
    }
}
impl Drop for HeaderOnlySource {
    fn drop(&mut self) {
        self.dropped
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}
fn assert_flac_fenced(data: Vec<u8>) {
    let (inner, stats) = source(data);
    let dropped = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let guarded = HeaderOnlySource {
        inner,
        dropped: dropped.clone(),
    };
    let error = match Decoder::open(Box::new(guarded), Cancellation::default(), segment()) {
        Err(e) => e,
        Ok(_) => panic!("unqualified native FLAC acquired a decode session"),
    };
    match &error {
        Error::CapabilityUnavailable(decision) => {
            assert_eq!(*decision, decode_capability(Container::Flac));
            assert_eq!(decision.revision, 3);
            assert_eq!(decision.symphonia_version, "0.6.1");
            assert_eq!(decision.route, BackendRoute::QualifiedOptionalFfmpeg);
            assert_eq!(
                decision.availability,
                DecodeAvailability::Unavailable(UnavailableReason::NativeFlacUnqualifiedF1F2F3)
            );
        }
        other => panic!("unexpected refusal: {other:?}"),
    }
    assert!(error.to_string().contains("F1/F2/F3"));
    assert!(error.to_string().contains("not yet qualified"));
    assert_eq!(dropped.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(stats.lock().unwrap().ranges, vec![(0, 4), (4, 38)]);
}
fn review_bytes(name: &str) -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../dev/artifacts/decoder-symphonia-review-20261018-r1");
    std::fs::read(dir.join(name)).unwrap()
}

#[test]
fn all_native_flac_profiles_and_three_review_findings_are_fenced_before_audio() {
    for (bits, c) in [(4, 1), (8, 2), (12, 1), (16, 2), (24, 6), (32, 8)] {
        for unknown in [false, true] {
            assert_flac_fenced(bytes(&format!(
                "flac-{bits}-{c}-{}.wav",
                if unknown { "unknown" } else { "known" }
            )));
        }
    }
    assert_flac_fenced(bytes("crc-zero-prefix-false-header.flac"));
    for name in [
        "left-side-32.flac",
        "mid-side-32.flac",
        "truncated-unknown-no-md5.flac",
        "trailing-partial-unknown-no-md5.flac",
    ] {
        assert_flac_fenced(review_bytes(name));
    }
}

#[test]
fn technical_flac_recognition_does_not_construct_or_admit_a_decoder() {
    for name in [
        "flac-4-1-known.wav",
        "flac-24-6-unknown.wav",
        "flac-32-8-known.wav",
    ] {
        let (inner, stats) = source(bytes(name));
        let dropped = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let result = probe(
            Box::new(HeaderOnlySource {
                inner,
                dropped: dropped.clone(),
            }),
            Cancellation::default(),
        )
        .unwrap();
        assert_eq!(result.stream.container, Container::Flac);
        assert_eq!(result.capability_revision, CAPABILITY_REVISION);
        assert_eq!(result.decode_capability, decode_capability(Container::Flac));
        assert_eq!(
            result.text_metadata,
            MetadataAvailability::NotProvidedByDecoder
        );
        assert_eq!(
            result.stream.declared_frames,
            if name.contains("unknown") {
                None
            } else {
                Some(4386)
            }
        );
        assert_eq!(dropped.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(stats.lock().unwrap().ranges, vec![(0, 4), (4, 38)]);
    }
    // Header-only recognition is not a successful empty decode/EOF.
    let header = bytes("flac-16-2-known.wav")[..42].to_vec();
    let result = probe(source(header.clone()).0, Cancellation::default()).unwrap();
    assert_eq!(
        result.decode_capability.availability,
        DecodeAvailability::Unavailable(UnavailableReason::NativeFlacUnqualifiedF1F2F3)
    );
    assert_flac_fenced(header);
}

#[test]
fn forged_probe_result_cannot_bypass_open_content_policy() {
    let name = "flac-32-8-known.wav";
    let mut result = probe(source(bytes(name)).0, Cancellation::default()).unwrap();
    result.stream.container = Container::Wave;
    result.decode_capability = decode_capability(Container::Wave);
    assert_eq!(
        result.decode_capability.availability,
        DecodeAvailability::Available
    );
    // Open takes an admitted source, not the caller-modified descriptive result.
    assert_flac_fenced(bytes(name));
}

#[test]
fn missing_unqualified_ffmpeg_keeps_wav_rf64_independent_and_exact() {
    assert_flac_fenced(review_bytes("left-side-32.flac"));
    for name in ["wave-32-2.bin", "padded24-rf64"] {
        let p = probe(source(bytes(name)).0, Cancellation::default()).unwrap();
        assert_eq!(p.decode_capability.route, BackendRoute::SymphoniaPcm);
        assert_eq!(
            p.decode_capability.availability,
            DecodeAvailability::Available
        );
        let mut d = open(name);
        assert_eq!(&p.stream, d.spec());
        assert_eq!(&p.identity, d.identity());
        drain_i32(&mut d, &expected_i32(name), 0);
    }
    // Misleading suffix is not a FLAC decode admission: actual float WAV works.
    let p = probe(source(bytes("float-64-2.flac")).0, Cancellation::default()).unwrap();
    assert_eq!(p.stream.container, Container::Wave);
    assert_eq!(
        p.decode_capability.availability,
        DecodeAvailability::Available
    );
}

#[test]
fn arbitrary_probe_io_cancel_and_unsupported_errors_do_not_select_ffmpeg() {
    let (src, stats) = source(bytes("wave-32-6.bin"));
    stats.lock().unwrap().fail_at = Some(0);
    assert!(matches!(
        Decoder::open(src, Cancellation::default(), segment()),
        Err(Error::Io(_))
    ));
    let cancel = Cancellation::default();
    cancel.request();
    assert!(matches!(
        Decoder::open(
            source(review_bytes("mid-side-32.flac")).0,
            cancel,
            segment()
        ),
        Err(Error::Canceled)
    ));
    assert!(matches!(
        probe(
            source(b"OggSunsupported".to_vec()).0,
            Cancellation::default()
        ),
        Err(Error::Invalid("truncated encoded extent"))
    ));
    let mut invalid = bytes("wave-16-2.bin");
    invalid[40..44].copy_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        Decoder::open(source(invalid).0, Cancellation::default(), segment()),
        Err(Error::Unsupported(_))
    ));
}

#[test]
fn post_output_read_failure_stays_terminal_without_restart_or_alternate() {
    let name = "wave-32-6.bin";
    let (src, stats) = source(bytes(name));
    let mut d = Decoder::open(src, Cancellation::default(), segment()).unwrap();
    let mut dst = vec![0; 1152 * 6];
    let first = d.read(d.segment(), Output::I32(&mut dst)).unwrap();
    assert!(matches!(first, Read::Chunk(_)));
    assert!(d.position() > 0);
    stats.lock().unwrap().fail_at = Some(0);
    let mut saw_error = false;
    for _ in 0..5 {
        let old = d.position();
        match d.read(d.segment(), Output::I32(&mut dst)) {
            Ok(Read::Chunk(_)) => (),
            Err(Error::Io(e)) => {
                assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
                assert_eq!(d.position(), old);
                saw_error = true;
                break;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(saw_error);
    let calls = stats.lock().unwrap().calls;
    let position = d.position();
    assert!(matches!(
        d.read(d.segment(), Output::I32(&mut dst)),
        Err(Error::Failed)
    ));
    assert!(matches!(d.seek(d.segment(), 0, 99), Err(Error::Failed)));
    assert_eq!(position, d.position());
    assert_eq!(calls, stats.lock().unwrap().calls);
}

#[test]
fn truncated_pcm_containers_fail_instead_of_routing_or_shortened_eof() {
    for name in ["wave-16-1.bin", "float-64-2.flac", "padded24-rf64"] {
        for remove in [1, 2, 17, 120] {
            let mut b = bytes(name);
            b.truncate(b.len() - remove);
            assert!(matches!(
                Decoder::open(source(b).0, Cancellation::default(), segment()),
                Err(Error::Invalid(_))
            ));
        }
    }
}

fn drain_native_bytes(d: &mut Decoder) -> Vec<u8> {
    let c = d.spec().channels;
    let mut actual = Vec::new();
    let mut i = vec![0i32; 127 * c];
    let mut f = vec![0f32; 127 * c];
    let mut g = vec![0f64; 127 * c];
    for _ in 0..100 {
        let result = match d.spec().native.representation() {
            Representation::I32 => d.read(d.segment(), Output::I32(&mut i)),
            Representation::F32 => d.read(d.segment(), Output::F32(&mut f)),
            Representation::F64 => d.read(d.segment(), Output::F64(&mut g)),
        }
        .unwrap();
        match result {
            Read::Chunk(chunk) => match d.spec().native.representation() {
                Representation::I32 => {
                    actual.extend(i[..chunk.frames * c].iter().flat_map(|v| v.to_le_bytes()))
                }
                Representation::F32 => {
                    actual.extend(f[..chunk.frames * c].iter().flat_map(|v| v.to_le_bytes()))
                }
                Representation::F64 => {
                    actual.extend(g[..chunk.frames * c].iter().flat_map(|v| v.to_le_bytes()))
                }
            },
            Read::End(end) => {
                assert_eq!(end.observed_frames, 4386);
                return actual;
            }
        }
    }
    panic!("bounded fixture did not finish")
}
fn basic_wave(ext: &[u8], cbsize: bool) -> Vec<u8> {
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&ext[44..46]);
    fmt.extend_from_slice(&ext[22..36]);
    if cbsize {
        fmt.extend_from_slice(&[0, 0]);
    }
    let mut chunks = b"fmt ".to_vec();
    chunks.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    chunks.extend_from_slice(&fmt);
    chunks.extend_from_slice(&ext[60..]);
    let mut result = b"RIFF".to_vec();
    result.extend_from_slice(&(chunks.len() as u32 + 4).to_le_bytes());
    result.extend_from_slice(b"WAVE");
    result.extend_from_slice(&chunks);
    result
}
fn rf64_wave(wave: &[u8]) -> Vec<u8> {
    let data = u32::from_le_bytes(wave[64..68].try_into().unwrap()) as u64;
    let align = u16::from_le_bytes(wave[32..34].try_into().unwrap()) as u64;
    let mut result = b"RF64\xff\xff\xff\xffWAVEds64".to_vec();
    result.extend_from_slice(&28u32.to_le_bytes());
    result.extend_from_slice(&(wave.len() as u64 + 36 - 8).to_le_bytes());
    result.extend_from_slice(&data.to_le_bytes());
    result.extend_from_slice(&(data / align).to_le_bytes());
    result.extend_from_slice(&0u32.to_le_bytes());
    result.extend_from_slice(&wave[12..]);
    result[100..104].fill(255);
    result
}

#[test]
fn basic_pcm_and_float_fmt_variants_preserve_native_bits() {
    for (bits, float) in [
        (8, false),
        (16, false),
        (24, false),
        (32, false),
        (32, true),
        (64, true),
    ] {
        for c in [1, 2] {
            let name = if float {
                format!("float-{bits}-{c}.flac")
            } else {
                format!("wave-{bits}-{c}.bin")
            };
            let suffix = if float {
                format!("f{bits}")
            } else {
                "i32".to_string()
            };
            let oracle = bytes(&format!("{name}.{suffix}"));
            for cbsize in [false, true] {
                let mut d = open_data(basic_wave(&bytes(&name), cbsize));
                assert_eq!(d.spec().container, Container::Wave);
                assert_eq!(drain_native_bytes(&mut d), oracle);
            }
        }
    }
}

#[test]
fn rf64_integer_and_float_scalar_layout_matrix_preserves_bits() {
    for (bits, float) in [
        (8, false),
        (16, false),
        (24, false),
        (32, false),
        (32, true),
        (64, true),
    ] {
        for c in [1, 2, if float { 8 } else { 6 }] {
            let name = if float {
                format!("float-{bits}-{c}.flac")
            } else {
                format!("wave-{bits}-{c}.bin")
            };
            let suffix = if float {
                format!("f{bits}")
            } else {
                "i32".to_string()
            };
            let oracle = bytes(&format!("{name}.{suffix}"));
            let mut d = open_data(rf64_wave(&bytes(&name)));
            assert_eq!(d.spec().container, Container::Rf64);
            assert_eq!(drain_native_bytes(&mut d), oracle);
        }
    }
}

#[test]
fn wav_source_timebase_44100_and_96000_seek_remains_exact() {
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
    }
}
