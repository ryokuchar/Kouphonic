use super::*;
use eq::scalar::*;
use eq::*;
use std::num::NonZeroU32;

fn basis() -> InputBasis {
    InputBasis {
        source: 1,
        header_policy: 2,
        matrix: 3,
        src: 4,
    }
}
fn matrix(
    precision: pcm::Precision,
    source: pcm::Layout,
    target: pcm::Layout,
    rate: u32,
) -> MatrixBasis {
    match precision {
        pcm::Precision::F32 => MatrixBasis::from_matrix(
            &pcm::Matrix::<f32>::new(source, target, pcm::IncludeLfe::Off).unwrap(),
            rate,
            rate,
        )
        .unwrap(),
        pcm::Precision::F64 => MatrixBasis::from_matrix(
            &pcm::Matrix::<f64>::new(source, target, pcm::IncludeLfe::Off).unwrap(),
            rate,
            rate,
        )
        .unwrap(),
    }
}
fn config(native: pcm::NativeSample, rate: u32, layout: pcm::Layout) -> ConversionConfig {
    ConversionConfig {
        source: pcm::StreamSpec {
            rate,
            layout,
            native,
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: None,
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Unavailable,
            timebase: pcm::Rational::new(1, rate as u64).unwrap(),
            revision: 1,
        },
        identity: pcm::Identity {
            spec_revision: 1,
            output_epoch: 1,
            segment: 1,
            ..Default::default()
        },
        output_rate: rate,
        output_layout: layout,
        encoding: pcm::Encoding::Float32,
        precision: pcm::PrecisionPolicy::Adaptive,
        explicit_f64_stage: false,
        include_lfe: pcm::IncludeLfe::Off,
        lossless_integer_decoder: false,
        ordinary_eq: false,
        phase: FramePhase::ZERO,
        slot_frames: 40,
        native_period_frames: 3,
    }
}

