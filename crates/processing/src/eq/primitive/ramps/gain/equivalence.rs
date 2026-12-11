//! Test-only pre-repair gain runner copied from runtime-cost-r1/before.
use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe};

fn bound_bits(b: StateBounds) -> Vec<u64> {
    std::iter::once(b.first_filter_input)
        .chain(b.section_output)
        .chain(b.section_accumulator)
        .chain(std::iter::once(b.final_output))
        .map(f64::to_bits)
        .collect()
}
fn state_bits<T: Native>(s: &[History<T>; MAX_BANDS * MAX_CHANNELS]) -> Vec<[u64; 4]> {
    s.iter()
        .map(|s| [s.x1, s.x2, s.y1, s.y2].map(|x| x.to_f64().to_bits()))
        .collect()
}
fn compare<T: Native>() {
    for bands_count in [0, 1, 32] {
        for inserted in [false, true] {
            for distributed in [false, true] {
                if distributed && bands_count < 2 {
                    continue;
                }
                let bands: Vec<_> = (0..bands_count)
                    .map(|i| BandSpec {
                        id: i as u64 + 1,
                        frequency_hz: 1000.0 + i as f64 * 400.0,
                        gain_db: -0.26,
                        q: 2.0,
                    })
                    .collect();
                let layout = Conventional::SevenOne.layout();
                let source = if inserted {
                    Conventional::Stereo.layout()
                } else {
                    layout
                };
                let matrix = MatrixBasis::from_matrix(
                    &Matrix::<T>::new(source, layout, IncludeLfe::On).unwrap(),
                    384000,
                    384000,
                )
                .unwrap();
                let request = |db| CompileRequest {
                    profile: ProfileDspSpec {
                        enabled: true,
                        bands: &bands,
                        suppress_boosts: false,
                    },
                    gain: GainInput {
                        requested_db: db,
                        peak: PeakInput::Unknown,
                    },
                    rate: 384000,
                    precision: T::PRECISION,
                    matrix,
                    basis: InputBasis {
                        source: 1,
                        header_policy: 0,
                        matrix: 1,
                        src: 1,
                    },
                    horizon: 1024,
                };
                let mut compiler = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
                let mut bank = compiler.compile(request(0.0), || false).unwrap();
                let mut changed = compiler.compile(request(-3.0), || false).unwrap();
                if distributed {
                    // Test-only equivalent exact-power-of-two placement.
                    bank.scales[1].exponent = -3;
                    bank.scales[bank.len].exponent += 3;
                    changed.scales[1].exponent = -3;
                    changed.scales[changed.len].exponent += 3;
                }
                let target = bank.gain_target();
                let ramp = prepare_gain_ramp(
                    &bank,
                    &target,
                    &changed.gain_target(),
                    std::num::NonZeroU32::new(1024).unwrap(),
                )
                .unwrap();
                for curve in [Curve::Hold(&target), Curve::Ramp(&ramp, 7)] {
                    let input: Vec<T> = (0..769 * 8)
                        .map(|i| {
                            T::from_f64(if i < 16 {
                                -0.0
                            } else {
                                ((i * 73 % 997) as f64 - 498.0) * 1e-6
                            })
                        })
                        .collect();
                    let mut a = [History::<T>::default(); MAX_BANDS * MAX_CHANNELS];
                    let mut b = a;
                    let mut oa = vec![T::default(); input.len()];
                    let mut ob = oa.clone();
                    for _ in 0..2 {
                        // Second pass proves retained nonzero history too.
                        let x = run(&bank, &mut a, curve, &input, Some(&mut oa)).unwrap();
                        let y = reference(&bank, &mut b, curve, &input, Some(&mut ob)).unwrap();
                        assert_eq!(
                            oa.iter().map(|x| x.to_f64().to_bits()).collect::<Vec<_>>(),
                            ob.iter().map(|x| x.to_f64().to_bits()).collect::<Vec<_>>()
                        );
                        assert_eq!(state_bits(&a), state_bits(&b));
                        assert_eq!(bound_bits(x), bound_bits(y));
                    }
                    let mut checked = a;
                    let x = run(&bank, &mut checked, curve, &input, None).unwrap();
                    let mut legacy = b;
                    let y = reference(&bank, &mut legacy, curve, &input, None).unwrap();
                    assert_eq!(bound_bits(x), bound_bits(y));
                    assert_eq!(state_bits(&checked), state_bits(&legacy));
                    for bad in [
                        f64::NAN,
                        if T::PRECISION == Precision::F32 {
                            f32::MAX as f64
                        } else {
                            f64::MAX
                        },
                    ] {
                        let mut input = input.clone();
                        input[300 * 8] = T::from_f64(bad);
                        let mut ca = a;
                        let mut cb = b;
                        match (
                            run(&bank, &mut ca, curve, &input, Some(&mut oa)),
                            reference(&bank, &mut cb, curve, &input, Some(&mut ob)),
                        ) {
                            (Err(a), Err(b)) => assert_eq!(a, b),
                            (Ok(a), Ok(b)) => {
                                assert_eq!(bound_bits(a), bound_bits(b));
                                assert_eq!(state_bits(&ca), state_bits(&cb));
                                assert_eq!(
                                    oa.iter().map(|x| x.to_f64().to_bits()).collect::<Vec<_>>(),
                                    ob.iter().map(|x| x.to_f64().to_bits()).collect::<Vec<_>>()
                                );
                            }
                            _ => panic!("changed admission disposition"),
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn section_major_gain_matches_frozen_runner_f32() {
    compare::<f32>();
}
#[test]
fn section_major_gain_matches_frozen_runner_f64() {
    compare::<f64>();
}

fn reference<T: Native>(
    d: &CompiledDsp,
    states: &mut [History<T>; MAX_BANDS * MAX_CHANNELS],
    curve: Curve<'_>,
    input: &[T],
    mut output: Option<&mut [T]>,
) -> DspResult<StateBounds> {
    let channels = d.matrix.channels;
    if d.precision != T::PRECISION {
        return Err(DspError::Precision);
    }
    if output.as_ref().is_some_and(|o| o.len() != input.len())
        || !input.len().is_multiple_of(channels)
        || input.len() / channels > d.horizon
    {
        return Err(DspError::Extent);
    }
    curve.extent(input.len() / channels)?;
    if input.iter().any(|x| !x.finite()) {
        return Err(DspError::NonFiniteInput);
    }
    let mut all = StateBounds::zero();
    let width = d.horizon.min(ARITHMETIC_QUANTUM) * channels;
    for start in (0..input.len()).step_by(width) {
        let end = (start + width).min(input.len());
        let input = &input[start..end];
        let curve = curve.shifted(start / channels);
        let mut bounds = StateBounds::zero();
        let mut first = [0.0_f64; MAX_CHANNELS];
        let mut post = curve.at(0)?.post;
        // Actual changing input products, not max(raw)*an endpoint gain. This
        // covers compensation, native subnormals and changing post placement.
        for (frame, row) in input.chunks_exact(channels).enumerate() {
            let p = curve.at(frame)?;
            post = maximum_scale(post, p.post);
            for (ch, x) in row.iter().enumerate() {
                if d.matrix.active & (1 << ch) == 0 {
                    continue;
                }
                if d.len > 0 && d.matrix.eq & (1 << ch) != 0 {
                    first[ch] = first[ch].max(x.scale_exact(p.input)?.to_f64().abs());
                } else {
                    bounds.final_output = bounds
                        .final_output
                        .max(x.scale_exact(p.global)?.to_f64().abs());
                }
            }
        }
        for (ch, u) in first.iter().copied().enumerate().take(channels) {
            if d.len == 0 || d.matrix.active & (1 << ch) == 0 || d.matrix.eq & (1 << ch) == 0 {
                continue;
            }
            let scalar_limit = if T::PRECISION == Precision::F32 {
                f32::MAX as f64
            } else {
                f64::MAX
            } / 32.0;
            let mut b = Bound::new(u)?;
            bounds.first_filter_input = bounds
                .first_filter_input
                .max(b.value(scalar_limit, DspError::ScalarOverflow)?);
            for i in 0..d.len {
                if i > 0 {
                    b = d.scales[i].bound(b, d.precision)?;
                    b.value(scalar_limit, DspError::ScalarOverflow)?;
                }
                let (next, acc) = envelope(
                    d.sections[i].as_ref().unwrap(),
                    b,
                    states[i * MAX_CHANNELS + ch],
                )?;
                b = next;
                bounds.section_output[i] = bounds.section_output[i]
                    .max(b.value(FILTER_LIMIT, DspError::UnsafeFilterEnvelope)?);
                bounds.section_accumulator[i] = bounds.section_accumulator[i].max(acc);
            }
            bounds.final_output = bounds.final_output.max(
                post.bound(b, d.precision)?
                    .value(FILTER_LIMIT, DspError::UnsafeFilterEnvelope)?,
            );
        }
        // Bound formulas above cover the complete quantum with retained native
        // history. Every actual product/sum is checked by the static primitive.
        for (frame, row) in input.chunks_exact(channels).enumerate() {
            let p = curve.at(frame)?;
            for (ch, x) in row.iter().enumerate() {
                let mut value = T::default();
                if d.matrix.active & (1 << ch) != 0 {
                    value = *x;
                    if d.len > 0 && d.matrix.eq & (1 << ch) != 0 {
                        value = value.scale_exact(p.input)?;
                        for i in 0..d.len {
                            if i > 0 {
                                value = value.scale_exact(d.scales[i])?;
                            }
                            value = states[i * MAX_CHANNELS + ch]
                                .run(d.sections[i].as_ref().unwrap().coefficients, value)?;
                        }
                        value = value.scale_exact(p.post)?;
                        if value.to_f64().abs() > FILTER_LIMIT {
                            return Err(DspError::UnsafeFilterEnvelope);
                        }
                    } else {
                        value = value.scale_exact(p.global)?;
                    }
                }
                if let Some(out) = output.as_deref_mut() {
                    out[start + frame * channels + ch] = value;
                }
            }
        }
        all.include(bounds);
    }
    Ok(all)
}
