//! GPL-3.0-only. Prepared ordinary-provider control; I registers/runs after adoption.
//! Generated PCM is CC0. No actual endpoint or downmix is requested.
use super::*;
#[path = "decoder_provider_rf64_20261102.rs"]
mod rf64_join;

fn carrier(
    valid: u16,
    effective: u32,
    original: u32,
    padding: bool,
    tail: usize,
    extension: bool,
    frames: usize,
) -> (Vec<u8>, Vec<i32>) {
    let stored = valid.div_ceil(8) * 8;
    let channels = effective.count_ones() as u16;
    let roles: Vec<_> = (0..18).filter(|r| effective & (1 << r) != 0).collect();
    let mut payload = Vec::new();
    let mut oracle = Vec::new();
    for frame in 0..frames {
        for role in &roles {
            let v = match frame % 11 {
                0 => -(1i64 << (valid - 1)),
                1 => (1i64 << (valid - 1)) - 1,
                2 => 0,
                3 => 1,
                4 => -1,
                _ => {
                    ((frame as i64 * 7919 + i64::from(*role) * 104729) % (1i64 << valid))
                        - (1i64 << (valid - 1))
                }
            };
            let word = (v << (32 - valid)) as i32;
            oracle.push(word);
            let low = if padding && stored > valid {
                (1u32 << (stored - valid)) - 1
            } else {
                0
            };
            let raw = if stored == 8 {
                ((word >> 24) + 128) as u32
            } else {
                (word >> (32 - stored)) as u32
            } | low;
            payload.extend_from_slice(&raw.to_le_bytes()[..usize::from(stored / 8)]);
        }
    }
    let align = channels * (stored / 8);
    let mut fmt = if extension { 0xfffeu16 } else { 1 }.to_le_bytes().to_vec();
    fmt.extend(channels.to_le_bytes());
    fmt.extend(48000u32.to_le_bytes());
    fmt.extend((48000 * u32::from(align)).to_le_bytes());
    fmt.extend(align.to_le_bytes());
    fmt.extend(if extension { stored } else { valid }.to_le_bytes());
    if extension {
        fmt.extend((22 + tail as u16).to_le_bytes());
        fmt.extend(valid.to_le_bytes());
        fmt.extend(original.to_le_bytes());
        fmt.extend(1u16.to_le_bytes());
        fmt.extend([0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    }
    fmt.extend((0..tail).map(|i| (i * 73 + 19) as u8));
    let mut b = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    b.extend((fmt.len() as u32).to_le_bytes());
    b.extend(&fmt);
    b.resize(b.len() + fmt.len() % 2, 0);
    b.extend(b"data");
    b.extend((payload.len() as u32).to_le_bytes());
    b.extend(&payload);
    b.resize(b.len() + payload.len() % 2, 0);
    let length = b.len() as u32 - 8;
    b[4..8].copy_from_slice(&length.to_le_bytes());
    (b, oracle)
}
struct Sink<'a> {
    identity: pcm::Identity,
    next: u64,
    channels: usize,
    mask: u32,
    native: pcm::NativeSample,
    oracle: &'a [i32],
    calls: usize,
}
impl ChunkConsumer for Sink<'_> {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert_eq!(input.identity, self.identity);
        assert_eq!(input.source_start, self.next);
        assert_eq!(input.spec.layout.mask(), self.mask);
        assert_eq!(input.spec.layout.channels(), self.channels);
        assert_eq!(input.spec.native, self.native);
        assert_eq!(input.spec.rate, 48000);
        for f in 0..input.frames {
            for c in 0..self.channels {
                let at = |s: &pcm::Samples<'_, i32>| match s {
                    pcm::Samples::Interleaved(v) => v[f * self.channels + c],
                    pcm::Samples::Planar(v) => v[c][f],
                };
                let expected = self.oracle[(self.next as usize + f) * self.channels + c];
                match &input.samples {
                    processing::SuppliedSamples::I32(v) => assert_eq!(at(v), expected),
                    processing::SuppliedSamples::F32(v) => {
                        let got = match v {
                            pcm::Samples::Interleaved(v) => v[f * self.channels + c],
                            pcm::Samples::Planar(v) => v[c][f],
                        };
                        assert_eq!(f64::from(got), f64::from(expected) / 2147483648.0)
                    }
                    processing::SuppliedSamples::F64(v) => {
                        let got = match v {
                            pcm::Samples::Interleaved(v) => v[f * self.channels + c],
                            pcm::Samples::Planar(v) => v[c][f],
                        };
                        assert_eq!(got, f64::from(expected) / 2147483648.0)
                    }
                }
            }
        }
        self.next += input.frames as u64;
        self.calls += 1;
        Ok(())
    }
}
#[test]
fn provider_wave_compat_precision_fmt_masks_native_borrow_and_exact_suffix_eof() {
    let fixture = Fixture::new();
    let mut cases = Vec::new();
    for valid in 1u16..=32 {
        for mask in [4, 3] {
            for padding in [false, true] {
                cases.push((valid, mask, mask, padding, 0, false, 2053usize));
            }
        }
    }
    for (mask, effective) in [(7, 3), (0x804, 4), (0x3ffff, 0x1ff), (0x3ffff, 0x1ffff)] {
        cases.push((31, effective, mask, true, 0, true, 2053));
    }
    for tail in [1, 4097] {
        cases.push((20, 3, 3, true, tail, false, 2053))
    }
    for tail in [1, 65513] {
        cases.push((20, 3, 3, false, tail, true, 2053))
    }
    cases.push((1, 4, 4, true, 0, false, 0));
    cases.push((32, 3, 3, false, 0, false, 0));
    assert_eq!(cases.len(), 138);
    let mut legs = 0;
    for (index, (valid, mask, original, padding, tail, extension, frames)) in
        cases.into_iter().enumerate()
    {
        let (bytes, oracle) = carrier(valid, mask, original, padding, tail, extension, frames);
        let mut targets = vec![0, 1, 1152, frames.saturating_sub(1), frames];
        targets.retain(|t| *t <= frames);
        targets.sort_unstable();
        targets.dedup();
        for precision in [
            pcm::PrecisionPolicy::Adaptive,
            pcm::PrecisionPolicy::ForceF64,
        ] {
            for &anchor in &targets {
                let filename = format!("wave-compat-{index}-{legs}.wav");
                let observation = fixture.put(&filename, &bytes);
                let mut provider =
                    bridge::DecoderProvider::new(Authority(Arc::new(AtomicBool::new(true))));
                let inspected = bridge::inspect(observation, Default::default()).unwrap();
                assert_eq!(inspected.availability(), bridge::Availability::Symphonia);
                let spec = inspected.spec().unwrap();
                let native = pcm::NativeSample::Integer(
                    pcm::IntegerSpec::new(
                        (valid.div_ceil(8) * 8) as u8,
                        valid as u8,
                        valid > 8,
                        pcm::Alignment::Left,
                    )
                    .unwrap(),
                );
                assert_eq!(spec.native, native);
                assert_eq!(spec.layout.mask(), mask);
                let decision = policy::shared_decision(
                    policy::EndpointKey {
                        id: "synthetic-compat-no-device".into(),
                        generation: 9,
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
                        mask,
                        pcm::Encoding::Float64,
                        policy::HeaderForm::Extensible,
                    )
                    .unwrap()
                    .wire(),
                )
                .unwrap();
                let segment = provider.register(inspected, stamp(), decision).unwrap();
                let (cancel, _) = cancellation(&segment);
                let mut source = provider.open(&segment, cancel).unwrap();
                assert!(
                    std::fs::OpenOptions::new()
                        .write(true)
                        .open(fixture.0.join(&filename))
                        .is_err()
                );
                source.seek(fence(&segment), anchor as u64).unwrap();
                let mut sink = Sink {
                    identity: segment.identity,
                    next: anchor as u64,
                    channels: mask.count_ones() as usize,
                    mask,
                    native,
                    oracle: &oracle,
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
                assert_eq!(sink.next, frames as u64);
                assert_eq!(sink.calls == 0, anchor == frames);
                assert_eq!(source.decode_generation(), segment.decode_generation);
                source.retire().unwrap();
                drop(source);
                provider.unregister(segment.identity).unwrap();
                legs += 1;
            }
        }
    }
    assert_eq!(legs, 1364);
    println!(
        "D35_ORDINARY_PROVIDER configurations=138 exact_native_precision_suffix_EOF_legs={legs} source_readonly_original_cleanup=true no_endpoint=true"
    );
}
