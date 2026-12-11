//! GPL-3.0-only. Semantic routing oracles through real pipeline publication.
use super::*;

#[test]
fn exact_channel_routes_preserve_bits_across_chunks_and_eof() {
    let stereo = pcm::Conventional::Stereo.layout();
    let all = pcm::Layout::from_mask(pcm::KNOWN_SPEAKER_MASK).unwrap();
    let mut reversed = all.speakers().to_vec();
    reversed.reverse();
    let reversed = pcm::Layout::new(&reversed).unwrap();
    let cases = [
        (stereo, stereo, vec![Some(0), Some(1)]),
        (
            pcm::Conventional::Mono.layout(),
            stereo,
            vec![Some(0), Some(0)],
        ),
        (
            stereo,
            pcm::Conventional::SevenOne.layout(),
            vec![Some(0), Some(1), None, None, None, None, None, None],
        ),
        (all, all, (0..all.channels()).map(Some).collect()),
        (reversed, all, (0..all.channels()).rev().map(Some).collect()),
    ];
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        for (source, target, route) in &cases {
            let mut c = config(native, 48000, 48000);
            c.source.layout = *source;
            c.output_layout = *target;
            let frames = 1041;
            let data: Vec<f64> = (0..frames * source.channels())
                .map(|i| {
                    if i % 13 == 0 {
                        -0.0
                    } else {
                        (i % 29) as f64 / 16.0 + 2f64.powi(-40)
                    }
                })
                .collect();
            let (actual, metas, count) = collect(c, &data, &[1, 7, 127, 512], None);
            let expected: Vec<u64> = data
                .chunks_exact(source.channels())
                .flat_map(|frame| {
                    route.iter().map(move |source| {
                        let value = source.map_or(0.0, |i| frame[i]);
                        if native == pcm::NativeSample::F32 {
                            f64::from(value as f32).to_bits()
                        } else {
                            value.to_bits()
                        }
                    })
                })
                .collect();
            assert_eq!(
                actual.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(count.frames, frames as u64);
            assert_eq!(actual.len(), frames * target.channels());
            assert_eq!(metas.iter().map(|m| m.frames).sum::<usize>(), frames);
            assert!(
                metas
                    .windows(2)
                    .all(|pair| pair[0].output_span.end().unwrap() == pair[1].output_span.start)
            );
        }
    }
}

#[test]
fn weighted_fold_keeps_normalization_and_finite_headroom() {
    let source = pcm::Layout::new(&[pcm::Speaker::Fl, pcm::Speaker::Fr, pcm::Speaker::Fc]).unwrap();
    let q = core::f64::consts::FRAC_1_SQRT_2;
    let gain = 1.0 / (1.0 + q);
    // Independent conventional L/R + center fold, including headroom above unity.
    let data = [2.0, -1.5, 0.5, -0.25, 0.75, -1.0];
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        let mut c = config(native, 48000, 48000);
        c.source.layout = source;
        let (actual, _, count) = collect(c, &data, &[1], None);
        let expected = if native == pcm::NativeSample::F64 {
            vec![
                2.0 * gain + 0.5 * (q * gain),
                -1.5 * gain + 0.5 * (q * gain),
                -0.25 * gain - q * gain,
                0.75 * gain - q * gain,
            ]
        } else {
            let (g, center) = (gain as f32, (q * gain) as f32);
            vec![
                f64::from(2.0 * g + 0.5 * center),
                f64::from(-1.5 * g + 0.5 * center),
                f64::from(-0.25 * g - center),
                f64::from(0.75 * g - center),
            ]
        };
        assert_eq!(actual, expected);
        assert!(actual[0] > 1.0);
        assert_eq!(count.frames, 2);
    }
}

#[test]
fn channel_routes_reject_nonfinite_input_with_sticky_fault_and_no_publication() {
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        for target in [
            pcm::Conventional::Stereo.layout(),
            pcm::Conventional::SevenOne.layout(),
        ] {
            for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let mut c = config(native, 48000, 48000);
                c.output_layout = target;
                let plan = Plan::new(c).unwrap();
                let mut pipeline = Pipeline::new(plan.clone()).unwrap();
                let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
                let f64s = [0.25, invalid];
                let f32s = f64s.map(|v| v as f32);
                let samples = if native == pcm::NativeSample::F32 {
                    SuppliedSamples::F32(pcm::Samples::Interleaved(&f32s))
                } else {
                    SuppliedSamples::F64(pcm::Samples::Interleaved(&f64s))
                };
                let fault = pipeline
                    .push(Input {
                        samples,
                        frames: 1,
                        source_start: 0,
                        spec: c.source,
                        identity: c.identity,
                    })
                    .unwrap_err();
                assert_eq!(pipeline.pending_frames(), 0);
                assert_eq!(pipeline.fault(), Some(fault));
                let token = pool.checkout(plan.representation()).unwrap();
                assert_eq!(pipeline.publish(&mut pool, &token), Err(fault));
                assert_eq!(
                    pipeline.finish_after_verified_eof(c.identity, 0),
                    Err(fault)
                );
                pool.recycle(&token).unwrap();
            }
        }
    }
}
