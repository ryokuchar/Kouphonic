//! Independent native-lattice references for the review's projection/ramp seam.
use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe, Matrix};

fn scalar(precision: Precision, gain_db: f64) -> ScalarPlan {
    let layout = Conventional::Mono.layout();
    let matrix = match precision {
        Precision::F32 => MatrixBasis::from_matrix(
            &Matrix::<f32>::new(layout, layout, IncludeLfe::Off).unwrap(),
            48000,
            48000,
        )
        .unwrap(),
        Precision::F64 => MatrixBasis::from_matrix(
            &Matrix::<f64>::new(layout, layout, IncludeLfe::Off).unwrap(),
            48000,
            48000,
        )
        .unwrap(),
    };
    ScalarPlan::new(ScalarRequest {
        gain: GainInput {
            requested_db: gain_db,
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
fn amplitude(target: ScalarTarget) -> f64 {
    target.scale.mantissa * 2.0f64.powi(target.scale.exponent)
}

// Exact bounded dyadic products/sum, rounded once by an independent integer
// nearest/even implementation. No production scale/interpolation helper is used.
fn dyadic(value: f64) -> (u128, i32) {
    if value == 0.0 {
        return (0, 0);
    }
    let bits = value.to_bits();
    let field = ((bits >> 52) & 2047) as i32;
    assert!(field > 0 && field < 2047 && value > 0.0);
    (
        u128::from((bits & ((1 << 52) - 1)) | (1 << 52)),
        field - 1023 - 52,
    )
}
fn reference_gain(from: f64, to: f64, k: u32, total: u32, precision: Precision) -> f64 {
    if k == 0 {
        return from;
    }
    if k == total {
        return to;
    }
    let (a, b) = match precision {
        Precision::F32 => {
            let b = k as f32 / total as f32;
            (f64::from(1.0f32 - b), f64::from(b))
        }
        Precision::F64 => {
            let b = f64::from(k) / f64::from(total);
            (1.0 - b, b)
        }
    };
    let (x, xe) = dyadic(from);
    let (y, ye) = dyadic(to);
    let (a, ae) = dyadic(a);
    let (b, be) = dyadic(b);
    let e = (xe + ae).min(ye + be);
    let n = (x * a)
        .checked_shl((xe + ae - e) as u32)
        .unwrap()
        .checked_add((y * b).checked_shl((ye + be - e) as u32).unwrap())
        .unwrap();
    let p = match precision {
        Precision::F32 => 24u32,
        Precision::F64 => 53,
    };
    let length = 128 - n.leading_zeros();
    let mut shift = length - p;
    assert!(shift > 0);
    let mut q = n >> shift;
    let remainder = n & ((1u128 << shift) - 1);
    let half = 1u128 << (shift - 1);
    q += u128::from(remainder > half || (remainder == half && q & 1 != 0));
    if q == (1u128 << p) {
        q >>= 1;
        shift += 1;
    }
    let unbiased = e + shift as i32 + p as i32 - 1;
    match precision {
        Precision::F32 => f64::from(f32::from_bits(
            ((unbiased + 127) as u32) << 23 | ((q as u32) & ((1 << 23) - 1)),
        )),
        Precision::F64 => {
            f64::from_bits(((unbiased + 1023) as u64) << 52 | ((q as u64) & ((1 << 52) - 1)))
        }
    }
}

#[test]
fn p_review_scalar_projection_native_roundtrip_ties_and_mantissa_two() {
    let vectors = [
        1.0,
        1.0 + 2.0f64.powi(-24),
        1.0 + 3.0 * 2.0f64.powi(-24),
        1.0 + 2.0f64.powi(-40),
        2.0f64.next_down(),
    ];
    for mantissa in vectors {
        for exponent in [-180, -126, -1, 0, 126, 200] {
            let original = ScalarTarget {
                precision: Precision::F64,
                scale: PlacedScale { mantissa, exponent },
            };
            let projected = original.project_precision(Precision::F32);
            let wanted = mantissa as f32;
            assert_eq!(
                projected.scale.mantissa.to_bits(),
                f64::from(wanted).to_bits()
            );
            assert_eq!(projected.scale.exponent, exponent);
            let returned = projected.project_precision(Precision::F64);
            assert_eq!(
                returned.scale.mantissa.to_bits(),
                f64::from(wanted).to_bits()
            );
            assert_eq!(returned.project_precision(Precision::F32), projected);
            let mut plan = scalar(Precision::F32, 0.0);
            plan.target = projected;
            let input = [-0.0f32, 0.0, 2.0f32.powi(-100), -2.0f32.powi(-100)];
            let mut output = [0.0; 4];
            plan.process_f32(&input, &mut output).unwrap();
            for (&x, &actual) in input.iter().zip(&output) {
                // Both native significands fit exactly in f64; this is one
                // independent final f32 rounding even if the factor cannot fit.
                let expected = (f64::from(x) * f64::from(wanted) * 2.0f64.powi(exponent)) as f32;
                assert_eq!(actual.to_bits(), expected.to_bits());
            }
            let mut wide = scalar(Precision::F64, 0.0);
            wide.target = returned;
            let mut result = [0.0; 1];
            wide.process_f64(&[0.25], &mut result).unwrap();
            assert_eq!(
                result[0].to_bits(),
                (0.25 * f64::from(wanted) * 2.0f64.powi(exponent)).to_bits()
            );
        }
    }
    let boundary = ScalarTarget {
        precision: Precision::F64,
        scale: PlacedScale {
            mantissa: 2.0f64.next_down(),
            exponent: -1,
        },
    }
    .project_precision(Precision::F32);
    assert_eq!(boundary.scale.mantissa, 2.0);
    assert_eq!(amplitude(boundary), 1.0);
}

#[test]
fn p_review_scalar_interrupted_f64_f32_f64_anchor_and_remaining_frames() {
    let start = scalar(Precision::F64, -20.0 * std::f64::consts::LOG10_2);
    let end64 = scalar(Precision::F64, 20.0 * std::f64::consts::LOG10_2);
    let first = ScalarRampPlan::new(end64, start.target(), NonZeroU32::new(97).unwrap()).unwrap();
    let first_input: Vec<f64> = (0..37)
        .map(|i| (i * 23 % 101) as f64 / 256.0 - 0.1875)
        .collect();
    let mut first_output = vec![0.0; 37];
    first
        .process_f64(0, &first_input[..16], &mut first_output[..16])
        .unwrap();
    first
        .process_f64(16, &first_input[16..], &mut first_output[16..])
        .unwrap();
    for (i, (&x, &actual)) in first_input.iter().zip(&first_output).enumerate() {
        let expected = x * reference_gain(0.5, 2.0, i as u32 + 1, 97, Precision::F64);
        assert_eq!(actual.to_bits(), expected.to_bits());
    }
    for k in 0..=37 {
        assert_eq!(
            amplitude(first.target_at(k).unwrap()).to_bits(),
            reference_gain(0.5, 2.0, k, 97, Precision::F64).to_bits()
        );
    }
    let held64 = amplitude(first.target_at(37).unwrap());
    let anchor32 = first
        .target_at(37)
        .unwrap()
        .project_precision(Precision::F32);
    assert_eq!(
        amplitude(anchor32).to_bits(),
        f64::from(held64 as f32).to_bits()
    );
    let end32 = scalar(Precision::F32, 20.0 * std::f64::consts::LOG10_2);
    let second = ScalarRampPlan::new(end32, anchor32, NonZeroU32::new(60).unwrap()).unwrap();
    assert_eq!(second.total_frames().get(), 97 - 37);
    let input32: Vec<f32> = (0..23)
        .map(|i| (i * 17 % 127) as f32 / 256.0 - 0.25)
        .collect();
    let mut output32 = vec![0.0; 23];
    second
        .process_f32(0, &input32[..7], &mut output32[..7])
        .unwrap();
    second
        .process_f32(7, &input32[7..], &mut output32[7..])
        .unwrap();
    for (i, (&x, &actual)) in input32.iter().zip(&output32).enumerate() {
        let gain =
            reference_gain(amplitude(anchor32), 2.0, i as u32 + 1, 60, Precision::F32) as f32;
        assert_eq!(actual.to_bits(), (x * gain).to_bits());
    }
    let held32 = second.target_at(23).unwrap();
    let final_anchor = held32.project_precision(Precision::F64);
    assert_eq!(
        amplitude(final_anchor).to_bits(),
        reference_gain(amplitude(anchor32), 2.0, 23, 60, Precision::F32).to_bits()
    );
    let third = first
        .reanchor(final_anchor, NonZeroU32::new(37).unwrap())
        .unwrap();
    assert_eq!(third.total_frames().get(), 97 - 37 - 23);
    let input64: Vec<f64> = (0..37)
        .map(|i| (i * 31 % 113) as f64 / 512.0 - 0.125)
        .collect();
    let mut output64 = vec![0.0; 37];
    third
        .process_f64(0, &input64[..19], &mut output64[..19])
        .unwrap();
    third
        .process_f64(19, &input64[19..], &mut output64[19..])
        .unwrap();
    for (i, (&x, &actual)) in input64.iter().zip(&output64).enumerate() {
        let gain = reference_gain(
            amplitude(final_anchor),
            2.0,
            i as u32 + 1,
            37,
            Precision::F64,
        );
        assert_eq!(
            amplitude(third.target_at(i as u32 + 1).unwrap()).to_bits(),
            gain.to_bits()
        );
        assert_eq!(actual.to_bits(), (x * gain).to_bits());
    }
    assert_eq!(amplitude(third.target_at(37).unwrap()), 2.0);
    let mut extra = [1.0];
    assert_eq!(
        third.process_f64(37, &[0.1], &mut extra),
        Err(DspError::Extent)
    );
    assert_eq!(extra, [0.0]);
}
