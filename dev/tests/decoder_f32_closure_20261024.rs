// GPL-3.0-only. Current-source F32 seek/count/EOF joins; original CC0 media only.
use kouphonic_decoder_core::*;
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

struct Source {
    bytes: Vec<u8>,
    reads: Arc<AtomicUsize>,
}
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"current-f32-closure".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        cancel.check()?;
        assert!(dst.len() <= MAX_READ_BYTES);
        self.reads.fetch_add(1, Ordering::SeqCst);
        let end = (at as usize)
            .checked_add(dst.len())
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        dst.copy_from_slice(
            self.bytes
                .get(at as usize..end)
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
fn segment() -> Segment {
    Segment {
        source_generation: 7,
        decode_generation: 0,
        track_segment: 11,
        handoff_ticket: None,
    }
}
fn open(bytes: Vec<u8>) -> (Decoder, Arc<AtomicUsize>) {
    let reads = Arc::new(AtomicUsize::new(0));
    (
        Decoder::open(
            Box::new(Source {
                bytes,
                reads: reads.clone(),
            }),
            Cancellation::default(),
            segment(),
        )
        .unwrap(),
        reads,
    )
}
fn drain(d: &mut Decoder, start: u64) -> Vec<f32> {
    let mut out = Vec::new();
    let mut cursor = start;
    for step in 0..100000 {
        let cap = [1, 127, 511, 512][step % 4];
        let result = d
            .with_native(d.segment(), cap, |input| {
                assert_eq!(input.chunk.start_frame, cursor);
                assert!(input.chunk.frames > 0 && input.chunk.frames <= cap);
                let NativePcm::F32(planes) = input.samples else {
                    panic!("F32 native ingress changed")
                };
                assert_eq!(planes.len(), 2);
                for i in 0..input.chunk.frames {
                    for plane in planes {
                        out.push(plane[i]);
                    }
                }
                cursor += input.chunk.frames as u64;
            })
            .unwrap();
        if let NativeRead::End(e) = result {
            assert_eq!(e.observed_frames, cursor);
            assert_eq!(d.position(), cursor);
            let mut called = false;
            assert!(matches!(
                d.with_native(d.segment(), 512, |_| called = true).unwrap(),
                NativeRead::End(_)
            ));
            assert!(!called);
            return out;
        }
    }
    panic!("unbounded decoder drain")
}
fn compare(a: &[f32], b: &[f32], tolerance: f32) {
    assert_eq!(a.len(), b.len());
    let max = a
        .iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(a.iter().all(|v| v.is_finite()));
    assert!(
        max <= tolerance,
        "decoded PCM difference {max} > {tolerance}"
    );
}
fn exercise(bytes: Vec<u8>, expected: &[f32], tolerance: f32, _compressed: bool) {
    let (mut d, reads) = open(bytes);
    assert_eq!(d.spec().native, NativeEncoding::F32);
    assert_eq!(d.spec().channels, 2);
    compare(&drain(&mut d, 0), expected, tolerance);
    let total = expected.len() as u64 / 2;
    assert_eq!(d.observed_total(), Some(total));
    for target in [73, 511, total - 1, total, 0] {
        let old = d.segment();
        let receipt = d.seek(old, target, old.decode_generation + 1).unwrap();
        assert_eq!(receipt.segment.decode_generation, old.decode_generation + 1);
        assert_eq!(d.position(), target);
        assert!(matches!(
            d.with_native(old, 512, |_| panic!("stale callback")),
            Err(Error::StaleGeneration)
        ));
        compare(
            &drain(&mut d, target),
            &expected[target as usize * 2..],
            tolerance,
        );
    }
    let old = d.segment();
    let pos = d.position();
    let before = reads.load(Ordering::SeqCst);
    let too_far = total + 1;
    let refused = d.seek(old, too_far, old.decode_generation + 1);
    assert!(matches!(refused, Err(Error::SeekOutOfRange)));
    assert_eq!(reads.load(Ordering::SeqCst), before);
    assert_eq!(d.position(), pos);
    assert_eq!(d.segment(), old);
}
#[test]
fn native_f32_compressed_seek_suffix_eof_and_limit_refusal() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../dev/artifacts/decoder-symphonia-expansion-20261018-r1/fixtures-r2");
    for (name, ext) in [
        ("mp3-cbr", "mp3"),
        ("mp3-vbr", "mp3"),
        ("vorbis-stereo", "ogg"),
        ("vorbis-partial", "ogg"),
    ] {
        let raw = std::fs::read(base.join(format!("{name}.f32"))).unwrap();
        let expected: Vec<_> = raw
            .chunks_exact(4)
            .map(|v| f32::from_le_bytes(v.try_into().unwrap()))
            .collect();
        exercise(
            std::fs::read(base.join(format!("{name}.{ext}"))).unwrap(),
            &expected,
            4e-5,
            true,
        );
    }
}
#[test]
fn generated_float_wave_seek_suffix_eof_and_extent_refusal() {
    for rate in [48000u32, 44100] {
        let expected: Vec<_> = (0..10001 * 2)
            .map(|i| ((i * 73 % 1009) as f32 - 504.) / 2048.)
            .collect();
        let raw: Vec<_> = expected.iter().flat_map(|x| x.to_le_bytes()).collect();
        let mut wave = b"RIFF".to_vec();
        wave.extend((36 + raw.len() as u32).to_le_bytes());
        wave.extend(b"WAVEfmt ");
        wave.extend(16u32.to_le_bytes());
        wave.extend(3u16.to_le_bytes());
        wave.extend(2u16.to_le_bytes());
        wave.extend(rate.to_le_bytes());
        wave.extend((rate * 8).to_le_bytes());
        wave.extend(8u16.to_le_bytes());
        wave.extend(32u16.to_le_bytes());
        wave.extend(b"data");
        wave.extend((raw.len() as u32).to_le_bytes());
        wave.extend(raw);
        exercise(wave, &expected, 0., false);
    }
}
