use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe, NativeSample, PrecisionPolicy};
use std::time::Instant;

fn band(id: u64, f: f64, g: f64, q: f64) -> BandSpec {
    BandSpec {
        id,
        frequency_hz: f,
        gain_db: g,
        q,
    }
}
fn request(bands: &[BandSpec], precision: Precision, rate: u32) -> CompileRequest<'_> {
    let layout = Conventional::Stereo.layout();
    let matrix = match precision {
        Precision::F32 => MatrixBasis::from_matrix(
            &Matrix::<f32>::new(layout, layout, IncludeLfe::Off).unwrap(),
            rate,
            rate,
        )
        .unwrap(),
        Precision::F64 => MatrixBasis::from_matrix(
            &Matrix::<f64>::new(layout, layout, IncludeLfe::Off).unwrap(),
            rate,
            rate,
        )
        .unwrap(),
    };
    CompileRequest {
        profile: ProfileDspSpec {
            enabled: true,
            bands,
            suppress_boosts: false,
        },
        gain: GainInput {
            requested_db: 0.0,
            peak: PeakInput::Unknown,
        },
        rate,
        precision,
        matrix,
        basis: InputBasis {
            source: 1,
            header_policy: 2,
            matrix: 3,
            src: 4,
        },
        horizon: 512,
    }
}
fn compiler() -> DspCompiler {
    DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap()
}

macro_rules! active_native_rounding {
    ($name:ident,$t:ty,$p:ident,$process:ident,$check:ident,$ramp:ident,$apply:ident,$mix:ident) => {
        #[test]
        fn $name() {
            let bands: Vec<_> = (0..32)
                .map(|i| {
                    band(
                        i + 1,
                        if Precision::$p == Precision::F32 {
                            1000.0 + i as f64 * 300.0
                        } else {
                            20.0 + i as f64
                        },
                        if Precision::$p == Precision::F64 {
                            24.0
                        } else if i % 2 == 0 {
                            3.0
                        } else {
                            -3.0
                        },
                        20.0,
                    )
                })
                .collect();
            let mut req = request(&bands, Precision::$p, 48000);
            req.profile.suppress_boosts = true;
            let d = compiler().compile(req, || false).unwrap();
            req.gain.requested_db = if Precision::$p == Precision::F32 {
                -54.0
            } else {
                -774.0
            };
            let changed = compiler().compile(req, || false).unwrap();
            assert!(d.state_compatible(&changed));
            let plan = prepare_gain_ramp(
                &d,
                &d.gain_target(),
                &changed.gain_target(),
                std::num::NonZeroU32::new(192).unwrap(),
            )
            .unwrap();
            let mut a = DspState::new(&d);
            let mut b = DspState::new(&d);
            let warm: Vec<$t> = (0..256)
                .map(|i| if i % 3 == 0 { 0.125 } else { -0.125 })
                .collect();
            let mut oa = vec![0.0; warm.len()];
            let mut ob = oa.clone();
            a.$process(&d, &warm, &mut oa).unwrap();
            b.$process(&d, &warm, &mut ob).unwrap();
            let q = <$t>::from_bits(1);
            let pattern = [
                0.0,
                -0.0,
                q,
                -q,
                <$t>::MIN_POSITIVE,
                -<$t>::MIN_POSITIVE,
                0.125,
                -0.125,
            ];
            let input: Vec<$t> = (0..768).map(|i| pattern[i % pattern.len()]).collect();
            oa.resize(input.len(), 0.0);
            ob.resize(input.len(), 0.0);
            a.$check(&d, &input).unwrap();
            let bounds = a.$process(&d, &input, &mut oa).unwrap();
            b.$process(&d, &input[..130], &mut ob[..130]).unwrap();
            b.$process(&d, &input[130..], &mut ob[130..]).unwrap();
            assert_eq!(
                oa.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                ob.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
            );
            assert!(
                oa.iter()
                    .all(|v| v.is_finite() && (*v as f64).abs() <= bounds.final_output)
            );
            a.$ramp(&d, &plan, 0, &input[..384], &mut oa[..384])
                .unwrap();
            b.$ramp(&d, &plan, 0, &input[..62], &mut ob[..62]).unwrap();
            b.$ramp(&d, &plan, 31, &input[62..384], &mut ob[62..384])
                .unwrap();
            assert_eq!(
                oa[..384].iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                ob[..384].iter().map(|x| x.to_bits()).collect::<Vec<_>>()
            );
            let tail = [0.0; 64];
            a.$process(&d, &tail, &mut oa[..64]).unwrap();
            b.$process(&d, &tail, &mut ob[..64]).unwrap();
            assert_eq!(
                oa[..64].iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                ob[..64].iter().map(|x| x.to_bits()).collect::<Vec<_>>()
            );
            let tiny_gain = prepare_output_gain_ramp(
                Precision::$p,
                q as f64,
                0.0,
                std::num::NonZeroU32::new(2).unwrap(),
            )
            .unwrap();
            assert_eq!(tiny_gain.target_at(1).unwrap(), 0.0);
            let quarter = prepare_output_gain_ramp(
                Precision::$p, 0.25, 0.25, std::num::NonZeroU32::new(2).unwrap()
            ).unwrap();
            let mut tiny = [-q];
            $apply(&quarter, 0, 1, &mut tiny).unwrap();
            assert_eq!(tiny[0].to_bits(), (-0.0 as $t).to_bits());
            let mix = prepare_mix(Precision::$p, std::num::NonZeroU32::new(2).unwrap()).unwrap();
            $mix(&mix, 0, 1, &[-q], &[-q], &mut tiny).unwrap();
            assert_eq!(tiny[0].to_bits(), (-0.0 as $t).to_bits());
            assert_eq!(a.fault(), None);
            assert_eq!(b.fault(), None);
            println!("NATIVE_ROUNDING_LAYOUT|numerical={}|ramp={}|coefficient={}|descriptor={}|state={}|gain_plan={}|mix={}|output={}",NUMERICAL_POLICY,RAMP_POLICY,COEFFICIENT_POLICY,CompiledDsp::DESCRIPTOR_BYTES,DspState::STATE_BYTES,GainRampPlan::BYTES,MixBounds::BYTES,OutputGainRampPlan::BYTES);
            let mut out = [1.0; 2];
            assert_eq!(
                a.$process(&d, &[<$t>::NAN; 2], &mut out).unwrap_err(),
                DspError::NonFiniteInput
            );
            assert_eq!(out, [0.0; 2]);
            assert_eq!(
                a.$process(&d, &[0.0; 2], &mut out).unwrap_err(),
                DspError::NonFiniteInput
            );
        }
    };
}
active_native_rounding!(
    active_native_rounding_f32,
    f32,
    F32,
    process_f32,
    check_f32,
    process_gain_ramp_f32,
    apply_output_gain_ramp_f32,
    mix_f32
);
active_native_rounding!(
    active_native_rounding_f64,
    f64,
    F64,
    process_f64,
    check_f64,
    process_gain_ramp_f64,
    apply_output_gain_ramp_f64,
    mix_f64
);

