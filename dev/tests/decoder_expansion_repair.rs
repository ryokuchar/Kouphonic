// GPL-3.0-only. Focused repair regressions. All recordings are original CC0.
use kouphonic_decoder_core as k;
use std::{
    io,
    path::{Path, PathBuf},
};
fn packet() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../dev/artifacts/decoder-symphonia-expansion-repair-20261018-r2")
}
fn old() -> PathBuf {
    packet()
        .parent()
        .unwrap()
        .join("decoder-symphonia-expansion-20261018-r1/fixtures-r2")
}
fn review() -> PathBuf {
    packet()
        .parent()
        .unwrap()
        .join("decoder-symphonia-expansion-review-20261018-r1")
}
struct Source(Vec<u8>);
impl k::AdmittedSource for Source {
    fn identity(&self) -> k::SourceIdentity {
        k::SourceIdentity {
            object_key: b"repair-original-synthetic.mp4".to_vec(),
            size: self.0.len() as u64,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &k::Cancellation) -> io::Result<()> {
        c.check()?;
        assert!(dst.len() <= k::MAX_READ_BYTES);
        dst.copy_from_slice(
            self.0
                .get(at as usize..at as usize + dst.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
fn seg() -> k::Segment {
    k::Segment {
        source_generation: 8,
        decode_generation: 1,
        track_segment: 3,
        handoff_ticket: Some(9),
    }
}
fn open(file: &Path) -> k::Decoder {
    k::Decoder::open(
        Box::new(Source(std::fs::read(file).unwrap())),
        k::Cancellation::default(),
        seg(),
    )
    .unwrap()
}
fn reference(file: &Path, channels: usize) -> Vec<f64> {
    let data = std::fs::read(file.with_extension("f32")).unwrap();
    let raw: Vec<_> = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|v| f64::from(f32::from_le_bytes(*v)))
        .collect();
    assert_eq!(raw.len() % channels, 0);
    let order: &[usize] = match channels {
        1 => &[0],
        2 => &[0, 1],
        3 => &[0, 2, 1],
        4 => &[0, 1, 2, 3],
        5 => &[0, 2, 1, 3, 4],
        6 => &[0, 2, 1, 4, 5, 3],
        7 => &[0, 2, 1, 5, 6, 4, 3],
        8 => &[0, 2, 1, 6, 7, 4, 5, 3],
        _ => unreachable!(),
    };
    let mut canonical = vec![0.; raw.len()];
    for (n, frame) in raw.chunks_exact(channels).enumerate() {
        for ch in 0..channels {
            canonical[n * channels + order[ch]] = frame[ch];
        }
    }
    canonical
}
fn compare(actual: &[f64], reference: &[f64]) -> f64 {
    assert_eq!(actual.len(), reference.len());
    let max = actual
        .iter()
        .zip(reference)
        .map(|(a, b)| (a - b).abs())
        .fold(0f64, f64::max);
    assert!(max <= 4e-5, "independent PCM mismatch {max}");
    max
}
fn collect(d: &mut k::Decoder, start: u64) -> Vec<f64> {
    let ch = d.spec().channels;
    let mut out = vec![];
    let mut dst = vec![0.; 127 * ch];
    for _ in 0..20000 {
        match d
            .read_precision(
                d.segment(),
                k::Precision::ForceF64,
                k::Output::F64(&mut dst),
            )
            .unwrap()
        {
            k::Read::Chunk(c) => {
                assert_eq!(c.start_frame, start + out.len() as u64 / ch as u64);
                assert_eq!(c.segment, d.segment());
                assert!(c.frames > 0);
                out.extend_from_slice(&dst[..c.frames * ch]);
            }
            k::Read::End(e) => {
                assert_eq!(e.observed_frames, start + out.len() as u64 / ch as u64);
                return out;
            }
        }
    }
    panic!("bounded test drain");
}
#[test]
fn patched_direct_codec_mapping_and_residue_oracles_before_promotion() {
    use symphonia::core::codecs::audio::AudioDecoder;
    use symphonia::core::{
        codecs::audio::AudioDecoderOptions,
        formats::{FormatOptions, probe::Hint},
        io::MediaSourceStream,
    };
    let mut cases = vec![
        (review().join("stereo-multicoupling.ogg"), 2),
        (packet().join("fixtures/stereo-unused-submap.ogg"), 2),
        (packet().join("fixtures/three-nonzero-type2.ogg"), 3),
    ];
    cases.extend((3..=8).map(|n| (old().join(format!("vorbis-{n}.ogg")), n)));
    for (file, ch) in cases {
        let mss = MediaSourceStream::new(
            Box::new(io::Cursor::new(std::fs::read(&file).unwrap())),
            Default::default(),
        );
        let mut format = symphonia::default::get_probe()
            .probe(
                &Hint::new(),
                mss,
                FormatOptions::default(),
                Default::default(),
            )
            .unwrap();
        let params = format.tracks()[0]
            .codec_params
            .as_ref()
            .unwrap()
            .audio()
            .unwrap();
        let mut decoder = symphonia_codec_vorbis::VorbisDecoder::try_new(
            params,
            &AudioDecoderOptions::default().gapless(true),
        )
        .unwrap();
        let mut actual = vec![];
        while let Some(packet) = format.next_packet().unwrap() {
            let buf = decoder.decode(&packet).unwrap();
            let mut dst = vec![0f64; buf.samples_interleaved()];
            buf.copy_to_slice_interleaved(&mut dst);
            actual.extend(dst);
        }
        let max = compare(&actual, &reference(&file, ch));
        println!(
            "DIRECT {} channels={ch} frames={} max={max}",
            file.file_stem().unwrap().to_string_lossy(),
            actual.len() / ch
        );
    }
}
#[test]
fn admitted_stereo_counterexample_and_multiple_submaps() {
    for file in [
        review().join("stereo-multicoupling.ogg"),
        packet().join("fixtures/stereo-unused-submap.ogg"),
    ] {
        let mut d = open(&file);
        let expected = reference(&file, 2);
        let actual = collect(&mut d, 0);
        let max = compare(&actual, &expected);
        println!(
            "PUBLIC {} frames={} max={max}",
            file.file_stem().unwrap().to_string_lossy(),
            actual.len() / 2
        );
        for target in [0, 1, 511, 512, 513, 1151, 1152, 32767, 32768, 0] {
            let old = d.segment();
            d.seek(old, target, old.decode_generation + 1).unwrap();
            assert!(matches!(
                d.read_precision(old, k::Precision::ForceF64, k::Output::F64(&mut [0.; 2])),
                Err(k::Error::StaleGeneration)
            ));
            let actual = collect(&mut d, target);
            compare(&actual, &expected[target as usize * 2..]);
        }
    }
}

fn assert_spec(d: &k::Decoder, channels: usize) {
    assert_eq!(d.spec().native, k::NativeEncoding::F32);
    assert_eq!(d.spec().channels, channels);
    assert_eq!(
        d.spec().channel_mask,
        [4, 3, 7, 0x33, 0x37, 0x3f, 0x70f, 0x63f][channels - 1]
    );
    assert_eq!(d.spec().trim, k::Trim::VorbisGranules);
}
#[test]
fn admitted_multichannel_semantics_trim_and_packet_edge_seeks() {
    let mut cases: Vec<_> = (3..=8)
        .map(|n| (old().join(format!("vorbis-{n}.ogg")), n, 5009usize))
        .collect();
    cases.push((packet().join("fixtures/three-nonzero-type2.ogg"), 3, 5009));
    cases.extend((3..=8).map(|n| {
        (
            packet().join(format!("layout-fixtures/markers-{n}.ogg")),
            n,
            n * 512 + 37,
        )
    }));
    for (file, ch, frames) in cases {
        let mut d = open(&file);
        assert_spec(&d, ch);
        let expected = reference(&file, ch);
        let actual = collect(&mut d, 0);
        assert_eq!(actual.len(), frames * ch);
        let max = compare(&actual, &expected);
        println!(
            "PUBLIC {} channels={ch} frames={frames} max={max}",
            file.file_stem().unwrap().to_string_lossy()
        );
        assert_eq!(d.observed_total(), Some(frames as u64));
        for target in [
            0,
            1,
            255,
            256,
            257,
            511,
            512,
            513,
            1023,
            1024,
            1025,
            1151,
            1152,
            frames - 1,
            frames,
            0,
        ] {
            let previous = d.segment();
            let receipt = d
                .seek(previous, target as u64, previous.decode_generation + 1)
                .unwrap();
            assert_eq!(receipt.anchor_frame, 0);
            assert_eq!(d.position(), target as u64);
            let actual = collect(&mut d, target as u64);
            compare(&actual, &expected[target * ch..]);
        }
        let p = k::probe(
            Box::new(Source(std::fs::read(file).unwrap())),
            k::Cancellation::default(),
        )
        .unwrap();
        assert_eq!(p.stream.channels, ch);
        assert_eq!(
            p.decode_capability.availability,
            k::DecodeAvailability::Available
        );
    }
}
#[test]
fn one_frame_multichannel_preserves_granules_and_repeatable_eof() {
    for ch in 3..=8 {
        let file = packet().join(format!("layout-fixtures/short-{ch}.ogg"));
        let expected = reference(&file, ch);
        let mut d = open(&file);
        assert_spec(&d, ch);
        compare(&collect(&mut d, 0), &expected);
        assert_eq!(d.observed_total(), Some(1));
        for target in [0, 1, 0] {
            let previous = d.segment();
            d.seek(previous, target, previous.decode_generation + 1)
                .unwrap();
            compare(&collect(&mut d, target), &expected[target as usize * ch..]);
            let mut dst = vec![0.; ch];
            assert!(matches!(
                d.read_precision(
                    d.segment(),
                    k::Precision::ForceF64,
                    k::Output::F64(&mut dst)
                )
                .unwrap(),
                k::Read::End(_)
            ));
        }
    }
}
fn page_crc(bytes: &[u8]) -> u32 {
    let mut v = 0u32;
    for b in bytes {
        v ^= u32::from(*b) << 24;
        for _ in 0..8 {
            v = if v & 0x80000000 != 0 {
                (v << 1) ^ 0x04c11db7
            } else {
                v << 1
            };
        }
    }
    v
}
#[test]
fn promoted_profile_keeps_bad_layout_and_truncated_stream_refusals() {
    let original = std::fs::read(old().join("vorbis-8.ogg")).unwrap();
    let mut bad = original.clone();
    let ident = bad.windows(7).position(|v| v == b"\x01vorbis").unwrap();
    bad[ident + 11] = 9;
    let header = 27 + bad[26] as usize;
    let end = header + bad[27..header].iter().map(|v| *v as usize).sum::<usize>();
    bad[22..26].fill(0);
    let crc = page_crc(&bad[..end]);
    bad[22..26].copy_from_slice(&crc.to_le_bytes());
    assert!(matches!(
        k::Decoder::open(Box::new(Source(bad)), k::Cancellation::default(), seg()),
        Err(k::Error::Unsupported(_))
    ));
    for cut in [1, 4, 27, 128] {
        let mut bad = original.clone();
        bad.truncate(bad.len() - cut);
        if let Ok(mut d) =
            k::Decoder::open(Box::new(Source(bad)), k::Cancellation::default(), seg())
        {
            let mut dst = [0.; 1024];
            let mut failed = false;
            for _ in 0..10000 {
                match d.read_precision(
                    d.segment(),
                    k::Precision::ForceF64,
                    k::Output::F64(&mut dst),
                ) {
                    Ok(k::Read::Chunk(_)) => {}
                    Err(_) => {
                        failed = true;
                        break;
                    }
                    Ok(k::Read::End(_)) => panic!("truncation became End"),
                }
            }
            assert!(failed);
        }
    }
}
