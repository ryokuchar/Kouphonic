use super::*;

#[cfg(windows)]
#[path = "../../dev/tests/conversion_batch.rs"]
mod adaptive_batch;

#[test]
fn public_packing_byte_cap_accepts_exact_limit_and_rejects_excess_before_writes() {
    let format = AudioFormat::float32(48_000, 1, 4);
    let count = MAX_CONVERSION_BYTES / 4;
    // Byte-admitted work may exceed the Converter's per-call frame ceiling.
    assert!(count > MAX_CONVERSION_FRAMES);
    let input = vec![0.25; count + 1];
    let mut output = vec![0xa5; MAX_CONVERSION_BYTES + 4];
    assert_eq!(
        pack_samples(&input, format, 1.0, &mut output),
        Err(ConversionError::Limit)
    );
    assert!(output.iter().all(|byte| *byte == 0xa5));
    assert_eq!(
        pack_samples(&input[..count], format, 1.0, &mut output),
        Ok(MAX_CONVERSION_BYTES)
    );
    assert!(
        output[..MAX_CONVERSION_BYTES]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|bytes| *bytes == 0.25_f32.to_le_bytes())
    );
    assert_eq!(&output[MAX_CONVERSION_BYTES..], &[0xa5; 4]);
}

fn integer(bits: u16, valid: u16) -> AudioFormat {
    AudioFormat {
        encoding: SampleEncoding::SignedInteger,
        container_bits: bits,
        valid_bits: valid,
        ..AudioFormat::float32(48_000, 1, 4)
    }
}
fn limits() -> ConversionLimits {
    ConversionLimits {
        max_input_frames: 128,
        max_output_frames: 8192,
        byte_cap: 524_288,
    }
}
fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

fn target_formats() -> [AudioFormat; 5] {
    [
        AudioFormat::float32(48_000, 1, 4),
        integer(16, 16),
        integer(24, 24),
        integer(32, 24),
        integer(32, 32),
    ]
}

#[test]
fn prepared_converter_keeps_headroom_until_current_gain_in_every_encoding() {
    let input = [-2.0, 2.0, -1.5, 1.5];
    for format in target_formats() {
        let mut owner =
            Converter::new(AudioFormat::float32(48_000, 1, 4), format, limits()).unwrap();
        let mut prepared = vec![0; owner.max_prepared_bytes()];
        assert_eq!(owner.prepare(&input, &mut prepared).unwrap(), 4);
        assert_eq!(floats(&prepared[..16]), input);
        let original: [u8; 16] = prepared[..16].try_into().unwrap();
        let width = usize::from(format.container_bits / 8);
        let mut actual = [99_u8; 20];
        for (gain, expected_float) in [
            (1.0, [-1.0_f32, 1.0, -1.0, 1.0]),
            (0.0, [0.0; 4]),
            (0.5, [-1.0, 1.0, -0.75, 0.75]),
            (0.25, [-0.5, 0.5, -0.375, 0.375]),
            (1.0, [-1.0, 1.0, -1.0, 1.0]),
        ] {
            super::super::pcm::assert_no_heap(|| {
                render_prepared(&original, format, gain, &mut actual).unwrap();
            });
            if gain == 0.0 {
                assert!(actual[..4 * width].iter().all(|byte| *byte == 0));
            }
            if format.encoding == SampleEncoding::Float {
                assert_eq!(floats(&actual[..16]), expected_float);
            } else {
                let scale = 1_i64 << (format.valid_bits - 1);
                let expected_integer = match gain {
                    0.0 => [0; 4],
                    0.5 => [-scale, scale - 1, -3 * scale / 4, 3 * scale / 4],
                    0.25 => [-scale / 2, scale / 2, -3 * scale / 8, 3 * scale / 8],
                    _ => [-scale, scale - 1, -scale, scale - 1],
                };
                for (sample, expected) in actual[..4 * width]
                    .chunks_exact(width)
                    .zip(expected_integer)
                {
                    let aligned = (expected << (format.container_bits - format.valid_bits)) as i32;
                    assert_eq!(sample, &aligned.to_le_bytes()[..width]);
                }
            }
            assert!(actual[4 * width..].iter().all(|byte| *byte == 99));
            assert_eq!(prepared[..16], original);
        }
        assert_eq!(owner.drain_prepared(&mut prepared).unwrap(), 0);
        assert!(owner.is_drained());
        assert_eq!(owner.drain_prepared(&mut prepared).unwrap(), 0);
    }
}

