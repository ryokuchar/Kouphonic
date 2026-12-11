use super::*;

const ENCODINGS: [Encoding; 4] = [
    Encoding::Pcm16,
    Encoding::Pcm24,
    Encoding::Pcm24In32,
    Encoding::Pcm32,
];

fn plan(bits: u8, encoding: Encoding, active: ChannelMask) -> IntegerPack {
    IntegerPack {
        valid_bits: bits,
        policy: PrecisionPolicy::Adaptive,
        encoding,
        active_channels: active,
        allow_bypass: true,
    }
}

// Independently select bytes from the canonical signed-left word. No production
// packing or floating conversion is used by this oracle.
fn expected(samples: &[i32], encoding: Encoding) -> Vec<u8> {
    let mut bytes = Vec::new();
    for sample in samples {
        let word = sample.to_le_bytes();
        match encoding {
            Encoding::Pcm16 => bytes.extend_from_slice(&word[2..]),
            Encoding::Pcm24 => bytes.extend_from_slice(&word[1..]),
            Encoding::Pcm24In32 | Encoding::Pcm32 => bytes.extend_from_slice(&word),
            _ => unreachable!(),
        }
    }
    bytes
}

fn corpus(bits: u8, count: usize) -> Vec<i32> {
    let padding = u32::MAX.checked_shr(u32::from(bits)).unwrap_or(0);
    (0..count)
        .map(|index| {
            let word = match index % 9 {
                0 => 0,
                1 => i32::MIN as u32,
                2 => i32::MAX as u32,
                3 => 1u32 << (32 - bits),
                4 => u32::MAX,
                _ => (index as u32).wrapping_mul(0x9e37_79b9).rotate_left(13),
            };
            (word & !padding) as i32
        })
        .collect()
}

#[test]
fn exact_integer_bytes_all_depths_encodings_and_storage() {
    assert_eq!(corpus(32, 5), [0, i32::MIN, i32::MAX, 1, -1]);
    for bits in 1..=32 {
        for layout in [
            mono(),
            stereo(),
            Layout::from_mask(KNOWN_SPEAKER_MASK).unwrap(),
        ] {
            let channels = layout.channels();
            let active = (1 << channels) - 1;
            for frames in [0, 1, 17, 512] {
                let samples = corpus(bits, frames * channels);
                let planes: Vec<Vec<i32>> = (0..channels)
                    .map(|channel| {
                        samples
                            .iter()
                            .skip(channel)
                            .step_by(channels)
                            .copied()
                            .collect()
                    })
                    .collect();
                let refs: Vec<&[i32]> = planes.iter().map(Vec::as_slice).collect();
                for encoding in ENCODINGS {
                    if encoding.valid_bits() < bits {
                        continue;
                    }
                    let wanted = expected(&samples, encoding);
                    let mut output = vec![0xa5; wanted.len()];
                    for storage in [Samples::Interleaved(&samples), Samples::Planar(&refs)] {
                        let input = PcmView::new(storage, frames, layout).unwrap();
                        EVENTS.with(|v| v.set(0));
                        WATCH.with(|v| v.set(true));
                        let result = pack_integer(
                            input,
                            plan(bits, encoding, active),
                            Gain::new(1.0, false).unwrap(),
                            &mut output,
                        );
                        WATCH.with(|v| v.set(false));
                        assert_eq!(EVENTS.with(Cell::get), 0);
                        assert_eq!(
                            result,
                            Ok(PackStats {
                                samples: samples.len() as u64,
                                clipped: 0
                            })
                        );
                        assert_eq!(
                            output, wanted,
                            "bits={bits}, encoding={encoding:?}, frames={frames}, channels={channels}"
                        );
                        output.fill(0xa5);
                    }
                }
            }
        }
    }
}

#[test]
fn exact_integer_preflight_preserves_destination_and_error_priority() {
    let layout = stereo();
    for bits in 1..32 {
        for encoding in ENCODINGS {
            if encoding.valid_bits() < bits {
                continue;
            }
            for position in [0, 17, 33] {
                let mut samples = corpus(bits, 34);
                samples[position] |= 1;
                let input = view(&samples, layout);
                let mut out = vec![0xa5; samples.len() * encoding.bytes()];
                EVENTS.with(|v| v.set(0));
                WATCH.with(|v| v.set(true));
                let result = pack_integer(
                    input,
                    plan(bits, encoding, 3),
                    Gain::new(1.0, false).unwrap(),
                    &mut out,
                );
                WATCH.with(|v| v.set(false));
                assert_eq!(EVENTS.with(Cell::get), 0);
                assert_eq!(result, Err(Error::Format));
                assert!(out.iter().all(|&byte| byte == 0xa5));
                let len = out.len();
                assert_eq!(
                    pack_integer(
                        input,
                        plan(bits, encoding, 3),
                        Gain::new(1.0, false).unwrap(),
                        &mut out[..len - 1]
                    ),
                    Err(Error::Capacity)
                );
                let mut invalid = plan(bits, encoding, 4);
                assert_eq!(
                    pack_integer(input, invalid, Gain::new(1.0, false).unwrap(), &mut out),
                    Err(Error::Layout)
                );
                invalid.policy = PrecisionPolicy::ForceF64;
                assert_eq!(
                    pack_integer(input, invalid, Gain::new(1.0, false).unwrap(), &mut out),
                    Err(Error::Precision)
                );
                assert!(out.iter().all(|&byte| byte == 0xa5));
            }
        }
    }
}

#[test]
#[ignore = "Explicit synthetic Release timing; no device or process CPU claim"]
fn measured_exact_integer_pack() {
    use std::{hint::black_box, time::Instant};
    for layout in [stereo(), Layout::from_mask(KNOWN_SPEAKER_MASK).unwrap()] {
        let channels = layout.channels();
        for encoding in ENCODINGS {
            let bits = encoding.valid_bits();
            let samples = corpus(bits, 512 * channels);
            let input = view(&samples, layout);
            let plan = plan(bits, encoding, (1 << channels) - 1);
            let gain = Gain::new(1.0, false).unwrap();
            let mut out = vec![0; samples.len() * encoding.bytes()];
            let iterations = 4096;
            for _ in 0..256 {
                black_box(
                    pack_integer(
                        black_box(input),
                        black_box(plan),
                        black_box(gain),
                        black_box(&mut out),
                    )
                    .unwrap(),
                );
            }
            let mut trials = [0u128; 7];
            for trial in &mut trials {
                let start = Instant::now();
                for _ in 0..iterations {
                    black_box(
                        pack_integer(
                            black_box(input),
                            black_box(plan),
                            black_box(gain),
                            black_box(&mut out),
                        )
                        .unwrap(),
                    );
                }
                *trial = start.elapsed().as_nanos();
            }
            assert_eq!(out, expected(&samples, encoding));
            let digest = out.iter().fold(0xcbf29ce484222325u64, |h, byte| {
                (h ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
            });
            println!(
                "PACK {{\"channels\":{channels},\"encoding\":\"{encoding:?}\",\"iterations\":{iterations},\"trials_ns\":{trials:?},\"digest\":\"{digest:016x}\"}}"
            );
        }
    }
}
