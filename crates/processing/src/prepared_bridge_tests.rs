use super::*;

fn configuration(bits: u8, rate: u32, layout: pcm::Layout) -> ConversionConfig {
    ConversionConfig {
        source: pcm::StreamSpec {
            rate,
            layout: pcm::Conventional::Stereo.layout(),
            native: pcm::NativeSample::Integer(
                pcm::IntegerSpec::new(32, bits, true, pcm::Alignment::Left).unwrap(),
            ),
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: Some(9),
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Unavailable,
            timebase: pcm::Rational::new(1, rate as u64).unwrap(),
            revision: 7,
        },
        identity: pcm::Identity {
            source: 123,
            spec_revision: 7,
            output_epoch: 3,
            segment: 5,
            ..Default::default()
        },
        output_rate: rate,
        output_layout: layout,
        encoding: if bits == 16 {
            pcm::Encoding::Pcm16
        } else {
            pcm::Encoding::Pcm32
        },
        precision: pcm::PrecisionPolicy::Adaptive,
        explicit_f64_stage: false,
        include_lfe: pcm::IncludeLfe::Off,
        lossless_integer_decoder: true,
        ordinary_eq: false,
        phase: FramePhase::new(13, 147).unwrap(),
        slot_frames: 3,
        native_period_frames: 3,
    }
}
fn resource_key(r: Resources) -> [usize; 10] {
    [
        r.processing_scratch_bytes,
        r.filter_state_bytes,
        r.prepared_pool_bytes,
        r.staging.native_bytes,
        r.staging.prepared_bytes,
        r.src.scratch_bytes,
        r.src.filter_state_bytes,
        r.src.output_capacity_frames,
        r.src.taps,
        r.src.reported_delay_frames,
    ]
}
fn same_facts(a: ConversionFacts, b: ConversionFacts) {
    assert_eq!(a.config(), b.config());
    assert_eq!(a.representation(), b.representation());
    assert_eq!(a.matrix(), b.matrix());
    assert_eq!(resource_key(a.resources()), resource_key(b.resources()));
}
fn engine_observation(engine: &Engine) -> (usize, Vec<usize>, String) {
    match engine {
        Engine::F32(e) => (
            (e.native.len() + e.mapped.len() + e.planes.len() + e.pending.len()) * 4,
            vec![
                e.native.as_ptr() as usize,
                e.mapped.as_ptr() as usize,
                e.planes.as_ptr() as usize,
                e.pending.as_ptr() as usize,
            ],
            format!("{:?}", e.core.accounting()),
        ),
        Engine::F64(e) => (
            (e.native.len() + e.mapped.len() + e.planes.len() + e.pending.len()) * 8,
            vec![
                e.native.as_ptr() as usize,
                e.mapped.as_ptr() as usize,
                e.planes.as_ptr() as usize,
                e.pending.as_ptr() as usize,
            ],
            format!("{:?}", e.core.accounting()),
        ),
        Engine::I32(e) => (
            (e.native.len() + e.pending.len()) * 4,
            vec![e.native.as_ptr() as usize, e.pending.as_ptr() as usize],
            String::new(),
        ),
    }
}
fn old_values(pool: &BlockPool, token: &SlotToken, identity: pcm::Identity) -> Vec<i32> {
    let block = pool.prepared(token, identity).unwrap();
    let pcm::PreparedView::I32 { pcm, .. } = block.samples().unwrap() else {
        panic!()
    };
    let mut values = vec![0; pcm.frames() * pcm.layout().channels()];
    pcm.copy_interleaved(&mut values).unwrap();
    values
}

