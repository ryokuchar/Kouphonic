//! GPL-3.0-only. Actual F64 owners, canonical ingress and operation boundaries.
use super::*;

#[test]
fn paired_low_bit_perturbations_survive_both_src_ratios_and_supplied_storage_boundaries() {
    for rate in [44100, 96000] {
        for native in [integer(32), pcm::NativeSample::F64] {
            let c = cfg(native, rate, pcm::PrecisionPolicy::ForceF64);
            let delta = if native == integer(32) {
                1. / 2147483648.
            } else {
                2f64.powi(-40)
            };
            let base = vec![0.5; 5009 * 2];
            let changed = vec![0.5 + delta; 5009 * 2];
            // A deliberate F32 ingress detour makes the complete stimuli equal.
            assert_eq!(
                base.iter().map(|v| *v as f32).collect::<Vec<_>>(),
                changed.iter().map(|v| *v as f32).collect::<Vec<_>>()
            );
            let (a, _, _) = collect(c, &base, &[512], None);
            let (b, _, _) = collect(c, &changed, &[7, 511], None);
            assert_eq!(a.len(), b.len());
            for range in [0..512, 512..a.len() - 512, a.len() - 512..a.len()] {
                let peak = range.map(|i| (b[i] - a[i]).abs()).fold(0., f64::max);
                assert!(
                    peak > delta * 0.1 && peak < delta * 2.,
                    "{native:?} rate{rate} lost F64 perturbation: {peak}"
                );
            }
            if native == integer(32) {
                // collect's F64 supplied storage above retains Integer32 facts.
                // Independently push canonical borrowed I32 and compare every
                // retained scalar, avoiding optional normalization a second time.
                let mut outputs = Vec::new();
                for scalar in [0x40000000i32, 0x40000001i32] {
                    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
                    let mut pool = BlockPool::new(p.plan().pool_plan()).unwrap();
                    let raw = vec![scalar; 5009 * 2];
                    let mut out = Vec::new();
                    let mut metas = Vec::new();
                    let mut start = 0;
                    while start < 5009 {
                        let n = 512.min(5009 - start);
                        p.push(Input {
                            samples: SuppliedSamples::I32(pcm::Samples::Interleaved(
                                &raw[start * 2..(start + n) * 2],
                            )),
                            frames: n,
                            source_start: start as u64,
                            spec: c.source,
                            identity: c.identity,
                        })
                        .unwrap();
                        start += n;
                        drain(&mut p, &mut pool, &mut out, &mut metas);
                    }
                    for _ in 0..33 {
                        let done = p.finish_after_verified_eof(c.identity, 5009).unwrap();
                        drain(&mut p, &mut pool, &mut out, &mut metas);
                        if done {
                            break;
                        }
                    }
                    assert!(p.completion().unwrap().is_some());
                    outputs.push(out);
                }
                assert_eq!(outputs[0], a);
                assert_eq!(outputs[1], b);
            }
            println!(
                "F64_PAIRED_PRECISION {native:?} source_rate={rate} delta={delta:e} frames={} first/interior/tail retained; F32-detour stimuli identical",
                a.len() / 2
            );
        }
    }
}

