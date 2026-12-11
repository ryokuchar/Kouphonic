//! Native conversion with the device's bounded policy and independent PCM/counts.
use super::*;
use crate::playback::{device::conversion_limits, pcm::assert_no_heap};

#[test]
fn adaptive_policy_has_known_batches_extreme_rate_ceiling_and_rejects_invalid_rates() {
    for (source, output, input_frames, output_frames) in [
        (8_000, 8_000, 128, 2176),
        (44_100, 48_000, 441, 2528),
        (48_000, 44_100, 480, 2489),
        (48_000, 48_000, 480, 2528),
        (96_000, 96_000, 512, 2560),
        (8_000, 384_000, 128, 8192),
        (384_000, 8_000, 512, 2059),
    ] {
        let limits = conversion_limits(source, output).unwrap();
        assert_eq!(limits.max_input_frames, input_frames);
        assert_eq!(limits.max_output_frames, output_frames);
    }
    for invalid in [0, 7999, 384_001, u32::MAX] {
        assert!(conversion_limits(invalid, 48_000).is_err());
        assert!(conversion_limits(48_000, invalid).is_err());
    }
}

#[test]
fn adaptive_exact_prepared_capacity_and_short_rejection_do_not_consume_input_or_drain() {
    let format = AudioFormat::float32(48_000, 2, 3);
    let limits = conversion_limits(48_000, 48_000).unwrap();
    let mut converter = Converter::new(format, format, limits).unwrap();
    let input = vec![0.25; limits.max_input_frames * 2];
    let capacity = converter.max_prepared_bytes();
    assert_eq!(capacity, 20_224);
    let mut bytes = vec![0xa5; capacity + 1];
    assert_eq!(
        converter.prepare(&input, &mut bytes[..capacity - 1]),
        Err(ConversionError::OutputTooSmall)
    );
    assert!(bytes.iter().all(|byte| *byte == 0xa5));
    let oversized_input = vec![0.25; (limits.max_input_frames + 1) * 2];
    assert_eq!(
        converter.prepare(&oversized_input, &mut bytes[..capacity]),
        Err(ConversionError::InvalidInput)
    );
    assert!(bytes.iter().all(|byte| *byte == 0xa5));
    let frames = assert_no_heap(|| converter.prepare(&input, &mut bytes[..capacity])).unwrap();
    assert_eq!(frames, limits.max_input_frames);
    assert!(
        bytes[..frames * 8]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|sample| *sample == 0.25_f32.to_le_bytes())
    );
    assert!(bytes[frames * 8..].iter().all(|byte| *byte == 0xa5));
    bytes.fill(0xa5);
    assert_eq!(
        converter.drain_prepared(&mut bytes[..capacity - 1]),
        Err(ConversionError::OutputTooSmall)
    );
    assert!(!converter.draining);
    assert!(bytes.iter().all(|byte| *byte == 0xa5));
    assert_eq!(converter.drain_prepared(&mut bytes[..capacity]).unwrap(), 0);
    assert!(converter.is_drained());
}

