//! GPL-3.0-only. Actual provider/lease/conversion controls; generated PCM only.
use super::*;

fn chunk(id: &[u8; 4], payload: &[u8], out: &mut Vec<u8>) {
    out.extend(id);
    out.extend(u32::try_from(payload.len()).unwrap().to_be_bytes());
    out.extend(payload);
    if payload.len() % 2 != 0 {
        out.push(0);
    }
}

// Exact stereo 48 kHz extended80 header. Padding contains non-PCM marker bytes.
fn carrier(frames: u32, float: bool, sound: Option<(usize, usize, u32)>) -> (Vec<u8>, Vec<f64>) {
    let original: Vec<f64> = (0..frames as usize * 2)
        .map(|n| match n % 7 {
            0 => -0.0,
            1 => 0.25 + (n as f64 + 1.0) / 35_184_372_088_832.0,
            2 => -1.5,
            3 => f64::from_bits(1),
            4 => -f64::from_bits(7),
            5 => 2.5,
            _ => -0.125 - (n as f64 + 1.0) / 17_592_186_044_416.0,
        })
        .collect();
    assert!(float || frames == 0);
    let mut body = if float {
        b"AIFC".to_vec()
    } else {
        b"AIFF".to_vec()
    };
    if float {
        chunk(b"FVER", &0xa280_5140u32.to_be_bytes(), &mut body);
    }
    let mut comm = 2u16.to_be_bytes().to_vec();
    comm.extend(frames.to_be_bytes());
    comm.extend((if float { 64u16 } else { 32u16 }).to_be_bytes());
    comm.extend([0x40, 0x0e, 0xbb, 0x80, 0, 0, 0, 0, 0, 0]);
    if float {
        comm.extend(b"fl64");
        comm.extend([0, 0]);
    }
    chunk(b"COMM", &comm, &mut body);
    if let Some((prefix, suffix, block)) = sound {
        let mut payload = u32::try_from(prefix).unwrap().to_be_bytes().to_vec();
        payload.extend(block.to_be_bytes());
        payload.resize(8 + prefix, 0xab);
        for value in &original {
            payload.extend(value.to_be_bytes());
        }
        payload.resize(payload.len() + suffix, 0xcd);
        chunk(b"SSND", &payload, &mut body);
    }
    let mut out = b"FORM".to_vec();
    out.extend(u32::try_from(body.len()).unwrap().to_be_bytes());
    out.extend(body);
    (out, original)
}

fn consume_to_end(
    source: &mut dyn transport::worker::Source,
    segment: &transport::worker::Segment,
    sink: &mut Sink,
    total: u64,
) {
    loop {
        match source.consume(fence(segment), sink).unwrap() {
            ReadStatus::Chunk => (),
            ReadStatus::VerifiedEnd { source_end } => {
                assert_eq!(source_end, total);
                break;
            }
        }
    }
    while !sink
        .pipeline
        .finish_after_verified_eof(segment.identity, total)
        .unwrap()
    {
        sink.drain();
    }
    sink.drain();
}

struct NativeSuffix {
    identity: pcm::Identity,
    next: u64,
    data: Vec<f64>,
    starts: Vec<u64>,
}
impl ChunkConsumer for NativeSuffix {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert_eq!(input.identity, self.identity);
        assert_eq!(input.source_start, self.next);
        assert_eq!(input.spec.native, pcm::NativeSample::F64);
        let processing::SuppliedSamples::F64(samples) = input.samples else {
            panic!("Native F64 seek suffix passed through another sample kind")
        };
        let channels = input.spec.layout.channels();
        for frame in 0..input.frames {
            for channel in 0..channels {
                self.data.push(match samples {
                    pcm::Samples::Interleaved(values) => values[frame * channels + channel],
                    pcm::Samples::Planar(planes) => planes[channel][frame],
                });
            }
        }
        self.starts.push(input.source_start);
        self.next += input.frames as u64;
        Ok(())
    }
}

#[test]
fn provider_ssnd_padded_f64_preserves_native_bits_counts_and_exact_seek_suffix() {
    let fixture = Fixture::new();
    for (prefix, suffix, block) in [(1, 3, 512), (513, 17, 7)] {
        let (bytes, original) = carrier(1027, true, Some((prefix, suffix, block)));
        for anchor in [0, 1, 511, 1026, 1027] {
            let mut provider =
                bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
            let source = fixture.put(&format!("f64-{prefix}-{anchor}.renamed"), &bytes);
            let inspection = bridge::inspect(source, Default::default()).unwrap();
            assert_eq!(inspection.availability(), bridge::Availability::Symphonia);
            assert_eq!(inspection.spec().unwrap().native, pcm::NativeSample::F64);
            let selected = decision(inspection.spec().unwrap());
            let segment = provider.register(inspection, stamp(), selected).unwrap();
            let (cancel, _) = cancellation(&segment);
            let mut decoder = provider.open(&segment, cancel).unwrap();
            decoder.seek(fence(&segment), anchor).unwrap();
            assert_eq!(decoder.decode_generation(), segment.decode_generation);
            // Origin traverses the real force-F64 pipeline. Seek suffixes
            // observe native borrows directly: a new Pipeline starts at zero
            // and must not be fed a forged epoch or relabelled source offset.
            let (data, starts) = if anchor == 0 {
                let mut sink = Sink::new(&segment);
                consume_to_end(decoder.as_mut(), &segment, &mut sink, 1027);
                (sink.data, sink.starts)
            } else {
                let mut sink = NativeSuffix {
                    identity: segment.identity,
                    next: anchor,
                    data: Vec::new(),
                    starts: Vec::new(),
                };
                loop {
                    match decoder.consume(fence(&segment), &mut sink).unwrap() {
                        ReadStatus::Chunk => (),
                        ReadStatus::VerifiedEnd { source_end } => {
                            assert_eq!(source_end, 1027);
                            break;
                        }
                    }
                }
                assert_eq!(sink.next, 1027);
                (sink.data, sink.starts)
            };
            let actual: Vec<_> = data.iter().map(|n| n.to_bits()).collect();
            let expected: Vec<_> = original[anchor as usize * 2..]
                .iter()
                .map(|n| n.to_bits())
                .collect();
            assert_eq!(actual, expected, "prefix={prefix} anchor={anchor}");
            if anchor < 1027 {
                assert_eq!(starts.first(), Some(&anchor));
            } else {
                assert!(starts.is_empty());
            }
            assert_eq!(
                provider
                    .completion(segment.identity)
                    .unwrap()
                    .observed_frames,
                1027
            );
            decoder.retire().unwrap();
            drop(decoder);
            provider.unregister(segment.identity).unwrap();
            assert_eq!(
                std::fs::read(fixture.0.join(format!("f64-{prefix}-{anchor}.renamed"))).unwrap(),
                bytes
            );
        }
    }
}