#[test]
fn zero_identity_exact_bits_and_existing_precision_policy() {
    assert_eq!(
        PrecisionPolicy::Adaptive.select(NativeSample::F32, false),
        Precision::F32
    );
    assert_eq!(
        PrecisionPolicy::ForceF64.select(NativeSample::F32, false),
        Precision::F64
    );
    let bands = [band(1, 20.0, 0.0, 20.0), band(2, 20000.0, -0.0, 0.1)];
    for p in [Precision::F32, Precision::F64] {
        let d = compiler()
            .compile(request(&bands, p, 48000), || false)
            .unwrap();
        assert!(d.exact_flat_unity());
        assert_eq!(d.section_count(), 0);
        assert_eq!(d.response_db(1000.0).unwrap(), 0.0);
        let mut s = DspState::new(&d);
        if p == Precision::F32 {
            let input = [-0.0, f32::MAX, f32::from_bits(1), -f32::MAX];
            let mut output = [0.0; 4];
            s.process_f32(&d, &input, &mut output).unwrap();
            assert_eq!(input.map(f32::to_bits), output.map(f32::to_bits));
        } else {
            let input = [-0.0, f64::MAX, f64::from_bits(1), 1.0 + f64::EPSILON];
            let mut output = [0.0; 4];
            s.process_f64(&d, &input, &mut output).unwrap();
            assert_eq!(input.map(f64::to_bits), output.map(f64::to_bits));
        }
    }
}

#[test]
fn validation_and_stable_frequency_order_preserve_equal_rows() {
    let mut c = compiler();
    for b in [
        band(0, 1000.0, 1.0, 1.0),
        band(1, f64::NAN, 0.0, 1.0),
        band(1, 1000.0, f64::INFINITY, 1.0),
        band(1, 1000.0, 0.0, 0.09),
        band(1, 19.0, 0.0, 1.0),
    ] {
        assert!(
            c.compile(request(&[b], Precision::F64, 48000), || false)
                .is_err()
        );
    }
    let bands = [
        band(1, 1000.0, 0.0, 1.0),
        band(2, 20.0, 0.0, 1.0),
        band(3, 1000.0, 0.0, 1.0),
    ];
    let d = c
        .compile(request(&bands, Precision::F64, 48000), || false)
        .unwrap();
    assert_eq!(
        d.coefficient_view().map(|v| v.band.id).collect::<Vec<_>>(),
        [2, 1, 3]
    );
    assert!(
        c.compile(request(&[bands[0]; 33], Precision::F64, 48000), || false)
            .is_err()
    );
    assert!(
        c.compile(request(&[bands[0]; 2], Precision::F64, 48000), || false)
            .is_err()
    );
}

#[test]
fn nyquist_inactive_retained_without_relocation_or_resampling() {
    let bands = [band(1, 4000.0, 24.0, 20.0), band(2, 20000.0, 12.0, 1.0)];
    let d = compiler()
        .compile(request(&bands, Precision::F32, 8000), || false)
        .unwrap();
    assert_eq!(d.rate(), 8000);
    assert_eq!(d.section_count(), 0);
    assert_eq!(d.gain().eq_db, 0.0);
    for (view, b) in d.coefficient_view().zip(bands) {
        assert_eq!(view.band, b);
        assert_eq!(view.activity, BandActivity::AtOrAboveNyquist);
    }
    assert_eq!(d.response_db(4000.0), Err(DspError::GraphFrequency));
    // A representable saved frequency strictly below Nyquist is attempted, not
    // silently shifted to a 0.49*rate cutoff. Rounded instability is explicit.
    let just = [band(3, 4000.0_f64.next_down(), 6.0, 20.0)];
    assert!(matches!(
        compiler().compile(request(&just, Precision::F32, 8000), || false),
        Err(DspError::UnstableRoundedPoles)
    ));
}

