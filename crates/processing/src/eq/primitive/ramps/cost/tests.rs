use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe};
use std::{hint::black_box, time::Instant};

fn nz(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}
fn bank(p: Precision, count: usize, db: f64) -> CompiledDsp {
    let layout = Conventional::Stereo.layout();
    let matrix = match p {
        Precision::F32 => MatrixBasis::from_matrix(
            &Matrix::<f32>::new(layout, layout, IncludeLfe::Off).unwrap(),
            48000,
            48000,
        ),
        Precision::F64 => MatrixBasis::from_matrix(
            &Matrix::<f64>::new(layout, layout, IncludeLfe::Off).unwrap(),
            48000,
            48000,
        ),
    }
    .unwrap();
    let bands: Vec<_> = (0..count)
        .map(|i| BandSpec {
            id: i as u64 + 1,
            frequency_hz: 80.0 + i as f64 * 500.0,
            gain_db: 6.0,
            q: 1.0,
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
                    requested_db: db,
                    peak: PeakInput::Unknown,
                },
                rate: 48000,
                precision: p,
                matrix,
                basis: InputBasis {
                    source: 1,
                    header_policy: 0,
                    matrix: 1,
                    src: 1,
                },
                horizon: 256,
            },
            || false,
        )
        .unwrap()
}
fn target(d: &CompiledDsp, m: f64, e: i32) -> GainTarget {
    let mut t = d.gain_target();
    let s = PlacedScale {
        mantissa: m,
        exponent: e,
    };
    t.placement.input = s;
    t.placement.global = s;
    t
}
fn order(s: PlacedScale) -> (i32, f64) {
    if s.mantissa == 2.0 {
        (s.exponent + 1, 1.0)
    } else {
        (s.exponent, s.mantissa)
    }
}
#[test]
fn authenticated_factor_and_distributed_reject_boundaries() {
    for p in [Precision::F32, Precision::F64] {
        let d = bank(p, 0, 0.0);
        assert_eq!(d.ordinary_scalar_cost_class().unwrap().precision(), p);
        let (lo, hi) = if p == Precision::F32 {
            (-126, 127)
        } else {
            (-1022, 1023)
        };
        for e in [lo, lo + 1, -1, 0, hi - 1, hi] {
            let t = target(&d, 1.0, e);
            let w = t.ordinary_scalar_cost_class().unwrap();
            assert_eq!(w.kind(), OrdinaryCostKind::SingleInputNativeNormalUnityV1);
            assert_eq!(
                (w.revision(), w.numerical_policy(), w.ramp_policy()),
                (1, 3, 2)
            );
        }
        for e in [lo - 1, hi + 1, i32::MIN, i32::MAX] {
            assert!(target(&d, 1.0, e).ordinary_scalar_cost_class().is_none());
        }
        for m in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::from_bits(1)] {
            assert!(target(&d, m, 0).ordinary_scalar_cost_class().is_none());
        }
        if p == Precision::F32 {
            assert!(
                target(&d, 1.0 + 2.0_f64.powi(-40), 0)
                    .ordinary_scalar_cost_class()
                    .is_none()
            );
        }
        let mut t = target(&d, 1.0, 0);
        t.placement.post = PlacedScale {
            mantissa: 2.0,
            exponent: -1,
        };
        assert!(t.ordinary_scalar_cost_class().is_none()); // same value, extra operation
        t.placement.post = PlacedScale::UNITY;
        t.placement.global.exponent = 1;
        assert!(t.ordinary_scalar_cost_class().is_none());
        let fallback = bank(
            p,
            0,
            if p == Precision::F32 {
                -1000.0
            } else {
                -7000.0
            },
        );
        assert!(fallback.ordinary_scalar_cost_class().is_none());
        let distributed = bank(
            p,
            3,
            if p == Precision::F32 {
                -2000.0
            } else {
                -7000.0
            },
        );
        assert!(!distributed.unity_interiors);
        assert!(distributed.ordinary_scalar_cost_class().is_none());
        assert!(
            distributed
                .gain_target()
                .ordinary_scalar_cost_class()
                .is_none()
        );
        // Equal summed exponents cannot authenticate physical interior placement.
        let mut cancellation = bank(p, 3, 0.0);
        cancellation.scales[1].exponent = -3;
        cancellation.scales[2].exponent = 3;
        cancellation.seal_scalar_cost_metadata();
        let t = cancellation.gain_target();
        assert_eq!(t.interior, 0);
        assert!(t.ordinary_scalar_cost_class().is_none());
    }
}