#[test]
fn f64_partial_publication_backpressure_and_borrowed_planar_precision() {
    let mut c = cfg(integer(32), 48000, pcm::PrecisionPolicy::ForceF64);
    c.slot_frames = 1;
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    let mut pool = BlockPool::new(p.plan().pool_plan()).unwrap();
    let data = [0x40000001, 1, -1, i32::MIN];
    let input = || Input {
        samples: SuppliedSamples::I32(pcm::Samples::Interleaved(&data)),
        frames: 2,
        source_start: 0,
        spec: c.source,
        identity: c.identity,
    };
    p.push(input()).unwrap();
    assert_eq!(p.push(input()), Err(Error::Busy));
    let tokens: Vec<_> = (0..8)
        .map(|_| pool.checkout(pcm::Representation::F64).unwrap())
        .collect();
    assert!(matches!(
        pool.checkout(pcm::Representation::F64),
        Err(pcm::Error::PoolFull)
    ));
    let mut wrong = BlockPool::new(
        pcm::PoolPlan::new(
            c.output_layout,
            c.output_rate,
            [pcm::Representation::F32; 8],
            1,
        )
        .unwrap(),
    )
    .unwrap();
    let bad = wrong.checkout(pcm::Representation::F32).unwrap();
    assert!(p.publish(&mut wrong, &bad).is_err());
    assert_eq!((p.pending_frames(), p.output_next()), (2, 0));
    let mut out = Vec::new();
    for t in &tokens[..2] {
        let meta = p.publish(&mut pool, t).unwrap().unwrap();
        assert_eq!(meta.frames, 1);
        let pcm::PreparedView::F64(view) = pool.prepared(t, c.identity).unwrap().samples().unwrap()
        else {
            panic!("F64 required")
        };
        let mut v = [0.; 2];
        view.copy_interleaved(&mut v).unwrap();
        out.extend(v);
    }
    assert_eq!(out, data.map(|v| f64::from(v) / 2147483648.));
    assert_eq!(p.pending_frames(), 0);
    for t in &tokens {
        pool.recycle(t).unwrap();
    }
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        let mut c = cfg(native, 48000, pcm::PrecisionPolicy::ForceF64);
        c.source.organization = pcm::Organization::Planar;
        let a = [-0.0f64, 0.5 + 2f64.powi(-40)];
        let b = [1.25f64, -1.25];
        let a32 = a.map(|v| v as f32);
        let b32 = b.map(|v| v as f32);
        let planes64 = [&a[..], &b[..]];
        let planes32 = [&a32[..], &b32[..]];
        let samples = if native == pcm::NativeSample::F64 {
            SuppliedSamples::F64(pcm::Samples::Planar(&planes64))
        } else {
            SuppliedSamples::F32(pcm::Samples::Planar(&planes32))
        };
        let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        assert!(p.conversion_facts().unwrap().f64_stereo_startup().is_some());
        p.push(Input {
            samples,
            frames: 2,
            source_start: 0,
            spec: c.source,
            identity: c.identity,
        })
        .unwrap();
        let mut pool = BlockPool::new(p.plan().pool_plan()).unwrap();
        let mut v = Vec::new();
        let mut metas = Vec::new();
        drain(&mut p, &mut pool, &mut v, &mut metas);
        assert_eq!(v[0].to_bits(), (-0.0f64).to_bits());
        assert_eq!(v[1], 1.25);
        assert_eq!(
            v[2],
            if native == pcm::NativeSample::F64 {
                a[1]
            } else {
                f64::from(a32[1])
            }
        );
        assert_eq!(v[3], -1.25);
    }
}