#[test]
fn provider_ssnd_empty_aiff_aifc_seek_zero_and_eof_never_call_pcm_consumer() {
    let fixture = Fixture::new();
    for float in [false, true] {
        for (index, sound) in [None, Some((0, 0, 0)), Some((513, 17, 512))]
            .into_iter()
            .enumerate()
        {
            let (bytes, _) = carrier(0, float, sound);
            let mut provider =
                bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
            let segment = register(
                &mut provider,
                fixture.put(&format!("empty-{float}-{index}"), &bytes),
            );
            let (cancel, _) = cancellation(&segment);
            let mut decoder = provider.open(&segment, cancel).unwrap();
            decoder.seek(fence(&segment), 0).unwrap();
            let mut sink = Sink::new(&segment);
            for _ in 0..3 {
                assert_eq!(
                    decoder.consume(fence(&segment), &mut sink).unwrap(),
                    ReadStatus::VerifiedEnd { source_end: 0 }
                );
            }
            assert!(sink.data.is_empty() && sink.starts.is_empty());
            assert_eq!(
                provider
                    .completion(segment.identity)
                    .unwrap()
                    .observed_frames,
                0
            );
            decoder.retire().unwrap();
            drop(decoder);
            provider.unregister(segment.identity).unwrap();
        }
    }
}

#[test]
fn provider_ssnd_original_readonly_pin_and_permit_survive_view_and_retirement() {
    let fixture = Fixture::new();
    let (bytes, _) = carrier(31, true, Some((513, 17, 512)));
    let observed = fixture.put("original-lease", &bytes);
    let mut provider = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
    let segment = register(&mut provider, observed);
    let pin = provider.pin(&segment).unwrap();
    let (cancel, _) = cancellation(&segment);
    let mut decoder = provider.open(&segment, cancel.clone()).unwrap();
    assert!(provider.open(&segment, cancel.clone()).is_err());
    assert!(provider.unregister(segment.identity).is_err());
    assert!(std::fs::OpenOptions::new()
        .write(true)
        .open(fixture.0.join("original-lease"))
        .is_err());
    let mut sink = Sink::new(&segment);
    consume_to_end(decoder.as_mut(), &segment, &mut sink, 31);
    decoder.retire().unwrap();
    assert!(provider.open(&segment, cancel).is_err());
    drop(decoder);
    assert!(provider.unregister(segment.identity).is_err());
    assert!(std::fs::OpenOptions::new()
        .write(true)
        .open(fixture.0.join("original-lease"))
        .is_err());
    drop(pin);
    provider.unregister(segment.identity).unwrap();
    assert_eq!(
        std::fs::read(fixture.0.join("original-lease")).unwrap(),
        bytes
    );
}

#[test]
fn provider_ssnd_nonfinite_f64_refuses_before_consumer_and_stays_failed() {
    let fixture = Fixture::new();
    let (mut bytes, _) = carrier(31, true, Some((1, 3, 512)));
    let ssnd = bytes.windows(4).position(|n| n == b"SSND").unwrap();
    let last = ssnd + 16 + 1 + (31 * 2 - 1) * 8;
    bytes[last..last + 8].copy_from_slice(&f64::INFINITY.to_be_bytes());
    let mut provider = bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
    let segment = register(&mut provider, fixture.put("nonfinite", &bytes));
    let (cancel, _) = cancellation(&segment);
    let mut decoder = provider.open(&segment, cancel).unwrap();
    let mut sink = Sink::new(&segment);
    assert_eq!(
        decoder.consume(fence(&segment), &mut sink),
        Err(ReadFailure::Source(transport::SourceFault::Malformed))
    );
    assert!(sink.data.is_empty() && sink.starts.is_empty());
    assert!(provider.completion(segment.identity).is_none());
    let first = provider.diagnostic(segment.identity).unwrap();
    assert!(decoder.consume(fence(&segment), &mut sink).is_err());
    assert_eq!(
        provider.diagnostic(segment.identity).unwrap().detail,
        first.detail
    );
    assert!(sink.data.is_empty() && sink.starts.is_empty());
    decoder.retire().unwrap();
}
