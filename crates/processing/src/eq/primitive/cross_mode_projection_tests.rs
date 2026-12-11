//! Cross-mode native signal references, using independent ordered DF1 and dyadic
//! interpolation from the parent control module rather than production helpers.
use super::*;
use crate::eq::scalar::{ScalarPlan, ScalarRampPlan, ScalarRequest};

fn scalar_from<T: Native>(db: f64, suppress: bool, layout: Layout) -> ScalarPlan {
    let r = request::<T>(&[], db, suppress, layout, layout, 44100);
    ScalarPlan::new(ScalarRequest {
        gain: r.gain,
        suppress_boosts: suppress,
        rate: r.rate,
        precision: r.precision,
        matrix: r.matrix,
        basis: r.basis,
    })
    .unwrap()
}
fn native_scale(scale: PlacedScale, precision: Precision) -> PlacedScale {
    PlacedScale {
        mantissa: match precision {
            Precision::F32 => f64::from(scale.mantissa as f32),
            Precision::F64 => scale.mantissa,
        },
        exponent: scale.exponent,
    }
}

#[test]
fn p_cross_mode_filtered_scalar_filtered_actual_interrupted_native_references() {
    let full = Layout::from_mask(kouphonic_pcm_core::KNOWN_SPEAKER_MASK).unwrap();
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 1100.0,
        gain_db: 3.0,
        q: 0.7,
    }];
    let changed = [BandSpec {
        id: 1,
        frequency_hz: 2700.0,
        gain_db: -3.0,
        q: 1.0,
    }];
    for precision in [Precision::F32, Precision::F64] {
        // Genuine guard/unfinished filtered scale differs from the static target.
        let a = bank::<f64>(&bands, 6.0, true, full, full, 48000);
        let guarded = bank::<f64>(&bands, 6.0, true, full, full, 44100);
        let guard = transition_guard_targets(&a, &guarded).unwrap();
        let ar = prepare_gain_ramp(&a, &guard.old, &a.gain_target(), nz(97)).unwrap();
        let actual = ar.target_at(29).unwrap();
        assert_ne!(actual.global_scale(), a.gain_target().global_scale());
        let b = if precision == Precision::F32 {
            scalar_from::<f32>(9.0, true, full)
        } else {
            scalar_from::<f64>(9.0, true, full)
        };
        let gain_b = b.gain();
        let anchor = b.project_filter_gain(&actual).unwrap();
        let expected_anchor = native_scale(actual.global_scale(), precision);
        let inspector = if precision == Precision::F32 {
            bank::<f32>(&[], 0.0, false, full, full, 48000)
        } else {
            bank::<f64>(&[], 0.0, false, full, full, 48000)
        };
        assert_eq!(
            inspector
                .project_scalar_gain(&anchor)
                .unwrap()
                .global_scale(),
            expected_anchor
        );
        let endpoint = inspector
            .project_scalar_gain(&b.target())
            .unwrap()
            .global_scale();
        assert_ne!(expected_anchor, endpoint);
        let template = ScalarRampPlan::new(b, b.target(), nz(960)).unwrap();
        let ramp = template.reanchor(anchor, nz(61)).unwrap();
        let expected_globals: Vec<_> = (1..=61)
            .map(|k| mix_ref(expected_anchor, endpoint, k, 61, precision))
            .collect();
        if precision == Precision::F32 {
            let input: Vec<f32> = (0..61 * 18)
                .map(|i| {
                    if i % 18 == 3 {
                        0.125
                    } else {
                        ((i * 17 % 97) as f32 - 48.0) * 1e-5
                    }
                })
                .collect();
            let mut out = vec![0.0; input.len()];
            ramp.process_f32(0, &input[..13 * 18], &mut out[..13 * 18])
                .unwrap();
            ramp.process_f32(13, &input[13 * 18..], &mut out[13 * 18..])
                .unwrap();
            for (frame, (xs, ys)) in input.chunks_exact(18).zip(out.chunks_exact(18)).enumerate() {
                for (&x, &y) in xs.iter().zip(ys) {
                    assert_eq!(y.to_bits(), scale32(x, expected_globals[frame]).to_bits());
                }
            }
            assert_ne!(
                out[3].to_bits(),
                scale32(out[3], expected_globals[0]).to_bits()
            );
        } else {
            let input: Vec<f64> = (0..61 * 18)
                .map(|i| {
                    if i % 18 == 3 {
                        0.125
                    } else {
                        ((i * 17 % 97) as f64 - 48.0) * 1e-5
                    }
                })
                .collect();
            let mut out = vec![0.0; input.len()];
            ramp.process_f64(0, &input[..13 * 18], &mut out[..13 * 18])
                .unwrap();
            ramp.process_f64(13, &input[13 * 18..], &mut out[13 * 18..])
                .unwrap();
            for (frame, (xs, ys)) in input.chunks_exact(18).zip(out.chunks_exact(18)).enumerate() {
                let factor = expected_globals[frame].mantissa
                    * 2.0f64.powi(expected_globals[frame].exponent);
                for (&x, &y) in xs.iter().zip(ys) {
                    assert_eq!(y.to_bits(), (x * factor).to_bits());
                }
            }
            let double =
                out[3] * (expected_globals[0].mantissa * 2.0f64.powi(expected_globals[0].exponent));
            assert_ne!(out[3].to_bits(), double.to_bits());
        }
        assert_eq!(b.gain(), gain_b);
        assert_eq!(ramp.target_at(61).unwrap(), b.target());
        assert!(matches!(ramp.target_at(62), Err(DspError::Extent)));
        // C adopts the actual unfinished B value, never B's final endpoint.
        let held = ramp.target_at(23).unwrap();
        let expected_held = mix_ref(expected_anchor, endpoint, 23, 61, precision);
        for next_precision in [Precision::F32, Precision::F64] {
            let c = if next_precision == Precision::F32 {
                bank::<f32>(
                    &changed,
                    -12.0,
                    false,
                    Conventional::Mono.layout(),
                    full,
                    48000,
                )
            } else {
                bank::<f64>(
                    &changed,
                    -12.0,
                    false,
                    Conventional::Mono.layout(),
                    full,
                    48000,
                )
            };
            let gain_c = c.gain();
            let projected = c.project_scalar_gain(&held).unwrap();
            assert_eq!(
                projected.global_scale(),
                native_scale(expected_held, next_precision)
            );
            assert_ne!(
                projected.global_scale(),
                c.project_scalar_gain(&b.target()).unwrap().global_scale()
            );
            let ct = prepare_gain_ramp(&c, &c.gain_target(), &c.gain_target(), nz(960)).unwrap();
            let cr = ct.reanchor_from_with_frames(&projected, nz(37)).unwrap();
            assert_eq!(cr.target_at(0).unwrap(), projected);
            let globals: Vec<_> = (1..=37)
                .map(|k| {
                    mix_ref(
                        projected.global_scale(),
                        c.gain_target().global_scale(),
                        k,
                        37,
                        next_precision,
                    )
                })
                .collect();
            if next_precision == Precision::F32 {
                let input: Vec<f32> = (0..37 * 18)
                    .map(|i| ((i * 19 % 101) as f32 - 50.0) * 1e-6)
                    .collect();
                let mut out = vec![0.0; input.len()];
                let mut state = DspState::new(&c);
                state
                    .process_gain_ramp_f32(&c, &cr, 0, &input[..7 * 18], &mut out[..7 * 18])
                    .unwrap();
                state
                    .process_gain_ramp_f32(&c, &cr, 7, &input[7 * 18..], &mut out[7 * 18..])
                    .unwrap();
                assert_eq!(
                    out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                    reference_f32(&c, &globals, &input)
                        .iter()
                        .map(|x| x.to_bits())
                        .collect::<Vec<_>>()
                );
            } else {
                let input: Vec<f64> = (0..37 * 18)
                    .map(|i| ((i * 19 % 101) as f64 - 50.0) * 1e-6)
                    .collect();
                let mut out = vec![0.0; input.len()];
                let mut state = DspState::new(&c);
                state
                    .process_gain_ramp_f64(&c, &cr, 0, &input[..7 * 18], &mut out[..7 * 18])
                    .unwrap();
                state
                    .process_gain_ramp_f64(&c, &cr, 7, &input[7 * 18..], &mut out[7 * 18..])
                    .unwrap();
                assert_eq!(
                    out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                    reference_f64(&c, &globals, &input)
                        .iter()
                        .map(|x| x.to_bits())
                        .collect::<Vec<_>>()
                );
            }
            assert_eq!(c.gain(), gain_c);
            assert_eq!(cr.target_at(37).unwrap(), c.gain_target());
        }
    }
}

