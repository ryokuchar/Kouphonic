use super::*;
macro_rules! extent_controls {
    ($name:ident,$t:ty,$variant:ident,$check:ident,$process:ident,$check_hold:ident,$hold:ident,$static:ident,$mix:ident,$apply:ident) => {
        #[test]
        fn $name() {
            assert_eq!(GainRampPlan::MAX_CALL_FRAMES, MixPlan::MAX_CALL_FRAMES);
            assert_eq!(OutputGainRampPlan::MAX_CALL_FRAMES, 4096);
            for channels in [1, 8] {
                for fill in [0.0 as $t, 0.01 as $t] {
                    let layout = if channels == 1 {
                        Conventional::Mono
                    } else {
                        Conventional::SevenOne
                    }
                    .layout();
                    let bands = [band()];
                    let bank = DspCompiler::new(DspCompiler::CACHE_BYTES)
                        .unwrap()
                        .compile(request::<$t>(&bands, -3.0, false, layout, layout), || false)
                        .unwrap();
                    let target = bank.gain_target();
                    let ramp = prepare_gain_ramp(&bank, &target, &target, nz(u32::MAX)).unwrap();
                    let input = vec![fill; 4097 * channels];
                    let mut out = vec![9.0 as $t; input.len()];
                    let warm = vec![0.01 as $t; 17 * channels];
                    let mut warm_out = warm.clone();
                    let mut s = DspState::new(&bank);
                    s.$static(&bank, &warm, &mut warm_out).unwrap();
                    // Large total and offset remain legal when each call is bounded.
                    s.$check(&bank, &ramp, u32::MAX - 4096, &input[..4096 * channels])
                        .unwrap();
                    s.$process(
                        &bank,
                        &ramp,
                        u32::MAX - 4096,
                        &input[..4096 * channels],
                        &mut out[..4096 * channels],
                    )
                    .unwrap();
                    s.$hold(
                        &bank,
                        &target,
                        &input[..4096 * channels],
                        &mut out[..4096 * channels],
                    )
                    .unwrap();
                    let snapshot = |s: &DspState| match &s.histories {
                        Histories::$variant(h) => {
                            h.map(|s| [bits(s.x1), bits(s.x2), bits(s.y1), bits(s.y2)])
                        }
                        _ => unreachable!(),
                    };
                    let before = snapshot(&s);
                    assert_eq!(
                        s.$check(&bank, &ramp, 0, &input).unwrap_err(),
                        DspError::Extent
                    );
                    assert_eq!(
                        s.$check_hold(&bank, &target, &input).unwrap_err(),
                        DspError::Extent
                    );
                    assert!(s.fault().is_none());
                    assert_eq!(snapshot(&s), before);
                    assert_eq!(
                        s.$process(&bank, &ramp, 0, &input, &mut out).unwrap_err(),
                        DspError::Extent
                    );
                    assert!(out.iter().all(|v| bits(*v) == 0));
                    assert_eq!(snapshot(&s), before);
                    assert_eq!(s.fault(), Some(DspError::Extent));
                    let mut h = DspState::new(&bank);
                    h.$static(&bank, &warm, &mut warm_out).unwrap();
                    let before = snapshot(&h);
                    assert_eq!(
                        h.$hold(&bank, &target, &input, &mut out).unwrap_err(),
                        DspError::Extent
                    );
                    assert_eq!(snapshot(&h), before);
                    assert_eq!(h.fault(), Some(DspError::Extent));
                    assert!(out.iter().all(|v| bits(*v) == 0));
                    let mix = prepare_mix(<$t as Sample>::PRECISION, nz(u32::MAX)).unwrap();
                    $mix(
                        &mix,
                        u32::MAX - 4096,
                        channels,
                        &input[..4096 * channels],
                        &input[..4096 * channels],
                        &mut out[..4096 * channels],
                    )
                    .unwrap();
                    out.fill(9.0 as $t);
                    assert_eq!(
                        $mix(&mix, 0, channels, &input, &input, &mut out).unwrap_err(),
                        DspError::Extent
                    );
                    assert!(out.iter().all(|v| bits(*v) == 0));
                    assert_eq!(mix.total_frames(), nz(u32::MAX));
                    let output_plan = prepare_output_gain_ramp(
                        <$t as Sample>::PRECISION,
                        0.5,
                        0.25,
                        nz(u32::MAX),
                    )
                    .unwrap();
                    out[..4096 * channels].copy_from_slice(&input[..4096 * channels]);
                    $apply(
                        &output_plan,
                        u32::MAX - 4096,
                        channels,
                        &mut out[..4096 * channels],
                    )
                    .unwrap();
                    out.copy_from_slice(&input);
                    assert_eq!(
                        $apply(&output_plan, 0, channels, &mut out).unwrap_err(),
                        DspError::Extent
                    );
                    assert!(out.iter().all(|v| bits(*v) == 0));
                    assert_eq!(output_plan.target_at(0).unwrap(), 0.5);
                    assert_eq!(output_plan.target_at(u32::MAX).unwrap(), 0.25);
                    assert_eq!(
                        $mix(
                            &mix,
                            u32::MAX,
                            channels,
                            &input[..channels],
                            &input[..channels],
                            &mut out[..channels]
                        )
                        .unwrap_err(),
                        DspError::Extent
                    );
                    assert_eq!(
                        $apply(&output_plan, u32::MAX, channels, &mut out[..channels]).unwrap_err(),
                        DspError::Extent
                    );
                    let mut short = request::<$t>(&bands, -3.0, false, layout, layout);
                    short.horizon = 16;
                    let short = DspCompiler::new(DspCompiler::CACHE_BYTES)
                        .unwrap()
                        .compile(short, || false)
                        .unwrap();
                    let mut s = DspState::new(&short);
                    s.$hold(
                        &short,
                        &short.gain_target(),
                        &input[..16 * channels],
                        &mut out[..16 * channels],
                    )
                    .unwrap();
                    assert_eq!(
                        s.$check_hold(&short, &short.gain_target(), &input[..17 * channels])
                            .unwrap_err(),
                        DspError::Extent
                    );
                }
            }
        }
    };
}
extent_controls!(
    extent_budget_f32,
    f32,
    F32,
    check_gain_ramp_f32,
    process_gain_ramp_f32,
    check_gain_target_f32,
    process_gain_target_f32,
    process_f32,
    mix_f32,
    apply_output_gain_ramp_f32
);
extent_controls!(
    extent_budget_f64,
    f64,
    F64,
    check_gain_ramp_f64,
    process_gain_ramp_f64,
    check_gain_target_f64,
    process_gain_target_f64,
    process_f64,
    mix_f64,
    apply_output_gain_ramp_f64
);