#[test]
fn inrange_integer_resampler_overshoot_and_tail_preserve_attenuation_linearity() {
    let source = AudioFormat::float32(44_100, 1, 4);
    let target = AudioFormat::float32(48_000, 1, 4);
    let mut owner = Converter::new(source, target, limits()).unwrap();
    let mut reference = Converter::new(source, target, limits()).unwrap();
    let mut prepared = vec![0; owner.max_prepared_bytes()];
    let mut reference_bytes = vec![0; reference.max_output_bytes()];
    let mut prepared_signal = Vec::new();
    let mut reference_signal = Vec::new();
    let mut input = [0.0_f32; 128];
    let mut attenuated = [0.0_f32; 128];
    for start in (0..8192).step_by(128) {
        for (index, (sample, half)) in input.iter_mut().zip(&mut attenuated).enumerate() {
            // Every source value is exactly representable legal S16-derived PCM.
            let sign = if ((start + index) / 100) % 2 == 0 {
                1.0
            } else {
                -1.0
            };
            *sample = sign * (32767.0 / 32768.0);
            *half = *sample * 0.5;
        }
        let frames = owner.prepare(&input, &mut prepared).unwrap();
        let reference_frames = reference
            .convert(&attenuated, 1.0, &mut reference_bytes)
            .unwrap();
        assert_eq!(frames, reference_frames);
        prepared_signal.extend_from_slice(&prepared[..frames * 4]);
        reference_signal.extend(floats(&reference_bytes[..frames * 4]));
    }
    let mut tail_frames = 0;
    for _ in 0..8 {
        let frames = owner.drain_prepared(&mut prepared).unwrap();
        let reference_frames = reference.drain(1.0, &mut reference_bytes).unwrap();
        assert_eq!(frames, reference_frames);
        tail_frames += frames;
        prepared_signal.extend_from_slice(&prepared[..frames * 4]);
        reference_signal.extend(floats(&reference_bytes[..frames * 4]));
        if frames == 0 {
            break;
        }
    }
    assert!(owner.is_drained() && reference.is_drained());
    assert!(tail_frames > 0);
    assert_eq!(reference_signal.len(), 8917);
    let peak = reference_signal
        .iter()
        .copied()
        .map(f32::abs)
        .fold(0.0, f32::max);
    assert!(
        peak > 0.63 && peak < 0.65,
        "independent attenuated-input peak {peak}"
    );
    assert!(
        floats(&prepared_signal)
            .iter()
            .any(|value| value.abs() > 1.2)
    );
    for format in target_formats() {
        let width = usize::from(format.container_bits / 8);
        let mut actual = vec![0; reference_signal.len() * width];
        super::super::pcm::assert_no_heap(|| {
            render_prepared(&prepared_signal, format, 0.5, &mut actual).unwrap();
        });
        for (sample, reference) in actual.chunks_exact(width).zip(&reference_signal) {
            if format.encoding == SampleEncoding::Float {
                assert!((f32::from_le_bytes(sample.try_into().unwrap()) - reference).abs() < 2e-6);
            } else {
                let scale = (1_i64 << (format.valid_bits - 1)) as f64;
                let expected = (f64::from(*reference) * scale).round() as i64;
                let aligned = (expected << (format.container_bits - format.valid_bits)) as i32;
                assert_eq!(sample, &aligned.to_le_bytes()[..width]);
            }
        }
    }
}

#[test]
fn prepared_nonfinite_sanitization_does_not_clip_finite_headroom() {
    let format = AudioFormat::float32(48_000, 1, 4);
    let mut owner = Converter::new(format, format, limits()).unwrap();
    let mut prepared = vec![0; owner.max_prepared_bytes()];
    let count = owner
        .prepare(
            &[f32::NAN, f32::INFINITY, -f32::INFINITY, 3.0],
            &mut prepared,
        )
        .unwrap();
    assert_eq!(count, 4);
    assert_eq!(floats(&prepared[..16]), [0.0, 0.0, 0.0, 3.0]);
    let mut actual = [0; 16];
    render_prepared(&prepared[..16], format, 0.25, &mut actual).unwrap();
    assert_eq!(floats(&actual), [0.0, 0.0, 0.0, 0.75]);
    let raw = [f32::NAN.to_le_bytes(), f32::INFINITY.to_le_bytes()].concat();
    render_prepared(&raw, format, 1.0, &mut actual[..8]).unwrap();
    assert_eq!(actual[..8], [0; 8]);
}

