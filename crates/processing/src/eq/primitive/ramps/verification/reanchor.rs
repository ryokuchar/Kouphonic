use super::*;
macro_rules! current_gain {
    ($name:ident,$t:ty,$static:ident,$check:ident,$process:ident) => {
        #[test]
        fn $name() {
            let mut c = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
            let bands = [band()];
            let layout = Conventional::Stereo.layout();
            let a = c
                .compile(request::<$t>(&bands, -3.0, true, layout, layout), || false)
                .unwrap();
            let guard = c
                .compile(request::<$t>(&bands, -12.0, true, layout, layout), || false)
                .unwrap();
            let mut b_request = request::<$t>(&bands, -6.0, true, layout, layout);
            b_request.basis.source = 42;
            let b = c.compile(b_request, || false).unwrap();
            let builds = c.stats().builds;
            let down =
                prepare_gain_ramp(&a, &a.gain_target(), &guard.gain_target(), nz(17)).unwrap();
            let template =
                prepare_gain_ramp(&b, &b.gain_target(), &b.gain_target(), nz(23)).unwrap();
            let mut left = DspState::new(&a);
            let mut right = DspState::new(&a);
            let mut scratch = [0.0 as $t; 128];
            left.$static(&a, &[0.01 as $t; 128], &mut scratch).unwrap();
            right.$static(&a, &[0.01 as $t; 128], &mut scratch).unwrap();
            left.$process(&a, &down, 0, &[0.02 as $t; 14], &mut scratch[..14])
                .unwrap();
            right
                .$process(&a, &down, 0, &[0.02 as $t; 14], &mut scratch[..14])
                .unwrap();
            let actual = down.target_at(7).unwrap();
            let reanchored = template.reanchor_from(&actual).unwrap();
            let reference = prepare_gain_ramp(&b, &actual, &b.gain_target(), nz(23)).unwrap();
            assert_eq!(reanchored.target_at(0).unwrap(), actual);
            assert_eq!(
                reanchored.target_at(23).unwrap(),
                template.target_at(23).unwrap()
            );
            assert_eq!(template.target_at(0).unwrap(), b.gain_target());
            assert_eq!(reanchored.total_frames(), nz(23));
            for k in 0..=23 {
                assert_eq!(
                    reanchored.target_at(k).unwrap(),
                    reference.target_at(k).unwrap()
                );
            }
            let input: Vec<$t> = (0..46)
                .map(|i| (((i * 37 % 61) as f64 - 30.0) / 4000.0) as $t)
                .collect();
            let mut output = [0.0 as $t; 46];
            let mut expected = output;
            let bound = left.$check(&b, &reanchored, 0, &input).unwrap();
            left.$process(&b, &reanchored, 0, &input, &mut output)
                .unwrap();
            right
                .$process(&b, &reference, 0, &input[..22], &mut expected[..22])
                .unwrap();
            right
                .$process(&b, &reference, 11, &input[22..], &mut expected[22..])
                .unwrap();
            assert_eq!(output.map(bits), expected.map(bits));
            assert!(output.iter().all(|x| x.abs() as f64 <= bound.final_output));
            assert_eq!(c.stats().builds, builds);
            let other = c
                .compile(
                    request::<$t>(
                        &[BandSpec {
                            gain_db: 4.0,
                            ..band()
                        }],
                        -3.0,
                        true,
                        layout,
                        layout,
                    ),
                    || false,
                )
                .unwrap();
            assert_eq!(
                template.reanchor_from(&other.gain_target()).unwrap_err(),
                DspError::IncompatibleState
            );
            let mut wrong = actual.clone();
            wrong.interior += 1;
            assert_eq!(
                template.reanchor_from(&wrong).unwrap_err(),
                DspError::IncompatibleState
            );
            for field in 0..3 {
                let mut bad = actual.clone();
                match field {
                    0 => bad.placement.input.mantissa = f64::NAN,
                    1 => bad.placement.post.mantissa = f64::INFINITY,
                    _ => bad.placement.global.mantissa = 0.0,
                };
                assert_eq!(
                    template.reanchor_from(&bad).unwrap_err(),
                    DspError::Parameter
                );
            }
            // Reanchoring is not an admission shortcut or a source-peak claim.
            assert_eq!(
                left.$check(&b, &reanchored, 0, &[<$t>::NAN; 2])
                    .unwrap_err(),
                DspError::NonFiniteInput
            );
            assert!(left.$check(&b, &reanchored, 0, &[<$t>::MAX; 2]).is_err());
            assert!(left.fault().is_none());
        }
    };
}
current_gain!(
    current_gain_reanchor_f32,
    f32,
    process_f32,
    check_gain_ramp_f32,
    process_gain_ramp_f32
);
current_gain!(
    current_gain_reanchor_f64,
    f64,
    process_f64,
    check_gain_ramp_f64,
    process_gain_ramp_f64
);

