//! GPL-3.0-only. Ordinary provider over generated CC0 AIFC witnesses.
//! No native runtime, output device or reference decoder is used.
use super::*;
#[path = "pcm_fixture.rs"]
mod pcm_fixture;
use pcm_fixture::{ALIAS_CASES, ExpectedSamples, alias_case};

struct Exact<'a> {
    identity: pcm::Identity,
    next: usize,
    channels: usize,
    native: pcm::NativeSample,
    expected: &'a [f64],
    calls: usize,
}
impl ChunkConsumer for Exact<'_> {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert_eq!(input.identity, self.identity);
        assert_eq!(input.source_start, self.next as u64);
        assert_eq!(input.spec.native, self.native);
        assert_eq!(input.spec.rate, 48000);
        assert_eq!(input.spec.layout.channels(), self.channels);
        assert_eq!(
            input.spec.layout.mask(),
            if self.channels == 1 { 4 } else { 3 }
        );
        for f in 0..input.frames {
            for c in 0..self.channels {
                let actual = match &input.samples {
                    processing::SuppliedSamples::I32(s) => {
                        let v = match s {
                            pcm::Samples::Interleaved(v) => v[f * self.channels + c],
                            pcm::Samples::Planar(v) => v[c][f],
                        };
                        f64::from(v) / 2147483648.0
                    }
                    processing::SuppliedSamples::F32(s) => {
                        let v = match s {
                            pcm::Samples::Interleaved(v) => v[f * self.channels + c],
                            pcm::Samples::Planar(v) => v[c][f],
                        };
                        f64::from(v)
                    }
                    processing::SuppliedSamples::F64(s) => match s {
                        pcm::Samples::Interleaved(v) => v[f * self.channels + c],
                        pcm::Samples::Planar(v) => v[c][f],
                    },
                };
                assert_eq!(
                    actual.to_bits(),
                    self.expected[(self.next + f) * self.channels + c].to_bits()
                );
            }
        }
        self.next += input.frames;
        self.calls += 1;
        Ok(())
    }
}

#[test]
fn provider_aifc_aliases_exact_precision_readonly_suffix_eof_and_original_retirement() {
    let fixture = Fixture::new();
    let mut cases = 0;
    let mut legs = 0;
    for (tag, bits, channels) in ALIAS_CASES
        .into_iter()
        .flat_map(|(tag, bits)| [1, 2].map(|channels| (tag, bits, channels)))
    {
        let (carrier, samples) = alias_case(tag, bits, channels);
        let expected: Vec<f64> = match samples {
            ExpectedSamples::Float(samples) => samples,
            ExpectedSamples::Integer(samples) => samples
                .into_iter()
                .map(|sample| f64::from(sample) / 2147483648.0)
                .collect(),
        };
        let frames = expected.len() / channels;
        let native = match tag {
            b"fl32" => pcm::NativeSample::F32,
            b"fl64" => pcm::NativeSample::F64,
            _ => pcm::NativeSample::Integer(
                pcm::IntegerSpec::new(
                    (bits.div_ceil(8) * 8) as u8,
                    bits as u8,
                    tag != b"raw ",
                    pcm::Alignment::Left,
                )
                .unwrap(),
            ),
        };
        for precision in [
            pcm::PrecisionPolicy::Adaptive,
            pcm::PrecisionPolicy::ForceF64,
        ] {
            for anchor in [0, 1, frames - 1, frames] {
                let name = format!("aifc-alias-{cases}-{legs}.aifc");
                let observation = fixture.put(&name, &carrier);
                let inspected = bridge::inspect(observation, Default::default()).unwrap();
                assert_eq!(inspected.availability(), bridge::Availability::Symphonia);
                let spec = inspected.spec().unwrap();
                assert_eq!(spec.native, native);
                let decision = policy::shared_decision(
                    policy::EndpointKey {
                        id: "synthetic-alias-no-device".into(),
                        generation: stamp().device_generation,
                    },
                    policy::Source {
                        rate: spec.rate,
                        layout: spec.layout,
                        native: spec.native,
                    },
                    policy::Preferences {
                        precision,
                        ..Default::default()
                    },
                    policy::Tuple::new(
                        spec.rate,
                        spec.layout.mask(),
                        pcm::Encoding::Float64,
                        policy::HeaderForm::Extensible,
                    )
                    .unwrap()
                    .wire(),
                )
                .unwrap();
                let mut provider =
                    bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
                let segment = provider.register(inspected, stamp(), decision).unwrap();
                let (cancel, _) = cancellation(&segment);
                let mut source = provider.open(&segment, cancel).unwrap();
                assert!(
                    std::fs::OpenOptions::new()
                        .write(true)
                        .open(fixture.0.join(&name))
                        .is_err()
                );
                source.seek(fence(&segment), anchor as u64).unwrap();
                let mut sink = Exact {
                    identity: segment.identity,
                    next: anchor,
                    channels,
                    native,
                    expected: &expected,
                    calls: 0,
                };
                loop {
                    match source.consume(fence(&segment), &mut sink).unwrap() {
                        ReadStatus::Chunk => (),
                        ReadStatus::VerifiedEnd { source_end } => {
                            assert_eq!(source_end, frames as u64);
                            break;
                        }
                    }
                }
                assert_eq!(sink.next, frames);
                assert_eq!(sink.calls == 0, anchor == frames);
                assert_eq!(source.decode_generation(), segment.decode_generation);
                source.retire().unwrap();
                drop(source);
                provider.unregister(segment.identity).unwrap();
                legs += 1;
            }
        }
        cases += 1;
    }
    assert_eq!((cases, legs), (18, 144));
    println!(
        "D51_PROVIDER generated_aliases={cases} exact_precision_suffix_EOF_legs={legs} original_retirement=true no_endpoint=true"
    );
}
