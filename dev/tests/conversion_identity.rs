//! Isolated proposal tests, intended for dev/tests after explicit application.
//! Native oracle disables only the shortcut before its first feed. No timing.
use super::*;
use crate::playback::pcm::assert_no_heap;

fn limits() -> ConversionLimits {
    ConversionLimits {
        max_input_frames: 512,
        max_output_frames: 8192,
        byte_cap: 524_288,
    }
}

fn pair(
    input: AudioFormat,
    output: AudioFormat,
    limits: ConversionLimits,
) -> (Converter, Converter) {
    let mut fast = Converter::new(input, output, limits).unwrap();
    let mut native = Converter::new(input, output, limits).unwrap();
    // Preserve the old feed/check_bound/run_native implementation as oracle.
    // Neither native context has consumed input or changed options yet.
    native.identity = false;
    fast.work = ConversionWork::default();
    native.work = ConversionWork::default();
    (fast, native)
}

#[test]
fn identity_eligibility_uses_semantic_layouts_and_equal_rates() {
    for rate in [8_000, 44_100, 48_000, 384_000] {
        for (channels, input_mask, output_mask) in [
            (1, 0, 4),
            (1, 4, 0),
            (1, 1, 1),
            (2, 0, 3),
            (2, 3, 0),
            (6, 0, 0),
            (8, 0, 0),
        ] {
            let converter = Converter::new(
                AudioFormat::float32(rate, channels, input_mask),
                AudioFormat::float32(rate, channels, output_mask),
                limits(),
            )
            .unwrap();
            assert!(converter.identity);
            // Native version/init and initial bound admission still occurred.
            assert_eq!(converter.work.delay_calls, 1);
            assert_eq!(converter.work.bound_calls, 1);
            assert_eq!(converter.work.convert_calls, 0);
        }
    }
    let format = AudioFormat::float32(48_000, 2, 3);
    assert_eq!(
        Converter::new(
            format,
            format,
            ConversionLimits {
                max_output_frames: 511,
                ..limits()
            },
        )
        .err(),
        Some(ConversionError::Limit)
    );
    let invalid = AudioFormat::float32(48_000, 2, 4);
    assert_eq!(
        Converter::new(invalid, format, limits()).err(),
        Some(ConversionError::InvalidFormat)
    );
}

#[test]
fn identity_prepared_bits_match_native_and_scalar_normalization_across_blocks() {
    // Covers signed zero, smallest/largest subnormals, finite headroom, extrema,
    // distinct channel positions, quiet/signaling NaNs and both infinities.
    let pattern = [
        0.0,
        -0.0,
        f32::from_bits(1),
        f32::from_bits(0x807f_ffff),
        f32::MIN_POSITIVE,
        0.25,
        -0.5,
        1.5,
        -2.5,
        f32::MAX,
        -f32::MAX,
        f32::NAN,
        f32::from_bits(0x7f80_0001),
        f32::INFINITY,
        -f32::INFINITY,
    ];
    for rate in [8_000, 44_100, 48_000, 384_000] {
        for (channels, input_mask, output_mask) in [(1, 0, 4), (2, 3, 0), (6, 0, 0), (8, 0, 0)] {
            let (mut fast, mut native) = pair(
                AudioFormat::float32(rate, channels, input_mask),
                AudioFormat::float32(rate, channels, output_mask),
                limits(),
            );
            assert!(fast.identity);
            let scratch = fast.scratch_bytes();
            let input_ptr = fast.input_scratch.as_ptr();
            let output_ptr = fast.output_scratch.as_ptr();
            let mut a = vec![0xa5; fast.max_prepared_bytes() + 16];
            let mut b = a.clone();
            let mut sample_offset = 0;
            let blocks = [1, 15, 16, 17, 127, 128, 129, 479, 480, 511, 512];
            for frames in blocks {
                let input: Vec<_> = (0..frames * usize::from(channels))
                    .map(|index| pattern[(sample_offset + index) % pattern.len()])
                    .collect();
                a.fill(0xa5);
                b.fill(0xa5);
                let af = assert_no_heap(|| fast.prepare(&input, &mut a)).unwrap();
                let bf = assert_no_heap(|| native.prepare(&input, &mut b)).unwrap();
                assert_eq!((af, bf), (frames, frames));
                assert_eq!(a, b, "rate={rate} channels={channels} frames={frames}");
                for (bytes, sample) in a[..input.len() * 4].as_chunks::<4>().0.iter().zip(&input) {
                    let expected = if sample.is_finite() {
                        sample.to_bits()
                    } else {
                        0
                    };
                    assert_eq!(u32::from_le_bytes(*bytes), expected);
                }
                assert!(a[input.len() * 4..].iter().all(|byte| *byte == 0xa5));
                sample_offset += input.len();
            }
            assert_eq!(
                fast.work,
                ConversionWork {
                    identity_samples: sample_offset as u64,
                    ..Default::default()
                }
            );
            assert_eq!(native.work.delay_calls, blocks.len() as u64);
            assert_eq!(native.work.bound_calls, blocks.len() as u64);
            assert_eq!(native.work.convert_calls, blocks.len() as u64);
            assert_eq!(native.work.copied_input_samples, sample_offset as u64);
            let before = fast.work;
            assert_eq!(fast.drain_prepared(&mut a).unwrap(), 0);
            assert_eq!(native.drain_prepared(&mut b).unwrap(), 0);
            assert_eq!(fast.work, before);
            assert!(fast.is_drained() && native.is_drained());
            assert_eq!(fast.scratch_bytes(), scratch);
            assert_eq!(fast.input_scratch.as_ptr(), input_ptr);
            assert_eq!(fast.output_scratch.as_ptr(), output_ptr);
        }
    }
}