#[test]
fn prepared_render_rejects_bad_frames_gains_capacity_before_writing_without_heap() {
    let mut actual = [99; 16];
    let prepared = [0; 16];
    let format = AudioFormat::float32(48_000, 2, 3);
    super::super::pcm::assert_no_heap(|| {
        for gain in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            assert_eq!(
                render_prepared(&prepared, format, gain, &mut actual),
                Err(ConversionError::InvalidGain)
            );
        }
        for length in [1, 4, 7, 9] {
            assert_eq!(
                render_prepared(&prepared[..length], format, 0.0, &mut actual),
                Err(ConversionError::InvalidInput)
            );
        }
        assert_eq!(
            render_prepared(&prepared, format, 0.0, &mut actual[..15]),
            Err(ConversionError::OutputTooSmall)
        );
        assert_eq!(
            render_prepared(&prepared, integer(32, 33), 0.0, &mut actual),
            Err(ConversionError::InvalidFormat)
        );
        render_prepared(&[], format, 0.5, &mut actual).unwrap();
    });
    assert_eq!(actual, [99; 16]);
    let oversized = vec![0; MAX_CONVERSION_BYTES + 8];
    assert_eq!(
        render_prepared(&oversized, format, 0.0, &mut actual),
        Err(ConversionError::Limit)
    );
    assert_eq!(actual, [99; 16]);
}

#[test]
fn preparation_bounds_and_draining_share_one_owning_native_state() {
    let input = AudioFormat::float32(48_000, 1, 4);
    let output = integer(16, 16);
    let mut owner = Converter::new(input, output, limits()).unwrap();
    let mut prepared = vec![99; owner.max_prepared_bytes()];
    assert_eq!(owner.max_prepared_bytes(), limits().max_output_frames * 4);
    assert_eq!(
        owner.prepare(&[2.0], &mut prepared[..owner.max_output_bytes()]),
        Err(ConversionError::OutputTooSmall)
    );
    assert_eq!(
        owner.prepare(&[], &mut prepared),
        Err(ConversionError::InvalidInput)
    );
    assert_eq!(owner.prepare(&[2.0], &mut prepared).unwrap(), 1);
    assert_eq!(floats(&prepared[..4]), [2.0]);
    let scratch = owner.scratch_bytes();
    assert_eq!(owner.drain_prepared(&mut prepared).unwrap(), 0);
    assert_eq!(
        owner.convert(&[0.5], 1.0, &mut prepared),
        Err(ConversionError::Draining)
    );
    assert_eq!(
        owner.prepare(&[0.5], &mut prepared),
        Err(ConversionError::Draining)
    );
    assert_eq!(owner.drain(1.0, &mut prepared).unwrap(), 0);
    assert_eq!(owner.scratch_bytes(), scratch);
}

#[test]
fn render_gain_float_sanitizes_clips_and_uses_current_gain() {
    let format = AudioFormat::float32(48_000, 2, 3);
    let mut prepared = [0_u8; 32];
    for (target, value) in prepared.as_chunks_mut::<4>().0.iter_mut().zip([
        -4.0,
        -0.5,
        0.5,
        4.0,
        f32::NAN,
        f32::INFINITY,
        -f32::INFINITY,
        0.25,
    ]) {
        *target = f32::to_le_bytes(value);
    }
    apply_gain(&mut prepared, format, 0.5).unwrap();
    assert_eq!(
        floats(&prepared),
        [-1.0, -0.25, 0.25, 1.0, 0.0, 0.0, 0.0, 0.125]
    );
    // Preparation precedes the new mute value, which is applied on submission.
    apply_gain(&mut prepared, format, 0.0).unwrap();
    assert_eq!(prepared, [0; 32]);
    let mut invalid_float = f32::NAN.to_le_bytes();
    apply_gain(&mut invalid_float, AudioFormat::float32(48_000, 1, 4), 1.0).unwrap();
    assert_eq!(invalid_float, [0; 4]);
}

