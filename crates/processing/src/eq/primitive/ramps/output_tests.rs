//! Frozen pre-optimization runner and native-bit controls for final master gain.
use super::*;

fn original_apply<T: Native>(
    plan: &OutputGainRampPlan,
    offset: u32,
    channels: usize,
    output: &mut [T],
) -> DspResult<MixBounds> {
    let result = (|| {
        extent::<T>(
            plan.precision,
            offset,
            channels,
            output.len(),
            plan.total.get(),
        )?;
        if output.iter().any(|x| !x.finite()) {
            return Err(DspError::NonFiniteInput);
        }
        let mut bounds = MixBounds::default();
        for write in [false, true] {
            for (frame, row) in output.chunks_exact_mut(channels).enumerate() {
                let gain = plan.at::<T>(offset + frame as u32 + 1)?;
                let gain = scalar_scale(gain)?;
                for x in row {
                    let y = scalar(*x, gain)?;
                    if write {
                        *x = y;
                    } else {
                        bounds.include(0.0, y.to_f64(), y.to_f64());
                    }
                }
            }
        }
        Ok(bounds)
    })();
    if result.is_err() {
        output.fill(T::default());
    }
    result
}

fn bits<T: Native>(x: T) -> u64 {
    if T::PRECISION == Precision::F32 {
        (x.to_f64() as f32).to_bits() as u64
    } else {
        x.to_f64().to_bits()
    }
}
fn bound_bits(b: MixBounds) -> [u64; 4] {
    [b.old_product, b.new_product, b.sum, b.output].map(f64::to_bits)
}
fn compare<T: Native>(plan: &OutputGainRampPlan, offset: u32, channels: usize, input: &[T]) {
    let mut original = input.to_vec();
    let mut actual = original.clone();
    assert_eq!(
        apply(plan, offset, channels, &mut actual).map(bound_bits),
        original_apply(plan, offset, channels, &mut original).map(bound_bits)
    );
    assert_eq!(
        actual.into_iter().map(bits).collect::<Vec<_>>(),
        original.into_iter().map(bits).collect::<Vec<_>>()
    );
}

fn equivalence<T: Native>() {
    let p = T::PRECISION;
    let (tiny, normal, max) = match p {
        Precision::F32 => (
            f32::from_bits(1) as f64,
            f32::MIN_POSITIVE as f64,
            f32::MAX as f64,
        ),
        Precision::F64 => (f64::from_bits(1), f64::MIN_POSITIVE, f64::MAX),
    };
    let values = [
        -0.0, 0.0, -tiny, tiny, -normal, normal, -1.0, 1.0, -max, max,
    ];
    for gain in [0.0, tiny, normal, 0.5, 1.0, 1.75, max] {
        let held =
            prepare_output_gain_ramp(p, gain, gain, NonZeroU32::new(u32::MAX).unwrap()).unwrap();
        for channels in [1, 2, MAX_CHANNELS] {
            let input: Vec<T> = (0..257 * channels)
                .map(|i| T::from_f64(values[i % values.len()]))
                .collect();
            compare(&held, 13, channels, &input);
            compare(&held, u32::MAX - 257, channels, &input);
            compare::<T>(&held, u32::MAX, channels, &[]);
            compare(&held, u32::MAX, channels, &input[..channels]);
            for fault in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let mut bad = input.clone();
                *bad.last_mut().unwrap() = T::from_f64(fault);
                compare(&held, 13, channels, &bad);
            }
            let mut state = input.clone();
            if let Ok(bounds) = apply(&held, 13, channels, &mut state) {
                for (x, y) in input.iter().zip(state) {
                    // One native multiply is the independent held-gain oracle.
                    let expected = if gain == 0.0 {
                        T::default()
                    } else {
                        *x * T::from_f64(gain)
                    };
                    assert_eq!(bits(y), bits(expected));
                    assert!(y.to_f64().abs() <= bounds.output);
                }
            }
        }
    }
    // Nonconstant fades, split boundaries and interrupted reanchors retain the
    // original interpolation and signed-zero/underflow behavior.
    for (from, to) in [(0.0, 1.0), (1.0, 0.0), (0.25, 0.75), (tiny, normal)] {
        let plan = prepare_output_gain_ramp(p, from, to, NonZeroU32::new(257).unwrap()).unwrap();
        let input: Vec<T> = (0..514)
            .map(|i| T::from_f64(values[i % values.len()]))
            .collect();
        compare(&plan, 0, 2, &input);
        compare(&plan, 31, 2, &input[..452]);
        let actual = plan.target_at(31).unwrap();
        let next = prepare_output_gain_ramp(p, 0.5, from, NonZeroU32::new(257).unwrap())
            .unwrap()
            .reanchor_from(actual)
            .unwrap();
        compare(&next, 0, 2, &input);
    }
}

#[test]
fn output_gain_native_bits_and_failure_equivalence_f32() {
    equivalence::<f32>();
}
#[test]
fn output_gain_native_bits_and_failure_equivalence_f64() {
    equivalence::<f64>();
}

fn timing<T: Native>() {
    use std::{hint::black_box, time::Instant};
    const ITERATIONS: u128 = 512;
    let input = [T::from_f64(0.75); 480];
    let mut out = input;
    for (name, from, to) in [
        ("mute", 0.0, 0.0),
        ("unity", 1.0, 1.0),
        ("held", 0.875, 0.875),
        ("fade", 1.0, 0.0),
    ] {
        let plan = prepare_output_gain_ramp(T::PRECISION, from, to, NonZeroU32::new(240).unwrap())
            .unwrap();
        let mut times = [[0u128; 9]; 2];
        for round in 0..10 {
            for kind in [round % 2, 1 - round % 2] {
                let start = Instant::now();
                for _ in 0..ITERATIONS {
                    out.copy_from_slice(black_box(&input));
                    let result = if kind == 0 {
                        original_apply(black_box(&plan), 0, 2, black_box(&mut out))
                    } else {
                        apply(black_box(&plan), 0, 2, black_box(&mut out))
                    };
                    black_box(result.unwrap());
                    black_box(&out);
                }
                if round > 0 {
                    times[kind][round - 1] = start.elapsed().as_nanos() / ITERATIONS;
                }
            }
        }
        let mut medians = times;
        medians[0].sort_unstable();
        medians[1].sort_unstable();
        println!(
            "MASTER_GAIN|precision={:?}|mode={name}|original={:?}|final={:?}|original_median={}|final_median={}",
            T::PRECISION,
            times[0],
            times[1],
            medians[0][4],
            medians[1][4]
        );
    }
}

#[test]
#[ignore = "explicit Release synthetic timing; no device or deadline claim"]
fn output_gain_timing_against_original() {
    assert!(!std::hint::black_box(cfg!(debug_assertions)));
    timing::<f32>();
    timing::<f64>();
}