#[test]
fn whole_gain_plan_native_hull_and_actual_reanchors() {
    let mut positions = 0usize;
    for p in [Precision::F32, Precision::F64] {
        let d = bank(p, 0, 0.0);
        let (lo, hi, next) = if p == Precision::F32 {
            (-126, 127, 1.0_f32.next_up() as f64)
        } else {
            (-1022, 1023, 1.0_f64.next_up())
        };
        for (am, ae, bm, be) in [
            (1.0, lo, next, lo),
            (1.0, lo, 1.0, hi),
            (1.0, 0, next, 0),
            (1.0, -8, 1.5, -3),
            (2.0, -1, 1.0, 0),
            (1.0, hi, 1.0, lo),
        ] {
            let from = target(&d, am, ae);
            let to = target(&d, bm, be);
            let x = order(from.placement.input);
            let y = order(to.placement.input);
            let (min, max) = if x <= y { (x, y) } else { (y, x) };
            for n in [1, 2, 3, 7, 256, 960, 16777217, u32::MAX] {
                let plan = prepare_gain_ramp(&d, &from, &to, nz(n)).unwrap();
                assert!(plan.ordinary_scalar_cost_class().is_some());
                assert!(plan.state_compatible(&d));
                let mut ks: Vec<_> = if n <= 960 {
                    (0..=n).collect()
                } else {
                    vec![0, 1, n / 2, n - 1, n]
                };
                if n > 960 {
                    let mut seed = 0x19d34ab7_u64;
                    for _ in 0..256 {
                        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                        ks.push((seed % (n as u64 + 1)) as u32);
                    }
                }
                for k in ks {
                    let actual = plan.target_at(k).unwrap();
                    positions += 1;
                    assert_eq!(actual.placement.input, actual.placement.global);
                    assert_eq!(actual.placement.post, PlacedScale::UNITY);
                    assert!(actual.ordinary_scalar_cost_class().is_some());
                    assert!(
                        order(actual.placement.input) >= min
                            && order(actual.placement.input) <= max
                    );
                    let (re, w) = plan.ordinary_reanchor_from(&actual).unwrap().unwrap();
                    assert_eq!(w.precision(), p);
                    assert_eq!(re.target_at(0).unwrap(), actual);
                    assert!(re.ordinary_scalar_cost_class().is_some());
                }
                assert!(plan.target_at(n).unwrap() == to);
            }
        }
        let from = d.gain_target();
        let plan = prepare_gain_ramp(&d, &from, &from, nz(7)).unwrap();
        let bad = target(&d, 1.0, lo - 1);
        assert!(plan.ordinary_reanchor_from(&bad).unwrap().is_none());
        let incompatible = bank(p, 1, 0.0).gain_target();
        assert_eq!(
            plan.ordinary_reanchor_from(&incompatible).unwrap_err(),
            DspError::IncompatibleState
        );
        assert!(!plan.state_compatible(&bank(p, 1, 0.0)));
        let unsupported = prepare_gain_ramp(&d, &bad, &from, nz(7)).unwrap();
        assert!(unsupported.ordinary_scalar_cost_class().is_none());
    }
    println!(
        "ORDINARY_GAIN_CLOSURE|checked_positions={positions}|no_frame_scan_in_production=true"
    );
}