#[test]
fn render_gain_integer_half_has_independent_extrema_and_tie_expectations() {
    for (bits, valid, minimum, maximum, half_minimum, half_maximum) in [
        (16, 16, -32768_i32, 32767_i32, -16384_i32, 16384_i32),
        (24, 24, -8388608, 8388607, -4194304, 4194304),
        (32, 24, -8388608, 8388607, -4194304, 4194304),
        (32, 32, i32::MIN, i32::MAX, -1073741824, 1073741824),
    ] {
        let width = usize::from(bits / 8);
        let shift = bits - valid;
        let mut prepared = [0_u8; 24];
        let mut expected = [0_u8; 24];
        for (target, value) in prepared[..6 * width]
            .chunks_exact_mut(width)
            .zip([minimum, -5, -1, 1, 5, maximum])
        {
            target.copy_from_slice(&(value << shift).to_le_bytes()[..width]);
        }
        for (target, value) in expected[..6 * width].chunks_exact_mut(width).zip([
            half_minimum,
            -3,
            -1,
            1,
            3,
            half_maximum,
        ]) {
            target.copy_from_slice(&(value << shift).to_le_bytes()[..width]);
        }
        apply_gain(&mut prepared[..6 * width], integer(bits, valid), 0.5).unwrap();
        assert_eq!(
            &prepared[..6 * width],
            &expected[..6 * width],
            "{valid}-in-{bits}"
        );
    }
}

#[test]
fn render_gain_clears_unused_bits_for_every_valid_integer_width() {
    for bits in [16_u16, 24, 32] {
        let width = usize::from(bits / 8);
        for valid in 1..=bits {
            let shift = bits - valid;
            let minimum = -(1_i64 << (valid - 1));
            let maximum = -minimum - 1;
            let mut prepared = [0_u8; 8];
            let mut expected = [0_u8; 8];
            for (index, value) in [minimum, maximum].into_iter().enumerate() {
                // Nonzero discarded low bits must not enter signed valid PCM.
                let container = ((value << shift) | ((1_i64 << shift) - 1)) as i32;
                prepared[index * width..(index + 1) * width]
                    .copy_from_slice(&container.to_le_bytes()[..width]);
                // Independent integer division oracle, rounding quarter ties away.
                let magnitude = (value.abs() + 2) / 4;
                let rounded = if value < 0 { -magnitude } else { magnitude };
                let aligned = (rounded << shift) as i32;
                expected[index * width..(index + 1) * width]
                    .copy_from_slice(&aligned.to_le_bytes()[..width]);
            }
            apply_gain(&mut prepared[..2 * width], integer(bits, valid), 0.25).unwrap();
            assert_eq!(
                &prepared[..2 * width],
                &expected[..2 * width],
                "{valid}-in-{bits}"
            );
        }
    }
}

#[test]
fn render_gain_integer_unity_preserves_low_precision_and_mute_zeros() {
    let mut prepared = [0_u8; 24];
    for (target, value) in prepared.as_chunks_mut::<4>().0.iter_mut().zip([
        i32::MIN,
        -16777217,
        -1,
        1,
        16777217,
        i32::MAX,
    ]) {
        *target = value.to_le_bytes();
    }
    let original = prepared;
    apply_gain(&mut prepared, integer(32, 32), 1.0).unwrap();
    assert_eq!(prepared, original);
    apply_gain(&mut prepared, integer(32, 32), -0.0).unwrap();
    assert_eq!(prepared, [0; 24]);
}

