// GPL-3.0-only. Focused contract tests; fixtures are original CC0 synthetic PCM.
use kouphonic_decoder_core::*;
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

fn segment() -> Segment {
    Segment {
        source_generation: 7,
        decode_generation: 0,
        track_segment: 11,
        handoff_ticket: Some(5),
    }
}
fn packet() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../dev/artifacts/decoder-symphonia-expansion-20261018-r1")
}
struct Source {
    bytes: Vec<u8>,
    reads: Arc<AtomicUsize>,
    cancel_after: Option<usize>,
    fail_after: Option<usize>,
}
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"synthetic-wrong-extension.flac".to_vec(),
            size: self.bytes.len() as u64,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        assert!(dst.len() <= MAX_READ_BYTES);
        let n = self.reads.fetch_add(1, Ordering::SeqCst);
        if self.cancel_after.is_some_and(|v| n >= v) {
            cancel.request();
            // A completed Other I/O failure remains authoritative even when
            // cancellation is requested; only Interrupted denotes cancellation.
            return Err(io::Error::other("synthetic completed canceled read"));
        }
        if self.fail_after.is_some_and(|v| n >= v) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "synthetic source failure",
            ));
        }
        let range = self
            .bytes
            .get(at as usize..at as usize + dst.len())
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        dst.copy_from_slice(range);
        Ok(())
    }
}
fn source(bytes: Vec<u8>) -> Box<dyn AdmittedSource> {
    Box::new(Source {
        bytes,
        reads: Arc::default(),
        cancel_after: None,
        fail_after: None,
    })
}
fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(packet().join("fixtures-r2").join(name)).unwrap()
}
fn decoder(name: &str) -> Decoder {
    Decoder::open(source(fixture(name)), Cancellation::default(), segment())
        .unwrap_or_else(|e| panic!("{name}: {e:?}"))
}
fn drain(d: &mut Decoder) -> Vec<f64> {
    let mut all = Vec::new();
    let channels = d.spec().channels;
    let mut dst = vec![0.; 127 * channels];
    for _ in 0..10000 {
        match d
            .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst))
            .unwrap()
        {
            Read::Chunk(c) => {
                assert_eq!(c.start_frame as usize * channels, all.len());
                assert!(c.frames > 0);
                all.extend_from_slice(&dst[..c.frames * channels]);
            }
            Read::End(e) => {
                assert_eq!(e.observed_frames as usize * channels, all.len());
                return all;
            }
        }
    }
    panic!("unbounded drain")
}
const MP3: &[(&str, u32, usize, usize)] = &[
    ("mp3-cbr", 44100, 2, 32768),
    ("mp3-vbr", 48000, 2, 5009),
    ("mp3-mpeg2", 22050, 1, 5009),
    ("mp3-mpeg25", 11025, 1, 5009),
    ("mp3-short", 44100, 2, 1),
    ("mp3-boundary", 44100, 1, 1152),
    ("mp3-partial", 44100, 2, 1153),
];
const VORBIS: &[(&str, u32, usize, usize)] = &[
    ("vorbis-stereo", 48000, 2, 32768),
    ("vorbis-short", 44100, 1, 1),
    ("vorbis-partial", 44100, 2, 1153),
    ("vorbis-96k", 96000, 2, 5009),
    ("vorbis-3", 48000, 3, 5009),
    ("vorbis-4", 48000, 4, 5009),
    ("vorbis-5", 48000, 5, 5009),
    ("vorbis-6", 48000, 6, 5009),
    ("vorbis-7", 48000, 7, 5009),
    ("vorbis-8", 48000, 8, 5009),
];
fn oracle_matrix(cases: &[(&str, u32, usize, usize)], ext: &str) {
    for &(name, rate, channels, frames) in cases {
        let mut d = decoder(&format!("{name}.{ext}"));
        assert_eq!(d.spec().sample_rate, rate);
        assert_eq!(d.spec().channels, channels);
        assert_eq!(d.spec().native, NativeEncoding::F32);
        let actual = drain(&mut d);
        assert_eq!(actual.len(), frames * channels, "{name} count");
        let bytes = fixture(&format!("{name}.f32"));
        let expected: Vec<_> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b) as f64)
            .collect();
        assert_eq!(actual.len(), expected.len());
        // Supported mono/stereo have identical order in both decoders.
        let max = actual
            .iter()
            .zip(&expected)
            .map(|(a, b)| (a - b).abs())
            .fold(0f64, f64::max);
        println!("ORACLE {name} frames={frames} channels={channels} max_absolute={max}");
        assert!(max <= 4e-5, "{name}: max {max}");
        let work = d.work();
        assert!(work.largest_source_read <= MAX_READ_BYTES);
        assert!(matches!(
            d.read_precision(
                d.segment(),
                Precision::ForceF64,
                Output::F64(&mut vec![0.; channels])
            )
            .unwrap(),
            Read::End(_)
        ));
    }
}
#[test]
fn mp3_independent_pcm_trim_and_native_precision() {
    oracle_matrix(MP3, "mp3");
}
#[test]
fn vorbis_independent_pcm_granules_and_semantic_order() {
    oracle_matrix(&VORBIS[..4], "ogg");
}
#[test]
fn aiff_endian_profiles_exact_formula() {
    for kind in ["AIFF", "NONE", "sowt"] {
        for bits in [8, 16, 24, 32] {
            let mut d = decoder(&format!("aiff-{kind}-{bits}.aif"));
            let actual = drain(&mut d);
            assert_eq!(actual.len(), 2307 * 2);
            for n in 0..2307 {
                for ch in 0..2 {
                    let x =
                        ((n * 193 + ch * 997 + 137) as i64 % (1i64 << bits)) - (1i64 << (bits - 1));
                    assert_eq!(actual[n * 2 + ch], x as f64 / (1u64 << (bits - 1)) as f64);
                }
            }
        }
    }
}
#[test]
fn compressed_seek_packet_edges_and_generation() {
    for (name, ext, total) in [
        ("mp3-cbr", "mp3", 32768),
        ("mp3-vbr", "mp3", 5009),
        ("mp3-mpeg2", "mp3", 5009),
        ("mp3-short", "mp3", 1),
        ("vorbis-stereo", "ogg", 32768),
        ("vorbis-short", "ogg", 1),
        ("vorbis-partial", "ogg", 1153),
    ] {
        let file = format!("{name}.{ext}");
        let reference = drain(&mut decoder(&file));
        let mut d = decoder(&file);
        let channels = d.spec().channels;
        let targets: Vec<_> = [
            0,
            1,
            575,
            576,
            577,
            1104,
            1105,
            1151,
            1152,
            1153,
            total - 1,
            total,
            0,
        ]
        .into_iter()
        .filter(|n| *n <= total)
        .collect();
        for (generation, target) in targets.into_iter().enumerate() {
            let old = d.segment();
            let receipt = d.seek(old, target, (generation + 1) as u64).unwrap();
            assert_eq!(receipt.anchor_frame, 0);
            assert_eq!(d.position(), target);
            let mut dst = vec![0.; 113 * channels];
            assert!(matches!(
                d.read_precision(old, Precision::ForceF64, Output::F64(&mut dst)),
                Err(Error::StaleGeneration)
            ));
            let mut actual = Vec::new();
            while let Read::Chunk(c) = d
                .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst))
                .unwrap()
            {
                assert_eq!(
                    c.start_frame,
                    target + actual.len() as u64 / channels as u64
                );
                actual.extend_from_slice(&dst[..c.frames * channels]);
            }
            assert_eq!(
                actual,
                &reference[target as usize * channels..],
                "{name} seek {target}"
            );
        }
    }
}
fn wave(bits: u16, valid: u16, tag: u16, data: &[u8]) -> Vec<u8> {
    let fmt = if valid == bits {
        let mut b = Vec::new();
        b.extend(tag.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(48000u32.to_le_bytes());
        b.extend((48000u32 * bits as u32 / 8).to_le_bytes());
        b.extend((bits / 8).to_le_bytes());
        b.extend(bits.to_le_bytes());
        b
    } else {
        let mut b = vec![];
        b.extend(0xfffeu16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(48000u32.to_le_bytes());
        b.extend((48000u32 * bits as u32 / 8).to_le_bytes());
        b.extend((bits / 8).to_le_bytes());
        b.extend(bits.to_le_bytes());
        b.extend(22u16.to_le_bytes());
        b.extend(valid.to_le_bytes());
        b.extend(4u32.to_le_bytes());
        b.extend((tag as u32).to_le_bytes());
        b.extend([0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
        b
    };
    let mut body = b"WAVEfmt ".to_vec();
    body.extend((fmt.len() as u32).to_le_bytes());
    body.extend(fmt);
    body.extend(b"data");
    body.extend((data.len() as u32).to_le_bytes());
    body.extend(data);
    if !data.len().is_multiple_of(2) {
        body.push(0);
    }
    let mut b = b"RIFF".to_vec();
    b.extend((body.len() as u32).to_le_bytes());
    b.extend(body);
    b
}
#[test]
fn precision_first_destination_values_and_padding() {
    for (bits, valid) in [(16, 16), (24, 24), (32, 24), (32, 32)] {
        let values = [
            i32::MIN,
            i32::MIN + 256,
            -512,
            -256,
            0,
            256,
            0x7ffffe00,
            0x7fffff00,
        ];
        let mut data = vec![];
        for x in values {
            let x = if bits == 32 && valid == 24 { x | 91 } else { x };
            data.extend(&x.to_le_bytes()[(4 - bits / 8) as usize..]);
        }
        let mut d = Decoder::open(
            source(wave(bits, valid, 1, &data)),
            Cancellation::default(),
            segment(),
        )
        .unwrap();
        let mut out = [0.; 8];
        d.read_precision(segment(), Precision::ForceF64, Output::F64(&mut out))
            .unwrap();
        for (i, x) in values.into_iter().enumerate() {
            let shift = 32 - valid;
            let expected = (x >> shift) << shift;
            assert_eq!(out[i], f64::from(expected) / 2147483648.0);
        }
        assert_eq!(
            d.spec().native,
            NativeEncoding::Integer {
                signed: true,
                container_bits: bits as u8,
                valid_bits: valid as u8
            }
        );
    }
    for (bits, data, expected) in [
        (
            32,
            [-0.0f32, 0.1, 1.125, -1.25]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>(),
            [-0.0f64, f64::from(0.1f32), 1.125, -1.25],
        ),
        (
            64,
            [-0.0f64, 1. + 2f64.powi(-45), 1.125, -1.25]
                .into_iter()
                .flat_map(f64::to_le_bytes)
                .collect::<Vec<_>>(),
            [-0.0, 1. + 2f64.powi(-45), 1.125, -1.25],
        ),
    ] {
        let mut d = Decoder::open(
            source(wave(bits, bits, 3, &data)),
            Cancellation::default(),
            segment(),
        )
        .unwrap();
        let mut out = [0.; 4];
        d.read_precision(segment(), Precision::ForceF64, Output::F64(&mut out))
            .unwrap();
        assert_eq!(out.map(f64::to_bits), expected.map(f64::to_bits));
    }
}
#[test]
fn precision_wrong_destination_preflight() {
    let mut d = decoder("mp3-cbr.mp3");
    let before = d.work();
    let mut out = [97f32; 2];
    assert!(matches!(
        d.read_precision(segment(), Precision::ForceF64, Output::F32(&mut out)),
        Err(Error::WrongOutput)
    ));
    assert_eq!(out, [97.; 2]);
    assert_eq!(before, d.work());
    assert_eq!(d.position(), 0);
    assert_eq!(
        Precision::Adaptive.select(NativeEncoding::F64),
        Representation::F64
    );
    assert_eq!(
        Precision::Adaptive.select(NativeEncoding::Integer {
            signed: true,
            container_bits: 32,
            valid_bits: 32
        }),
        Representation::F64
    );
}
#[test]
fn truncated_inputs_never_clean_eof() {
    for name in [
        "mp3-cbr.mp3",
        "mp3-vbr.mp3",
        "vorbis-stereo.ogg",
        "aiff-AIFF-16.aif",
    ] {
        for remove in [1, 3, 17, 128] {
            let mut b = fixture(name);
            b.truncate(b.len() - remove);
            if let Ok(mut d) = Decoder::open(source(b), Cancellation::default(), segment()) {
                let mut out = vec![0.; 127 * d.spec().channels];
                let mut error = false;
                for _ in 0..10000 {
                    match d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut out))
                    {
                        Ok(Read::Chunk(_)) => {}
                        Ok(Read::End(_)) => panic!("{name} -{remove} became EOF"),
                        Err(_) => {
                            error = true;
                            break;
                        }
                    }
                }
                assert!(error);
                assert!(matches!(
                    d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut out)),
                    Err(Error::Failed)
                ));
            }
        }
    }
}
#[test]
fn canceled_and_io_cause_retained() {
    let bytes = fixture("mp3-cbr.mp3");
    for cancel in [true, false] {
        let reads = Arc::new(AtomicUsize::new(0));
        let source = Source {
            bytes: bytes.clone(),
            reads: reads.clone(),
            cancel_after: if cancel { Some(20) } else { None },
            fail_after: if cancel { None } else { Some(20) },
        };
        let c = Cancellation::default();
        let mut d = Decoder::open(Box::new(source), c.clone(), segment()).unwrap();
        let mut out = [0.; 254];
        let mut found = false;
        for _ in 0..1000 {
            match d.read_precision(segment(), Precision::ForceF64, Output::F64(&mut out)) {
                Err(Error::Io(e)) => {
                    assert_eq!(
                        e.kind(),
                        if cancel {
                            io::ErrorKind::Other
                        } else {
                            io::ErrorKind::PermissionDenied
                        }
                    );
                    assert_eq!(
                        e.to_string(),
                        if cancel {
                            "synthetic completed canceled read"
                        } else {
                            "synthetic source failure"
                        }
                    );
                    found = true;
                    break;
                }
                Ok(Read::Chunk(_)) => {}
                r => panic!("wrong cause {r:?}"),
            }
        }
        assert!(found);
        assert!(
            d.position() > 0,
            "The completed source fault follows nonempty PCM"
        );
        assert_eq!(c.is_requested(), cancel);
        let count = reads.load(Ordering::SeqCst);
        assert!(matches!(
            d.read_precision(segment(), Precision::ForceF64, Output::F64(&mut out)),
            Err(Error::Failed)
        ));
        assert_eq!(count, reads.load(Ordering::SeqCst));
    }
}