#[test]
fn compensated_header_control_and_disabled_finite_above_sixteen() {
    let bands = [band(1, 1000.0, -3.0, 1.0)];
    for p in [Precision::F32, Precision::F64] {
        let mut r = request(&bands, p, 48000);
        r.gain.requested_db = -30.0;
        let d = compiler().compile(r, || false).unwrap();
        let mut s = DspState::new(&d);
        let raw = 0.75 * 10.0_f64.powf(30.0 / 20.0);
        if p == Precision::F32 {
            let mut output = [0.0; 2];
            let b = s.process_f32(&d, &[raw as f32; 2], &mut output).unwrap();
            assert!((0.75..0.75001).contains(&b.first_filter_input));
            println!(
                "header control f32: raw={raw}, first_filter_bound={}, output={}",
                b.first_filter_input, output[0]
            );
            let expected = 0.75 * d.section_certificate(0).unwrap().coefficients().b0;
            assert!((output[0] as f64 - expected).abs() < 2e-7);
            assert!(b.section_output[0] < 100.0);
        } else {
            let mut output = [0.0; 2];
            let b = s.process_f64(&d, &[raw; 2], &mut output).unwrap();
            assert!((0.75..0.750000000001).contains(&b.first_filter_input));
            println!(
                "header control f64: raw={raw}, first_filter_bound={}, output={}",
                b.first_filter_input, output[0]
            );
            let expected = 0.75 * d.section_certificate(0).unwrap().coefficients().b0;
            assert!((output[0] - expected).abs() < 1e-14);
        }
        let mut flat = request(&[], p, 48000);
        flat.profile.enabled = false;
        let flat = compiler().compile(flat, || false).unwrap();
        if p == Precision::F32 {
            let mut output = [0.0; 2];
            DspState::new(&flat)
                .process_f32(&flat, &[23.717082; 2], &mut output)
                .unwrap();
            assert!(output[0] > 16.0);
        } else {
            let mut output = [0.0; 2];
            DspState::new(&flat)
                .process_f64(&flat, &[raw; 2], &mut output)
                .unwrap();
            assert_eq!(output, [raw; 2]);
        }
    }
}

#[test]
fn finite_and_state_bounds_are_distinct_from_clipping() {
    let bands = [band(1, 1000.0, 6.0, 1.0)];
    let d = compiler()
        .compile(request(&bands, Precision::F64, 48000), || false)
        .unwrap();
    for (input, error) in [
        (f64::NAN, DspError::NonFiniteInput),
        (f64::INFINITY, DspError::NonFiniteInput),
        (1e20, DspError::UnsafeFilterEnvelope),
    ] {
        let mut out = [7.0; 2];
        let mut s = DspState::new(&d);
        assert_eq!(s.process_f64(&d, &[input; 2], &mut out).unwrap_err(), error);
        assert_eq!(out, [0.0; 2]);
        assert_eq!(s.fault(), Some(error));
        assert_eq!(s.process_f64(&d, &[0.0; 2], &mut out).unwrap_err(), error);
    }
    // Finite moderate overshoot is left for the existing final packer to count.
    let mut out = [0.0; 2];
    DspState::new(&d)
        .process_f64(&d, &[2.0; 2], &mut out)
        .unwrap();
    assert!(out[0] > 1.0);
}

#[test]
fn independent_cookbook_center_response_and_impulse_oracle() {
    for p in [Precision::F32, Precision::F64] {
        let bands = [band(1, 1000.0, 12.0, 2.0)];
        let d = compiler()
            .compile(request(&bands, p, 48000), || false)
            .unwrap();
        assert!((d.response_db(1000.0).unwrap() - 12.0).abs() < 2e-4);
        let c = d.section_certificate(0).unwrap().coefficients();
        let n = 512;
        let mut reference = vec![0.0_f64; n];
        for i in 0..n {
            reference[i] = match i {
                0 => c.b0,
                1 => c.b1,
                2 => c.b2,
                _ => 0.0,
            } - if i >= 1 { c.a1 * reference[i - 1] } else { 0.0 }
                - if i >= 2 { c.a2 * reference[i - 2] } else { 0.0 };
        }
        let mut input = vec![0.0; n * 2];
        input[0] = 1.0;
        input[1] = 1.0;
        let mut s = DspState::new(&d);
        let actual = if p == Precision::F64 {
            let mut out = vec![0.0; n * 2];
            s.process_f64(&d, &input, &mut out).unwrap();
            out
        } else {
            let input: Vec<f32> = input.iter().map(|v| *v as f32).collect();
            let mut out = vec![0.0; n * 2];
            s.process_f32(&d, &input, &mut out).unwrap();
            out.into_iter().map(f64::from).collect()
        };
        let err = actual
            .as_chunks::<2>()
            .0
            .iter()
            .zip(&reference)
            .map(|(a, r)| (a[0] - r).abs())
            .fold(0.0, f64::max);
        assert!(
            err < if p == Precision::F32 { 1e-6 } else { 1e-13 },
            "{p:?}: {err}"
        );
        assert!(
            reference.iter().map(|v| v.abs()).sum::<f64>()
                < d.section_certificate(0).unwrap().impulse_l1()
        );
    }
}

#[test]
fn bounded_sine_reference_and_graph_use_same_rounded_coefficients() {
    let bands = [band(1, 2000.0, -6.0, 0.7), band(2, 3000.0, 6.0, 2.0)];
    let d = compiler()
        .compile(request(&bands, Precision::F64, 48000), || false)
        .unwrap();
    let mut s = DspState::new(&d);
    let mut energy = 0.0;
    let mut reference = 0.0;
    for block in 0..64 {
        let input: Vec<_> = (0..512)
            .flat_map(|i| {
                let x = 0.1
                    * (std::f64::consts::TAU * 3000.0 * (block * 512 + i) as f64 / 48000.0).sin();
                [x, x]
            })
            .collect();
        let mut out = vec![0.0; 1024];
        s.process_f64(&d, &input, &mut out).unwrap();
        if block >= 32 {
            energy += out.iter().map(|v| v * v).sum::<f64>();
            reference += input.iter().map(|v| v * v).sum::<f64>();
        }
    }
    let measured = 10.0 * (energy / reference).log10();
    assert!((measured - d.response_db(3000.0).unwrap()).abs() < 1e-10);
}

#[test]
fn repeated_and_near_unit_pole_certificates_bound_dense_finite_reference() {
    for pole in [0.0, 0.5, 0.999, 0.999999] {
        let c = Coefficients {
            b0: 0.01,
            b1: 0.0,
            b2: 0.0,
            a1: -2.0 * pole,
            a2: pole * pole,
        };
        let cert = certificate::build(c, Precision::F64, 512, &mut || false).unwrap();
        let mut sum = 0.0;
        let mut p1 = 0.0;
        let mut p2 = 0.0;
        for n in 0..65536 {
            let h = if n == 0 { c.b0 } else { 0.0 } - c.a1 * p1 - c.a2 * p2;
            sum += h.abs();
            p2 = p1;
            p1 = h;
        }
        assert!(
            sum <= cert.impulse_l1(),
            "pole {pole}, {sum} > {}",
            cert.impulse_l1()
        );
    }
    let unstable = Coefficients {
        a1: -2.0,
        a2: 1.0,
        ..Coefficients::IDENTITY
    };
    assert_eq!(
        certificate::build(unstable, Precision::F64, 512, &mut || false).unwrap_err(),
        DspError::UnstableRoundedPoles
    );
}