#[test]
fn p_cross_mode_dry_unity_to_real_plans_native_samples_and_destination_failures() {
    let full = Layout::from_mask(kouphonic_pcm_core::KNOWN_SPEAKER_MASK).unwrap();
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 700.0,
        gain_db: 6.0,
        q: 0.7,
    }];
    for rate in [8000, 384000] {
        for precision in [Precision::F32, Precision::F64] {
            let mut r = request::<f64>(&bands, 9.0, true, full, full, rate);
            r.rate = rate;
            r.precision = precision;
            r.matrix = if precision == Precision::F32 {
                MatrixBasis::from_matrix(
                    &Matrix::<f32>::new(full, full, IncludeLfe::Off).unwrap(),
                    rate,
                    rate,
                )
                .unwrap()
            } else {
                MatrixBasis::from_matrix(
                    &Matrix::<f64>::new(full, full, IncludeLfe::Off).unwrap(),
                    rate,
                    rate,
                )
                .unwrap()
            };
            let mut compiler = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
            let b = compiler.compile(r, || false).unwrap();
            let scalar = ScalarPlan::new(ScalarRequest {
                gain: r.gain,
                suppress_boosts: true,
                rate,
                precision,
                matrix: r.matrix,
                basis: r.basis,
            })
            .unwrap();
            let before = b.gain();
            let before_s = scalar.gain();
            let unity = b.unity_gain_target().unwrap();
            assert_eq!(unity.global_scale(), PlacedScale::UNITY);
            assert!(unity.state_compatible(&b));
            assert_eq!(
                b.project_scalar_gain(&scalar.unity_target().unwrap())
                    .unwrap(),
                unity
            );
            assert_eq!(
                scalar.project_filter_gain(&unity).unwrap(),
                scalar.unity_target().unwrap()
            );
            let ft = prepare_gain_ramp(&b, &b.gain_target(), &b.gain_target(), nz(960)).unwrap();
            let fr = ft.reanchor_from_with_frames(&unity, nz(31)).unwrap();
            let globals: Vec<_> = (1..=31)
                .map(|k| {
                    mix_ref(
                        PlacedScale::UNITY,
                        b.gain_target().global_scale(),
                        k,
                        31,
                        precision,
                    )
                })
                .collect();
            if precision == Precision::F32 {
                let input: Vec<f32> = (0..31 * 18)
                    .map(|i| {
                        if i % 18 == 3 {
                            0.125
                        } else {
                            ((i * 7 % 79) as f32 - 39.0) * 1e-5
                        }
                    })
                    .collect();
                let mut out = vec![0.0; input.len()];
                let mut state = DspState::new(&b);
                state
                    .process_gain_ramp_f32(&b, &fr, 0, &input, &mut out)
                    .unwrap();
                assert_eq!(
                    out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                    reference_f32(&b, &globals, &input)
                        .iter()
                        .map(|x| x.to_bits())
                        .collect::<Vec<_>>()
                );
            } else {
                let input: Vec<f64> = (0..31 * 18)
                    .map(|i| {
                        if i % 18 == 3 {
                            0.125
                        } else {
                            ((i * 7 % 79) as f64 - 39.0) * 1e-5
                        }
                    })
                    .collect();
                let mut out = vec![0.0; input.len()];
                let mut state = DspState::new(&b);
                state
                    .process_gain_ramp_f64(&b, &fr, 0, &input, &mut out)
                    .unwrap();
                assert_eq!(
                    out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                    reference_f64(&b, &globals, &input)
                        .iter()
                        .map(|x| x.to_bits())
                        .collect::<Vec<_>>()
                );
            }
            assert_eq!(b.gain(), before);
            assert_eq!(scalar.gain(), before_s);
            let mut broken = b.clone();
            broken.sections[0] = None;
            assert!(matches!(
                broken.unity_gain_target(),
                Err(DspError::IncompatibleState)
            ));
            assert!(matches!(
                broken.project_scalar_gain(&scalar.target()),
                Err(DspError::IncompatibleState)
            ));
        }
    }
}