#[test]
fn output_whole_plan_and_reanchor_native_boundaries() {
    let mut positions = 0usize;
    for p in [Precision::F32, Precision::F64] {
        let (normal, tiny, field_value): (f64, f64, fn(u32) -> f64) = if p == Precision::F32 {
            (f32::MIN_POSITIVE as f64, f32::from_bits(1) as f64, |f| {
                f32::from_bits(f << 23) as f64
            })
        } else {
            (f64::MIN_POSITIVE, f64::from_bits(1), |f| {
                f64::from_bits((f as u64) << 52)
            })
        };
        for (a, b) in [
            (0.0, 0.0),
            (0.0, 0.25),
            (1.0, 0.0),
            (0.25, 0.75),
            (normal, normal * 2.0),
        ] {
            for n in [1, 2, 7, 256, 960, u32::MAX] {
                let plan = prepare_output_gain_ramp(p, a, b, nz(n)).unwrap();
                assert_eq!(
                    plan.ordinary_cost_class().unwrap().kind(),
                    OrdinaryCostKind::NativeOutputNormalOrMuteV1
                );
                let ks: Vec<_> = if n <= 960 {
                    (0..=n).collect()
                } else {
                    vec![0, 1, 2, n / 2, n - 1, n]
                };
                for k in ks {
                    let gain = plan.target_at(k).unwrap();
                    positions += 1;
                    assert!(endpoint_field(gain, p).is_some());
                    let (_, w) = plan.ordinary_reanchor_from(gain).unwrap().unwrap();
                    assert_eq!(w.precision(), p);
                }
            }
        }
        let min_to_zero = prepare_output_gain_ramp(p, normal, 0.0, nz(2)).unwrap();
        assert!(min_to_zero.ordinary_cost_class().is_none());
        assert!(
            min_to_zero.target_at(1).unwrap() > 0.0 && min_to_zero.target_at(1).unwrap() < normal
        );
        assert!(
            prepare_output_gain_ramp(p, tiny, tiny, nz(7))
                .unwrap()
                .ordinary_cost_class()
                .is_none()
        );
        assert!(
            prepare_output_gain_ramp(p, 1.0, 2.0, nz(7))
                .unwrap()
                .ordinary_cost_class()
                .is_none()
        );
        let n = 960_u32;
        let field = (u32::BITS - (n - 1).leading_zeros()) + 2;
        assert!(
            prepare_output_gain_ramp(p, 0.0, field_value(field), nz(n))
                .unwrap()
                .ordinary_cost_class()
                .is_some()
        );
        assert!(
            prepare_output_gain_ramp(p, 0.0, field_value(field - 1), nz(n))
                .unwrap()
                .ordinary_cost_class()
                .is_none()
        );
        let template = prepare_output_gain_ramp(p, 0.25, 0.0, nz(960)).unwrap();
        assert!(template.ordinary_reanchor_from(normal).unwrap().is_none());
        assert!(template.reanchor_from(normal).is_ok()); // numerically valid, unqualified work
        assert_eq!(
            template.ordinary_reanchor_from(f64::NAN).unwrap_err(),
            DspError::Parameter
        );
        let one = prepare_output_gain_ramp(p, 0.0, 1.0, nz(7)).unwrap();
        assert_eq!(
            one.ordinary_reanchor_from(f64::from_bits(1))
                .unwrap()
                .is_some(),
            p == Precision::F32
        );
        let narrowed = prepare_output_gain_ramp(p, 1.0 + 2.0_f64.powi(-40), 1.0, nz(7)).unwrap();
        assert_eq!(
            narrowed.ordinary_cost_class().is_some(),
            p == Precision::F32
        );
    }
    println!(
        "ORDINARY_OUTPUT_CLOSURE|checked_positions={positions}|fallback_boundaries_rejected=true"
    );
}

#[test]
fn mix_weights_and_cached_metadata_fit_existing_layouts() {
    assert_eq!(
        (
            CompiledDsp::DESCRIPTOR_BYTES,
            DspState::STATE_BYTES,
            GainRampPlan::BYTES,
            OutputGainRampPlan::BYTES
        ),
        // Exact coefficient bits with a shared presence mask save 248 bytes
        // per retained state key; channel histories and descriptor are unchanged.
        (3896, 20352, 2008, 24)
    );
    assert_eq!(OrdinaryCostWitness::BYTES, 2);
    for p in [Precision::F32, Precision::F64] {
        for n in [1, 2, 7, 960, u32::MAX] {
            let plan = prepare_mix(p, nz(n)).unwrap();
            let w = plan.ordinary_cost_class();
            assert_eq!(w.kind(), OrdinaryCostKind::NativeConvexMixV1);
            assert_eq!(w.precision(), p);
            for k in [1, n / 2 + 1, n] {
                let check = |x: f64| assert!(x == 0.0 || endpoint_field(x, p).is_some());
                match p {
                    Precision::F32 => {
                        let (a, b) = weights::<f32>(k, n);
                        check(a as f64);
                        check(b as f64);
                    }
                    Precision::F64 => {
                        let (a, b) = weights::<f64>(k, n);
                        check(a);
                        check(b);
                    }
                }
            }
        }
    }
    println!(
        "ORDINARY_LAYOUT|descriptor={}|state={}|gain_target={}|gain_plan={}|output_plan={}|witness={}",
        CompiledDsp::DESCRIPTOR_BYTES,
        DspState::STATE_BYTES,
        GainTarget::BYTES,
        GainRampPlan::BYTES,
        OutputGainRampPlan::BYTES,
        OrdinaryCostWitness::BYTES
    );
}