#[test]
fn extreme_boost_and_cancellation_never_use_later_cut_as_protection() {
    let boosts: Vec<_> = (0..32).map(|i| band(i + 1, 1000.0, 24.0, 1.0)).collect();
    let mut r = request(&boosts, Precision::F32, 48000);
    let mut c = compiler();
    let d = c.compile(r, || false).unwrap();
    let mut output = [0.0; 2];
    assert!(
        DspState::new(&d)
            .process_f32(&d, &[1.0; 2], &mut output)
            .is_err()
    );
    assert_eq!(output, [0.0; 2]);
    r.profile.suppress_boosts = true;
    let d = c.compile(r, || false).unwrap();
    assert_eq!(d.gain().effective_db, -768.0);
    assert!(d.scales().iter().filter(|s| s.exponent < 0).count() > 1);
    let result = DspState::new(&d).process_f32(&d, &[1.0; 2], &mut output);
    println!(
        "32 boosts with suppression, f32: admission={:?}, output={output:?}",
        result.map(|b| b.final_output)
    );
    // Conservative certificate/scaling refusal is allowed, never NaN/Inf output.
    assert!(output.iter().all(|v| v.is_finite()));
    let mut cancellation = boosts[..16].to_vec();
    for i in 16..32 {
        cancellation.push(band(i + 1, 1000.0, -24.0, 1.0));
    }
    let d = c
        .compile(request(&cancellation, Precision::F64, 48000), || false)
        .unwrap();
    assert!(
        DspState::new(&d)
            .process_f64(&d, &[1.0; 2], &mut [0.0; 2])
            .is_err()
    );
}

#[test]
fn suppression_exact_terms_peak_credit_matrix_and_rate_basis() {
    let bands = [
        band(1, 1000.0, 12.0, 1.0),
        band(2, 12000.0, 24.0, 1.0),
        band(3, 2000.0, -24.0, 1.0),
    ];
    for (peak, pdb) in [
        (PeakInput::Unknown, 0.0),
        (PeakInput::Matching(0.5), 20.0 * 0.5_f64.log10()),
        (PeakInput::Matching(1.0), 0.0),
        (PeakInput::Matching(2.0), 20.0 * 2.0_f64.log10()),
    ] {
        let mut r = request(&bands, Precision::F64, 24000);
        r.profile.suppress_boosts = true;
        r.gain = GainInput {
            requested_db: 3.0,
            peak,
        };
        let layout = Conventional::Stereo.layout();
        r.matrix = MatrixBasis::from_matrix(
            &Matrix::<f64>::new(layout, layout, IncludeLfe::Off).unwrap(),
            48000,
            24000,
        )
        .unwrap();
        let d = compiler().compile(r, || false).unwrap();
        let g = d.gain();
        assert_eq!(g.eq_db, 12.0);
        assert_eq!(g.matrix_db, 0.0);
        assert_eq!(g.src_db, 6.0);
        assert_eq!(g.peak_db, pdb);
        assert_eq!(g.reduction_db, (3.0 + pdb + 18.0).max(0.0));
        assert!(g.effective_db <= g.requested_db);
        r.profile.suppress_boosts = false;
        assert_eq!(
            compiler().compile(r, || false).unwrap().gain().effective_db,
            3.0
        );
    }
}

#[test]
fn gain_edits_reuse_certificates_horizon_precision_invalidate() {
    let bands = [band(1, 1000.0, -3.0, 1.0)];
    let mut c = compiler();
    let r = request(&bands, Precision::F64, 48000);
    let a = c.compile(r, || false).unwrap();
    let start = c.stats();
    for gain in [-30.0, 0.0, 6.0, -24.0] {
        let mut r = r;
        r.gain.requested_db = gain;
        let b = c.compile(r, || false).unwrap();
        assert!(Arc::ptr_eq(
            a.section_certificate(0).unwrap(),
            b.section_certificate(0).unwrap()
        ));
        assert_eq!(a.response_db(1000.0), b.response_db(1000.0));
    }
    assert_eq!(c.stats().builds, start.builds);
    assert_eq!(c.stats().coefficient_designs, start.coefficient_designs);
    assert_eq!(c.stats().coefficient_hits, start.coefficient_hits + 4);
    assert_eq!(c.stats().hits, start.hits + 4);
    let mut changed = r;
    changed.horizon = 128;
    c.compile(changed, || false).unwrap();
    assert_eq!(c.stats().builds, start.builds + 1);
    let b = c
        .compile(request(&bands, Precision::F32, 48000), || false)
        .unwrap();
    assert!(!a.state_compatible(&b));
    let b = c
        .compile(request(&bands, Precision::F64, 96000), || false)
        .unwrap();
    assert!(!a.state_compatible(&b));
}

#[test]
fn cache_exact_cap_pinned_budget_reuse_and_off_owner_eviction() {
    assert!(matches!(
        DspCompiler::new(DspCompiler::CACHE_BYTES - 1),
        Err(DspError::CacheBudget)
    ));
    let mut c = compiler();
    let mut pins = Vec::new();
    for i in 0..MAX_CERTIFICATES {
        let bands = [band(1, 1000.0 + i as f64 * 10.0, 3.0, 1.0)];
        let d = c
            .compile(request(&bands, Precision::F64, 48000), || false)
            .unwrap();
        pins.push(Arc::clone(d.section_certificate(0).unwrap()));
    }
    assert_eq!(c.stats().entries, MAX_CERTIFICATES);
    assert!(c.stats().bytes <= DspCompiler::CACHE_BYTES);
    let bands = [band(1, 8000.0, 3.0, 1.0)];
    assert!(matches!(
        c.compile(request(&bands, Precision::F64, 48000), || false),
        Err(DspError::CacheBudget)
    ));
    drop(pins);
    c.compile(request(&bands, Precision::F64, 48000), || false)
        .unwrap();
    assert_eq!(c.stats().entries, MAX_CERTIFICATES);
}

