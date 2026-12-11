//! GPL-3.0-only. Focused supplied-storage/native-provenance ingress regressions.
use super::*;

fn prepared(c: ConversionConfig, samples: NativeSamples<'_>, frames: usize) -> Vec<f64> {
    let plan = Plan::new(c).unwrap();
    let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
    let mut pipeline = Pipeline::new(plan).unwrap();
    pipeline
        .push(Input {
            samples,
            frames,
            source_start: 0,
            spec: c.source,
            identity: c.identity,
        })
        .unwrap();
    assert_eq!(pipeline.plan().config().source, c.source);
    let mut data = Vec::new();
    let mut metadata = Vec::new();
    drain(&mut pipeline, &mut pool, &mut data, &mut metadata);
    for _ in 0..33 {
        let done = pipeline
            .finish_after_verified_eof(c.identity, frames as u64)
            .unwrap();
        drain(&mut pipeline, &mut pool, &mut data, &mut metadata);
        if done {
            break;
        }
    }
    assert!(pipeline.completion().unwrap().is_some());
    assert_eq!(pipeline.plan().config().source.native, c.source.native);
    data
}

#[test]
fn materialized_f64_preserves_native_provenance() {
    let cases = [
        (
            pcm::NativeSample::F32,
            pcm::PrecisionPolicy::ForceF64,
            false,
        ),
        (integer(16), pcm::PrecisionPolicy::ForceF64, false),
        (integer(24), pcm::PrecisionPolicy::Adaptive, true),
        (integer(32), pcm::PrecisionPolicy::Adaptive, false),
        (
            pcm::NativeSample::F64,
            pcm::PrecisionPolicy::Adaptive,
            false,
        ),
    ];
    for (native, policy, explicit) in cases {
        let mut c = config(native, 48000, 48000);
        c.precision = policy;
        c.explicit_f64_stage = explicit;
        let samples = if native == integer(32) {
            [f64::from(0x40000001i32) / 2147483648.0, -0.25, 0.0, -0.0]
        } else if native == pcm::NativeSample::F32 {
            [f64::from(0.3f32), -0.25, 0.0, -0.0]
        } else {
            [0.5, -0.25, 0.0, -0.0]
        };
        assert_eq!(
            Plan::new(c).unwrap().representation(),
            pcm::Representation::F64
        );
        // F64 describes actual already-normalized storage, not a relabeled source.
        let result = prepared(
            c,
            NativeSamples::F64(pcm::Samples::Interleaved(&samples)),
            2,
        );
        assert_eq!(
            result.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            samples.map(f64::to_bits)
        );
    }
}

#[test]
fn materialized_and_native_routes_are_equal_for_planar_and_interleaved() {
    for rate in [48000, 44100] {
        let raw: [i32; 34] = core::array::from_fn(|i| (i as i32 * 900919) - 17000001);
        let normalized: [f64; 34] = raw.map(|v| f64::from(v) / 2147483648.0);
        let mut c = config(integer(32), 48000, rate);
        let a = prepared(c, NativeSamples::I32(pcm::Samples::Interleaved(&raw)), 17);
        let b = prepared(
            c,
            NativeSamples::F64(pcm::Samples::Interleaved(&normalized)),
            17,
        );
        assert_eq!(a, b);
        let native: [f32; 34] = core::array::from_fn(|i| (i as f32 - 16.0) / 37.0);
        let widened = native.map(f64::from);
        c = config(pcm::NativeSample::F32, 48000, rate);
        c.precision = pcm::PrecisionPolicy::ForceF64;
        let a = prepared(
            c,
            NativeSamples::F32(pcm::Samples::Interleaved(&native)),
            17,
        );
        let b = prepared(
            c,
            NativeSamples::F64(pcm::Samples::Interleaved(&widened)),
            17,
        );
        assert_eq!(a, b);
        c.source.organization = pcm::Organization::Planar;
        let left = core::array::from_fn::<_, 17, _>(|i| widened[2 * i]);
        let right = core::array::from_fn::<_, 17, _>(|i| widened[2 * i + 1]);
        let planes: [&[f64]; 2] = [&left, &right];
        let p = prepared(c, NativeSamples::F64(pcm::Samples::Planar(&planes)), 17);
        assert_eq!(p, b);
    }
}

