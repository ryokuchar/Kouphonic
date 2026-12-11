use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe};
fn nz(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}
fn request<T: Native>(
    bands: &[BandSpec],
    db: f64,
    on: bool,
    layout: Conventional,
) -> CompileRequest<'_> {
    let layout = layout.layout();
    CompileRequest {
        profile: ProfileDspSpec {
            enabled: true,
            bands,
            suppress_boosts: on,
        },
        gain: GainInput {
            requested_db: db,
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
        horizon: 4096,
    }
}
fn compile<T: Native>(bands: &[BandSpec], db: f64, on: bool) -> CompiledDsp {
    DspCompiler::new(DspCompiler::CACHE_BYTES)
        .unwrap()
        .compile(request::<T>(bands, db, on, Conventional::Stereo), || false)
        .unwrap()
}
fn band() -> BandSpec {
    BandSpec {
        id: 1,
        frequency_hz: 1000.0,
        gain_db: 6.0,
        q: 1.0,
    }
}

#[test]
fn scalar_sums_native_endpoints() {
    for p in [Precision::F32, Precision::F64] {
        let plan = prepare_output_gain_ramp(p, 0.0, 1.0, NonZeroU32::new(4).unwrap()).unwrap();
        for (k, want) in [0.0, 0.25, 0.5, 0.75, 1.0].into_iter().enumerate() {
            assert_eq!(plan.target_at(k as u32).unwrap(), want);
        }
    }
}

macro_rules! continuity {
    ($name:ident,$t:ty,$process:ident,$check:ident,$hold:ident,$static:ident,$bits:ident) => {
        #[test]
        fn $name() {
            let bands = [band()];
            let old = compile::<$t>(&bands, -12.0, false);
            let new = compile::<$t>(&bands, -3.0, false);
            let ramp =
                prepare_gain_ramp(&old, &old.gain_target(), &new.gain_target(), nz(777)).unwrap();
            assert_eq!(ramp.target_at(0).unwrap(), old.gain_target());
            assert_eq!(ramp.target_at(777).unwrap(), new.gain_target());
            let input: Vec<$t> = (0..1554)
                .map(|i| (((i * 73 % 509) as f64 - 254.0) / 700.0) as $t)
                .collect();
            let mut a = DspState::new(&old);
            let mut b = DspState::new(&old);
            let warm = [0.05 as $t; 128];
            let mut temp = [0.0 as $t; 128];
            a.$static(&old, &warm, &mut temp).unwrap();
            b.$static(&old, &warm, &mut temp).unwrap();
            let mut whole = vec![0.0 as $t; 1554];
            let mut split = whole.clone();
            let checked = a.$check(&old, &ramp, 0, &input).unwrap();
            let actual = a.$process(&old, &ramp, 0, &input, &mut whole).unwrap();
            assert_eq!(checked.final_output, actual.final_output);
            b.$process(&old, &ramp, 0, &input[..514], &mut split[..514])
                .unwrap();
            b.$process(&new, &ramp, 257, &input[514..], &mut split[514..])
                .unwrap();
            assert_eq!(
                whole.iter().map(|v| v.$bits()).collect::<Vec<_>>(),
                split.iter().map(|v| v.$bits()).collect::<Vec<_>>()
            );
            a.$hold(&new, &new.gain_target(), &warm, &mut temp).unwrap();
            let mut other = [0.0 as $t; 128];
            b.$static(&new, &warm, &mut other).unwrap();
            assert_eq!(temp.map(<$t>::$bits), other.map(<$t>::$bits));
            assert!(whole.iter().all(|x| x.abs() as f64 <= actual.final_output));
            // Resuming from an exact current scalar carries no counter/history.
            let mid = ramp.target_at(200).unwrap();
            assert!(prepare_gain_ramp(&new, &mid, &old.gain_target(), nz(40)).is_ok());
        }
    };
}
continuity!(
    stateful_gain_ramp_split_f32,
    f32,
    process_gain_ramp_f32,
    check_gain_ramp_f32,
    process_gain_target_f32,
    process_f32,
    to_bits
);
continuity!(
    stateful_gain_ramp_split_f64,
    f64,
    process_gain_ramp_f64,
    check_gain_ramp_f64,
    process_gain_target_f64,
    process_f64,
    to_bits
);