fn cfg(native: pcm::NativeSample, rate: u32, policy: pcm::PrecisionPolicy) -> ConversionConfig {
    let mut c = config(native, rate, 48000);
    c.encoding = pcm::Encoding::Float32;
    c.precision = policy;
    c.slot_frames = 1200;
    c.native_period_frames = 2400;
    c
}
fn normalized(native: pcm::NativeSample, frames: usize) -> (Vec<i32>, Vec<f32>, Vec<f64>) {
    let bits = match native {
        pcm::NativeSample::Integer(n) => n.valid_bits(),
        _ => 32,
    };
    let raw: Vec<i32> = (0..frames * 2)
        .map(|i| {
            let v = match i % 11 {
                0 => i32::MIN,
                1 => i32::MAX,
                2 => -1,
                3 => 1,
                _ => (i as i32).wrapping_mul(1580030173),
            };
            (v >> (32 - bits)) << (32 - bits)
        })
        .collect();
    let f32s: Vec<f32> = (0..frames * 2)
        .map(|i| {
            if i == 0 {
                -0.0
            } else {
                (i as f32 * 0.017).sin() * 1.25
            }
        })
        .collect();
    let f64s = match native {
        pcm::NativeSample::Integer(_) => raw.iter().map(|v| f64::from(*v) / 2147483648.0).collect(),
        pcm::NativeSample::F32 => f32s.iter().map(|v| f64::from(*v)).collect(),
        pcm::NativeSample::F64 => (0..frames * 2)
            .map(|i| {
                if i == 0 {
                    -0.0
                } else {
                    0.5 + (i as f64 + 1.) * 2f64.powi(-40)
                }
            })
            .collect(),
    };
    (raw, f32s, f64s)
}
fn run(
    c: ConversionConfig,
    frames: usize,
    supplied_f64: bool,
    chunks: &[usize],
    seek: Option<u64>,
) -> Vec<f64> {
    let (raw, f32s, f64s) = normalized(c.source.native, frames);
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    let facts = p.conversion_facts().unwrap();
    assert!(facts.f64_stereo_startup().is_some());
    assert_eq!(facts.representation(), pcm::Representation::F64);
    assert_eq!(facts.config().source.native, c.source.native);
    let mut pool = BlockPool::new(p.plan().pool_plan()).unwrap();
    let mut identity = c.identity;
    let mut start = 0;
    if let Some(target) = seek {
        identity.output_epoch += 1;
        start = p.reset_seek(identity, target).unwrap().source_anchor as usize;
    }
    let mut out = Vec::new();
    let mut metas = Vec::new();
    let mut index = 0;
    while start < frames {
        let n = chunks[index % chunks.len()].min(frames - start);
        index += 1;
        let range = start * 2..(start + n) * 2;
        let samples = if supplied_f64 || c.source.native == pcm::NativeSample::F64 {
            SuppliedSamples::F64(pcm::Samples::Interleaved(&f64s[range]))
        } else if c.source.native == pcm::NativeSample::F32 {
            SuppliedSamples::F32(pcm::Samples::Interleaved(&f32s[range]))
        } else {
            SuppliedSamples::I32(pcm::Samples::Interleaved(&raw[range]))
        };
        p.push(Input {
            samples,
            frames: n,
            source_start: start as u64,
            spec: c.source,
            identity,
        })
        .unwrap();
        start += n;
        drain(&mut p, &mut pool, &mut out, &mut metas);
    }
    let mut done = false;
    for _ in 0..33 {
        done = p.finish_after_verified_eof(identity, start as u64).unwrap();
        drain(&mut p, &mut pool, &mut out, &mut metas);
        if done {
            break;
        }
    }
    assert!(done);
    let completion = p.completion().unwrap().unwrap();
    if seek.is_none() {
        assert_eq!(
            completion.frames as u128,
            frames as u128 * 48000 / u128::from(c.source.rate)
        );
        assert_eq!(
            completion.next,
            FramePhase::new(
                frames as u128 * 48000 % u128::from(c.source.rate),
                u128::from(c.source.rate)
            )
            .unwrap()
        );
    }
    assert!(p.finish_after_verified_eof(identity, start as u64).unwrap());
    assert_eq!(p.pending_frames(), 0);
    out
}

#[test]
fn thirty_nine_actual_ingress_policy_shapes_preserve_f64_and_exact_once_normalization() {
    let natives = [
        integer(8),
        integer(16),
        integer(24),
        integer(32),
        pcm::NativeSample::F32,
        pcm::NativeSample::F64,
    ];
    let mut variants = 0;
    for native in natives {
        for policy in [
            pcm::PrecisionPolicy::ForceF64,
            pcm::PrecisionPolicy::Adaptive,
        ] {
            if policy == pcm::PrecisionPolicy::Adaptive
                && !matches!(native, pcm::NativeSample::F64)
                && native != integer(32)
            {
                continue;
            }
            for supplied in [false, true] {
                if supplied
                    && (native == pcm::NativeSample::F64
                        || policy == pcm::PrecisionPolicy::Adaptive)
                {
                    continue;
                }
                for rate in [48000, 44100, 96000] {
                    let c = cfg(native, rate, policy);
                    let a = run(c, 5009, supplied, &[1, 7, 511, 512], None);
                    let split = run(c, 5009, supplied, &[512], None);
                    assert_eq!(a, split);
                    let normalized = normalized(native, 5009).2;
                    let (reference, _, phase) = collect(
                        cfg(pcm::NativeSample::F64, rate, policy),
                        &normalized,
                        &[512],
                        None,
                    );
                    assert_eq!(a, reference);
                    if rate == 48000 {
                        assert_eq!(
                            a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                            normalized.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                        );
                        if native == integer(32) {
                            assert!(a.iter().any(|v| *v != f64::from(*v as f32)));
                        }
                        if native == pcm::NativeSample::F64 {
                            assert_eq!(a[1], 0.5 + 2. * 2f64.powi(-40));
                        }
                    } else if rate == 44100 {
                        assert_eq!((a.len() / 2, phase.next.parts()), (5451, (143, 147)));
                    } else {
                        assert_eq!((a.len() / 2, phase.next.parts()), (2504, (1, 2)));
                    }
                    println!(
                        "F64_VARIANT {native:?} {policy:?} supplied_f64={supplied} rate={rate} resources={:?}",
                        Pipeline::new(Plan::new(c).unwrap())
                            .unwrap()
                            .conversion_facts()
                            .unwrap()
                            .resources()
                    );
                    variants += 1;
                }
            }
        }
    }
    assert_eq!(variants, 39);
}

