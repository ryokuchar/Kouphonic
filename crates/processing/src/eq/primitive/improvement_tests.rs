//! Independent original key representation, exact compatibility and cost checks.
use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe};
use std::{hint::black_box, time::Instant};

#[derive(PartialEq)]
struct OriginalKey {
    rate: u32,
    precision: Precision,
    active: ChannelMask,
    eq: ChannelMask,
    unity_interiors: bool,
    channels: usize,
    coefficients: [Option<[u64; 5]>; MAX_BANDS],
    scales: [PlacedScale; MAX_BANDS],
    layout: kouphonic_pcm_core::Layout,
}
impl OriginalKey {
    fn new(d: &CompiledDsp) -> Self {
        let mut scales = [PlacedScale::UNITY; MAX_BANDS];
        if d.len > 1 {
            scales[1..d.len].copy_from_slice(&d.scales[1..d.len]);
        }
        Self {
            rate: d.rate,
            precision: d.precision,
            active: d.matrix.active,
            eq: d.matrix.eq,
            unity_interiors: d.unity_interiors,
            channels: d.matrix.channels,
            coefficients: std::array::from_fn(|i| {
                d.sections[i].as_ref().map(|c| c.coefficients.bits())
            }),
            scales,
            layout: d.matrix.layout,
        }
    }
}
fn bank<T: Sample>(count: usize) -> CompiledDsp {
    let layout = Conventional::Stereo.layout();
    let bands: Vec<_> = (0..count)
        .map(|i| BandSpec {
            id: i as u64 + 1,
            frequency_hz: 1000.0 + i as f64 * 400.0,
            gain_db: -0.26,
            q: 2.0,
        })
        .collect();
    DspCompiler::new(DspCompiler::CACHE_BYTES)
        .unwrap()
        .compile(
            CompileRequest {
                profile: ProfileDspSpec {
                    enabled: true,
                    bands: &bands,
                    suppress_boosts: false,
                },
                gain: GainInput {
                    requested_db: 0.0,
                    peak: PeakInput::Unknown,
                },
                rate: 48000,
                precision: T::PRECISION,
                matrix: MatrixBasis::from_matrix(
                    &Matrix::<T>::new(layout, layout, IncludeLfe::Off).unwrap(),
                    48000,
                    48000,
                )
                .unwrap(),
                basis: InputBasis {
                    source: 1,
                    header_policy: 2,
                    matrix: 3,
                    src: 4,
                },
                horizon: 256,
            },
            || false,
        )
        .unwrap()
}
fn compare<T: Sample>() {
    for count in [0, 1, 32] {
        let d = bank::<T>(count);
        let old = OriginalKey::new(&d);
        let key = StateKey::new(&d);
        let check =
            |other: &CompiledDsp| assert_eq!(key.matches(other), old == OriginalKey::new(other));
        check(&d);
        let mut other = d.clone();
        other.rate += 1;
        check(&other);
        other = d.clone();
        other.precision = if T::PRECISION == Precision::F32 {
            Precision::F64
        } else {
            Precision::F32
        };
        check(&other);
        other = d.clone();
        other.matrix.active ^= 1;
        check(&other);
        other = d.clone();
        other.matrix.eq ^= 1;
        check(&other);
        other = d.clone();
        other.matrix.channels += 1;
        check(&other);
        other = d.clone();
        other.matrix.layout = Conventional::Mono.layout();
        check(&other);
        other = d.clone();
        other.unity_interiors = !other.unity_interiors;
        check(&other);
        other = d.clone();
        // These facts do not reset histories; later owners still admit them.
        other.basis.source += 1;
        other.horizon = 128;
        other.gain.effective_db = -6.0;
        check(&other);
        for i in 0..=count {
            for mantissa in [false, true] {
                other = d.clone();
                if mantissa {
                    other.scales[i].mantissa = 1.5;
                } else {
                    other.scales[i].exponent = -1;
                }
                check(&other);
            }
        }
        for i in 0..count {
            for coefficient in 0..5 {
                other = d.clone();
                let cert = Arc::make_mut(other.sections[i].as_mut().unwrap());
                let field = match coefficient {
                    0 => &mut cert.coefficients.b0,
                    1 => &mut cert.coefficients.b1,
                    2 => &mut cert.coefficients.b2,
                    3 => &mut cert.coefficients.a1,
                    _ => &mut cert.coefficients.a2,
                };
                *field = f64::from_bits(field.to_bits() ^ 1);
                check(&other);
            }
            other = d.clone();
            other.sections[i] = None;
            check(&other);
        }
    }
}
#[test]
fn borrowed_key_matches_original_exact_identity_f32_and_f64() {
    compare::<f32>();
    compare::<f64>();
}

fn measure(f: &mut impl FnMut()) -> u128 {
    let begin = Instant::now();
    for _ in 0..32768 {
        f();
    }
    begin.elapsed().as_nanos() / 32768
}
fn costs<T: Sample>() {
    for count in [0, 1, 32] {
        let d = bank::<T>(count);
        let old = OriginalKey::new(&d);
        let key = StateKey::new(&d);
        let mut original_call = || {
            black_box(OriginalKey::new(black_box(&d)) == *black_box(&old));
        };
        let mut borrowed_call = || {
            black_box(black_box(&key).matches(black_box(&d)));
        };
        for _ in 0..1024 {
            original_call();
            borrowed_call();
        }
        let mut original = [0; 9];
        let mut borrowed = [0; 9];
        for trial in 0..9 {
            if trial % 2 == 0 {
                original[trial] = measure(&mut original_call);
                borrowed[trial] = measure(&mut borrowed_call);
            } else {
                borrowed[trial] = measure(&mut borrowed_call);
                original[trial] = measure(&mut original_call);
            }
        }
        println!(
            "KEY_COST|precision={:?}|bands={count}|calls=32768|warmup=1024|original_ns={original:?}|borrowed_ns={borrowed:?}",
            T::PRECISION
        );
    }
}
#[test]
#[ignore = "explicit finite Release compatibility attribution, not a device deadline"]
fn borrowed_key_cost_and_layout() {
    assert!(!black_box(cfg!(debug_assertions)));
    println!(
        "KEY_PROCESS|pid={}|alternating_trial_order=true|wall_clock=Instant",
        std::process::id()
    );
    costs::<f32>();
    costs::<f64>();
    println!(
        "KEY_LAYOUT|original_key={}|key={}|state={}|target={}|ramp={}|guard={}|scratch={}",
        std::mem::size_of::<OriginalKey>(),
        std::mem::size_of::<StateKey>(),
        DspState::STATE_BYTES,
        GainTarget::BYTES,
        GainRampPlan::BYTES,
        GuardTargets::BYTES,
        GainRampPlan::SCRATCH_BYTES
    );
}