#[test]
fn identity_gain_packing_and_delayed_headroom_match_old_native_path() {
    let source = AudioFormat::float32(48_000, 2, 0);
    for (encoding, bits, valid) in [
        (SampleEncoding::Float, 32, 32),
        (SampleEncoding::SignedInteger, 16, 16),
        (SampleEncoding::SignedInteger, 24, 24),
        (SampleEncoding::SignedInteger, 32, 24),
        (SampleEncoding::SignedInteger, 32, 32),
    ] {
        let output = AudioFormat {
            encoding,
            container_bits: bits,
            valid_bits: valid,
            ..AudioFormat::float32(48_000, 2, 3)
        };
        let input = [1.5, -1.5, 2.5, -2.5, 0.0, -0.0, f32::NAN, f32::INFINITY];
        let (mut fast, mut native) = pair(source, output, limits());
        assert!(fast.identity); // Final integer descriptors still prepare floats.
        let mut a = vec![0xa5; fast.max_output_bytes() + 16];
        let mut b = a.clone();
        for gain in [0.0, 0.25, 0.5, 1.0] {
            a.fill(0xa5);
            b.fill(0xa5);
            assert_eq!(fast.convert(&input, gain, &mut a).unwrap(), 4);
            assert_eq!(native.convert(&input, gain, &mut b).unwrap(), 4);
            assert_eq!(a, b);
            if gain == 0.0 {
                if encoding == SampleEncoding::Float {
                    // Existing float packing preserves negative zero at gain0.
                    let expected = [0, 0x8000_0000, 0, 0x8000_0000, 0, 0x8000_0000, 0, 0];
                    for (bytes, bits) in
                        a[..input.len() * 4].as_chunks::<4>().0.iter().zip(expected)
                    {
                        assert_eq!(u32::from_le_bytes(*bytes), bits);
                    }
                } else {
                    assert!(
                        a[..4 * output.frame_bytes().unwrap()]
                            .iter()
                            .all(|byte| *byte == 0)
                    );
                }
            }
        }
        let mut prepared = vec![0xa5; fast.max_prepared_bytes()];
        assert_eq!(fast.prepare(&input, &mut prepared).unwrap(), 4);
        assert_eq!(&prepared[..4], &1.5_f32.to_le_bytes());
        render_prepared(&prepared[..input.len() * 4], output, 0.5, &mut a).unwrap();
        let expected: &[u8] = match (encoding, bits, valid) {
            (SampleEncoding::Float, _, _) => &[0, 0, 0x40, 0x3f], // 0.75f32
            (_, 16, _) => &[0, 0x60],
            (_, 24, _) => &[0, 0, 0x60],
            (_, 32, _) => &[0, 0, 0, 0x60],
            _ => unreachable!(),
        };
        assert_eq!(&a[..expected.len()], expected);
    }
}