#[test]
fn f64_storage_cannot_silently_narrow_or_enter_integer_bypass() {
    let data = [0.5, -0.5];
    for native in [pcm::NativeSample::F32, integer(24), integer(32)] {
        let mut c = config(native, 48000, 48000);
        if native == integer(32) {
            c.encoding = pcm::Encoding::Pcm32;
            c.lossless_integer_decoder = true;
        }
        let plan = Plan::new(c).unwrap();
        assert_ne!(plan.representation(), pcm::Representation::F64);
        let mut p = Pipeline::new(plan).unwrap();
        assert_eq!(
            p.push(Input {
                samples: NativeSamples::F64(pcm::Samples::Interleaved(&data)),
                frames: 1,
                source_start: 0,
                spec: c.source,
                identity: c.identity
            }),
            Err(Error::Pcm(pcm::Error::Precision))
        );
        assert_eq!(
            (p.source_next(), p.output_next(), p.pending_frames()),
            (0, 0, 0)
        );
    }
}

#[test]
fn f32_storage_never_claims_native_f64_or_high_integer_precision() {
    let data = [0.5f32, -0.5];
    for native in [pcm::NativeSample::F64, integer(32), integer(24)] {
        let mut c = config(native, 48000, 48000);
        c.precision = pcm::PrecisionPolicy::ForceF64;
        let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        assert_eq!(
            p.push(Input {
                samples: NativeSamples::F32(pcm::Samples::Interleaved(&data)),
                frames: 1,
                source_start: 0,
                spec: c.source,
                identity: c.identity
            }),
            Err(Error::Pcm(pcm::Error::Precision))
        );
        assert_eq!(p.pending_frames(), 0);
    }
}

#[test]
fn materialized_storage_keeps_shape_identity_and_finiteness_guards() {
    let mut c = config(pcm::NativeSample::F32, 48000, 48000);
    c.precision = pcm::PrecisionPolicy::ForceF64;
    let plan = Plan::new(c).unwrap();
    for malformed in 0..7 {
        let mut p = Pipeline::new(plan.clone()).unwrap();
        let mut actual = c;
        let finite = [0.5, 0.25];
        let nonfinite = [f64::NAN, 0.25];
        let partial = [0.5];
        let excessive = [0.0; 1026];
        let mut start = 0;
        let mut frames = 1;
        let data: &[f64] = match malformed {
            0 => {
                actual.source.native = pcm::NativeSample::F64;
                &finite
            }
            1 => {
                actual.identity.source_generation += 1;
                &finite
            }
            2 => {
                actual.source.organization = pcm::Organization::Planar;
                &finite
            }
            3 => {
                start = 1;
                &finite
            }
            4 => &partial,
            5 => &nonfinite,
            _ => {
                frames = 513;
                &excessive
            }
        };
        let result = p.push(Input {
            samples: NativeSamples::F64(pcm::Samples::Interleaved(data)),
            frames,
            source_start: start,
            spec: actual.source,
            identity: actual.identity,
        });
        assert!(result.is_err());
        assert_eq!((p.source_next(), p.pending_frames()), (0, 0));
        assert!(p.fault().is_some());
    }
    let mut planar = c;
    planar.source.organization = pcm::Organization::Planar;
    let mut p = Pipeline::new(Plan::new(planar).unwrap()).unwrap();
    assert_eq!(
        p.push(Input {
            samples: NativeSamples::F64(pcm::Samples::Interleaved(&[0.0, 0.0])),
            frames: 1,
            source_start: 0,
            spec: planar.source,
            identity: planar.identity
        }),
        Err(Error::Identity)
    );
}