#[test]
fn p_cross_mode_filter_actual_shape_and_runtime_errors_are_typed() {
    let mono = Conventional::Mono.layout();
    let b = bank::<f32>(&[], 0.0, false, mono, mono, 48000);
    let scalar = scalar_from::<f32>(-6.0, false, mono);
    let mut actual = b.gain_target();
    actual.placement.global.mantissa = f64::NAN;
    assert!(matches!(
        scalar.project_filter_gain(&actual),
        Err(DspError::Parameter)
    ));
    let mut actual = b.gain_target();
    actual.placement.global.exponent = i32::MAX;
    assert!(matches!(
        scalar.project_filter_gain(&actual),
        Err(DspError::ScalarOverflow)
    ));
    let mut actual = b.gain_target();
    actual.placement.input.mantissa = 1.0 + 2.0f64.powi(-40);
    assert!(matches!(
        scalar.project_filter_gain(&actual),
        Err(DspError::Precision)
    ));
    let mut actual = b.gain_target();
    actual.interior = 1;
    assert!(matches!(
        scalar.project_filter_gain(&actual),
        Err(DspError::IncompatibleState)
    ));
    let st = ScalarRampPlan::new(scalar, scalar.unity_target().unwrap(), nz(31)).unwrap();
    let mut output = [7.0f32];
    assert!(matches!(
        st.process_f32(0, &[f32::NAN], &mut output),
        Err(DspError::NonFiniteInput)
    ));
    assert_eq!(output, [0.0]);
    assert!(matches!(
        st.process_f32(31, &[0.1], &mut output),
        Err(DspError::Extent)
    ));
}