fn measure(mut op: impl FnMut()) -> [u128; 7] {
    for _ in 0..1024 {
        op();
    }
    std::array::from_fn(|_| {
        let t = Instant::now();
        for _ in 0..16384 {
            op();
        }
        t.elapsed().as_nanos() / 16384
    })
}

// Exact pre-cost-metadata key shape and constructor from the sealed before
// primitive.rs. Test-only same-image attribution; no duplicate processing crate.
#[derive(PartialEq)]
struct BeforeKey {
    rate: u32,
    precision: Precision,
    active: ChannelMask,
    eq: ChannelMask,
    channels: usize,
    coefficients: [Option<[u64; 5]>; MAX_BANDS],
    scales: [PlacedScale; MAX_BANDS],
    layout: kouphonic_pcm_core::Layout,
}
impl BeforeKey {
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
            channels: d.matrix.channels,
            coefficients: std::array::from_fn(|i| {
                d.sections[i].as_ref().map(|v| v.coefficients.bits())
            }),
            scales,
            layout: d.matrix.layout,
        }
    }
}
#[test]
#[ignore = "explicit Release metadata/reanchor timing, not a render deadline"]
fn ordinary_cost_accessor_and_reanchor_timing() {
    assert!(!black_box(cfg!(debug_assertions)));
    for p in [Precision::F32, Precision::F64] {
        let d = bank(p, 32, 0.0);
        let a = d.gain_target();
        let changed = bank(p, 32, -6.0);
        let b = changed.gain_target();
        let plan = prepare_gain_ramp(&d, &a, &b, nz(960)).unwrap();
        let output = prepare_output_gain_ramp(p, 0.25, 0.75, nz(960)).unwrap();
        let compiled = measure(|| {
            black_box(black_box(&d).ordinary_scalar_cost_class());
        });
        let target = measure(|| {
            black_box(black_box(&a).ordinary_scalar_cost_class());
        });
        let compiled_normal = measure(|| {
            black_box(black_box(&changed).ordinary_scalar_cost_class());
        });
        let target_normal = measure(|| {
            black_box(black_box(&b).ordinary_scalar_cost_class());
        });
        let before_key = BeforeKey::new(&d);
        let current_key = StateKey::new(&d);
        assert_eq!(
            std::mem::size_of::<BeforeKey>(),
            std::mem::size_of::<StateKey>() + 248
        );
        let key_before = measure(|| {
            black_box(BeforeKey::new(black_box(&d)) == *black_box(&before_key));
        });
        let key_after = measure(|| {
            black_box(black_box(&current_key).matches(black_box(&d)));
        });
        let whole = measure(|| {
            black_box(black_box(&plan).ordinary_scalar_cost_class());
        });
        let reanchor = measure(|| {
            black_box(black_box(&plan).reanchor_from(black_box(&a)).unwrap());
        });
        let certified = measure(|| {
            black_box(
                black_box(&plan)
                    .ordinary_reanchor_from(black_box(&a))
                    .unwrap()
                    .unwrap(),
            );
        });
        let out = measure(|| {
            black_box(black_box(&output).ordinary_cost_class());
        });
        let out_reanchor = measure(|| {
            black_box(black_box(&output).reanchor_from(black_box(0.5)).unwrap());
        });
        let out_certified = measure(|| {
            black_box(
                black_box(&output)
                    .ordinary_reanchor_from(black_box(0.5))
                    .unwrap()
                    .unwrap(),
            );
        });
        println!(
            "ORDINARY_COST_NS|{p:?}|48000|stereo|quantum256|compiled_unity={compiled:?}|target_unity={target:?}|compiled_normal={compiled_normal:?}|target_normal={target_normal:?}|key_before={key_before:?}|key_after={key_after:?}|whole={whole:?}|reanchor={reanchor:?}|certified={certified:?}|output={out:?}|out_reanchor={out_reanchor:?}|out_certified={out_certified:?}"
        );
    }
}