#[test]
fn cancellation_polls_bounded_prefix_chunks_and_returns_no_descriptor() {
    let bands = [band(1, 20.0, 24.0, 20.0)];
    let mut polls = 0;
    assert!(matches!(
        compiler().compile(request(&bands, Precision::F64, 192000), || {
            polls += 1;
            polls == 3
        }),
        Err(DspError::Canceled)
    ));
    assert_eq!(polls, 3);
}

#[test]
fn high_q_rate_extremes_report_exact_unmet_gate() {
    let mut accepted = 0;
    let mut refused = 0;
    let start = Instant::now();
    for p in [Precision::F32, Precision::F64] {
        for rate in [8000, 44100, 48000, 96000, 192000, 384000] {
            for f in [20.0, 1000.0, 20000.0] {
                for q in [0.1, 20.0] {
                    for g in [-24.0, 24.0] {
                        let bands = [band(1, f, g, q)];
                        let result = compiler().compile(request(&bands, p, rate), || false);
                        match result {
                            Ok(d) => {
                                accepted += 1;
                                for c in d.sections.iter().flatten() {
                                    assert!(
                                        c.pole_radius_upper() < 1.0 && c.impulse_l1().is_finite()
                                    );
                                }
                            }
                            Err(
                                DspError::RoundoffBoundUnavailable | DspError::UnstableRoundedPoles,
                            ) => {
                                refused += 1;
                                println!(
                                    "refused {p:?} {rate} Hz, f={f}, Q={q}, gain={g}: {:?}",
                                    result.unwrap_err()
                                );
                            }
                            Err(e) => panic!("unexpected {e:?}"),
                        }
                    }
                }
            }
        }
    }
    println!(
        "extreme grid: accepted={accepted}, refused={refused}, elapsed={:?}",
        start.elapsed()
    );
    assert_eq!(accepted + refused, 144);
}

