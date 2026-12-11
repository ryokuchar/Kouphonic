//! Private scalar shape/rounding and dry-ramp native reference controls.
use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe};
fn plan(precision: Precision) -> ScalarPlan {
    let layout = Conventional::Mono.layout();
    let matrix = if precision == Precision::F32 {
        MatrixBasis::from_matrix(
            &Matrix::<f32>::new(layout, layout, IncludeLfe::Off).unwrap(),
            48000,
            48000,
        )
        .unwrap()
    } else {
        MatrixBasis::from_matrix(
            &Matrix::<f64>::new(layout, layout, IncludeLfe::Off).unwrap(),
            48000,
            48000,
        )
        .unwrap()
    };
    ScalarPlan::new(ScalarRequest {
        gain: GainInput {
            requested_db: -6.0,
            peak: PeakInput::Unknown,
        },
        suppress_boosts: false,
        rate: 48000,
        precision,
        matrix,
        basis: InputBasis {
            source: 1,
            header_policy: 2,
            matrix: 3,
            src: 4,
        },
    })
    .unwrap()
}
#[test]
fn p_cross_mode_scalar_checked_ties_exponents_roundtrip_and_refusals() {
    let narrow = plan(Precision::F32);
    let wide = plan(Precision::F64);
    let layout = Conventional::Mono.layout();
    let bank = DspCompiler::new(DspCompiler::CACHE_BYTES)
        .unwrap()
        .compile(
            CompileRequest {
                profile: ProfileDspSpec {
                    enabled: true,
                    bands: &[],
                    suppress_boosts: false,
                },
                gain: GainInput {
                    requested_db: 12.0,
                    peak: PeakInput::Unknown,
                },
                rate: 48000,
                precision: Precision::F32,
                matrix: MatrixBasis::from_matrix(
                    &Matrix::<f32>::new(layout, layout, IncludeLfe::Off).unwrap(),
                    48000,
                    48000,
                )
                .unwrap(),
                basis: wide.basis,
                horizon: 256,
            },
            || false,
        )
        .unwrap();
    for (mantissa, bits) in [
        (1.0, 0x3f800000),
        (1.0 + 2.0f64.powi(-24), 0x3f800000),
        (1.0 + 3.0 * 2.0f64.powi(-24), 0x3f800002),
        (2.0f64.next_down(), 0x40000000),
    ] {
        for exponent in [-32768, -180, -126, -1, 0, 126, 200, 32768] {
            let actual = ScalarTarget {
                precision: Precision::F64,
                scale: PlacedScale { mantissa, exponent },
            };
            let projected = narrow.project_source_gain(&actual).unwrap();
            assert_eq!(
                projected.scale,
                PlacedScale {
                    mantissa: f64::from(f32::from_bits(bits)),
                    exponent
                }
            );
            let filtered = bank.project_scalar_gain(&actual).unwrap();
            assert_eq!(filtered.global_scale(), projected.scale);
            let returned = wide.project_filter_gain(&filtered).unwrap();
            assert_eq!(returned.scale, projected.scale);
            assert_eq!(narrow.project_source_gain(&returned).unwrap(), projected);
        }
    }
    for (mantissa, exponent, precision, error) in [
        (f64::NAN, 0, Precision::F64, DspError::Parameter),
        (0.0, 0, Precision::F64, DspError::Parameter),
        (1.0, i32::MAX, Precision::F64, DspError::ScalarOverflow),
        (
            1.0 + 2.0f64.powi(-40),
            0,
            Precision::F32,
            DspError::Precision,
        ),
    ] {
        let invalid = ScalarTarget {
            precision,
            scale: PlacedScale { mantissa, exponent },
        };
        assert_eq!(narrow.project_source_gain(&invalid), Err(error));
        assert_eq!(bank.project_scalar_gain(&invalid), Err(error));
    }
}
#[test]
fn p_cross_mode_dry_scalar_native_ramp_signed_zero_subnormal_and_interruption() {
    for precision in [Precision::F32, Precision::F64] {
        let b = plan(precision);
        let before = b.gain();
        let unity = b.unity_target().unwrap();
        assert_eq!(unity.scale, PlacedScale::UNITY);
        let ramp = ScalarRampPlan::new(b, b.target(), NonZeroU32::new(960).unwrap())
            .unwrap()
            .reanchor(unity, NonZeroU32::new(16).unwrap())
            .unwrap();
        for k in 0..=16 {
            let got = ramp.target_at(k).unwrap();
            // For this small normal interval, a wide exact product/sum and
            // one final native rounding provide an independent f32 reference.
            if precision == Precision::F32 {
                let w = k as f32 / 16.0;
                let target = b.target.scale.mantissa * 2.0f64.powi(b.target.scale.exponent);
                let expected = (f64::from(1.0f32 - w) + f64::from(w) * target) as f32;
                let actual = got.scale.mantissa * 2.0f64.powi(got.scale.exponent);
                assert_eq!(actual.to_bits(), f64::from(expected).to_bits());
            }
        }
        if precision == Precision::F32 {
            let input = [
                -0.0f32,
                0.0,
                f32::from_bits(1),
                -f32::from_bits(1),
                f32::from_bits(31),
                0.125,
                -0.125,
                0.25,
            ];
            let mut out = [0.0; 8];
            ramp.process_f32(0, &input[..3], &mut out[..3]).unwrap();
            ramp.process_f32(3, &input[3..], &mut out[3..]).unwrap();
            for (i, (&x, &y)) in input.iter().zip(&out).enumerate() {
                let s = ramp.target_at(i as u32 + 1).unwrap().scale;
                let expected = (f64::from(x) * s.mantissa * 2.0f64.powi(s.exponent)) as f32;
                assert_eq!(y.to_bits(), expected.to_bits());
            }
            assert_eq!(out[0].to_bits(), (-0.0f32).to_bits());
            assert!(out[4].is_subnormal());
        } else {
            // Native dyadic products with a bounded normal factor: exact power
            // of two placement leaves only the prescribed one multiplication.
            let input = [
                -0.0f64,
                0.0,
                f64::from_bits(1),
                -f64::from_bits(1),
                f64::from_bits(31),
                0.125,
                -0.125,
                0.25,
            ];
            let mut out = [0.0; 8];
            ramp.process_f64(0, &input[..3], &mut out[..3]).unwrap();
            ramp.process_f64(3, &input[3..], &mut out[3..]).unwrap();
            for (i, (&x, &y)) in input.iter().zip(&out).enumerate() {
                let s = ramp.target_at(i as u32 + 1).unwrap().scale;
                let expected = x * (s.mantissa * 2.0f64.powi(s.exponent));
                assert_eq!(y.to_bits(), expected.to_bits());
            }
            assert_eq!(out[0].to_bits(), (-0.0f64).to_bits());
            assert!(out[4].is_subnormal());
        }
        let actual = ramp.target_at(7).unwrap();
        let restarted = ramp.reanchor(actual, NonZeroU32::new(9).unwrap()).unwrap();
        assert_eq!(restarted.target_at(0).unwrap(), actual);
        assert_eq!(restarted.total_frames().get(), 9);
        assert_eq!(restarted.target_at(9).unwrap(), b.target());
        assert_eq!(b.gain(), before);
    }
}