#[test]
fn normalization_is_not_applied_twice_and_headroom_remains_finite() {
    let mut c = config(integer(16), 48000, 48000);
    c.precision = pcm::PrecisionPolicy::ForceF64;
    // Normalized f64 PCM may already include backend-mandatory gain. It is not
    // an endian-decoded raw integer word and must not be divided by 2^31 again.
    let data = [1.25, -1.125, 0.25, -0.5];
    assert_eq!(
        prepared(c, NativeSamples::F64(pcm::Samples::Interleaved(&data)), 2),
        data
    );
    // The original borrowed normalized-I32 padding guard remains in force.
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    assert_eq!(
        p.push(Input {
            samples: NativeSamples::I32(pcm::Samples::Interleaved(&[1, 0])),
            frames: 1,
            source_start: 0,
            spec: c.source,
            identity: c.identity
        }),
        Err(Error::Pcm(pcm::Error::Format))
    );
}

#[test]
fn materialized_ingress_respects_backpressure_cancel_and_epoch_reset() {
    let mut c = config(pcm::NativeSample::F32, 48000, 48000);
    c.precision = pcm::PrecisionPolicy::ForceF64;
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    let samples = [0.25, -0.25];
    let chunk = |c: ConversionConfig, start| Input {
        samples: NativeSamples::F64(pcm::Samples::Interleaved(&samples)),
        frames: 1,
        source_start: start,
        spec: c.source,
        identity: c.identity,
    };
    p.push(chunk(c, 0)).unwrap();
    assert_eq!(p.push(chunk(c, 1)), Err(Error::Busy));
    assert_eq!(p.source_next(), 1);
    p.cancel();
    assert_eq!(p.pending_frames(), 0);
    c.identity.output_epoch += 1;
    p.reset_seek(c.identity, 1).unwrap();
    p.push(chunk(c, 1)).unwrap();
    assert_eq!(p.plan().config().source.native, pcm::NativeSample::F32);
}

#[test]
fn materialized_f64_ingress_adds_no_steady_allocation_or_free() {
    let mut c = config(pcm::NativeSample::F32, 48000, 44100);
    c.precision = pcm::PrecisionPolicy::ForceF64;
    let plan = Plan::new(c).unwrap();
    let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
    let mut p = Pipeline::new(plan).unwrap();
    let data: [f64; 34] = core::array::from_fn(|i| f64::from((i as f32 - 16.0) / 37.0));
    let allocation_watch = AllocationWatch::begin();
    for k in 0..40 {
        p.push(Input {
            samples: NativeSamples::F64(pcm::Samples::Interleaved(&data)),
            frames: 17,
            source_start: k * 17,
            spec: c.source,
            identity: c.identity,
        })
        .unwrap();
        while p.pending_frames() != 0 {
            let token = pool.checkout(p.plan().representation()).unwrap();
            p.publish(&mut pool, &token).unwrap();
            pool.recycle(&token).unwrap();
            drop(token);
        }
    }
    assert_eq!(allocation_watch.finish(), 0);
}

#[test]
fn variant_imports_preserve_legacy_enum_namespace() {
    use kouphonic_processing::NativeSamples::{F32, F64, I32};

    fn same_type<'a>(value: NativeSamples<'a>) -> SuppliedSamples<'a> {
        value
    }
    let f32_pcm = [0.25_f32, -0.5];
    let f64_pcm = [0.25_f64, -0.5];
    let i32_pcm = [0x20000001_i32, -0x20000001];
    let variants = [
        same_type(F32(pcm::Samples::Interleaved(&f32_pcm))),
        same_type(F64(pcm::Samples::Interleaved(&f64_pcm))),
        same_type(I32(pcm::Samples::Interleaved(&i32_pcm))),
    ];
    assert!(matches!(variants[0], SuppliedSamples::F32(_)));
    assert!(matches!(variants[1], SuppliedSamples::F64(_)));
    assert!(matches!(variants[2], SuppliedSamples::I32(_)));
    for (expected, value) in variants.into_iter().enumerate() {
        let actual = match value {
            F32(_) => 0,
            F64(_) => 1,
            I32(_) => 2,
        };
        assert_eq!(actual, expected);
    }
}
