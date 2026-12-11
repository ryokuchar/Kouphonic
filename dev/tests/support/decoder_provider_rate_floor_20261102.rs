//! GPL-3.0-only. Original provider over reviewed generated R82 rate witnesses.
//! No native runtime, output device or reference decoder is used.
use super::*;

struct Exact<'a> {
    identity: pcm::Identity,
    next: usize,
    channels: usize,
    native: pcm::NativeSample,
    rate: u32,
    mask: u32,
    tolerance: f64,
    expected: &'a [f64],
    calls: usize,
}
impl ChunkConsumer for Exact<'_> {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert_eq!(input.identity, self.identity);
        assert_eq!(input.source_start, self.next as u64);
        assert_eq!(input.spec.native, self.native);
        assert_eq!(input.spec.rate, self.rate);
        assert_eq!(input.spec.layout.channels(), self.channels);
        assert_eq!(input.spec.layout.mask(), self.mask);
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
                let wanted = self.expected[(self.next + f) * self.channels + c];
                assert!(actual.is_finite());
                if self.tolerance == 0.0 {
                    assert_eq!(actual, wanted, "frame={} channel={c}", self.next + f);
                } else {
                    assert!(
                        (actual - wanted).abs() <= self.tolerance,
                        "frame={} channel={c} actual={actual} wanted={wanted}",
                        self.next + f
                    );
                }
            }
        }
        self.next += input.frames;
        self.calls += 1;
        Ok(())
    }
}

#[test]
#[ignore = "Requires KOUPHONIC_D_WORKSPACE and the reviewed KOUPHONIC_I_RATE_MATRIX"]
fn provider_rate_floor_exact_precision_readonly_suffix_eof_and_original_retirement() {
    let root = PathBuf::from(
        std::env::var_os("KOUPHONIC_D_WORKSPACE").expect("Explicit generated fixture root"),
    );
    let matrix = std::fs::read_to_string(
        std::env::var_os("KOUPHONIC_I_RATE_MATRIX").expect("Explicit retained matrix"),
    )
    .unwrap();
    let fixture = Fixture::new();
    let mut cases = 0;
    let mut legs = 0;
    for row in matrix.lines() {
        let cols = row.split('\t').collect::<Vec<_>>();
        assert_eq!(cols.len(), 9);
        let rate = cols[3].parse::<u32>().unwrap();
        let channels = cols[4].parse::<usize>().unwrap();
        let mask = cols[5].parse::<u32>().unwrap();
        let frames = cols[7].parse::<usize>().unwrap();
        let tolerance = cols[8].parse::<f64>().unwrap();
        let carrier = std::fs::read(root.join(cols[1])).unwrap();
        let oracle = std::fs::read(root.join(cols[2])).unwrap();
        assert_eq!(oracle.len(), frames * channels * 8);
        let expected: Vec<f64> = oracle
            .chunks_exact(8)
            .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let native = match cols[6] {
            "F32" => pcm::NativeSample::F32,
            "F64" => pcm::NativeSample::F64,
            tag => {
                let bits = tag[1..].parse::<u8>().unwrap();
                pcm::NativeSample::Integer(
                    pcm::IntegerSpec::new(bits, bits, tag.starts_with('S'), pcm::Alignment::Left)
                        .unwrap(),
                )
            }
        };
        for precision in [
            pcm::PrecisionPolicy::Adaptive,
            pcm::PrecisionPolicy::ForceF64,
        ] {
            for anchor in [0, 1, frames / 2, frames - 1, frames] {
                let name = format!("rate-floor-{cases}-{legs}.bin");
                let observation = fixture.put(&name, &carrier);
                let inspected = bridge::inspect(observation, Default::default()).unwrap();
                assert_eq!(inspected.availability(), bridge::Availability::Symphonia);
                let spec = inspected.spec().unwrap();
                assert_eq!(spec.native, native);
                assert_eq!(spec.rate, rate);
                assert_eq!(spec.layout.mask(), mask);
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
                    rate,
                    mask,
                    tolerance,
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
    assert_eq!((cases, legs), (60, 600));
    println!(
        "R82_PROVIDER retained_configurations={cases} exact_precision_suffix_EOF_legs={legs} original_retirement=true no_endpoint=true"
    );
}