#[test]
fn guard_uses_each_branch_request_max_headroom_peak_and_explicit_flag() {
    let old = compile::<f64>(&[band()], -12.0, true);
    let mut req = request::<f64>(&[], 3.0, true, Conventional::Stereo);
    req.gain.peak = PeakInput::Matching(0.5);
    let new = DspCompiler::new(DspCompiler::CACHE_BYTES)
        .unwrap()
        .compile(req, || false)
        .unwrap();
    assert_eq!(old.gain().reduction_db, 0.0);
    assert!(old.suppression_enabled());
    let guard = transition_guard_targets(&old, &new).unwrap();
    assert_eq!(guard.headroom_db(), 6.0);
    assert_eq!(guard.peak_db(), 0.0);
    assert!((guard.old.amplitude_db() + 12.0).abs() < 1e-12);
    assert!((guard.new.amplitude_db() + 6.0).abs() < 1e-12);
    let off = compile::<f64>(&[], 3.0, false);
    let g = transition_guard_targets(&old, &off).unwrap();
    assert_eq!(g.new, off.gain_target());
    assert!(prepare_gain_ramp(&old, &old.gain_target(), &guard.old, nz(960)).is_ok());
    assert!(prepare_gain_ramp(&new, &guard.new, &new.gain_target(), nz(960)).is_ok());
}

#[test]
fn gain_only_compatibility_cancellation_and_cache_reuse() {
    let mut c = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
    let bands = [band()];
    let a = c
        .compile(
            request::<f64>(&bands, 0.0, false, Conventional::Stereo),
            || false,
        )
        .unwrap();
    let mut r = request::<f64>(&bands, -10.0, true, Conventional::Stereo);
    r.basis.source = 999;
    let b = c.compile(r, || false).unwrap();
    assert!(std::sync::Arc::ptr_eq(
        a.sections[0].as_ref().unwrap(),
        b.sections[0].as_ref().unwrap()
    ));
    for stop in 1..=3 {
        let mut polls = 0;
        assert_eq!(
            prepare_gain_ramp_cancellable(
                &a,
                &a.gain_target(),
                &b.gain_target(),
                nz(u32::MAX),
                || {
                    polls += 1;
                    polls == stop
                }
            )
            .unwrap_err(),
            DspError::Canceled
        );
        assert_eq!(polls, stop);
    }
    let mut polls = 0;
    prepare_gain_ramp_cancellable(&a, &a.gain_target(), &b.gain_target(), nz(u32::MAX), || {
        polls += 1;
        false
    })
    .unwrap();
    assert_eq!(polls, 3);
    let different = compile::<f64>(
        &[BandSpec {
            gain_db: 7.0,
            ..band()
        }],
        0.0,
        false,
    );
    assert_eq!(
        prepare_gain_ramp(&a, &a.gain_target(), &different.gain_target(), nz(1)).unwrap_err(),
        DspError::IncompatibleState
    );
    let mut altered = b.gain_target();
    altered.key.scales[1].exponent = 1;
    assert_eq!(
        prepare_gain_ramp(&a, &a.gain_target(), &altered, nz(1)).unwrap_err(),
        DspError::IncompatibleState
    );
    const {
        assert!(GainRampPlan::BYTES < 8192);
    }
    const {
        // The channel ceiling is now 18. Charge the actual wider history
        // and bounded ancillary objects rather than retaining the old 8-plane claim.
        assert!(GainRampPlan::SCRATCH_BYTES < DspState::STATE_BYTES + 4096);
    }
    println!(
        "P2_BYTES target={} guard={} ramp={} ramp_logical_scratch={} mix={} mix_scratch={} output={} output_scratch={} bounds={} state={} descriptor={}",
        GainTarget::BYTES,
        GuardTargets::BYTES,
        GainRampPlan::BYTES,
        GainRampPlan::SCRATCH_BYTES,
        MixPlan::BYTES,
        MixPlan::SCRATCH_BYTES,
        OutputGainRampPlan::BYTES,
        OutputGainRampPlan::SCRATCH_BYTES,
        MixBounds::BYTES,
        DspState::STATE_BYTES,
        std::mem::size_of::<CompiledDsp>()
    );
}

