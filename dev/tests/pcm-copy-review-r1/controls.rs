//! GPL-3.0-only. Independent finite counterexamples for two PCM copy changes.
use kouphonic_pcm_core as pcm;
use kouphonic_processing::*;

fn config(native: pcm::NativeSample) -> ConversionConfig {
    ConversionConfig {
        source: pcm::StreamSpec {
            rate: 48000,
            layout: pcm::Conventional::Stereo.layout(),
            native,
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: None,
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Unavailable,
            timebase: pcm::Rational::new(1, 48000).unwrap(),
            revision: 1,
        },
        identity: pcm::Identity {
            source: 1,
            spec_revision: 1,
            output_epoch: 1,
            ..Default::default()
        },
        output_rate: 48000,
        output_layout: pcm::Conventional::Stereo.layout(),
        encoding: pcm::Encoding::Float64,
        precision: pcm::PrecisionPolicy::Adaptive,
        explicit_f64_stage: false,
        include_lfe: pcm::IncludeLfe::Off,
        lossless_integer_decoder: true,
        ordinary_eq: false,
        phase: FramePhase::ZERO,
        slot_frames: 5,
        native_period_frames: 1,
    }
}

#[test]
fn held_block_submissions_change_gain_mute_and_bypass_without_replay() {
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        let c = config(native);
        let plan = Plan::new(c).unwrap();
        let pack = plan.pack_plan();
        let mut pipeline = Pipeline::new(plan.clone()).unwrap();
        let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
        let source64: [f64; 10] = core::array::from_fn(|i| if i % 2 == 0 { 0.5 } else { -0.25 });
        let source32 = source64.map(|v| v as f32);
        let samples = if native == pcm::NativeSample::F32 {
            SuppliedSamples::F32(pcm::Samples::Interleaved(&source32))
        } else {
            SuppliedSamples::F64(pcm::Samples::Interleaved(&source64))
        };
        pipeline
            .push(Input {
                samples,
                frames: 5,
                source_start: 0,
                spec: c.source,
                identity: c.identity,
            })
            .unwrap();
        let token = pool.checkout(plan.representation()).unwrap();
        pipeline.publish(&mut pool, &token).unwrap();
        let block = pool.prepared(&token, c.identity).unwrap();
        // Reordered ranges on one held block, with a new scalar/mute/ramp each call.
        for (offset, gain, muted, ramp) in [
            (1, 0.5, false, false),
            (0, 1.0, false, false),
            (3, 1.0, true, false),
            (2, 0.25, false, true),
            (4, 1.0, false, false),
        ] {
            let mut scratch32 = [99.0f32; 5];
            let mut scratch64 = [99.0f64; 5];
            let scratch = if native == pcm::NativeSample::F32 {
                pcm::StorageMut::F32(&mut scratch32)
            } else {
                pcm::StorageMut::F64(&mut scratch64)
            };
            let mut bytes = [0xa5; 16];
            pack.pack_range(
                block,
                c.identity,
                offset,
                1,
                scratch,
                pcm::Gain::new(gain, muted).unwrap(),
                ramp,
                &mut bytes,
            )
            .unwrap();
            let expected = if muted {
                [0.0f64, 0.0]
            } else {
                [0.5 * gain, -0.25 * gain]
            };
            assert_eq!(
                bytes,
                expected
                    .into_iter()
                    .flat_map(f64::to_le_bytes)
                    .collect::<Vec<_>>()
                    .as_slice()
            );
            assert!(scratch32[2..].iter().all(|v| *v == 99.0));
            assert!(scratch64[2..].iter().all(|v| *v == 99.0));
        }
        pool.recycle(&token).unwrap();
    }
    for (bits, raw) in [(16, 0x40010000i32), (24, 0x40000100), (32, 0x40000001)] {
        let native = pcm::NativeSample::Integer(
            pcm::IntegerSpec::new(32, bits, true, pcm::Alignment::Left).unwrap(),
        );
        let mut c = config(native);
        c.encoding = pcm::Encoding::Pcm32;
        let plan = Plan::new(c).unwrap();
        assert_eq!(
            plan.representation(),
            pcm::Representation::I32 { valid_bits: bits }
        );
        let pack = plan.pack_plan();
        let mut pipeline = Pipeline::new(plan.clone()).unwrap();
        let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
        let data: [i32; 10] = core::array::from_fn(|i| if i % 2 == 0 { raw } else { -raw });
        pipeline
            .push(Input {
                samples: SuppliedSamples::I32(pcm::Samples::Interleaved(&data)),
                frames: 5,
                source_start: 0,
                spec: c.source,
                identity: c.identity,
            })
            .unwrap();
        let token = pool.checkout(plan.representation()).unwrap();
        pipeline.publish(&mut pool, &token).unwrap();
        let block = pool.prepared(&token, c.identity).unwrap();
        for (offset, gain, muted, ramp, expected) in [
            (1, 0.5, false, false, ((i64::from(raw) + 1) / 2) as i32),
            (0, 1.0, false, false, raw),
            (3, 1.0, true, false, 0),
            (2, 0.25, false, true, ((i64::from(raw) + 2) / 4) as i32),
            (4, 1.0, false, false, raw),
        ] {
            let mut scratch = [0x12345678; 5];
            let mut bytes = [0xa5; 8];
            pack.pack_range(
                block,
                c.identity,
                offset,
                1,
                pcm::StorageMut::I32(&mut scratch),
                pcm::Gain::new(gain, muted).unwrap(),
                ramp,
                &mut bytes,
            )
            .unwrap();
            assert_eq!(
                i32::from_le_bytes(bytes[..4].try_into().unwrap()),
                expected,
                "valid bits {bits}"
            );
            assert_eq!(
                i32::from_le_bytes(bytes[4..].try_into().unwrap()),
                -expected
            );
            assert_eq!(&scratch[2..], &[0x12345678; 3]);
        }
        pool.recycle(&token).unwrap();
    }
}