#[test]
fn tiny_eof_seek_and_generation_reset_all_three_shapes() {
    for rate in [48000, 44100, 96000] {
        for native in [integer(32), pcm::NativeSample::F32, pcm::NativeSample::F64] {
            let c = cfg(native, rate, pcm::PrecisionPolicy::ForceF64);
            for frames in [0, 1, 7, 511, 512, 513, 5009] {
                let a = run(c, frames, false, &[7, 512], None);
                assert_eq!(
                    a.len(),
                    (frames as u64 * 48000 / u64::from(rate)) as usize * 2
                );
            }
            let all = run(c, 5009, false, &[512], None);
            for target in [1, 147, 512, 4501] {
                assert_eq!(
                    run(c, 5009, false, &[7, 511], Some(target)),
                    all[(target * 48000 / u64::from(rate)) as usize * 2..]
                );
            }
        }
    }
}

#[test]
fn capability_refuses_unproved_depth_policy_and_operation_without_narrowing() {
    for bits in 1..=32 {
        for policy in [
            pcm::PrecisionPolicy::ForceF64,
            pcm::PrecisionPolicy::Adaptive,
        ] {
            let c = cfg(integer(bits), 48000, policy);
            let facts = Pipeline::new(Plan::new(c).unwrap())
                .unwrap()
                .conversion_facts()
                .unwrap();
            assert_eq!(
                facts.f64_stereo_startup().is_some(),
                matches!(bits, 8 | 16 | 24 | 32)
                    && (policy == pcm::PrecisionPolicy::ForceF64 || bits == 32)
            );
        }
    }
    for variant in 0..8 {
        let mut c = cfg(integer(32), 48000, pcm::PrecisionPolicy::ForceF64);
        match variant {
            0 => c.explicit_f64_stage = true,
            1 => c.output_rate = 44100,
            2 => c.source.rate = 88200,
            3 => c.source.layout = pcm::Conventional::Mono.layout(),
            4 => c.output_layout = pcm::Conventional::Mono.layout(),
            5 => c.phase = FramePhase::new(1, 2).unwrap(),
            6 => c.encoding = pcm::Encoding::Float64,
            _ => c.ordinary_eq = true,
        }
        match Plan::new(c).and_then(Pipeline::new) {
            Ok(p) => assert!(p.conversion_facts().unwrap().f64_stereo_startup().is_none()),
            Err(e) => assert_eq!(e, Error::EqUnavailable),
        }
    }
}

#[test]
fn dirty_canonical_padding_nonfinite_sticky_fault_and_cancellation() {
    for bits in [8, 16, 24] {
        let c = cfg(integer(bits), 48000, pcm::PrecisionPolicy::ForceF64);
        let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        let input = || Input {
            samples: SuppliedSamples::I32(pcm::Samples::Interleaved(&[1, 0])),
            frames: 1,
            source_start: 0,
            spec: c.source,
            identity: c.identity,
        };
        assert_eq!(p.push(input()), Err(Error::Pcm(pcm::Error::Format)));
        assert_eq!(p.push(input()), Err(Error::Pcm(pcm::Error::Format)));
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let c = cfg(
            pcm::NativeSample::F64,
            48000,
            pcm::PrecisionPolicy::ForceF64,
        );
        let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        let data = [value, 0.];
        let input = || Input {
            samples: SuppliedSamples::F64(pcm::Samples::Interleaved(&data)),
            frames: 1,
            source_start: 0,
            spec: c.source,
            identity: c.identity,
        };
        assert!(p.push(input()).is_err());
        assert!(p.push(input()).is_err());
    }
    let c = cfg(
        pcm::NativeSample::F64,
        48000,
        pcm::PrecisionPolicy::ForceF64,
    );
    let out = run(c, 7, false, &[7], None);
    assert!(out.iter().all(|v| v.is_finite()));
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    p.cancel();
    assert_eq!(
        p.finish_after_verified_eof(c.identity, 0),
        Err(Error::Canceled)
    );
}