#[test]
fn p_generalization_scalar_matches_flat_eq_native_and_inserted_channels() {
    let stereo = pcm::Conventional::Stereo.layout();
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        for rate in [8000, 44100, 48000, 192000, 384000] {
            for target in [
                pcm::Conventional::Mono.layout(),
                stereo,
                pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap(),
            ] {
                let source = if target.channels() > 2 {
                    stereo
                } else {
                    target
                };
                let matrix = matrix(precision, source, target, rate);
                for requested_db in [-18.0, 0.0, 18.0] {
                    for suppress in [false, true] {
                        let gain = GainInput {
                            requested_db,
                            peak: PeakInput::Matching(0.75),
                        };
                        let scalar = ScalarPlan::new(ScalarRequest {
                            gain,
                            suppress_boosts: suppress,
                            rate,
                            precision,
                            matrix,
                            basis: basis(),
                        })
                        .unwrap();
                        let bank = DspCompiler::new(DspCompiler::CACHE_BYTES)
                            .unwrap()
                            .compile(
                                CompileRequest {
                                    profile: ProfileDspSpec {
                                        enabled: false,
                                        bands: &[],
                                        suppress_boosts: suppress,
                                    },
                                    gain,
                                    rate,
                                    precision,
                                    matrix,
                                    basis: basis(),
                                    horizon: 256,
                                },
                                || false,
                            )
                            .unwrap();
                        assert_eq!(scalar.gain(), bank.gain());
                        assert_eq!(
                            scalar.work(17).unwrap().active_samples,
                            17 * matrix.active_channels().count_ones() as usize
                        );
                        let mut state = DspState::new(&bank);
                        macro_rules! check {
                            ($ty:ty,$process:ident) => {{
                                let input: Vec<$ty> = (0..17 * target.channels())
                                    .map(|i| {
                                        if i % 7 == 0 {
                                            -0.0
                                        } else {
                                            (i as f64 * 0.017 - 0.2) as $ty
                                        }
                                    })
                                    .collect();
                                let mut actual = vec![0.0; input.len()];
                                let mut expected = actual.clone();
                                scalar.$process(&input, &mut actual).unwrap();
                                state.$process(&bank, &input, &mut expected).unwrap();
                                assert_eq!(
                                    actual.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                                    expected.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
                                );
                            }};
                        }
                        match precision {
                            pcm::Precision::F32 => check!(f32, process_f32),
                            pcm::Precision::F64 => check!(f64, process_f64),
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn p_generalization_scalar_ramp_split_exact_scale_and_failure_controls() {
    let layout = pcm::Conventional::Mono.layout();
    let make = |db| {
        ScalarPlan::new(ScalarRequest {
            gain: GainInput {
                requested_db: db,
                peak: PeakInput::Unknown,
            },
            suppress_boosts: false,
            rate: 8000,
            precision: pcm::Precision::F32,
            matrix: matrix(pcm::Precision::F32, layout, layout, 8000),
            basis: basis(),
        })
        .unwrap()
    };
    let start = make(-12.0);
    let end = make(12.0);
    let ramp = ScalarRampPlan::new(end, start.target(), NonZeroU32::new(97).unwrap()).unwrap();
    let input: Vec<f32> = (0..97).map(|i| i as f32 / 113.0 - 0.3).collect();
    let mut whole = vec![0.0; 97];
    let mut split = whole.clone();
    ramp.process_f32(0, &input, &mut whole).unwrap();
    ramp.process_f32(0, &input[..31], &mut split[..31]).unwrap();
    ramp.process_f32(31, &input[31..], &mut split[31..])
        .unwrap();
    assert_eq!(
        whole.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
        split.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
    );
    assert_eq!(ramp.target_at(97).unwrap(), end.target());
    let tiny = make(-160.0 * 20.0 * std::f64::consts::LOG10_2);
    let mut output = [0.0f32];
    tiny.process_f32(&[2.0f32.powi(100)], &mut output).unwrap();
    assert_eq!(output[0].to_bits(), 2.0f32.powi(-60).to_bits());
    assert_eq!(
        end.process_f32(&[f32::NAN], &mut output),
        Err(DspError::NonFiniteInput)
    );
    assert_eq!(output, [0.0]);
    assert_eq!(
        end.process_f32(&[f32::MAX], &mut output),
        Err(DspError::ScalarOverflow)
    );
    assert_eq!(output, [0.0]);
    assert_eq!(end.work(257), Err(DspError::Extent));
}

#[test]
fn p_generalization_constructed_facts_cover_precision_rates_roles_and_allocations() {
    let all = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
    for bits in [4, 12, 20, 24, 25, 32] {
        for policy in [
            pcm::PrecisionPolicy::Adaptive,
            pcm::PrecisionPolicy::ForceF64,
        ] {
            for rate in [8000, 44100, 48000, 192000, 384000] {
                let native = pcm::NativeSample::Integer(
                    pcm::IntegerSpec::new(32, bits, true, pcm::Alignment::Right).unwrap(),
                );
                let mut c = config(native, rate, all);
                c.precision = policy;
                let pipeline = Pipeline::new(Plan::for_processing(c).unwrap()).unwrap();
                let facts = pipeline.conversion_facts().unwrap();
                assert_eq!(facts.config().source.native, native);
                assert_eq!(facts.selected_precision(), policy.select(native, false));
                assert_eq!(facts.active_channels(), pcm::KNOWN_SPEAKER_MASK);
                assert_eq!(facts.eq_channels(), pcm::KNOWN_SPEAKER_MASK & !(1 << 3));
                let pool = BlockPool::new(pipeline.publication_pool_plan().unwrap()).unwrap();
                let publication = pipeline.publication_facts(&pool).unwrap();
                assert_eq!(publication.frames(), 40);
                assert_eq!(
                    publication.payload_bytes(),
                    8 * 40 * 18 * facts.representation().bytes()
                );
                assert!(publication.reservation_bytes() >= publication.payload_bytes());
            }
        }
    }
    let mut c = config(pcm::NativeSample::F64, 44100, all);
    c.output_rate = 48000;
    c.phase = FramePhase::new(13, 147).unwrap();
    let pipeline = Pipeline::new(Plan::for_processing(c).unwrap()).unwrap();
    let facts = pipeline.conversion_facts().unwrap();
    assert_eq!(facts.config().phase, c.phase);
    assert!(facts.resources().src.taps > 0);
}

#[test]
fn p_generalization_worker_bridge_keeps_published_i32_and_exact_watermark() {
    let layout = pcm::Conventional::Stereo.layout();
    let native = pcm::NativeSample::Integer(
        pcm::IntegerSpec::new(32, 16, true, pcm::Alignment::Left).unwrap(),
    );
    let mut c = config(native, 48000, layout);
    c.lossless_integer_decoder = true;
    c.encoding = pcm::Encoding::Pcm16;
    c.slot_frames = 3;
    let mut pipeline = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    let mut old_pool = BlockPool::new(pipeline.publication_pool_plan().unwrap()).unwrap();
    let input: Vec<i32> = (0..16).map(|i| (i * 321 - 1234) << 16).collect();
    pipeline
        .push(Input {
            samples: SuppliedSamples::I32(pcm::Samples::Interleaved(&input)),
            frames: 8,
            source_start: 0,
            spec: c.source,
            identity: c.identity,
        })
        .unwrap();
    let token = old_pool
        .checkout(pcm::Representation::I32 { valid_bits: 16 })
        .unwrap();
    let old = pipeline.publish(&mut old_pool, &token).unwrap().unwrap();
    assert_eq!(old.output_span.start, 0);
    assert_eq!(old.frames, 3);
    let bridge = pipeline.prepare_float_bridge().unwrap();
    let cut = pipeline.apply_float_bridge(bridge).unwrap();
    assert_eq!(cut.output_ordinal, 3);
    assert_eq!(cut.source_next, 8);
    assert_eq!(cut.phase, c.phase);
    assert_eq!(
        old_pool
            .prepared(&token, c.identity)
            .unwrap()
            .representation(),
        pcm::Representation::I32 { valid_bits: 16 }
    );
    let mut pool = BlockPool::new(pipeline.publication_pool_plan().unwrap()).unwrap();
    let mut values = Vec::new();
    while pipeline.pending_frames() > 0 {
        let token = pool.checkout(pcm::Representation::F32).unwrap();
        let meta = pipeline.publish(&mut pool, &token).unwrap().unwrap();
        assert_eq!(meta.output_span.start, 3 + values.len() as u64 / 2);
        let pcm::PreparedView::F32(view) = pool
            .prepared(&token, c.identity)
            .unwrap()
            .samples()
            .unwrap()
        else {
            panic!()
        };
        let mut part = vec![0.0; meta.frames * 2];
        view.copy_interleaved(&mut part).unwrap();
        values.extend(part);
        pool.recycle(&token).unwrap();
    }
    let expected: Vec<f32> = input[6..]
        .iter()
        .map(|x| *x as f32 / 2147483648.0)
        .collect();
    assert_eq!(values, expected);
    assert!(pipeline.finish_after_verified_eof(c.identity, 8).unwrap());
    assert_eq!(pipeline.completion().unwrap().unwrap().frames, 8);
}

#[test]
fn p_generalization_filter_work_fade_swap_and_narrow_failure_classification() {
    let layout = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
    for rate in [8000, 44101, 384000] {
        let precision = pcm::Precision::F64;
        let matrix = matrix(precision, layout, layout, rate);
        let band = [BandSpec {
            id: 1,
            frequency_hz: 1000.0,
            gain_db: 3.0,
            q: 1.0,
        }];
        let bank = DspCompiler::new(DspCompiler::CACHE_BYTES)
            .unwrap()
            .compile(
                CompileRequest {
                    profile: ProfileDspSpec {
                        enabled: true,
                        bands: &band,
                        suppress_boosts: false,
                    },
                    gain: GainInput {
                        requested_db: 0.0,
                        peak: PeakInput::Unknown,
                    },
                    rate,
                    precision,
                    matrix,
                    basis: basis(),
                    horizon: 256,
                },
                || false,
            )
            .unwrap();
        let work = bank.filter_work(256).unwrap();
        assert_eq!(work.section_evaluations(), 256 * 17);
        assert_eq!(work.ordered_multiplications(), 256 * 17 * 5);
        assert_eq!(work.state_bytes(), DspState::STATE_BYTES);
        let plan = FadeSwapPlan::new(&bank, &bank).unwrap();
        assert_eq!(plan.leg_frames().get(), (rate * 20).div_ceil(1000));
        assert_eq!(
            plan.fade_out().target_at(plan.leg_frames().get()).unwrap(),
            0.0
        );
        assert_eq!(plan.fade_in().target_at(0).unwrap(), 0.0);
        assert_eq!(
            plan.fade_in().target_at(plan.leg_frames().get()).unwrap(),
            1.0
        );
        let mut state = DspState::new(&bank);
        let input = vec![0.001; 18 * 17];
        let mut output = vec![0.0; input.len()];
        state.process_f64(&bank, &input, &mut output).unwrap();
    }
    for error in [
        DspError::CacheBudget,
        DspError::Allocation,
        DspError::NonFiniteInput,
        DspError::NonFiniteState,
        DspError::ScalarOverflow,
        DspError::Canceled,
        DspError::IncompatibleState,
    ] {
        assert_eq!(error.filter_numerical_limit(), None);
    }
    assert_eq!(
        DspError::UnstableRoundedPoles.filter_numerical_limit(),
        Some(FilterNumericalLimit::RoundedPoles)
    );
}

#[test]
fn p_generalization_src_extreme_ratios_drain_counts_and_inserted_planes() {
    let mono = pcm::Conventional::Mono.layout();
    let output = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
    for (source_rate, output_rate) in [
        (8000, 384000),
        (384000, 8000),
        (44100, 48000),
        (12345, 48000),
    ] {
        for policy in [
            pcm::PrecisionPolicy::Adaptive,
            pcm::PrecisionPolicy::ForceF64,
        ] {
            let mut c = config(pcm::NativeSample::F32, source_rate, mono);
            c.output_rate = output_rate;
            c.output_layout = output;
            c.precision = policy;
            c.source.exact_presentation_total = Some(257);
            let mut pipeline = Pipeline::new(Plan::for_processing(c).unwrap()).unwrap();
            let facts = pipeline.conversion_facts().unwrap();
            let mut pool = BlockPool::new(pipeline.publication_pool_plan().unwrap()).unwrap();
            let input: Vec<f32> = (0..257).map(|i| (i as f32 * 0.03).sin() * 0.1).collect();
            pipeline
                .push(Input {
                    samples: SuppliedSamples::F32(pcm::Samples::Interleaved(&input)),
                    frames: 257,
                    source_start: 0,
                    spec: c.source,
                    identity: c.identity,
                })
                .unwrap();
            let mut count = 0usize;
            loop {
                while pipeline.pending_frames() > 0 {
                    let token = pool.checkout(facts.representation()).unwrap();
                    let meta = pipeline.publish(&mut pool, &token).unwrap().unwrap();
                    macro_rules! verify {
                        ($view:expr,$ty:ty) => {{
                            let mut samples = vec![0.0 as $ty; meta.frames * 18];
                            $view.copy_interleaved(&mut samples).unwrap();
                            for row in samples.chunks_exact(18) {
                                assert!(row.iter().all(|x| x.is_finite()));
                                for (ch, x) in row.iter().enumerate() {
                                    if ch != 2 {
                                        assert_eq!(*x, 0.0);
                                    }
                                }
                            }
                        }};
                    }
                    match pool
                        .prepared(&token, c.identity)
                        .unwrap()
                        .samples()
                        .unwrap()
                    {
                        pcm::PreparedView::F32(v) => verify!(v, f32),
                        pcm::PreparedView::F64(v) => verify!(v, f64),
                        _ => panic!(),
                    }
                    count += meta.frames;
                    pool.recycle(&token).unwrap();
                }
                if pipeline.completion().unwrap().is_some() {
                    break;
                }
                pipeline.finish_after_verified_eof(c.identity, 257).unwrap();
            }
            assert_eq!(
                count as u64,
                c.phase
                    .advance(257, source_rate, output_rate)
                    .unwrap()
                    .frames
            );
        }
    }
}

#[test]
fn p_generalization_f64_bridge_direct_normalization_and_stale_owner_control() {
    let layout = pcm::Conventional::Mono.layout();
    let native = pcm::NativeSample::Integer(
        pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
    );
    let mut c = config(native, 48000, layout);
    c.lossless_integer_decoder = true;
    c.encoding = pcm::Encoding::Pcm32;
    let mut pipeline = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    let input = [i32::MAX, i32::MIN, 123456789];
    pipeline
        .push(Input {
            samples: SuppliedSamples::I32(pcm::Samples::Interleaved(&input)),
            frames: 3,
            source_start: 0,
            spec: c.source,
            identity: c.identity,
        })
        .unwrap();
    let bridge = pipeline.prepare_float_bridge().unwrap();
    let cut = pipeline.apply_float_bridge(bridge).unwrap();
    assert_eq!(cut.precision, pcm::Precision::F64);
    assert_eq!(cut.output_ordinal, 0);
    let mut pool = BlockPool::new(pipeline.publication_pool_plan().unwrap()).unwrap();
    let token = pool.checkout(pcm::Representation::F64).unwrap();
    pipeline.publish(&mut pool, &token).unwrap();
    let pcm::PreparedView::F64(view) = pool
        .prepared(&token, c.identity)
        .unwrap()
        .samples()
        .unwrap()
    else {
        panic!()
    };
    let mut actual = [0.0; 3];
    view.copy_interleaved(&mut actual).unwrap();
    assert_eq!(actual, input.map(|x| f64::from(x) / 2147483648.0));
    assert_ne!(actual[0], f64::from(input[0] as f32) / 2147483648.0);
    let mut stale = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    let bridge = stale.prepare_float_bridge().unwrap();
    stale.cancel();
    assert!(matches!(
        stale.apply_float_bridge(bridge),
        Err(Error::Canceled)
    ));
}

#[test]
fn p_generalization_actual_numerical_layouts_are_reported_for_owner_charges() {
    println!(
        "P_NUMERICAL_LAYOUTS state={} descriptor={} filter_ramp={} filter_ramp_scratch={} scalar={} scalar_ramp={} fade_swap={} matrix={}",
        DspState::STATE_BYTES,
        CompiledDsp::DESCRIPTOR_BYTES,
        GainRampPlan::BYTES,
        GainRampPlan::SCRATCH_BYTES,
        ScalarPlan::BYTES,
        ScalarRampPlan::BYTES,
        FadeSwapPlan::BYTES,
        std::mem::size_of::<MatrixBasis>()
    );
    assert!(ScalarPlan::BYTES < 512);
    assert!(ScalarRampPlan::BYTES < 1024);
}

#[test]
fn p_generalization_filter_high_planes_match_independent_mono_histories() {
    let full = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
    let mono = pcm::Conventional::Mono.layout();
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        let band = [BandSpec {
            id: 1,
            frequency_hz: 1234.0,
            gain_db: 6.0,
            q: 2.0,
        }];
        let mut compiler = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
        let mut make = |layout| {
            compiler
                .compile(
                    CompileRequest {
                        profile: ProfileDspSpec {
                            enabled: true,
                            bands: &band,
                            suppress_boosts: false,
                        },
                        gain: GainInput {
                            requested_db: 0.0,
                            peak: PeakInput::Unknown,
                        },
                        rate: 48000,
                        precision,
                        matrix: matrix(precision, layout, layout, 48000),
                        basis: basis(),
                        horizon: 256,
                    },
                    || false,
                )
                .unwrap()
        };
        let wide = make(full);
        let single = make(mono);
        let mut state = DspState::new(&wide);
        macro_rules! compare {
            ($ty:ty,$process:ident) => {{
                let input: Vec<$ty> = (0..63 * 18)
                    .map(|i| ((i * 37 % 997) as f64 * 1e-6 - 0.0003) as $ty)
                    .collect();
                let mut output = vec![0.0; input.len()];
                state
                    .$process(&wide, &input[..17 * 18], &mut output[..17 * 18])
                    .unwrap();
                state
                    .$process(&wide, &input[17 * 18..], &mut output[17 * 18..])
                    .unwrap();
                for ch in 0..18 {
                    let channel: Vec<$ty> = input.chunks_exact(18).map(|row| row[ch]).collect();
                    let mut expected = vec![0.0; 63];
                    if ch == 3 {
                        expected.copy_from_slice(&channel);
                    } else {
                        DspState::new(&single)
                            .$process(&single, &channel, &mut expected)
                            .unwrap();
                    }
                    assert_eq!(
                        output
                            .chunks_exact(18)
                            .map(|row| row[ch].to_bits())
                            .collect::<Vec<_>>(),
                        expected.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
                    );
                }
            }};
        }
        match precision {
            pcm::Precision::F32 => compare!(f32, process_f32),
            pcm::Precision::F64 => compare!(f64, process_f64),
        }
    }
}

#[test]
fn p_generalization_actual_filter_outcome_proof_binds_complete_request() {
    let layout = pcm::Conventional::Stereo.layout();
    let precision = pcm::Precision::F32;
    let bands = [BandSpec {
        id: 1,
        frequency_hz: 4000.0_f64.next_down(),
        gain_db: 6.0,
        q: 20.0,
    }];
    let request = CompileRequest {
        profile: ProfileDspSpec {
            enabled: true,
            bands: &bands,
            suppress_boosts: false,
        },
        gain: GainInput {
            requested_db: 0.0,
            peak: PeakInput::Unknown,
        },
        rate: 8000,
        precision,
        matrix: matrix(precision, layout, layout, 8000),
        basis: basis(),
        horizon: 256,
    };
    let mut compiler = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
    let FilterPreparationOutcome::FilterInfeasible(proof) =
        compiler.prepare_filter(request, || false)
    else {
        panic!("rounded Nyquist predecessor must be infeasible")
    };
    assert_eq!(proof.numerical_limit(), FilterNumericalLimit::RoundedPoles);
    assert!(proof.matches_request(&request));
    let mut changed = request;
    changed.basis.source += 1;
    assert!(!proof.matches_request(&changed));
    let mut changed = request;
    changed.gain.requested_db = 1.0;
    assert!(!proof.matches_request(&changed));
    let mut bad_peak = request;
    bad_peak.gain.peak = PeakInput::Matching(f64::NAN);
    assert!(matches!(
        compiler.prepare_filter(bad_peak, || false),
        FilterPreparationOutcome::Failed(DspError::Parameter)
    ));
    let mut invalid = request;
    invalid.rate = 0;
    assert!(matches!(
        compiler.prepare_filter(invalid, || false),
        FilterPreparationOutcome::Failed(DspError::Tuple)
    ));
    assert!(matches!(
        compiler.prepare_filter(request, || true),
        FilterPreparationOutcome::Failed(DspError::Canceled)
    ));
    let flat = CompileRequest {
        profile: ProfileDspSpec {
            enabled: false,
            bands: &[],
            suppress_boosts: false,
        },
        ..request
    };
    assert!(matches!(
        compiler.prepare_filter(flat, || false),
        FilterPreparationOutcome::Ready(_)
    ));
}

#[test]
fn p_generalization_sparse_matrix_basis_covers_all_adopted_role_mappings() {
    let roles = [
        pcm::Speaker::Fl,
        pcm::Speaker::Fr,
        pcm::Speaker::Fc,
        pcm::Speaker::Lfe,
        pcm::Speaker::Bl,
        pcm::Speaker::Br,
        pcm::Speaker::Bc,
        pcm::Speaker::Sl,
        pcm::Speaker::Sr,
    ];
    for mask in 1u32..(1 << roles.len()) {
        let source = pcm::Layout::new(
            &roles
                .iter()
                .enumerate()
                .filter_map(|(i, r)| (mask & (1 << i) != 0).then_some(*r))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        for target in pcm::Conventional::ALL {
            if let Ok(map) = pcm::Matrix::<f64>::new(source, target.layout(), pcm::IncludeLfe::On) {
                let basis = MatrixBasis::from_matrix(&map, 44100, 48000).unwrap();
                assert!(basis.nonzero_terms() <= 18);
            }
        }
    }
    let full = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
    let map = pcm::Matrix::<f32>::new(full, full, pcm::IncludeLfe::Off).unwrap();
    assert_eq!(
        MatrixBasis::from_matrix(&map, 48000, 48000)
            .unwrap()
            .nonzero_terms(),
        18
    );
}

#[test]
fn p_generalization_pinned_certificate_pressure_is_transient_until_actual_retirement() {
    let layout = pcm::Conventional::Stereo.layout();
    let precision = pcm::Precision::F64;
    let matrix = matrix(precision, layout, layout, 48000);
    let mut compiler = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
    let mut held = Vec::new();
    fn make(bands: &[BandSpec], matrix: MatrixBasis) -> CompileRequest<'_> {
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
            rate: 48000,
            precision: Precision::F64,
            matrix,
            basis: basis(),
            horizon: 256,
        }
    }
    for group in 0..3 {
        let bands: Vec<_> = (0..32)
            .map(|i| BandSpec {
                id: i + 1,
                frequency_hz: 500.0 + group as f64 * 4000.0 + i as f64 * 50.0,
                gain_db: 3.0,
                q: 1.0,
            })
            .collect();
        let FilterPreparationOutcome::Ready(bank) =
            compiler.prepare_filter(make(&bands, matrix), || false)
        else {
            panic!("initial fixed cache capacity must fit")
        };
        held.push(bank);
    }
    let next = [BandSpec {
        id: 1,
        frequency_hz: 15001.0,
        gain_db: 3.0,
        q: 1.0,
    }];
    assert!(matches!(
        compiler.prepare_filter(make(&next, matrix), || false),
        FilterPreparationOutcome::TransientBlocked(
            FilterTransientDependency::CertificateOwnerRetirement
        )
    ));
    drop(held.pop());
    assert!(matches!(
        compiler.prepare_filter(make(&next, matrix), || false),
        FilterPreparationOutcome::Ready(_)
    ));
}

#[path = "unsigned_subbyte_pipeline_tests.rs"]
mod unsigned_subbyte_pipeline_tests;