#[test]
fn p_cross_mode_scalar_to_distributed_filter_preserves_actual_tiny_gain_and_lfe() {
    let full = Layout::from_mask(kouphonic_pcm_core::KNOWN_SPEAKER_MASK).unwrap();
    let bands: Vec<_> = (0..32)
        .map(|i| BandSpec {
            id: i + 1,
            frequency_hz: 1000.0,
            gain_db: 24.0,
            q: 1.0,
        })
        .collect();
    let a = bank::<f64>(&bands, 0.0, true, full, full, 48000);
    let guarded = bank::<f64>(&bands, 0.0, true, full, full, 44100);
    let guard = transition_guard_targets(&a, &guarded).unwrap();
    let actual = prepare_gain_ramp(&a, &guard.old, &a.gain_target(), nz(960))
        .unwrap()
        .target_at(137)
        .unwrap();
    let scalar = scalar_from::<f64>(9.0, true, full);
    let scalar_anchor = scalar.project_filter_gain(&actual).unwrap();
    let scalar_ramp = ScalarRampPlan::new(scalar, scalar.target(), nz(960))
        .unwrap()
        .reanchor(scalar_anchor, nz(61))
        .unwrap();
    // The actual held source anchor remains tiny. It is not the scalar plan's
    // much larger EQ-zero configured target; preserving it avoids an abrupt jump.
    let b = bank::<f32>(&bands, 12.0, true, full, full, 44100);
    let before = b.gain();
    let anchor = b
        .project_scalar_gain(&scalar_ramp.target_at(0).unwrap())
        .unwrap();
    assert_eq!(
        anchor.global_scale(),
        native_scale(actual.global_scale(), Precision::F32)
    );
    assert_ne!(
        anchor.global_scale(),
        b.project_scalar_gain(&scalar.target())
            .unwrap()
            .global_scale()
    );
    assert!(
        b.scales()[1..b.section_count()]
            .iter()
            .any(|s| s.exponent != 0)
    );
    let input: Vec<f32> = (0..257 * 18)
        .map(|i| {
            if i % 18 == 3 {
                0.125
            } else {
                ((i * 31 % 127) as f32 - 63.0) * 1e-11
            }
        })
        .collect();
    let mut out = vec![0.0; input.len()];
    let mut state = DspState::new(&b);
    state
        .process_gain_target_f32(&b, &anchor, &input[..113 * 18], &mut out[..113 * 18])
        .unwrap();
    state
        .process_gain_target_f32(&b, &anchor, &input[113 * 18..], &mut out[113 * 18..])
        .unwrap();
    let expected = reference_f32(&b, &vec![anchor.global_scale(); 257], &input);
    assert_eq!(
        out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
        expected.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
    );
    assert!(
        out.chunks_exact(18)
            .all(|row| row[3] != 0.0 && row[3].is_subnormal())
    );
    assert_ne!(
        out[3].to_bits(),
        scale32(out[3], anchor.global_scale()).to_bits()
    );
    assert_eq!(b.gain(), before);
}