#[test]
fn identity_refusals_empty_input_and_drain_keep_old_error_order_and_sentinels() {
    let format = AudioFormat::float32(48_000, 2, 3);
    let (mut fast, mut native) = pair(format, format, limits());
    let oversized = vec![0.25; (limits().max_input_frames + 1) * 2];
    for owner in [&mut fast, &mut native] {
        let capacity = owner.max_prepared_bytes();
        let mut bytes = vec![0xa5; capacity];
        let work = owner.work;
        assert_eq!(
            owner.prepare(&[], &mut bytes),
            Err(ConversionError::InvalidInput)
        );
        assert_eq!(
            owner.prepare(&[0.25], &mut bytes),
            Err(ConversionError::InvalidInput)
        );
        assert_eq!(
            owner.prepare(&oversized, &mut bytes),
            Err(ConversionError::InvalidInput)
        );
        assert_eq!(
            owner.prepare(&[0.25, -0.25], &mut bytes[..capacity - 1]),
            Err(ConversionError::OutputTooSmall)
        );
        assert_eq!(
            owner.convert(&[0.25, -0.25], f32::NAN, &mut bytes),
            Err(ConversionError::InvalidGain)
        );
        assert_eq!(
            owner.drain(f32::INFINITY, &mut bytes),
            Err(ConversionError::InvalidGain)
        );
        assert_eq!(
            owner.drain_prepared(&mut bytes[..capacity - 1]),
            Err(ConversionError::OutputTooSmall)
        );
        assert!(!owner.draining && !owner.drained);
        assert_eq!(owner.work, work);
        assert!(bytes.iter().all(|byte| *byte == 0xa5));
        assert_eq!(owner.drain_prepared(&mut bytes).unwrap(), 0); // No prior input.
        assert!(owner.draining && owner.drained);
        let after = owner.work;
        assert_eq!(owner.drain_prepared(&mut bytes).unwrap(), 0);
        assert_eq!(
            owner.prepare(&[0.25, -0.25], &mut bytes),
            Err(ConversionError::Draining)
        );
        // prepare checks capacity first; convert checks drained first.
        assert_eq!(
            owner.prepare(&[0.25, -0.25], &mut []),
            Err(ConversionError::OutputTooSmall)
        );
        assert_eq!(
            owner.convert(&[0.25, -0.25], f32::NAN, &mut []),
            Err(ConversionError::Draining)
        );
        assert_eq!(owner.work, after);
        assert!(bytes.iter().all(|byte| *byte == 0xa5));
    }
    assert_eq!(fast.work, ConversionWork::default());
    assert_eq!(native.work.delay_calls, 1);
    assert_eq!(native.work.bound_calls, 1);
    assert_eq!(native.work.convert_calls, 1);
}

#[test]
fn unequal_rates_channels_or_speaker_positions_keep_native_work_and_parity() {
    for (source_rate, output_rate, input_channels, output_channels, input_mask, output_mask) in [
        (44_100, 48_000, 2, 2, 3, 3),
        (48_000, 44_100, 2, 2, 3, 3),
        (8_000, 384_000, 2, 2, 3, 3),
        (384_000, 8_000, 2, 2, 3, 3),
        (48_000, 48_000, 1, 2, 4, 3),
        (48_000, 48_000, 6, 6, 0x60f, 0x3f),
    ] {
        let limits = ConversionLimits {
            max_input_frames: 128,
            ..limits()
        };
        let (mut fast, mut native) = pair(
            AudioFormat::float32(source_rate, input_channels, input_mask),
            AudioFormat::float32(output_rate, output_channels, output_mask),
            limits,
        );
        assert!(!fast.identity);
        let input: Vec<_> = (0..128 * usize::from(input_channels))
            .map(|index| ((index % 17) as f32 - 8.0) / 32.0)
            .collect();
        let mut a = vec![0xa5; fast.max_prepared_bytes()];
        let mut b = a.clone();
        assert_eq!(
            fast.prepare(&input, &mut a).unwrap(),
            native.prepare(&input, &mut b).unwrap()
        );
        assert_eq!(a, b);
        assert_eq!(fast.work, native.work);
        assert_eq!(
            (
                fast.work.delay_calls,
                fast.work.bound_calls,
                fast.work.convert_calls
            ),
            (1, 1, 1)
        );
        assert_eq!(fast.work.copied_input_samples, input.len() as u64);
        for _ in 0..16 {
            a.fill(0xa5);
            b.fill(0xa5);
            let ac = fast.drain_prepared(&mut a).unwrap();
            let bc = native.drain_prepared(&mut b).unwrap();
            assert_eq!(ac, bc);
            assert_eq!(a, b);
            if ac == 0 {
                break;
            }
        }
        assert!(fast.is_drained() && native.is_drained());
    }
}

#[test]
fn identity_fresh_owners_have_no_tail_or_cross_generation_pcm() {
    for value in [1.5_f32, -0.25, 0.0] {
        let format = AudioFormat::float32(48_000, 2, 3);
        let (mut fast, mut native) = pair(format, format, limits());
        assert!(!fast.draining && !fast.drained);
        let input = [value; 34];
        let mut a = vec![0xa5; fast.max_prepared_bytes()];
        let mut b = a.clone();
        assert_eq!(fast.prepare(&input, &mut a).unwrap(), 17);
        assert_eq!(native.prepare(&input, &mut b).unwrap(), 17);
        assert_eq!(a, b);
        assert_eq!(&a[..4], &value.to_le_bytes());
        assert_eq!(fast.drain_prepared(&mut a).unwrap(), 0);
        assert_eq!(native.drain_prepared(&mut b).unwrap(), 0);
        // Seek/reset/device generations already construct a new Converter.
        // These owners drop here; no native buffered state is reused.
    }
}