#[test]
fn render_gain_rejects_invalid_bounds_formats_and_frames_before_writing() {
    let mut untouched = [99_u8; 8];
    for gain in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
        assert_eq!(
            apply_gain(&mut untouched, integer(32, 32), gain),
            Err(ConversionError::InvalidGain)
        );
    }
    assert_eq!(
        apply_gain(&mut untouched, integer(32, 33), 0.0),
        Err(ConversionError::InvalidFormat)
    );
    assert_eq!(
        apply_gain(&mut untouched[..7], integer(32, 32), 0.0),
        Err(ConversionError::InvalidInput)
    );
    assert_eq!(
        apply_gain(&mut untouched[..4], AudioFormat::float32(48_000, 2, 3), 0.0),
        Err(ConversionError::InvalidInput)
    );
    assert_eq!(untouched, [99; 8]);
    let mut over_cap = vec![99; MAX_CONVERSION_BYTES + 4];
    assert_eq!(
        apply_gain(&mut over_cap, integer(32, 32), 0.0),
        Err(ConversionError::Limit)
    );
    assert!(over_cap.iter().all(|byte| *byte == 99));
    apply_gain(&mut [], integer(32, 32), 0.5).unwrap();
}

#[test]
fn render_gain_all_formats_and_rejected_input_have_no_heap_events() {
    let mut output = [0_u8; 128];
    super::super::pcm::assert_no_heap(|| {
        for format in [
            AudioFormat::float32(48_000, 2, 3),
            integer(16, 16),
            integer(24, 24),
            integer(32, 24),
            integer(32, 32),
        ] {
            let length = if format.container_bits == 24 {
                126
            } else {
                128
            };
            for gain in [0.0, 0.25, 1.0] {
                apply_gain(&mut output[..length], format, gain).unwrap();
            }
        }
        assert_eq!(
            apply_gain(&mut output[..1], integer(32, 32), 0.5),
            Err(ConversionError::InvalidInput)
        );
    });
}