#[test]
fn p_bridge_prepared_facts_preserve_old_pcm_and_authenticate_future_owner_before_w() {
    let full = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
    let mut roles = full.speakers().to_vec();
    roles.reverse();
    let reverse = pcm::Layout::with_mask(&roles, pcm::KNOWN_SPEAKER_MASK).unwrap();
    for bits in [16, 32] {
        for rate in [8000, 48000, 384000] {
            for layout in [pcm::Conventional::Stereo.layout(), reverse] {
                let c = configuration(bits, rate, layout);
                let mut pipeline = Pipeline::new(Plan::new(c).unwrap()).unwrap();
                let old_rep = pcm::Representation::I32 { valid_bits: bits };
                assert_eq!(pipeline.plan().representation(), old_rep);
                let input: Vec<i32> = (0..18)
                    .map(|i| {
                        if bits == 16 {
                            (i * 257 - 2000) << 16
                        } else if i == 1 {
                            i32::MIN
                        } else {
                            i32::MAX - i * 100000003
                        }
                    })
                    .collect();
                pipeline
                    .push(Input {
                        samples: SuppliedSamples::I32(pcm::Samples::Interleaved(&input)),
                        frames: 9,
                        source_start: 0,
                        spec: c.source,
                        identity: c.identity,
                    })
                    .unwrap();
                let mut old_pool =
                    BlockPool::new(pipeline.publication_pool_plan().unwrap()).unwrap();
                let first = old_pool.checkout(old_rep).unwrap();
                pipeline.publish(&mut old_pool, &first).unwrap().unwrap();
                let first_values = old_values(&old_pool, &first, c.identity);
                let old_facts = pipeline.conversion_facts().unwrap();
                let old_owner = engine_observation(&pipeline.engine);
                let cursor = (
                    pipeline.source_next(),
                    pipeline.output_next(),
                    pipeline.pending_frames(),
                );
                assert_eq!(cursor, (9, 3, 6));
                let bridge = pipeline.prepare_float_bridge().unwrap();
                let future_owner = engine_observation(&bridge.engine);
                let future = bridge.conversion_facts().unwrap();
                assert_eq!(future.config(), c);
                assert_eq!(future.config().source.native, c.source.native);
                assert_eq!(future.config().phase, c.phase);
                let precision = if bits == 16 {
                    pcm::Precision::F32
                } else {
                    pcm::Precision::F64
                };
                assert_eq!(future.selected_precision(), precision);
                assert_eq!(
                    future.representation(),
                    if bits == 16 {
                        pcm::Representation::F32
                    } else {
                        pcm::Representation::F64
                    }
                );
                assert_eq!(future.representation(), bridge.representation());
                assert_eq!(
                    resource_key(future.resources()),
                    resource_key(bridge.replacement_resources())
                );
                assert_eq!(
                    future.resources().processing_scratch_bytes,
                    future_owner.0 + future.resources().src.scratch_bytes
                );
                assert!(
                    old_facts
                        .resources()
                        .processing_scratch_bytes
                        .checked_add(future.resources().processing_scratch_bytes)
                        .unwrap()
                        > old_facts.resources().processing_scratch_bytes
                );
                for _ in 0..3 {
                    same_facts(future, bridge.conversion_facts().unwrap());
                    assert_eq!(engine_observation(&bridge.engine), future_owner);
                }
                assert_eq!(engine_observation(&pipeline.engine), old_owner);
                assert_eq!(
                    (
                        pipeline.source_next(),
                        pipeline.output_next(),
                        pipeline.pending_frames()
                    ),
                    cursor
                );
                assert_eq!(old_values(&old_pool, &first, c.identity), first_values);
                assert_eq!(pipeline.plan().representation(), old_rep);

                // A can compile a real candidate against the actual future typed owner
                // while old queued audio remains I32. This grants no cutover/write.
                let basis = eq::InputBasis {
                    source: 1,
                    header_policy: 2,
                    matrix: 3,
                    src: 4,
                };
                let gain = eq::GainInput {
                    requested_db: -3.0,
                    peak: eq::PeakInput::Unknown,
                };
                let scalar = eq::scalar::ScalarPlan::new(eq::scalar::ScalarRequest {
                    gain,
                    suppress_boosts: false,
                    rate,
                    precision,
                    matrix: future.matrix(),
                    basis,
                })
                .unwrap();
                assert_eq!(scalar.precision(), precision);
                let bands = [eq::BandSpec {
                    id: 1,
                    frequency_hz: 1000.0,
                    gain_db: 3.0,
                    q: 1.0,
                }];
                let bank = eq::DspCompiler::new(eq::DspCompiler::CACHE_BYTES)
                    .unwrap()
                    .compile(
                        eq::CompileRequest {
                            profile: eq::ProfileDspSpec {
                                enabled: true,
                                bands: &bands,
                                suppress_boosts: false,
                            },
                            gain,
                            rate,
                            precision,
                            matrix: future.matrix(),
                            basis,
                            horizon: 256,
                        },
                        || false,
                    )
                    .unwrap();
                assert_eq!(bank.precision(), precision);
                assert_eq!(engine_observation(&bridge.engine), future_owner);
                assert_eq!(old_values(&old_pool, &first, c.identity), first_values);

                // Additional old publication is permitted after factual preparation.
                // Only actual application establishes W, here6 rather than observed3.
                let second = old_pool.checkout(old_rep).unwrap();
                pipeline.publish(&mut old_pool, &second).unwrap().unwrap();
                let second_values = old_values(&old_pool, &second, c.identity);
                let cut = pipeline.apply_float_bridge(bridge).unwrap();
                assert_eq!(cut.output_ordinal, 6);
                assert_eq!(cut.source_next, 9);
                assert_eq!(cut.phase, c.phase);
                assert_eq!(cut.identity, c.identity);
                same_facts(future, pipeline.conversion_facts().unwrap());
                assert_eq!(old_values(&old_pool, &first, c.identity), first_values);
                assert_eq!(old_values(&old_pool, &second, c.identity), second_values);
                let mut new_pool =
                    BlockPool::new(pipeline.publication_pool_plan().unwrap()).unwrap();
                let token = new_pool.checkout(future.representation()).unwrap();
                let meta = pipeline.publish(&mut new_pool, &token).unwrap().unwrap();
                assert_eq!(meta.output_span.start, 6);
                assert_eq!(meta.frames, 3);
                let input_ref = &input;
                let expected: Vec<f64> = (6..9)
                    .flat_map(|frame| {
                        layout.speakers().iter().map(move |speaker| match speaker {
                            pcm::Speaker::Fl => f64::from(input_ref[frame * 2]) / 2147483648.0,
                            pcm::Speaker::Fr => f64::from(input_ref[frame * 2 + 1]) / 2147483648.0,
                            _ => 0.0,
                        })
                    })
                    .collect();
                match new_pool
                    .prepared(&token, c.identity)
                    .unwrap()
                    .samples()
                    .unwrap()
                {
                    pcm::PreparedView::F32(v) => {
                        let mut actual = vec![0.0; expected.len()];
                        v.copy_interleaved(&mut actual).unwrap();
                        assert_eq!(
                            actual,
                            expected.iter().map(|v| *v as f32).collect::<Vec<_>>()
                        );
                    }
                    pcm::PreparedView::F64(v) => {
                        let mut actual = vec![0.0; expected.len()];
                        v.copy_interleaved(&mut actual).unwrap();
                        assert_eq!(actual, expected);
                        assert!(actual.iter().any(|v| *v != f64::from(*v as f32)));
                    }
                    _ => panic!(),
                }
                assert!(pipeline.finish_after_verified_eof(c.identity, 9).unwrap());
                assert_eq!(pipeline.completion().unwrap().unwrap().frames, 9);
                old_pool.recycle(&first).unwrap();
                old_pool.recycle(&second).unwrap();
                new_pool.recycle(&token).unwrap();
            }
        }
    }
}