#[test]
fn repaired_multichannel_vorbis_has_profile_admission() {
    for &(name, _, channels, _) in &VORBIS[4..] {
        let bytes = fixture(&format!("{name}.ogg"));
        let decoder =
            Decoder::open(source(bytes.clone()), Cancellation::default(), segment()).unwrap();
        assert_eq!(decoder.spec().channels, channels);
        assert_eq!(
            probe(source(bytes), Cancellation::default())
                .unwrap()
                .stream
                .channels,
            channels
        );
    }
}

#[test]
fn unknown_mp3_duration_and_trim_retain_independent_raw_pcm() {
    let path = packet().join("derived-r2/mp3-unknown.mp3");
    let mut d = Decoder::open(
        source(std::fs::read(path).unwrap()),
        Cancellation::default(),
        segment(),
    )
    .unwrap();
    assert_eq!(d.spec().declared_frames, None);
    assert_eq!(d.spec().trim, Trim::Unknown);
    let out = drain(&mut d);
    assert_eq!(out.len(), 34560 * 2);
    assert_eq!(d.observed_total(), Some(34560));
    let refbytes = std::fs::read(packet().join("derived-r2/mp3-unknown.f32")).unwrap();
    for (i, b) in refbytes.as_chunks::<4>().0.iter().enumerate() {
        let want = f32::from_le_bytes(*b) as f64;
        assert!((out[i] - want).abs() <= 4e-5, "raw sample {i}");
    }
}
fn crc(page: &[u8]) -> u32 {
    let mut n = 0u32;
    for b in page {
        n ^= u32::from(*b) << 24;
        for _ in 0..8 {
            n = if n & 0x80000000 != 0 {
                (n << 1) ^ 0x04c11db7
            } else {
                n << 1
            };
        }
    }
    n
}
fn fix_pages(b: &mut [u8]) {
    let mut at = 0;
    while at < b.len() {
        let n = 27 + b[at + 26] as usize;
        let payload: usize = b[at + 27..at + n].iter().map(|v| *v as usize).sum();
        let end = at + n + payload;
        b[at + 22..at + 26].fill(0);
        let v = crc(&b[at..end]);
        b[at + 22..at + 26].copy_from_slice(&v.to_le_bytes());
        at = end;
    }
}
fn must_fail(bytes: Vec<u8>) {
    match Decoder::open(source(bytes), Cancellation::default(), segment()) {
        Err(_) => {}
        Ok(mut d) => {
            let mut dst = vec![0.; d.spec().channels * 512];
            for _ in 0..10000 {
                match d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst)) {
                    Err(_) => return,
                    Ok(Read::End(_)) => panic!("malformed became clean EOF"),
                    _ => {}
                }
            }
            panic!("work bound");
        }
    }
}
#[test]
fn malformed_ogg_metadata_codebooks_crc_sequence_and_eos() {
    let original = fixture("vorbis-stereo.ogg");
    let mut bad = original.clone();
    bad[28] ^= 2;
    must_fail(bad); // CRC
    let mut bad = original.clone();
    bad[18] = 1;
    fix_pages(&mut bad);
    must_fail(bad); // BOS sequence
    let mut bad = original.clone();
    bad.extend_from_slice(&original);
    must_fail(bad); // chained
    let mut bad = original.clone();
    let setup = bad.windows(7).position(|w| w == b"\x05vorbis").unwrap();
    // First codebook dimensions/entry count are attacker controlled. Refuse
    // expanded table growth before handing it to Symphonia.
    bad[setup + 11..setup + 13].copy_from_slice(&64u16.to_le_bytes());
    bad[setup + 13..setup + 16].fill(255);
    fix_pages(&mut bad);
    must_fail(bad);
    let mut bad = original.clone();
    let comment = bad.windows(7).position(|w| w == b"\x03vorbis").unwrap();
    bad[comment + 7..comment + 11].fill(255);
    fix_pages(&mut bad);
    must_fail(bad);
    let mut bad = original.clone();
    let mut at = 0;
    let mut last = 0;
    while at < bad.len() {
        last = at;
        let h = 27 + bad[at + 26] as usize;
        at += h + bad[at + 27..at + h]
            .iter()
            .map(|v| *v as usize)
            .sum::<usize>();
    }
    bad[last + 6..last + 14].copy_from_slice(&999999u64.to_le_bytes());
    fix_pages(&mut bad);
    must_fail(bad);
    let mut bad = original;
    bad[last + 5] &= !4;
    fix_pages(&mut bad);
    must_fail(bad);
}
#[test]
fn content_pair_routing_and_bounded_profiles() {
    for b in [
        b"\0\0\0\x18ftypM4A ".to_vec(),
        b"\xff\xf1\x50\x80\0\x1f\xfc".to_vec(),
        b"\xff\xfd\x90\0".repeat(500),
    ] {
        assert!(matches!(
            Decoder::open(source(b), Cancellation::default(), segment()),
            Err(Error::Unsupported(_))
        ));
    }
    let mut ogg = fixture("vorbis-stereo.ogg");
    let id = ogg.windows(7).position(|w| w == b"\x01vorbis").unwrap();
    ogg[id..id + 7].copy_from_slice(b"OpusHea");
    fix_pages(&mut ogg);
    assert!(matches!(
        Decoder::open(source(ogg), Cancellation::default(), segment()),
        Err(Error::Unsupported(_))
    ));
    let mut mp3 = fixture("mp3-cbr.mp3");
    assert_eq!(mp3[0], 0xff);
    assert_ne!(mp3[1] & 1, 0);
    // Claim CRC protection without inserting/recomputing its checksum. This
    // corrupts the physical frame and must fail before codec construction.
    mp3[1] &= !1;
    assert!(matches!(
        Decoder::open(source(mp3), Cancellation::default(), segment()),
        Err(Error::Invalid("MP3 MPEG CRC/header"))
    ));
    let mut id3 = b"ID3\x04\0\0\x7f\x7f\x7f\x7f".to_vec();
    id3.extend(fixture("mp3-cbr.mp3"));
    // The declared tag extends past this physical source. Envelope integrity
    // is checked before an otherwise valid tag's acquisition work budget.
    assert!(matches!(
        Decoder::open(source(id3), Cancellation::default(), segment()),
        Err(Error::Invalid("ID3 envelope header/footer"))
    ));
    for name in ["mp3-cbr.mp3", "vorbis-stereo.ogg", "aiff-AIFF-24.aif"] {
        let p = probe(source(fixture(name)), Cancellation::default()).unwrap();
        assert_eq!(p.decode_capability.route, BackendRoute::SymphoniaExpanded);
        assert_eq!(p.text_metadata, MetadataAvailability::NotProvidedByDecoder);
    }
    // Independently generated FLAC STREAMINFO is still a capability decision,
    // never an alternate decoder or a successful empty track.
    let mut flac = b"fLaC\x80\0\0\x22".to_vec();
    let mut si = [0u8; 34];
    si[..4].copy_from_slice(&[0, 16, 0, 16]);
    let packed = (48000u64 << 44) | (15u64 << 36) | 16;
    si[10..18].copy_from_slice(&packed.to_be_bytes());
    flac.extend(si);
    match Decoder::open(source(flac), Cancellation::default(), segment()) {
        Err(Error::CapabilityUnavailable(d)) => {
            assert_eq!(d.route, BackendRoute::QualifiedOptionalFfmpeg);
            assert_eq!(d.revision, 3);
        }
        _ => panic!("FLAC fence"),
    }
}