#[test]
fn changing_post_placement_and_compensated_raw_have_full_window_bounds() {
    for p in [Precision::F32, Precision::F64] {
        let bands = [BandSpec {
            gain_db: 24.0,
            ..band()
        }];
        let (from, to) = if p == Precision::F32 {
            (
                compile::<f32>(&bands, -1000.0, false),
                compile::<f32>(&bands, -6.0, false),
            )
        } else {
            (
                compile::<f64>(&bands, -7000.0, false),
                compile::<f64>(&bands, -6.0, false),
            )
        };
        let ramp =
            prepare_gain_ramp(&from, &from.gain_target(), &to.gain_target(), nz(64)).unwrap();
        assert_ne!(ramp.from.post, ramp.to.post);
        let middle = ramp.target_at(32).unwrap();
        assert!(
            (middle.global_scale().mantissa * 2.0_f64.powi(middle.global_scale().exponent)
                - 0.5 * 10.0_f64.powf(-6.0 / 20.0))
            .abs()
                < 1e-7
        );
        let product = middle.input_scale().mantissa
            * middle.post_scale().mantissa
            * 2.0_f64.powi(middle.input_scale().exponent + middle.post_scale().exponent);
        assert!((product - 0.5 * 10.0_f64.powf(-6.0 / 20.0)).abs() < 1e-7);
        if p == Precision::F32 {
            let mut s = DspState::new(&from);
            s.process_gain_ramp_f32(&from, &ramp, 0, &[0.01; 128], &mut [0.0; 128])
                .unwrap();
            let a = compile::<f32>(&[band()], -410.0, false);
            let b = compile::<f32>(&[band()], -390.0, false);
            let r = prepare_gain_ramp(&a, &a.gain_target(), &b.gain_target(), nz(64)).unwrap();
            DspState::new(&a)
                .process_gain_ramp_f32(&a, &r, 0, &[1e20; 128], &mut [0.0; 128])
                .unwrap();
        } else {
            let mut s = DspState::new(&from);
            s.process_gain_ramp_f64(&from, &ramp, 0, &[0.01; 128], &mut [0.0; 128])
                .unwrap();
            let a = compile::<f64>(&[band()], -5010.0, false);
            let b = compile::<f64>(&[band()], -4990.0, false);
            let r = prepare_gain_ramp(&a, &a.gain_target(), &b.gain_target(), nz(64)).unwrap();
            DspState::new(&a)
                .process_gain_ramp_f64(&a, &r, 0, &[1e250; 128], &mut [0.0; 128])
                .unwrap();
        }
    }
}

#[test]
fn whole_window_failure_zeros_scratch_preserves_history_and_faults() {
    let d = compile::<f64>(&[band()], 0.0, false);
    let target = d.gain_target();
    let ramp = prepare_gain_ramp(&d, &target, &target, nz(600)).unwrap();
    let mut s = DspState::new(&d);
    let mut input = [0.01; 1200];
    let mut output = [9.0; 1200];
    input[1199] = 1e30;
    assert!(s.check_gain_ramp_f64(&d, &ramp, 0, &input).is_err());
    assert!(s.fault().is_none());
    assert!(
        s.process_gain_ramp_f64(&d, &ramp, 0, &input, &mut output)
            .is_err()
    );
    assert!(output.iter().all(|x| x.to_bits() == 0));
    assert!(s.fault().is_some());
    if let Histories::F64(h) = s.histories {
        assert!(
            h.iter()
                .all(|s| s.x1 == 0.0 && s.x2 == 0.0 && s.y1 == 0.0 && s.y2 == 0.0)
        );
    }
    let mut s = DspState::new(&d);
    if let Histories::F64(h) = &mut s.histories {
        h[0].y1 = f64::NAN;
    }
    assert_eq!(
        s.check_gain_target_f64(&d, &target, &[0.0; 2]).unwrap_err(),
        DspError::NonFiniteState
    );
    assert_eq!(
        DspState::new(&d)
            .check_gain_ramp_f64(&d, &ramp, u32::MAX, &[0.0; 2])
            .unwrap_err(),
        DspError::Extent
    );
}

