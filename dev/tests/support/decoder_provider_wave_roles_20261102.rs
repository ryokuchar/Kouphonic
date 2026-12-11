//! GPL-3.0-only. Ordinary core provider, positioned18-role native sample proof.
use super::*;

fn wave(bits: u16, float: bool, rate: u32, frames: usize) -> (Vec<u8>, Vec<f64>) {
    let mut data = Vec::new();
    let mut expected = Vec::new();
    for f in 0..frames {
        for c in 0..18 {
            if float {
                let v = if (f + c) % 17 == 0 {
                    -0.0
                } else {
                    (f as f64 * 19.0 + c as f64 * 37.0 - 23000.0) / 65536.0
                };
                if bits == 32 {
                    let v = v as f32;
                    data.extend(v.to_le_bytes());
                    expected.push(f64::from(v));
                } else {
                    let v = v + if v == 0.0 { 0.0 } else { 1.0 / 1099511627776.0 };
                    data.extend(v.to_le_bytes());
                    expected.push(v);
                }
            } else {
                let base = (f as i32 * 71 + c as i32 * 131) % 60001 - 30000;
                match bits {
                    16 => {
                        data.extend((base as i16).to_le_bytes());
                        expected.push(f64::from(base) / 32768.0);
                    }
                    24 => {
                        let v = base * 127 + 17;
                        data.extend(&v.to_le_bytes()[..3]);
                        expected.push(f64::from(v) / 8388608.0);
                    }
                    32 => {
                        let v = base * 65003 + 13;
                        data.extend(v.to_le_bytes());
                        expected.push(f64::from(v) / 2147483648.0);
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend((60 + data.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(40u32.to_le_bytes());
    out.extend(0xfffeu16.to_le_bytes());
    out.extend(18u16.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * 18 * u32::from(bits) / 8).to_le_bytes());
    out.extend((18 * bits / 8).to_le_bytes());
    out.extend(bits.to_le_bytes());
    out.extend(22u16.to_le_bytes());
    out.extend(bits.to_le_bytes());
    out.extend(0x3ffffu32.to_le_bytes());
    out.extend((if float { 3u32 } else { 1u32 }).to_le_bytes());
    out.extend([0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
    out.extend(b"data");
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    (out, expected)
}
fn at<T: Copy>(s: &pcm::Samples<'_, T>, f: usize, c: usize) -> T {
    match s {
        pcm::Samples::Interleaved(v) => v[f * 18 + c],
        pcm::Samples::Planar(v) => v[c][f],
    }
}
struct NativeRoles<'a> {
    identity: pcm::Identity,
    next: u64,
    oracle: &'a [f64],
    calls: usize,
    rate: u32,
}
impl ChunkConsumer for NativeRoles<'_> {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert_eq!(input.identity, self.identity);
        assert_eq!(input.source_start, self.next);
        assert_eq!(input.spec.layout.mask(), 0x3ffff);
        assert_eq!(input.spec.layout.channels(), 18);
        assert_eq!(input.spec.rate, self.rate);
        assert!(input.frames > 0 && input.frames <= 512);
        for f in 0..input.frames {
            for c in 0..18 {
                let got = match &input.samples {
                    processing::SuppliedSamples::I32(v) => f64::from(at(v, f, c)) / 2147483648.0,
                    processing::SuppliedSamples::F32(v) => f64::from(at(v, f, c)),
                    processing::SuppliedSamples::F64(v) => at(v, f, c),
                };
                assert_eq!(
                    got.to_bits(),
                    self.oracle[(self.next as usize + f) * 18 + c].to_bits(),
                    "Role{c}/frame{}",
                    self.next + f as u64
                );
            }
        }
        self.next += input.frames as u64;
        self.calls += 1;
        Ok(())
    }
}
#[test]
fn provider_wave18_preserves_all_roles_typed_bits_rates_and_seek_eof() {
    let fixture = Fixture::new();
    let frames = 2053usize;
    for (bits, float) in [
        (16, false),
        (24, false),
        (32, false),
        (32, true),
        (64, true),
    ] {
        for rate in [8000, 384000] {
            let (bytes, expected) = wave(bits, float, rate, frames);
            for anchor in [0, 1, 511, 2052, 2053] {
                let observation = fixture.put(
                    &format!("roles18-{bits}-{float}-{rate}-{anchor}.wav"),
                    &bytes,
                );
                let mut provider =
                    bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
                let inspected = bridge::inspect(observation, Default::default()).unwrap();
                assert_eq!(inspected.availability(), bridge::Availability::Symphonia);
                let spec = inspected.spec().unwrap();
                assert_eq!(spec.layout.mask(), 0x3ffff);
                assert_eq!(spec.layout.channels(), 18);
                // Qualify actual source roles independently of an undefined
                // height/front-of-center stereo-fold policy (R97 preserved).
                let selected = policy::shared_decision(
                    policy::EndpointKey {
                        id: "synthetic18-no-device".into(),
                        generation: 9,
                    },
                    policy::Source {
                        rate: spec.rate,
                        layout: spec.layout,
                        native: spec.native,
                    },
                    policy::Preferences {
                        precision: pcm::PrecisionPolicy::ForceF64,
                        ..Default::default()
                    },
                    policy::Tuple::new(
                        spec.rate,
                        0x3ffff,
                        pcm::Encoding::Float64,
                        policy::HeaderForm::Extensible,
                    )
                    .unwrap()
                    .wire(),
                )
                .unwrap();
                let segment = provider.register(inspected, stamp(), selected).unwrap();
                let (cancel, _) = cancellation(&segment);
                let mut source = provider.open(&segment, cancel).unwrap();
                assert!(
                    std::fs::OpenOptions::new()
                        .write(true)
                        .open(
                            fixture
                                .0
                                .join(format!("roles18-{bits}-{float}-{rate}-{anchor}.wav"))
                        )
                        .is_err()
                );
                source.seek(fence(&segment), anchor).unwrap();
                let mut sink = NativeRoles {
                    identity: segment.identity,
                    next: anchor,
                    oracle: &expected,
                    calls: 0,
                    rate,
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
                assert_eq!(sink.next, frames as u64);
                assert_eq!(sink.calls == 0, anchor == frames as u64);
                assert_eq!(source.decode_generation(), segment.decode_generation);
                source.retire().unwrap();
                drop(source);
                provider.unregister(segment.identity).unwrap();
            }
        }
    }
    println!(
        "Ordinary18-role provider:10 typed/rate shapes,50 exact origin/seek/EOF legs; no device or downmix numerical claim"
    );
}