#[test]
fn split_continuous_input_preserves_primitive_state_and_samples() {
    let bands = [band(1, 20.0, 6.0, 20.0)];
    let d = compiler()
        .compile(request(&bands, Precision::F64, 48000), || false)
        .unwrap();
    let input: Vec<_> = (0..512)
        .flat_map(|i| [(i as f64 * 0.1).sin() * 0.01; 2])
        .collect();
    let mut whole = vec![0.0; 1024];
    DspState::new(&d)
        .process_f64(&d, &input, &mut whole)
        .unwrap();
    let mut split = vec![0.0; 1024];
    let mut s = DspState::new(&d);
    s.process_f64(&d, &input[..514], &mut split[..514]).unwrap();
    s.process_f64(&d, &input[514..], &mut split[514..]).unwrap();
    assert_eq!(
        whole.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        split.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
}

#[test]
fn low_level_high_q_tail_retains_gradual_underflow_without_fp_mode_changes() {
    let bands = [band(1, 20.0, 6.0, 20.0)];
    for p in [Precision::F32, Precision::F64] {
        let d = compiler()
            .compile(request(&bands, p, 48000), || false)
            .unwrap();
        let mut state = DspState::new(&d);
        if p == Precision::F32 {
            let mut input = [0.0_f32; 1024];
            input[0] = 1e-35;
            input[1] = 1e-35;
            let mut output = [0.0; 1024];
            state.process_f32(&d, &input, &mut output).unwrap();
            input.fill(0.0);
            for _ in 0..63 {
                state.process_f32(&d, &input, &mut output).unwrap();
            }
            assert!(output.iter().all(|v| v.is_finite()));
            assert!(output.iter().any(|v| v.is_subnormal()));
        } else {
            let mut input = [0.0_f64; 1024];
            input[0] = 1e-35;
            input[1] = 1e-35;
            let mut output = [0.0; 1024];
            state.process_f64(&d, &input, &mut output).unwrap();
            input.fill(0.0);
            for _ in 0..63 {
                state.process_f64(&d, &input, &mut output).unwrap();
            }
            assert!(output.iter().all(|v| v.is_finite()));
            assert!(output.iter().any(|v| *v != 0.0));
        }
    }
}

#[test]
fn exponent_safe_bound_compensation_and_native_rounded_zero() {
    let b = Bound::new(f64::MAX)
        .unwrap()
        .times(f64::MAX)
        .unwrap()
        .shift(-2048)
        .unwrap();
    let v = b.value(2.0, DspError::BoundOverflow).unwrap();
    assert!((1.0..1.00000000000001).contains(&v));
    let b = Bound::new(f64::from_bits(1)).unwrap();
    assert!(
        b.shift(1074)
            .unwrap()
            .value(2.0, DspError::BoundOverflow)
            .unwrap()
            >= 1.0
    );
    let mut r = request(&[], Precision::F32, 48000);
    r.gain.requested_db = -1000.0;
    let d = compiler().compile(r, || false).unwrap();
    let mut out = [1.0; 2];
    DspState::new(&d)
        .process_f32(&d, &[1.0; 2], &mut out)
        .unwrap();
    assert_eq!(out, [0.0; 2]);
    // The scalar product is safe even though multiplying MAX by the >1 binary
    // mantle before its compensating exponent would overflow ordinary f64.
    let bands = [band(1, 1000.0, -3.0, 1.0)];
    let mut r = request(&bands, Precision::F64, 48000);
    r.gain.requested_db = -6200.0;
    let d = compiler().compile(r, || false).unwrap();
    let mut out = [0.0; 2];
    let bound = DspState::new(&d)
        .process_f64(&d, &[f64::MAX; 2], &mut out)
        .unwrap();
    assert!(bound.first_filter_input < 0.1 && out[0] > 0.0 && out[0].is_finite());
}

#[test]
fn native_lfe_global_gain_inserted_positive_zero_and_actual_matrix_terms() {
    use kouphonic_pcm_core::Speaker;
    let bands = [band(1, 1000.0, 12.0, 1.0)];
    let target = Conventional::FiveOneSide.layout();
    let mut r = request(&bands, Precision::F64, 48000);
    r.gain.requested_db = -6.0;
    r.matrix = MatrixBasis::from_matrix(
        &Matrix::<f64>::new(target, target, IncludeLfe::Off).unwrap(),
        48000,
        48000,
    )
    .unwrap();
    let d = compiler().compile(r, || false).unwrap();
    let mut out = [0.0; 6];
    DspState::new(&d)
        .process_f64(&d, &[0.25; 6], &mut out)
        .unwrap();
    let lfe = target.index(Speaker::Lfe).unwrap();
    assert!((out[lfe] - 0.25 * 10.0_f64.powf(-6.0 / 20.0)).abs() < 1e-15);
    assert!(out[0] > out[lfe]);
    let source = Conventional::Stereo.layout();
    r.matrix = MatrixBasis::from_matrix(
        &Matrix::<f64>::new(source, target, IncludeLfe::Off).unwrap(),
        48000,
        48000,
    )
    .unwrap();
    let d = compiler().compile(r, || false).unwrap();
    let mut out = [1.0; 6];
    DspState::new(&d)
        .process_f64(&d, &[-0.0; 6], &mut out)
        .unwrap();
    for (ch, value) in out.iter().enumerate() {
        if d.active_channels() & (1 << ch) == 0 {
            assert_eq!(value.to_bits(), 0);
        }
    }
    let fold = Matrix::<f32>::new(Conventional::SevenOne.layout(), source, IncludeLfe::On).unwrap();
    let basis = MatrixBasis::from_matrix(&fold, 96000, 48000).unwrap();
    let expected = (0..source.channels())
        .map(|r| {
            (0..8)
                .map(|s| fold.coefficient(r, s).unwrap().abs() as f64)
                .sum::<f64>()
        })
        .fold(1.0, f64::max);
    assert_eq!(basis.row_sum, expected);
    assert!(basis.rate_changes);
}

#[test]
fn scalar_reuse_preserves_state_but_checks_new_gain_and_noop_preflight() {
    let bands = [band(1, 1000.0, -3.0, 1.0)];
    let mut c = compiler();
    let r = request(&bands, Precision::F64, 48000);
    let a = c.compile(r, || false).unwrap();
    let mut r2 = r;
    r2.gain.requested_db = 6.0;
    let b = c.compile(r2, || false).unwrap();
    assert!(a.state_compatible(&b));
    assert_eq!(a.response_identity(), b.response_identity());
    assert_eq!(
        a.section_certificate(0).unwrap().key(),
        b.section_certificate(0).unwrap().key()
    );
    let mut checked = DspState::new(&a);
    let mut control = DspState::new(&a);
    checked.check_f64(&a, &[0.25; 128]).unwrap();
    let mut x = [0.0; 128];
    let mut y = [0.0; 128];
    checked.process_f64(&a, &[0.25; 128], &mut x).unwrap();
    control.process_f64(&a, &[0.25; 128], &mut y).unwrap();
    assert_eq!(x, y);
    checked.process_f64(&b, &[0.25; 128], &mut x).unwrap();
    // R supplies the eventual amplitude ramp; this static core retains history
    // under compatible host-gain changes and still admits actual state each time.
    r2.gain.requested_db = 200.0;
    let unsafe_gain = c.compile(r2, || false).unwrap();
    assert_eq!(
        checked.check_f64(&unsafe_gain, &[0.25; 128]).unwrap_err(),
        DspError::UnsafeFilterEnvelope
    );
    assert_eq!(checked.fault(), None);
    let mut wrong = r;
    wrong.rate = 96000;
    assert!(matches!(c.compile(wrong, || false), Err(DspError::Tuple)));
    assert_eq!(
        checked.check_f64(&b, &[0.0; 1026]).unwrap_err(),
        DspError::Extent
    );
}

#[test]
fn longest_service_uses_safe_stateful_quantum_without_precision_promotion() {
    let bands = [band(1, 20.0, 24.0, 20.0)];
    let mut r = request(&bands, Precision::F32, 384000);
    r.horizon = MAX_HORIZON;
    let d = compiler().compile(r, || false).unwrap();
    assert_eq!(d.precision(), Precision::F32);
    assert_eq!(d.horizon(), 4096);
    assert_eq!(
        d.section_certificate(0).unwrap().horizon(),
        ARITHMETIC_QUANTUM
    );
    let mut out = vec![0.0; 4096 * 2];
    let mut state = DspState::new(&d);
    state
        .process_f32(&d, &vec![0.001; 4096 * 2], &mut out)
        .unwrap();
    assert!(out.iter().all(|v| v.is_finite()));
    r = request(&bands, Precision::F64, 384000);
    r.horizon = MAX_HORIZON;
    assert_eq!(
        compiler().compile(r, || false).unwrap().precision(),
        Precision::F64
    );
}

#[test]
fn cold_unique_maximum_work_and_hot_scalar_reuse_observation() {
    let bands: Vec<_> = (0..32)
        .map(|i| band(i + 1, 20.0 + i as f64, 24.0, 20.0))
        .collect();
    let mut r = request(&bands, Precision::F64, 384000);
    r.horizon = MAX_HORIZON;
    r.profile.suppress_boosts = true;
    let layout = Conventional::SevenOne.layout();
    r.matrix = MatrixBasis::from_matrix(
        &Matrix::<f64>::new(layout, layout, IncludeLfe::Off).unwrap(),
        384000,
        384000,
    )
    .unwrap();
    let mut c = compiler();
    let start = Instant::now();
    let d = c.compile(r, || false).unwrap();
    let cold = start.elapsed();
    let prefix: usize = d
        .sections
        .iter()
        .flatten()
        .map(|c| c.prefix_samples())
        .sum();
    let start = Instant::now();
    for i in 0..64 {
        r.gain.requested_db = -(i as f64);
        c.compile(r, || false).unwrap();
    }
    let hot = start.elapsed();
    assert_eq!(c.stats().builds, 32);
    assert_eq!(c.stats().hits, 64 * 32);
    assert_eq!(c.stats().coefficient_designs, 32);
    assert_eq!(c.stats().coefficient_hits, 64 * 32);
    assert!(prefix <= MAX_PREFIX * 32);
    let input = vec![1e-100; 4096 * 8];
    let mut output = vec![0.0; input.len()];
    let start = Instant::now();
    let admission = DspState::new(&d).process_f64(&d, &input, &mut output);
    let service = start.elapsed();
    assert!(
        admission.is_ok(),
        "sealed tiny-input case must admit: {admission:?}"
    );
    println!(
        "cold32={cold:?}; hot64={hot:?}; prefix_samples={prefix}; single_4096x8_attempt={service:?}; attempt_admission={:?}; cache={:?}; descriptor_bytes={}; state_bytes={}; debug_assertions={}",
        admission.map(|b| b.final_output),
        c.stats(),
        CompiledDsp::DESCRIPTOR_BYTES,
        DspState::STATE_BYTES,
        cfg!(debug_assertions)
    );
    assert!(output.iter().all(|v| v.is_finite()));
}

#[test]
fn ordinary_bass_and_modest_cascade_must_admit_across_stateful_windows() {
    for p in [Precision::F32, Precision::F64] {
        for gain in [-6.0, 6.0] {
            for sine in [false, true] {
                let bands = [band(1, 20.0, gain, 1.0)];
                let mut r = request(&bands, p, 48000);
                r.horizon = 4096;
                let d = compiler().compile(r, || false).unwrap();
                let mut state = DspState::new(&d);
                let mut peak = 0.0_f64;
                for block in 0..16 {
                    let input: Vec<f64> = (0..4096)
                        .flat_map(|i| {
                            let x = if sine {
                                0.25 * (std::f64::consts::TAU * 20.0 * (block * 4096 + i) as f64
                                    / 48000.0)
                                    .sin()
                            } else {
                                0.5
                            };
                            [x, x]
                        })
                        .collect();
                    let (actual, bound) = if p == Precision::F64 {
                        let mut output = vec![0.0; input.len()];
                        let b = state.process_f64(&d, &input, &mut output).unwrap();
                        (output, b)
                    } else {
                        let input: Vec<_> = input.iter().map(|v| *v as f32).collect();
                        let mut output = vec![0.0; input.len()];
                        let b = state.process_f32(&d, &input, &mut output).unwrap();
                        (output.into_iter().map(f64::from).collect(), b)
                    };
                    let max = actual.iter().map(|v| v.abs()).fold(0.0, f64::max);
                    assert!(max <= bound.final_output);
                    assert!(max <= bound.section_output[0]);
                    peak = peak.max(max);
                }
                assert!(peak < 1.1);
                println!(
                    "ordinary mandatory: {p:?}, 20 Hz {gain} dB Q1, sine={sine}, 65536 frames peak={peak}"
                );
            }
        }
    }
    let bands = [
        band(1, 20.0, 6.0, 1.0),
        band(2, 100.0, -6.0, 0.7),
        band(3, 1000.0, 3.0, 2.0),
        band(4, 12000.0, -3.0, 1.0),
    ];
    for p in [Precision::F32, Precision::F64] {
        let mut r = request(&bands, p, 48000);
        r.horizon = 4096;
        let d = compiler().compile(r, || false).unwrap();
        let mut s = DspState::new(&d);
        for _ in 0..16 {
            if p == Precision::F64 {
                let mut out = vec![0.0; 8192];
                let b = s.process_f64(&d, &vec![0.25; 8192], &mut out).unwrap();
                assert!(out.iter().all(|v| v.abs() <= b.final_output));
            } else {
                let mut out = vec![0.0; 8192];
                let b = s.process_f32(&d, &vec![0.25; 8192], &mut out).unwrap();
                assert!(out.iter().all(|v| (*v as f64).abs() <= b.final_output));
            }
        }
    }
}

#[test]
fn upstream_provenance_changes_preserve_physical_state_and_packed_continuity() {
    use kouphonic_pcm_core as pcm;
    let bands = [band(1, 20.0, 6.0, 1.0), band(2, 1000.0, -3.0, 1.0)];
    let mut c = compiler();
    for p in [Precision::F32, Precision::F64] {
        let a = c.compile(request(&bands, p, 48000), || false).unwrap();
        let mut r = request(&bands, p, 48000);
        let stereo = Conventional::Stereo.layout();
        r.matrix = if p == Precision::F64 {
            MatrixBasis::from_matrix(
                &Matrix::<f64>::new(Conventional::FiveOneSide.layout(), stereo, IncludeLfe::On)
                    .unwrap(),
                44100,
                48000,
            )
            .unwrap()
        } else {
            MatrixBasis::from_matrix(
                &Matrix::<f32>::new(Conventional::FiveOneSide.layout(), stereo, IncludeLfe::On)
                    .unwrap(),
                44100,
                48000,
            )
            .unwrap()
        };
        r.basis = InputBasis {
            source: 100,
            header_policy: 200,
            matrix: 300,
            src: 400,
        };
        let b = c.compile(r, || false).unwrap();
        assert!(a.state_compatible(&b));
        assert_eq!(a.response_identity(), b.response_identity());
        let input: Vec<_> = (0..512)
            .flat_map(|i| [(i as f64 * 0.1).sin() * 0.1; 2])
            .collect();
        let (whole, split) = if p == Precision::F64 {
            let mut whole = vec![0.0; 1024];
            let mut split = vec![0.0; 1024];
            DspState::new(&a)
                .process_f64(&a, &input, &mut whole)
                .unwrap();
            let mut s = DspState::new(&a);
            s.process_f64(&a, &input[..514], &mut split[..514]).unwrap();
            s.process_f64(&b, &input[514..], &mut split[514..]).unwrap();
            (whole, split)
        } else {
            let input: Vec<_> = input.iter().map(|v| *v as f32).collect();
            let mut whole = vec![0.0; 1024];
            let mut split = vec![0.0; 1024];
            DspState::new(&a)
                .process_f32(&a, &input, &mut whole)
                .unwrap();
            let mut s = DspState::new(&a);
            s.process_f32(&a, &input[..514], &mut split[..514]).unwrap();
            s.process_f32(&b, &input[514..], &mut split[514..]).unwrap();
            (
                whole.into_iter().map(f64::from).collect(),
                split.into_iter().map(f64::from).collect(),
            )
        };
        assert_eq!(
            whole.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            split.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
        let mut packed_a = vec![0; 512 * 2 * 4];
        let mut packed_b = vec![0; packed_a.len()];
        let stats_a = pcm::pack_float(
            pcm::PcmView::new(pcm::Samples::Interleaved(&whole), 512, stereo).unwrap(),
            pcm::Encoding::Float32,
            pcm::Gain::new(1.0, false).unwrap(),
            3,
            &mut packed_a,
        )
        .unwrap();
        let stats_b = pcm::pack_float(
            pcm::PcmView::new(pcm::Samples::Interleaved(&split), 512, stereo).unwrap(),
            pcm::Encoding::Float32,
            pcm::Gain::new(1.0, false).unwrap(),
            3,
            &mut packed_b,
        )
        .unwrap();
        assert_eq!(packed_a, packed_b);
        assert_eq!(format!("{stats_a:?}"), format!("{stats_b:?}"));
        let mut mask = b.clone();
        mask.matrix.eq ^= 1;
        assert!(!a.state_compatible(&mask));
        let mut order = b.clone();
        order.sections.swap(0, 1);
        assert!(!a.state_compatible(&order));
        let mut scale = b.clone();
        scale.scales[1].exponent -= 1;
        assert!(!a.state_compatible(&scale));
    }
}

#[test]
fn scale_bounds_cover_flat_filter_input_and_final_gain_positions() {
    for p in [Precision::F32, Precision::F64] {
        for exponent in [-1, 20] {
            let scale = PlacedScale {
                mantissa: 1.5,
                exponent,
            };
            for position in 0..3 {
                let bands = if position == 0 {
                    vec![]
                } else {
                    vec![band(1, 1000.0, 6.0, 1.0)]
                };
                let mut d = compiler()
                    .compile(request(&bands, p, 48000), || false)
                    .unwrap();
                d.gain.effective_db = 20.0 * (1.5 * 2.0_f64.powi(exponent)).log10();
                let index = if position == 2 { d.len } else { 0 };
                d.scales[index] = scale;
                let mut state = DspState::new(&d);
                if p == Precision::F32 {
                    let raw = [f32::from_bits(1); 2];
                    let mut out = [0.0; 2];
                    let b = state.process_f32(&d, &raw, &mut out).unwrap();
                    assert!(
                        out.iter()
                            .all(|v| v.is_finite() && (*v as f64).abs() <= b.final_output)
                    );
                } else {
                    let raw = [f64::from_bits(1); 2];
                    let mut out = [0.0; 2];
                    let b = state.process_f64(&d, &raw, &mut out).unwrap();
                    assert!(
                        out.iter()
                            .all(|v| v.is_finite() && v.abs() <= b.final_output)
                    );
                }
            }
        }
    }
}

#[test]
fn prefix_modal_tail_and_near_separation_cases_export_high_precision_oracles() {
    let emit = std::env::var_os("KOUPHONIC_EQ_R2_VECTOR_LOG").is_some();
    let mut cases = Vec::new();
    for (i, (a1, a2)) in [
        (-1.0, 0.25),
        (-1.0, 0.25 + 2.0_f64.powi(-48)),
        (-1.0, 0.25 - 2.0_f64.powi(-48)),
        (-1.999998, 0.999998000001),
        (-1.999998, 0.999998000001 + 2.0_f64.powi(-45)),
        (-1.999998, 0.999998000001 - 2.0_f64.powi(-45)),
    ]
    .into_iter()
    .enumerate()
    {
        cases.push((
            format!("near-{i}"),
            Coefficients {
                b0: 0.001,
                b1: -0.0005,
                b2: 0.0001,
                a1,
                a2,
            },
        ));
    }
    for (i, f) in [20.0, 51.0, 1000.0].into_iter().enumerate() {
        cases.push((
            format!("pinned-{i}"),
            Coefficients::design(band(1, f, 24.0, 20.0), 384000, Precision::F64).unwrap(),
        ));
    }
    for (name, c) in cases {
        let cert =
            certificate::build(c, Precision::F64, ARITHMETIC_QUANTUM, &mut || false).unwrap();
        let mut h1 = 0.0;
        let mut h2 = 0.0;
        let mut sum = 0.0;
        for n in 0..65536 {
            let feed = match n {
                0 => c.b0,
                1 => c.b1,
                2 => c.b2,
                _ => 0.0,
            };
            let y = feed - c.a1 * h1 - c.a2 * h2;
            sum += y.abs();
            h2 = h1;
            h1 = y;
        }
        assert!(sum <= cert.impulse_l1());
        if emit {
            println!(
                "PREFIX|{name}|{}|{}|{:016x}|{:016x}|{:016x}",
                c.values()
                    .map(|v| format!("{:016x}", v.to_bits()))
                    .join(","),
                cert.prefix_samples(),
                cert.impulse_l1().to_bits(),
                cert.prefix_error_bound().to_bits(),
                cert.tail_bound().to_bits()
            );
        }
    }
}

#[path = "tests/gate_b_20261024.rs"]
mod gate_b;
