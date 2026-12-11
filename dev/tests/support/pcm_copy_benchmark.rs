//! GPL-3.0-only. Synthetic, source-bound copy control, not a player benchmark.
use super::*;
use std::{hint::black_box, time::Instant};

trait Scalar: pcm::Sample {
    const NATIVE: pcm::NativeSample;
    const ENCODING: pcm::Encoding;
    fn supplied(s: &[Self]) -> SuppliedSamples<'_>;
    fn scratch(s: &mut [Self]) -> pcm::StorageMut<'_>;
}
impl Scalar for f32 {
    const NATIVE: pcm::NativeSample = pcm::NativeSample::F32;
    const ENCODING: pcm::Encoding = pcm::Encoding::Float32;
    fn supplied(s: &[Self]) -> SuppliedSamples<'_> {
        SuppliedSamples::F32(pcm::Samples::Interleaved(s))
    }
    fn scratch(s: &mut [Self]) -> pcm::StorageMut<'_> {
        pcm::StorageMut::F32(s)
    }
}
impl Scalar for f64 {
    const NATIVE: pcm::NativeSample = pcm::NativeSample::F64;
    const ENCODING: pcm::Encoding = pcm::Encoding::Float64;
    fn supplied(s: &[Self]) -> SuppliedSamples<'_> {
        SuppliedSamples::F64(pcm::Samples::Interleaved(s))
    }
    fn scratch(s: &mut [Self]) -> pcm::StorageMut<'_> {
        pcm::StorageMut::F64(s)
    }
}
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}
fn run<T: Scalar>(layout: pcm::Layout) {
    const BLOCK: usize = 512;
    const SUBMISSION: usize = 64;
    const WARMUP: usize = 256;
    const ITERATIONS: usize = 4096;
    const TRIALS: usize = 7;
    let channels = layout.channels();
    let mut c = config(T::NATIVE, 48000, 48000);
    c.source.layout = layout;
    c.output_layout = layout;
    c.encoding = T::ENCODING;
    c.slot_frames = BLOCK;
    c.native_period_frames = SUBMISSION;
    let plan = Plan::new(c).unwrap();
    let pack = plan.pack_plan();
    let mut p = Pipeline::new(plan.clone()).unwrap();
    let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
    // Nonconstant finite values, including signed zero and sub-f32 f64 bits.
    let data: Vec<T> = (0..BLOCK * channels)
        .map(|i| {
            T::from_f64(if i == 0 {
                -0.0
            } else {
                ((i * 73 % 1009) as f64 - 504.0) / 1100.0 + 2f64.powi(-40)
            })
        })
        .collect();
    let mut scratch = vec![T::from_f64(-1234.0); BLOCK * channels];
    let mut bytes = vec![0; SUBMISSION * channels * c.encoding.bytes()];
    let gain = pcm::Gain::new(1.0, false).unwrap();
    let mut start = 0;
    let mut produce = |p: &mut Pipeline, pool: &mut BlockPool| {
        p.push(Input {
            samples: T::supplied(black_box(&data)),
            frames: BLOCK,
            source_start: start,
            spec: c.source,
            identity: c.identity,
        })
        .unwrap();
        start += BLOCK as u64;
        let token = pool.checkout(plan.representation()).unwrap();
        let meta = p.publish(pool, &token).unwrap().unwrap();
        assert_eq!(meta.frames, BLOCK);
        black_box(pool.prepared(&token, c.identity).unwrap());
        pool.recycle(&token).unwrap();
    };
    for _ in 0..WARMUP {
        produce(&mut p, &mut pool);
    }
    let mut push_ns = [0u128; TRIALS];
    for elapsed in &mut push_ns {
        let begin = Instant::now();
        for _ in 0..ITERATIONS {
            produce(&mut p, &mut pool);
        }
        *elapsed = begin.elapsed().as_nanos();
    }
    drop(produce);
    p.push(Input {
        samples: T::supplied(&data),
        frames: BLOCK,
        source_start: start,
        spec: c.source,
        identity: c.identity,
    })
    .unwrap();
    let token = pool.checkout(plan.representation()).unwrap();
    let meta = p.publish(&mut pool, &token).unwrap().unwrap();
    let block = pool.prepared(&token, c.identity).unwrap();
    // Observe actual destination writes for ONE 64-frame subrange: all source
    // values differ from sentinel. Repeat this geometry for eight submissions.
    pack.pack_range(
        block,
        c.identity,
        64,
        SUBMISSION,
        T::scratch(&mut scratch),
        gain,
        false,
        &mut bytes,
    )
    .unwrap();
    let touched = scratch.iter().filter(|v| v.to_f64() != -1234.0).count();
    let mut digest_bytes = vec![0; BLOCK * channels * c.encoding.bytes()];
    for offset in (0..meta.frames).step_by(SUBMISSION) {
        pack.pack_range(
            block,
            c.identity,
            offset,
            SUBMISSION,
            T::scratch(&mut scratch),
            gain,
            false,
            &mut bytes,
        )
        .unwrap();
        let begin = offset * channels * c.encoding.bytes();
        digest_bytes[begin..begin + bytes.len()].copy_from_slice(&bytes);
    }
    let digest = hash(&digest_bytes);
    let mut submit = || {
        for offset in (0..meta.frames).step_by(SUBMISSION) {
            black_box(
                pack.pack_range(
                    black_box(block),
                    c.identity,
                    offset,
                    SUBMISSION,
                    T::scratch(black_box(&mut scratch)),
                    black_box(gain),
                    false,
                    black_box(&mut bytes),
                )
                .unwrap(),
            );
            black_box(&bytes);
        }
    };
    for _ in 0..WARMUP {
        submit();
    }
    let mut pack_ns = [0u128; TRIALS];
    for elapsed in &mut pack_ns {
        let begin = Instant::now();
        for _ in 0..ITERATIONS {
            submit();
        }
        *elapsed = begin.elapsed().as_nanos();
    }
    println!(
        "PCM_COPY {{\"scalar\":\"{}\",\"channels\":{},\"block_frames\":{},\"submission_frames\":{},\"submissions_per_block\":{},\"samples_per_block\":{},\"observed_scratch_writes_per_submission\":{},\"logical_range_copy_samples_per_block\":{},\"iterations\":{},\"warmup\":{},\"digest\":\"{:016x}\",\"push_publish_ns\":{:?},\"pack_ns\":{:?}}}",
        std::any::type_name::<T>(),
        channels,
        meta.frames,
        SUBMISSION,
        meta.frames / SUBMISSION,
        meta.frames * channels,
        touched,
        touched * (meta.frames / SUBMISSION),
        ITERATIONS,
        WARMUP,
        digest,
        push_ns,
        pack_ns
    );
    pool.recycle(&token).unwrap();
}

#[test]
#[ignore = "Explicit matched Release synthetic copy measurement only"]
fn measured_copy_geometry() {
    for layout in [
        pcm::Conventional::Mono.layout(),
        pcm::Conventional::Stereo.layout(),
        pcm::Conventional::SevenOne.layout(),
    ] {
        run::<f32>(layout);
        run::<f64>(layout);
    }
}