#[test]
fn gain_and_float_clipping_are_explicit() {
    let mut output = [0_u8; 32];
    pack_samples(
        &[-4.0, -1.0, -0.5, 0.5, 1.0, 4.0, f32::NAN, f32::INFINITY],
        AudioFormat::float32(48_000, 1, 4),
        0.5,
        &mut output,
    )
    .unwrap();
    assert_eq!(
        floats(&output),
        [-1.0, -0.5, -0.25, 0.25, 0.5, 1.0, 0.0, 0.0]
    );
}
#[test]
fn signed16_has_asymmetric_full_scale_and_nearest_rounding() {
    let mut output = [0_u8; 14];
    pack_samples(
        &[-2.0, -1.0, -0.5, -0.5 / 32768.0, 0.5 / 32768.0, 0.5, 2.0],
        integer(16, 16),
        1.0,
        &mut output,
    )
    .unwrap();
    let values: Vec<_> = output
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();
    assert_eq!(values, [-32768, -32768, -16384, -1, 1, 16384, 32767]);
}
#[test]
fn packed24_and_valid24_in32_differ_only_in_padding() {
    let input = [-1.0, -0.5, 0.0, 0.5, 1.0];
    let mut packed = [0_u8; 15];
    let mut padded = [0_u8; 20];
    pack_samples(&input, integer(24, 24), 1.0, &mut packed).unwrap();
    pack_samples(&input, integer(32, 24), 1.0, &mut padded).unwrap();
    assert_eq!(
        packed,
        [0, 0, 128, 0, 0, 192, 0, 0, 0, 0, 0, 64, 255, 255, 127]
    );
    for (packed, padded) in packed
        .as_chunks::<3>()
        .0
        .iter()
        .zip(padded.as_chunks::<4>().0.iter())
    {
        assert_eq!(padded[0], 0);
        assert_eq!(packed, &padded[1..]);
    }
}
#[test]
fn signed32_clip_and_zero_gain_never_overflow() {
    let mut output = [0_u8; 16];
    pack_samples(
        &[-f32::MAX, -1.0, 1.0, f32::MAX],
        integer(32, 32),
        1.0,
        &mut output,
    )
    .unwrap();
    let values: Vec<_> = output
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| i32::from_le_bytes(*b))
        .collect();
    assert_eq!(values, [i32::MIN, i32::MIN, i32::MAX, i32::MAX]);
    pack_samples(
        &[-f32::MAX, -1.0, 1.0, f32::NAN],
        integer(32, 32),
        0.0,
        &mut output,
    )
    .unwrap();
    assert_eq!(output, [0; 16]);
}
#[test]
fn rejects_invalid_formats_gain_and_buffers_without_writes() {
    let mut untouched = [99_u8; 4];
    assert_eq!(
        pack_samples(&[0.5], integer(24, 25), 1.0, &mut untouched),
        Err(ConversionError::InvalidFormat)
    );
    assert_eq!(
        pack_samples(&[0.5], integer(16, 16), f32::NAN, &mut untouched),
        Err(ConversionError::InvalidGain)
    );
    assert_eq!(
        pack_samples(&[0.5], integer(16, 16), 1.1, &mut untouched),
        Err(ConversionError::InvalidGain)
    );
    assert_eq!(
        pack_samples(&[0.5, 0.5, 0.5], integer(16, 16), 1.0, &mut untouched),
        Err(ConversionError::OutputTooSmall)
    );
    assert_eq!(untouched, [99; 4]);
    assert_eq!(
        AudioFormat::float32(48_000, 2, 4).frame_bytes(),
        Err(ConversionError::InvalidFormat)
    );
}
#[test]
fn native_identity_conversion_keeps_order_channels_and_count() {
    let format = AudioFormat::float32(48_000, 2, 3);
    let mut owner = Converter::new(format, format, limits()).unwrap();
    let mut bytes = vec![0; owner.max_output_bytes()];
    let input: Vec<f32> = (0..128)
        .flat_map(|i| [i as f32 / 512.0, -(i as f32) / 256.0])
        .collect();
    let frames = owner.convert(&input, 1.0, &mut bytes).unwrap();
    assert_eq!(frames, 128);
    assert_eq!(floats(&bytes[..frames * 8]), input);
    assert_eq!(owner.drain(1.0, &mut bytes).unwrap(), 0);
    assert!(owner.is_drained());
    assert_eq!(
        owner.convert(&input, 1.0, &mut bytes),
        Err(ConversionError::Draining)
    );
}
#[test]
fn mono_to_stereo_has_independent_equal_power_matrix_expectation() {
    let mut owner = Converter::new(
        AudioFormat::float32(48_000, 1, 4),
        AudioFormat::float32(48_000, 2, 3),
        limits(),
    )
    .unwrap();
    let mut bytes = vec![0; owner.max_output_bytes()];
    let input = [-0.5, 0.0, 0.25, 0.5];
    let count = owner.convert(&input, 1.0, &mut bytes).unwrap();
    assert_eq!(count, input.len());
    for (frame, source) in floats(&bytes[..count * 8])
        .as_chunks::<2>()
        .0
        .iter()
        .zip(input)
    {
        let expected = source * std::f32::consts::FRAC_1_SQRT_2;
        assert!((frame[0] - expected).abs() < 1e-7);
        assert!((frame[1] - expected).abs() < 1e-7);
    }
}
#[test]
fn native_rate_conversion_drains_exact_second_and_has_bounded_payload() {
    for (source, target) in [
        (44_100, 48_000),
        (48_000, 44_100),
        (8_000, 384_000),
        (384_000, 8_000),
    ] {
        let mut owner = Converter::new(
            AudioFormat::float32(source, 1, 4),
            AudioFormat::float32(target, 1, 4),
            limits(),
        )
        .unwrap();
        let initial_payload = owner.scratch_bytes();
        let initial_input_ptr = owner.input_scratch.as_ptr();
        let initial_output_ptr = owner.output_scratch.as_ptr();
        let mut bytes = vec![0; owner.max_output_bytes()];
        let input = [0.25_f32; 128];
        let mut source_left = source as usize;
        let mut count = 0;
        let mut interior_error = 0.0_f32;
        while source_left > 0 {
            let frames = source_left.min(128);
            let produced = owner.convert(&input[..frames], 1.0, &mut bytes).unwrap();
            count += produced;
            for sample in floats(&bytes[..produced * 4]) {
                interior_error = interior_error.max((sample - 0.25).abs());
            }
            source_left -= frames;
        }
        for _ in 0..8 {
            let produced = owner.drain(1.0, &mut bytes).unwrap();
            count += produced;
            if produced == 0 {
                break;
            }
        }
        assert!(owner.is_drained(), "{source}->{target}");
        assert_eq!(count, target as usize, "{source}->{target}");
        assert!(
            interior_error < 2e-4,
            "{source}->{target}: {interior_error}"
        );
        assert_eq!(owner.scratch_bytes(), initial_payload);
        assert_eq!(owner.input_scratch.as_ptr(), initial_input_ptr);
        assert_eq!(owner.output_scratch.as_ptr(), initial_output_ptr);
        assert_eq!(owner.drain(1.0, &mut bytes).unwrap(), 0);
    }
}
#[test]
fn rejected_short_output_does_not_consume_native_input() {
    let format = AudioFormat::float32(48_000, 1, 4);
    let mut owner = Converter::new(format, format, limits()).unwrap();
    assert_eq!(
        owner.convert(&[0.25; 128], 1.0, &mut [0; 4]),
        Err(ConversionError::OutputTooSmall)
    );
    let mut bytes = vec![0; owner.max_output_bytes()];
    assert_eq!(owner.convert(&[0.5; 128], 1.0, &mut bytes).unwrap(), 128);
    assert_eq!(floats(&bytes[..128 * 4]), [0.5; 128]);
}
#[test]
fn construction_refuses_insufficient_output_or_payload_bounds() {
    let source = AudioFormat::float32(8_000, 8, 0);
    let target = AudioFormat::float32(384_000, 8, 0);
    assert!(matches!(
        Converter::new(
            source,
            target,
            ConversionLimits {
                max_input_frames: 128,
                max_output_frames: 64,
                byte_cap: 524_288
            }
        ),
        Err(ConversionError::Limit)
    ));
    assert!(matches!(
        Converter::new(
            source,
            target,
            ConversionLimits {
                max_input_frames: 128,
                max_output_frames: 8192,
                byte_cap: 262_144
            }
        ),
        Err(ConversionError::Limit)
    ));
}