#[test]
fn partial_pending_seek_discards_old_owned_suffix_and_preserves_absolute_end() {
    for known_total in [None, Some(17)] {
        for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
            let mut c = config(native);
            c.precision = pcm::PrecisionPolicy::ForceF64;
            c.source.exact_presentation_total = known_total;
            c.slot_frames = 3;
            let plan = Plan::new(c).unwrap();
            let old_pack = plan.pack_plan();
            let mut pipeline = Pipeline::new(plan.clone()).unwrap();
            let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
            let source: Vec<f64> = (0..34)
                .map(|i| {
                    if i == 0 {
                        -0.0
                    } else {
                        (i as f64 - 17.0) / 64.0
                    }
                })
                .collect();
            let mut borrowed = source[..22].to_vec();
            pipeline
                .push(Input {
                    samples: SuppliedSamples::F64(pcm::Samples::Interleaved(&borrowed)),
                    frames: 11,
                    source_start: 0,
                    spec: c.source,
                    identity: c.identity,
                })
                .unwrap();
            borrowed.fill(9.0);
            let old_token = pool.checkout(plan.representation()).unwrap();
            let meta = pipeline.publish(&mut pool, &old_token).unwrap().unwrap();
            assert_eq!(meta.frames, 3);
            assert_eq!(pipeline.pending_frames(), 8);
            assert_eq!(
                pipeline.finish_after_verified_eof(c.identity, 11),
                Err(Error::Busy)
            );
            {
                let block = pool.prepared(&old_token, c.identity).unwrap();
                let pcm::PreparedView::F64(view) = block.samples().unwrap() else {
                    panic!("F64 required")
                };
                let mut first = [0.0; 6];
                view.copy_interleaved_range(0, 3, &mut first).unwrap();
                assert_eq!(
                    first.map(f64::to_bits).as_slice(),
                    source[..6].iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                );
            }
            c.identity.output_epoch += 1;
            // Simulated worker reset after caller stop acknowledgement; no endpoint.
            let seek = pipeline.reset_seek(c.identity, 7).unwrap();
            assert_eq!(
                (seek.source_anchor, seek.output_target, seek.preroll_frames),
                (7, 7, 0)
            );
            assert_eq!(
                (
                    pipeline.source_next(),
                    pipeline.output_next(),
                    pipeline.pending_frames()
                ),
                (7, 7, 0)
            );
            {
                let block = pool.prepared(&old_token, meta.identity).unwrap();
                let mut bytes = [0xa5; 16];
                let mut scratch = [0.0; 2];
                assert_eq!(
                    old_pack.pack_range(
                        block,
                        c.identity,
                        0,
                        1,
                        pcm::StorageMut::F64(&mut scratch),
                        pcm::Gain::new(1.0, false).unwrap(),
                        false,
                        &mut bytes
                    ),
                    Err(Error::Identity)
                );
                assert_eq!(bytes, [0xa5; 16]);
            }
            pool.recycle(&old_token).unwrap();
            pipeline
                .push(Input {
                    samples: SuppliedSamples::F64(pcm::Samples::Interleaved(&source[14..])),
                    frames: 10,
                    source_start: 7,
                    spec: c.source,
                    identity: c.identity,
                })
                .unwrap();
            let mut actual = Vec::new();
            while pipeline.pending_frames() != 0 {
                let token = pool.checkout(plan.representation()).unwrap();
                let meta = pipeline.publish(&mut pool, &token).unwrap().unwrap();
                let block = pool.prepared(&token, c.identity).unwrap();
                let pcm::PreparedView::F64(view) = block.samples().unwrap() else {
                    panic!("F64 required")
                };
                let mut data = vec![0.0; meta.frames * 2];
                view.copy_interleaved_range(0, meta.frames, &mut data)
                    .unwrap();
                actual.extend(data);
                pool.recycle(&token).unwrap();
            }
            assert_eq!(actual, source[14..]);
            assert!(pipeline.finish_after_verified_eof(c.identity, 17).unwrap());
            assert!(pipeline.finish_after_verified_eof(c.identity, 17).unwrap());
            assert_eq!(pipeline.completion().unwrap().unwrap().frames, 17);
            c.identity.output_epoch += 1;
            pipeline.reset_seek(c.identity, 17).unwrap();
            assert!(pipeline.finish_after_verified_eof(c.identity, 17).unwrap());
            assert_eq!(pipeline.completion().unwrap().unwrap().frames, 17);
        }
    }
}