#[test]
fn adaptive_rate_batches_short_final_chunks_and_drain_match_independent_tone_and_counts() {
    for (source, output) in [
        (8_000, 8_000),
        (44_100, 48_000),
        (48_000, 44_100),
        (48_000, 48_000),
        (8_000, 384_000),
        (384_000, 8_000),
    ] {
        let limits = conversion_limits(source, output).unwrap();
        let mut converter = Converter::new(
            AudioFormat::float32(source, 1, 4),
            AudioFormat::float32(output, 1, 4),
            limits,
        )
        .unwrap();
        let payload = converter.scratch_bytes();
        let input_ptr = converter.input_scratch.as_ptr();
        let output_ptr = converter.output_scratch.as_ptr();
        let capacity = converter.max_prepared_bytes();
        let mut bytes = vec![0xa5; capacity + 16];
        let mut input = vec![0.0; limits.max_input_frames];
        let mut fed = 0;
        let mut emitted = 0;
        let mut last_input_frames = 0;
        let mut max_error = 0.0_f64;
        let mut inspect = |bytes: &[u8]| {
            for sample in bytes.as_chunks::<4>().0 {
                if emitted >= output as usize / 10 && emitted < output as usize * 9 / 10 {
                    let expected = 0.25
                        * (std::f64::consts::TAU * 100.0 * emitted as f64 / f64::from(output))
                            .sin();
                    max_error =
                        max_error.max((f64::from(f32::from_le_bytes(*sample)) - expected).abs());
                }
                emitted += 1;
            }
        };
        while fed < source as usize {
            // The first short read makes the final read short even at exact
            // whole-second multiples of the policy's normal batch size.
            let frames = if fed == 0 {
                17
            } else {
                limits.max_input_frames
            }
            .min(source as usize - fed);
            for (index, value) in input[..frames].iter_mut().enumerate() {
                *value = (0.25
                    * (std::f64::consts::TAU * 100.0 * (fed + index) as f64 / f64::from(source))
                        .sin()) as f32;
            }
            bytes.fill(0xa5);
            let count =
                assert_no_heap(|| converter.prepare(&input[..frames], &mut bytes[..capacity]))
                    .unwrap();
            inspect(&bytes[..count * 4]);
            assert!(bytes[count * 4..].iter().all(|byte| *byte == 0xa5));
            fed += frames;
            last_input_frames = frames;
        }
        assert!(last_input_frames < limits.max_input_frames);
        for _ in 0..16 {
            bytes.fill(0xa5);
            let count =
                assert_no_heap(|| converter.drain_prepared(&mut bytes[..capacity])).unwrap();
            inspect(&bytes[..count * 4]);
            assert!(bytes[count * 4..].iter().all(|byte| *byte == 0xa5));
            if count == 0 {
                break;
            }
        }
        assert!(converter.is_drained(), "{source}->{output}");
        assert_eq!(emitted, output as usize, "{source}->{output}");
        assert!(max_error < 3e-4, "{source}->{output}: {max_error}");
        assert_eq!(converter.scratch_bytes(), payload);
        assert_eq!(converter.input_scratch.as_ptr(), input_ptr);
        assert_eq!(converter.output_scratch.as_ptr(), output_ptr);
    }
}

#[test]
#[ignore = "Fixed Release component observation; requires a released execution slot"]
fn matched_conversion_batches() {
    fn feed(
        converter: &mut Converter,
        input: &[f32],
        bytes: &mut [u8],
        total: usize,
    ) -> (usize, usize) {
        let channels = 2;
        let batch = input.len() / channels;
        let mut left = total;
        let mut frames = 0;
        let mut calls = 0;
        while left != 0 {
            let count = left.min(batch);
            let produced = converter
                .prepare(&input[..count * channels], bytes)
                .unwrap();
            std::hint::black_box(&bytes[..produced * channels * 4]);
            frames += produced;
            calls += 1;
            left -= count;
        }
        (frames, calls)
    }
    if cfg!(debug_assertions) {
        panic!("Use the Release profile");
    }
    for (source, output) in [
        (48_000, 48_000),
        (44_100, 48_000),
        (8_000, 384_000),
        (384_000, 8_000),
    ] {
        let policy = conversion_limits(source, output).unwrap();
        for (leg, batch) in [128, policy.max_input_frames, policy.max_input_frames, 128]
            .into_iter()
            .enumerate()
        {
            // Reproduce the previous fixed-input/output-headroom policy in the
            // same binary. This isolates conversion batching, not whole-player
            // effects or a predecessor executable comparison.
            let limits = if leg == 0 || leg == 3 {
                ConversionLimits {
                    max_input_frames: 128,
                    max_output_frames: (128 * output as usize / source as usize + 2048).min(8192),
                    byte_cap: 524_288,
                }
            } else {
                policy
            };
            let mut converter = Converter::new(
                AudioFormat::float32(source, 2, 3),
                AudioFormat::float32(output, 2, 3),
                limits,
            )
            .unwrap();
            let input = vec![0.125; batch * 2];
            let mut bytes = vec![0; converter.max_prepared_bytes()];
            let (warmup, _) = feed(&mut converter, &input, &mut bytes, source as usize);
            let start = std::time::Instant::now();
            let (mut frames, calls) =
                feed(&mut converter, &input, &mut bytes, source as usize * 10);
            let mut drains = 0;
            for _ in 0..16 {
                let count = converter.drain_prepared(&mut bytes).unwrap();
                std::hint::black_box(&bytes[..count * 8]);
                frames += count;
                drains += 1;
                if count == 0 {
                    break;
                }
            }
            let elapsed = start.elapsed().as_nanos();
            assert!(converter.is_drained());
            assert_eq!(frames + warmup, output as usize * 11);
            println!(
                "source={source} output={output} leg={leg} batch={batch} prepare_calls={calls} drain_calls={drains} elapsed_ns={elapsed} scratch_bytes={} pending_bytes={}",
                converter.scratch_bytes(),
                bytes.len()
            );
        }
    }
}