macro_rules! current_output {
    ($name:ident,$t:ty,$apply:ident) => {
        #[test]
        fn $name() {
            let p = <$t as Sample>::PRECISION;
            let interrupted = prepare_output_gain_ramp(p, 1.0, 0.0, nz(17)).unwrap();
            let actual = interrupted.target_at(7).unwrap();
            let template = prepare_output_gain_ramp(p, 0.25, 0.0, nz(23)).unwrap();
            let plan = template.reanchor_from(actual).unwrap();
            let reference = prepare_output_gain_ramp(p, actual, 0.0, nz(23)).unwrap();
            assert_eq!(plan.target_at(0).unwrap().to_bits(), actual.to_bits());
            assert_eq!(plan.total_frames(), nz(23));
            assert_eq!(template.target_at(0).unwrap(), 0.25);
            for k in 0..=23 {
                assert_eq!(
                    plan.target_at(k).unwrap().to_bits(),
                    reference.target_at(k).unwrap().to_bits()
                );
            }
            let mut a = [0.5 as $t; 46];
            let mut b = a;
            $apply(&plan, 0, 2, &mut a).unwrap();
            $apply(&reference, 0, 2, &mut b[..22]).unwrap();
            $apply(&reference, 11, 2, &mut b[22..]).unwrap();
            assert_eq!(a.map(bits), b.map(bits));
            assert_eq!(bits(a[45]), 0);
            assert_eq!(
                plan.reanchor_from(0.0)
                    .unwrap()
                    .target_at(0)
                    .unwrap()
                    .to_bits(),
                0
            );
            let tiny = value::<$t>(1).to_f64();
            assert_eq!(
                plan.reanchor_from(tiny)
                    .unwrap()
                    .target_at(0)
                    .unwrap()
                    .to_bits(),
                tiny.to_bits()
            );
            let tiny_plan = plan.reanchor_from(tiny).unwrap();
            let mut tiny_input = [0.5 as $t; 2];
            $apply(&tiny_plan, 0, 2, &mut tiny_input).unwrap();
            assert_eq!(tiny_input.map(bits), [0, 0]);
            let huge = plan.reanchor_from(<$t>::MAX as f64).unwrap();
            let mut input = [<$t>::MAX; 2];
            assert_eq!(
                $apply(&huge, 0, 2, &mut input).unwrap_err(),
                DspError::ScalarOverflow
            );
            assert_eq!(input.map(bits), [0, 0]);
            let mut input = [<$t>::NAN; 2];
            assert_eq!(
                $apply(&plan.reanchor_from(0.0).unwrap(), 0, 2, &mut input).unwrap_err(),
                DspError::NonFiniteInput
            );
            assert_eq!(input.map(bits), [0, 0]);
        }
    };
}
current_output!(current_output_reanchor_f32, f32, apply_output_gain_ramp_f32);
current_output!(current_output_reanchor_f64, f64, apply_output_gain_ramp_f64);

#[test]
fn output_reanchor_endpoint_policy_and_precision() {
    let layout = Conventional::Stereo.layout();
    let mut c = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
    let a = c
        .compile(request::<f32>(&[], 0.0, false, layout, layout), || false)
        .unwrap();
    let b = c
        .compile(request::<f64>(&[], 0.0, false, layout, layout), || false)
        .unwrap();
    let plan = prepare_gain_ramp(&a, &a.gain_target(), &a.gain_target(), nz(1)).unwrap();
    assert_eq!(
        plan.reanchor_from(&b.gain_target()).unwrap_err(),
        DspError::IncompatibleState
    );
    for p in [Precision::F32, Precision::F64] {
        let plan = prepare_output_gain_ramp(p, 0.0, 1.0, nz(u32::MAX)).unwrap();
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.1] {
            assert_eq!(
                plan.reanchor_from(invalid).unwrap_err(),
                DspError::Parameter
            );
        }
        assert_eq!(
            plan.reanchor_from(-0.0)
                .unwrap()
                .target_at(0)
                .unwrap()
                .to_bits(),
            0
        );
        assert_eq!(plan.total_frames(), nz(u32::MAX));
        assert_eq!(plan.target_at(u32::MAX).unwrap(), 1.0);
        if p == Precision::F32 {
            assert_eq!(
                plan.reanchor_from(f64::from_bits(1))
                    .unwrap()
                    .target_at(0)
                    .unwrap(),
                0.0
            );
            assert_eq!(
                plan.reanchor_from(f64::MAX).unwrap_err(),
                DspError::ScalarOverflow
            );
            assert_eq!(
                plan.reanchor_from(1.0 + 2.0_f64.powi(-40))
                    .unwrap()
                    .target_at(0)
                    .unwrap(),
                1.0
            );
        } else {
            let x = 1.0 + f64::EPSILON;
            assert_eq!(
                plan.reanchor_from(x)
                    .unwrap()
                    .target_at(0)
                    .unwrap()
                    .to_bits(),
                x.to_bits()
            );
        }
    }
}