#[test]
fn native_resampled_tone_matches_time_domain_oracle() {
    for (source, target) in [(44_100_u32, 48_000_u32), (48_000, 44_100)] {
        let mut owner = Converter::new(
            AudioFormat::float32(source, 1, 4),
            AudioFormat::float32(target, 1, 4),
            limits(),
        )
        .unwrap();
        let mut bytes = vec![0; owner.max_output_bytes()];
        let mut input = [0.0_f32; 128];
        let mut fed = 0_usize;
        let mut emitted = 0_usize;
        let mut max_error = 0.0_f64;
        let mut inspect = |samples: &[u8]| {
            for sample in floats(samples) {
                if emitted >= 128 && emitted < target as usize - 128 {
                    let expected = 0.25
                        * (std::f64::consts::TAU * 1000.0 * emitted as f64 / f64::from(target))
                            .sin();
                    max_error = max_error.max((f64::from(sample) - expected).abs());
                }
                emitted += 1;
            }
        };
        while fed < source as usize {
            let frames = 128.min(source as usize - fed);
            for (index, sample) in input[..frames].iter_mut().enumerate() {
                *sample = (0.25
                    * (std::f64::consts::TAU * 1000.0 * (fed + index) as f64 / f64::from(source))
                        .sin()) as f32;
            }
            let count = owner.convert(&input[..frames], 1.0, &mut bytes).unwrap();
            inspect(&bytes[..count * 4]);
            fed += frames;
        }
        for _ in 0..8 {
            let count = owner.drain(1.0, &mut bytes).unwrap();
            inspect(&bytes[..count * 4]);
            if count == 0 {
                break;
            }
        }
        assert!(owner.is_drained());
        assert_eq!(emitted, target as usize);
        assert!(
            max_error < 1e-4,
            "{source}->{target}: sine maximum absolute error {max_error}"
        );
    }
}

#[test]
fn native_input_nonfinite_sanitization_does_not_poison_later_pcm() {
    let format = AudioFormat::float32(48_000, 1, 4);
    let mut owner = Converter::new(format, format, limits()).unwrap();
    let mut bytes = vec![0; owner.max_output_bytes()];
    let frames = owner
        .convert(
            &[f32::NAN, f32::INFINITY, -f32::INFINITY, 0.5],
            1.0,
            &mut bytes,
        )
        .unwrap();
    assert_eq!(floats(&bytes[..frames * 4]), [0.0, 0.0, 0.0, 0.5]);
    let frames = owner.convert(&[0.25, -0.25], 1.0, &mut bytes).unwrap();
    assert_eq!(floats(&bytes[..frames * 4]), [0.25, -0.25]);
}