#[test]
fn borrowed_native_to_accepted_processing_force_f64() {
    use kouphonic_pcm_core as pcm;
    use kouphonic_processing as process;
    let ints = [i32::MIN, -1, 0, 1, i32::MAX, 0x7ffffffe];
    let floats = [-0.0f32, 0.1, 0.5, -0.125, 1.0, -1.25];
    let doubles = [-0.0f64, 1. + 2f64.powi(-45), 0.5, -0.125, 1.0, -1.25];
    let inputs = [
        wave(
            32,
            32,
            1,
            &ints
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
        wave(
            32,
            32,
            3,
            &floats
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
        wave(
            64,
            64,
            3,
            &doubles
                .into_iter()
                .flat_map(f64::to_le_bytes)
                .collect::<Vec<_>>(),
        ),
    ];
    for (index, bytes) in inputs.into_iter().enumerate() {
        let mut d = Decoder::open(source(bytes), Cancellation::default(), segment()).unwrap();
        let native = match d.spec().native {
            NativeEncoding::Integer { valid_bits, .. } => pcm::NativeSample::Integer(
                pcm::IntegerSpec::new(32, valid_bits, true, pcm::Alignment::Left).unwrap(),
            ),
            NativeEncoding::F32 => pcm::NativeSample::F32,
            NativeEncoding::F64 => pcm::NativeSample::F64,
        };
        let layout = pcm::Conventional::Mono.layout();
        let spec = pcm::StreamSpec {
            rate: 48000,
            layout,
            native,
            organization: if index == 0 {
                pcm::Organization::Interleaved
            } else {
                pcm::Organization::Planar
            },
            exact_presentation_total: Some(6),
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Verified {
                leading: 0,
                trailing: 0,
            },
            timebase: pcm::Rational::new(1, 48000).unwrap(),
            revision: 1,
        };
        let identity = pcm::Identity {
            spec_revision: 1,
            source_generation: 7,
            segment: 11,
            ..Default::default()
        };
        let config = process::ConversionConfig {
            source: spec,
            identity,
            output_rate: 48000,
            output_layout: layout,
            encoding: pcm::Encoding::Float64,
            precision: pcm::PrecisionPolicy::ForceF64,
            explicit_f64_stage: false,
            include_lfe: pcm::IncludeLfe::Off,
            lossless_integer_decoder: index == 0,
            ordinary_eq: false,
            phase: process::FramePhase::ZERO,
            slot_frames: 127,
            native_period_frames: 64,
        };
        let mut pipeline = process::Pipeline::new(process::Plan::new(config).unwrap()).unwrap();
        assert_eq!(pipeline.plan().representation(), pcm::Representation::F64);
        let mut pool = process::BlockPool::new(pipeline.plan().pool_plan()).unwrap();
        let mut actual = vec![];
        loop {
            match d
                .with_native(d.segment(), 2, |input| {
                    assert_eq!(input.native, doubles_native(index));
                    let samples = match input.samples {
                        NativePcm::I32(v) => {
                            process::NativeSamples::I32(pcm::Samples::Interleaved(v))
                        }
                        NativePcm::F32(v) => process::NativeSamples::F32(pcm::Samples::Planar(v)),
                        NativePcm::F64(v) => process::NativeSamples::F64(pcm::Samples::Planar(v)),
                    };
                    pipeline.push(process::Input {
                        samples,
                        frames: input.chunk.frames,
                        source_start: input.chunk.start_frame,
                        spec,
                        identity,
                    })
                })
                .unwrap()
            {
                NativeRead::Chunk { value, .. } => value.unwrap(),
                NativeRead::End(e) => {
                    assert!(
                        pipeline
                            .finish_after_verified_eof(identity, e.observed_frames)
                            .unwrap()
                    );
                    break;
                }
            }
            while pipeline.pending_frames() != 0 {
                let token = pool.checkout(pipeline.plan().representation()).unwrap();
                let m = pipeline.publish(&mut pool, &token).unwrap().unwrap();
                let block = pool.prepared(&token, identity).unwrap();
                if let pcm::PreparedView::F64(v) = block.samples().unwrap() {
                    let mut tmp = vec![0.; m.frames];
                    v.copy_interleaved(&mut tmp).unwrap();
                    actual.extend(tmp);
                } else {
                    panic!("hidden f32 stage");
                }
                pool.recycle(&token).unwrap();
            }
        }
        let expected: Vec<f64> = match index {
            0 => ints.iter().map(|v| f64::from(*v) / 2147483648.).collect(),
            1 => floats.iter().map(|v| f64::from(*v)).collect(),
            _ => doubles.to_vec(),
        };
        assert_eq!(
            actual.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
    }
}
fn doubles_native(i: usize) -> NativeEncoding {
    match i {
        0 => NativeEncoding::Integer {
            signed: true,
            container_bits: 32,
            valid_bits: 32,
        },
        1 => NativeEncoding::F32,
        _ => NativeEncoding::F64,
    }
}

#[test]
fn mp3_trim_facts_impossible_metadata_and_midstream_shape() {
    for &(name, _, _, frames) in MP3 {
        let b = fixture(&format!("{name}.mp3"));
        let d = Decoder::open(source(b.clone()), Cancellation::default(), segment()).unwrap();
        let Trim::DecoderOwned { leading, trailing } = d.spec().trim else {
            panic!("reliable fixture trim missing");
        };
        assert_eq!(leading, 1105);
        assert_eq!(d.spec().declared_frames, Some(frames as u64));
        assert!(trailing < 4096);
    }
    let mut bad = fixture("mp3-short.mp3");
    let lame = bad.windows(4).position(|b| b == b"LAME").unwrap();
    bad[lame + 21..lame + 24].fill(255);
    assert!(matches!(
        Decoder::open(source(bad), Cancellation::default(), segment()),
        Err(Error::Invalid(_))
    ));
    let mut bad = fixture("mp3-cbr.mp3");
    let info = bad.windows(4).position(|b| b == b"Info").unwrap();
    bad[info + 8..info + 12].fill(0);
    assert!(matches!(
        Decoder::open(source(bad), Cancellation::default(), segment()),
        Err(Error::Invalid(_))
    ));
    let mut bad = fixture("mp3-cbr.mp3");
    let rate = [44100, 48000, 32000][((bad[2] >> 2) & 3) as usize];
    let bitrate = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ][(bad[2] >> 4) as usize];
    let next = (144000 * bitrate / rate + u32::from((bad[2] >> 1) & 1)) as usize;
    bad[next + 3] = (bad[next + 3] & 63) | 192; // change stereo to mono
    must_fail(bad);
}

#[test]
fn native_borrow_preflight_cancel_and_fences() {
    let mut d = decoder("vorbis-stereo.ogg");
    let before = d.work();
    assert!(matches!(
        d.with_native(segment(), 0, |_| panic!("wrong shape callback")),
        Err(Error::WrongOutput)
    ));
    let mut stale = segment();
    stale.decode_generation += 1;
    assert!(matches!(
        d.with_native(stale, 512, |_| panic!("stale callback")),
        Err(Error::StaleGeneration)
    ));
    assert_eq!(before, d.work());
    let cancel = Cancellation::default();
    let mut d = Decoder::open(source(fixture("mp3-cbr.mp3")), cancel.clone(), segment()).unwrap();
    assert!(matches!(
        d.with_native(segment(), 512, |_| cancel.request()),
        Err(Error::Canceled)
    ));
    assert_eq!(d.position(), 0);
    assert!(matches!(
        d.with_native(segment(), 512, |_| ()),
        Err(Error::Failed)
    ));
    let mut d = decoder("mp3-cbr.mp3");
    let session: &mut dyn DecodeSession = &mut d;
    let mut dst = [0f64; 2];
    assert!(matches!(
        session
            .read_precision(segment(), Precision::ForceF64, Output::F64(&mut dst))
            .unwrap(),
        Read::Chunk(_)
    ));
}