#[test]
fn p_bridge_prepared_facts_refuse_internal_mismatch_and_drop_without_applying() {
    let c = configuration(16, 48000, pcm::Conventional::Stereo.layout());
    let pipeline = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    let old = engine_observation(&pipeline.engine);
    let old_facts = pipeline.conversion_facts().unwrap();
    let bridge = pipeline.prepare_float_bridge().unwrap();
    assert_eq!(
        bridge.conversion_facts().unwrap().representation(),
        pcm::Representation::F32
    );
    drop(bridge);
    same_facts(old_facts, pipeline.conversion_facts().unwrap());
    assert_eq!(engine_observation(&pipeline.engine), old);
    assert_eq!(pipeline.output_next(), 0);
    let mut bad = pipeline.prepare_float_bridge().unwrap();
    bad.plan.resources.processing_scratch_bytes += 1;
    assert_eq!(bad.conversion_facts().unwrap_err(), Error::Identity);
    drop(bad);
    let mut bad = pipeline.prepare_float_bridge().unwrap();
    bad.plan.representation = pcm::Representation::F64;
    assert_eq!(bad.conversion_facts().unwrap_err(), Error::Identity);
    drop(bad);
    let mut bad = pipeline.prepare_float_bridge().unwrap();
    bad.plan.config.output_rate = 44100;
    assert_eq!(bad.conversion_facts().unwrap_err(), Error::Identity);
    drop(bad);
    let mut bad = pipeline.prepare_float_bridge().unwrap();
    bad.plan.config.phase = FramePhase::ZERO;
    bad.from.phase = FramePhase::ZERO;
    assert_eq!(bad.conversion_facts().unwrap_err(), Error::Identity);
    drop(bad);
    same_facts(old_facts, pipeline.conversion_facts().unwrap());
    assert_eq!(engine_observation(&pipeline.engine), old);
}