#[test]
fn mix_and_output_two_widths_endpoints_split_mute_and_refusals() {
    for p in [Precision::F32, Precision::F64] {
        let plan = prepare_mix(p, nz(7)).unwrap();
        let master = prepare_output_gain_ramp(p, 1.0, 0.0, nz(7)).unwrap();
        if p == Precision::F32 {
            let old = [0.25; 14];
            let new = [-0.5; 14];
            let mut all = [0.0; 14];
            let mut split = all;
            let bounds = mix_f32(&plan, 0, 2, &old, &new, &mut all).unwrap();
            mix_f32(&plan, 0, 2, &old[..6], &new[..6], &mut split[..6]).unwrap();
            mix_f32(&plan, 3, 2, &old[6..], &new[6..], &mut split[6..]).unwrap();
            assert_eq!(all, split);
            assert_eq!(all[13], -0.5);
            assert!(all.iter().all(|v| v.abs() as f64 <= bounds.sum));
            apply_output_gain_ramp_f32(&master, 0, 2, &mut all).unwrap();
            assert_eq!(all[13].to_bits(), 0);
            let mut o = [7.0; 2];
            assert_eq!(
                mix_f32(&plan, 6, 2, &[f32::NAN; 2], &[1.0; 2], &mut o).unwrap_err(),
                DspError::NonFiniteInput
            );
            assert_eq!(o, [0.0; 2]);
            mix_f32(
                &prepare_mix(p, nz(2)).unwrap(),
                0,
                2,
                &[f32::from_bits(1); 2],
                &[0.0; 2],
                &mut o,
            )
            .unwrap();
            assert_eq!(o.map(f32::to_bits), [0; 2]);
        } else {
            let old = [0.25; 14];
            let new = [-0.5; 14];
            let mut all = [0.0; 14];
            let mut split = all;
            let bounds = mix_f64(&plan, 0, 2, &old, &new, &mut all).unwrap();
            mix_f64(&plan, 0, 2, &old[..6], &new[..6], &mut split[..6]).unwrap();
            mix_f64(&plan, 3, 2, &old[6..], &new[6..], &mut split[6..]).unwrap();
            assert_eq!(all, split);
            assert_eq!(all[13], -0.5);
            assert!(all.iter().all(|v| v.abs() <= bounds.sum));
            apply_output_gain_ramp_f64(&master, 0, 2, &mut all).unwrap();
            assert_eq!(all[13].to_bits(), 0);
            let mut o = [f64::MAX; 2];
            let huge = prepare_output_gain_ramp(p, 2.0, 2.0, nz(1)).unwrap();
            assert_eq!(
                apply_output_gain_ramp_f64(&huge, 0, 2, &mut o).unwrap_err(),
                DspError::ScalarOverflow
            );
            assert_eq!(o, [0.0; 2]);
            mix_f64(
                &prepare_mix(p, nz(2)).unwrap(),
                0,
                2,
                &[f64::from_bits(1); 2],
                &[0.0; 2],
                &mut o,
            )
            .unwrap();
            assert_eq!(o.map(f64::to_bits), [0; 2]);
        }
        assert_eq!(
            prepare_output_gain_ramp(p, f64::NAN, 0.0, nz(1)).unwrap_err(),
            DspError::Parameter
        );
    }
    assert_eq!(
        prepare_output_gain_ramp(Precision::F32, f64::MAX, 0.0, nz(1)).unwrap_err(),
        DspError::ScalarOverflow
    );
    assert_eq!(
        prepare_output_gain_ramp(Precision::F32, f64::from_bits(1), 0.0, nz(1))
            .unwrap()
            .target_at(0)
            .unwrap(),
        0.0
    );
}
