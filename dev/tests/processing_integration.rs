//! GPL-3.0-only. New composition controls; accepted DSP gates are source-bound.
#[path = "support/processing_channel_map.rs"]
mod channel_map_controls;
#[path = "support/eq_ramp_work.rs"]
mod eq_ramp_work;
#[path = "support/eq_response_compile.rs"]
mod eq_response_compile;
#[path = "support/f32_startup_20261024.rs"]
mod f32_startup;
#[path = "support/f64_startup_20261024.rs"]
mod f64_startup;
#[path = "support/processing_ingress.rs"]
mod ingress_repair;
#[path = "support/integer_startup_20261024.rs"]
mod integer_startup;
#[path = "support/pcm_copy_benchmark.rs"]
mod pcm_copy_benchmark;
#[path = "support/pcm_copy_controls.rs"]
mod pcm_copy_controls;
use kouphonic_pcm_core as pcm;
use kouphonic_processing::*;
use kouphonic_resampler as src;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Watch;
thread_local! {
    static ALLOCATION_EVENTS: Cell<Option<usize>> = const { Cell::new(None) };
}

struct AllocationWatch;
impl AllocationWatch {
    fn begin() -> Self {
        ALLOCATION_EVENTS.with(|events| {
            assert!(events.get().is_none(), "Allocation measurement already active");
            events.set(Some(0));
        });
        Self
    }

    fn finish(self) -> usize {
        ALLOCATION_EVENTS.with(|events| events.take().expect("Active allocation measurement"))
    }
}
impl Drop for AllocationWatch {
    fn drop(&mut self) {
        ALLOCATION_EVENTS.with(|events| events.set(None));
    }
}

fn record_allocation() {
    // The measured work is synchronous on the test's thread. Ignore allocations
    // from libtest and other test threads, including during their TLS teardown.
    let _ = ALLOCATION_EVENTS.try_with(|events| {
        if let Some(count) = events.get() {
            events.set(Some(count.saturating_add(1)));
        }
    });
}
unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_allocation();
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        record_allocation();
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        record_allocation();
        unsafe { System.realloc(ptr, layout, new) }
    }
}
#[global_allocator]
static ALLOC: Watch = Watch;

fn config(native: pcm::NativeSample, source_rate: u32, output_rate: u32) -> ConversionConfig {
    ConversionConfig {
        source: pcm::StreamSpec {
            rate: source_rate,
            layout: pcm::Conventional::Stereo.layout(),
            native,
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: None,
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Unavailable,
            timebase: pcm::Rational::new(1, source_rate as u64).unwrap(),
            revision: 4,
        },
        identity: pcm::Identity {
            source: 77,
            spec_revision: 4,
            output_epoch: 1,
            segment: 6,
            ..Default::default()
        },
        output_rate,
        output_layout: pcm::Conventional::Stereo.layout(),
        encoding: pcm::Encoding::Float64,
        precision: pcm::PrecisionPolicy::Adaptive,
        explicit_f64_stage: false,
        include_lfe: pcm::IncludeLfe::Off,
        lossless_integer_decoder: false,
        ordinary_eq: false,
        phase: FramePhase::ZERO,
        slot_frames: 127,
        native_period_frames: 64,
    }
}
fn integer(bits: u8) -> pcm::NativeSample {
    pcm::NativeSample::Integer(pcm::IntegerSpec::new(32, bits, true, pcm::Alignment::Left).unwrap())
}
fn input<'a>(c: ConversionConfig, data: &'a [f64], start: u64) -> Input<'a> {
    Input {
        samples: NativeSamples::F64(pcm::Samples::Interleaved(data)),
        frames: data.len() / c.source.layout.channels(),
        source_start: start,
        spec: c.source,
        identity: c.identity,
    }
}
fn markers(frames: usize, channels: usize) -> Vec<f64> {
    (0..frames * channels)
        .map(|i| ((i * 73 % 1009) as f64 - 504.0) / 1100.0)
        .collect()
}
fn drain(
    p: &mut Pipeline,
    pool: &mut BlockPool,
    data: &mut Vec<f64>,
    metas: &mut Vec<pcm::BlockMeta>,
) {
    while p.pending_frames() != 0 {
        let token = pool.checkout(p.plan().representation()).unwrap();
        let meta = p.publish(pool, &token).unwrap().unwrap();
        let block = pool.prepared(&token, meta.identity).unwrap();
        match block.samples().unwrap() {
            pcm::PreparedView::F64(v) => {
                let mut s = vec![0.0; meta.frames * meta.layout.channels()];
                v.copy_interleaved(&mut s).unwrap();
                data.extend(s);
            }
            pcm::PreparedView::F32(v) => {
                let mut s = vec![0.0; meta.frames * meta.layout.channels()];
                v.copy_interleaved(&mut s).unwrap();
                data.extend(s.into_iter().map(f64::from));
            }
            _ => panic!("float collector"),
        }
        metas.push(meta);
        pool.recycle(&token).unwrap();
    }
}
fn collect(
    c: ConversionConfig,
    data: &[f64],
    chunks: &[usize],
    seek: Option<u64>,
) -> (Vec<f64>, Vec<pcm::BlockMeta>, FrameAdvance) {
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    let mut pool = BlockPool::new(p.plan().pool_plan()).unwrap();
    let mut c = c;
    let mut start = 0;
    if let Some(target) = seek {
        c.identity.output_epoch += 1;
        start = p.reset_seek(c.identity, target).unwrap().source_anchor as usize;
    }
    let channels = c.source.layout.channels();
    let f32data: Vec<f32> = data.iter().map(|v| *v as f32).collect();
    let mut out = Vec::new();
    let mut metas = Vec::new();
    let mut i = 0;
    while start < data.len() / channels {
        let n = chunks[i % chunks.len()].min(data.len() / channels - start);
        i += 1;
        let samples = if c.source.native == pcm::NativeSample::F32 {
            NativeSamples::F32(pcm::Samples::Interleaved(
                &f32data[start * channels..(start + n) * channels],
            ))
        } else {
            NativeSamples::F64(pcm::Samples::Interleaved(
                &data[start * channels..(start + n) * channels],
            ))
        };
        p.push(Input {
            samples,
            frames: n,
            source_start: start as u64,
            spec: c.source,
            identity: c.identity,
        })
        .unwrap();
        start += n;
        drain(&mut p, &mut pool, &mut out, &mut metas);
    }
    let mut done = false;
    for _ in 0..33 {
        done = p
            .finish_after_verified_eof(c.identity, start as u64)
            .unwrap();
        drain(&mut p, &mut pool, &mut out, &mut metas);
        if done {
            break;
        }
    }
    assert!(done);
    (out, metas, p.completion().unwrap().unwrap())
}

#[test]
fn identity_float_bits_permutation_insertion_and_final_pack() {
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        let mut c = config(native, 48000, 48000);
        c.output_layout = pcm::Conventional::SevenOne.layout();
        let data = [-0.0, 0.25, 0.5, -0.125];
        let (out, meta, budget) = collect(c, &data, &[1, 1], None);
        assert_eq!(budget.frames, 2);
        assert_eq!(meta.len(), 2);
        assert_eq!(out[0].to_bits(), (-0.0f64).to_bits());
        assert_eq!(out[1], 0.25);
        for row in out.as_chunks::<8>().0 {
            for &v in &row[2..] {
                assert_eq!(v.to_bits(), 0);
            }
        }
    }
    let mut c = config(pcm::NativeSample::F64, 48000, 48000);
    c.output_layout = pcm::Layout::new(&[pcm::Speaker::Fr, pcm::Speaker::Fl]).unwrap();
    let (out, _, _) = collect(c, &[0.125, 0.25], &[1], None);
    assert_eq!(out, [0.25, 0.125]);
}

#[test]
fn native_precision_and_forced_f64_first_storage() {
    for (native, force) in [
        (pcm::NativeSample::F64, false),
        (pcm::NativeSample::F32, true),
        (integer(32), false),
        (integer(24), true),
    ] {
        let mut c = config(native, 48000, 48000);
        if force {
            c.precision = pcm::PrecisionPolicy::ForceF64;
        }
        let plan = Plan::new(c).unwrap();
        assert_eq!(plan.representation(), pcm::Representation::F64);
        let mut p = Pipeline::new(plan).unwrap();
        let mut pool = BlockPool::new(p.plan().pool_plan()).unwrap();
        let floats = [0.5 + 2.0f64.powi(-40), -0.25];
        let f32s = [0.3f32, -0.4];
        let ints = [0x40000100, -0x40000100];
        let samples = match native {
            pcm::NativeSample::F32 => NativeSamples::F32(pcm::Samples::Interleaved(&f32s)),
            pcm::NativeSample::F64 => NativeSamples::F64(pcm::Samples::Interleaved(&floats)),
            _ => NativeSamples::I32(pcm::Samples::Interleaved(&ints)),
        };
        p.push(Input {
            samples,
            frames: 1,
            source_start: 0,
            spec: c.source,
            identity: c.identity,
        })
        .unwrap();
        let t = pool.checkout(p.plan().representation()).unwrap();
        p.publish(&mut pool, &t).unwrap();
        let b = pool.prepared(&t, c.identity).unwrap();
        let pcm::PreparedView::F64(v) = b.samples().unwrap() else {
            panic!()
        };
        let mut actual = [0.0; 2];
        v.copy_interleaved(&mut actual).unwrap();
        let expected = match native {
            pcm::NativeSample::F32 => f64::from(f32s[0]),
            pcm::NativeSample::F64 => floats[0],
            _ => f64::from(ints[0]) / 2147483648.0,
        };
        assert_eq!(actual[0].to_bits(), expected.to_bits());
        let mut bytes = [0; 16];
        p.plan()
            .pack_plan()
            .pack(
                b,
                c.identity,
                pcm::Gain::new(1.0, false).unwrap(),
                false,
                &mut bytes,
            )
            .unwrap();
        assert_eq!(f64::from_le_bytes(bytes[..8].try_into().unwrap()), expected);
    }
}

#[test]
fn integer_exact_route_rechecks_live_gain_mute_and_ramp() {
    let mut c = config(integer(32), 48000, 48000);
    c.encoding = pcm::Encoding::Pcm32;
    c.lossless_integer_decoder = true;
    c.output_layout = pcm::Conventional::SevenOne.layout();
    let plan = Plan::new(c).unwrap();
    assert_eq!(
        plan.representation(),
        pcm::Representation::I32 { valid_bits: 32 }
    );
    let pack = plan.pack_plan();
    let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
    let mut p = Pipeline::new(plan).unwrap();
    let raw = [1073741825i32, -1073741825];
    p.push(Input {
        samples: NativeSamples::I32(pcm::Samples::Interleaved(&raw)),
        frames: 1,
        source_start: 0,
        spec: c.source,
        identity: c.identity,
    })
    .unwrap();
    let t = pool.checkout(p.plan().representation()).unwrap();
    p.publish(&mut pool, &t).unwrap();
    let b = pool.prepared(&t, c.identity).unwrap();
    let mut bytes = [0xa5; 32];
    pack.pack(
        b,
        c.identity,
        pcm::Gain::new(1.0, false).unwrap(),
        false,
        &mut bytes,
    )
    .unwrap();
    assert_eq!(i32::from_le_bytes(bytes[..4].try_into().unwrap()), raw[0]);
    assert_eq!(&bytes[8..], &[0; 24]);
    pack.pack(
        b,
        c.identity,
        pcm::Gain::new(0.5, false).unwrap(),
        false,
        &mut bytes,
    )
    .unwrap();
    assert_eq!(
        i32::from_le_bytes(bytes[..4].try_into().unwrap()),
        536870913
    );
    pack.pack(
        b,
        c.identity,
        pcm::Gain::new(1.0, true).unwrap(),
        true,
        &mut bytes,
    )
    .unwrap();
    assert_eq!(bytes, [0; 32]);
    c.precision = pcm::PrecisionPolicy::ForceF64;
    assert_eq!(
        Plan::new(c).unwrap().representation(),
        pcm::Representation::F64
    );
}

#[test]
fn nonidentity_f32_f64_chunk_boundaries_and_phase_counts() {
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        for (a, b) in [(44100, 48000), (48000, 44100), (8000, 384000)] {
            let mut c = config(native, a, b);
            c.phase = FramePhase::new(13, 147).unwrap();
            let data = markers(1031, 2);
            let (x, m, q) = collect(c, &data, &[512], None);
            let (y, _, r) = collect(c, &data, &[1, 127, 511, 3, 257], None);
            assert_eq!(x, y);
            assert_eq!(q, r);
            assert_eq!(x.len() as u64 / 2, q.frames);
            assert_eq!(q, c.phase.advance(1031, a, b).unwrap());
            for pair in m.windows(2) {
                assert_eq!(
                    pair[0].output_span.end().unwrap(),
                    pair[1].output_span.start
                );
            }
            for meta in m {
                assert_eq!(meta.output_phase.numerator(), 13);
                assert_eq!(meta.output_phase.denominator(), 147);
            }
        }
    }
}

#[test]
fn downmix_precedes_src_exact_composition_reference() {
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        let mut c = config(native, 48000, 44100);
        c.source.layout = pcm::Conventional::FiveOneSide.layout();
        c.include_lfe = pcm::IncludeLfe::On;
        let data = markers(1037, 6);
        let (actual, _, _) = collect(c, &data, &[97, 512, 3], None);
        let mut mapped = vec![0.0; 1037 * 2];
        if native == pcm::NativeSample::F64 {
            let matrix =
                pcm::Matrix::<f64>::new(c.source.layout, c.output_layout, c.include_lfe).unwrap();
            matrix
                .apply(
                    pcm::PcmView::new(pcm::Samples::Interleaved(&data), 1037, c.source.layout)
                        .unwrap(),
                    &mut mapped,
                )
                .unwrap();
        } else {
            let raw: Vec<f32> = data.iter().map(|n| *n as f32).collect();
            let mut output = vec![0.0f32; 1037 * 2];
            pcm::Matrix::<f32>::new(c.source.layout, c.output_layout, c.include_lfe)
                .unwrap()
                .apply(
                    pcm::PcmView::new(pcm::Samples::Interleaved(&raw), 1037, c.source.layout)
                        .unwrap(),
                    &mut output,
                )
                .unwrap();
            for (dest, src) in mapped.iter_mut().zip(output) {
                *dest = f64::from(src);
            }
        }
        let mut identity = c;
        identity.source.layout = c.output_layout;
        let (expected, _, _) = collect(identity, &mapped, &[512], None);
        assert_eq!(actual, expected);
    }
    // SRC processes the actual target planes, including positive-zero inserted
    // channels. A high ratio forces output splitting across many reused slots.
    let mut c = config(pcm::NativeSample::F64, 8000, 384000);
    c.output_layout = pcm::Conventional::SevenOne.layout();
    let (out, _, _) = collect(c, &markers(17, 2), &[7, 10], None);
    for row in out.as_chunks::<8>().0 {
        for value in &row[2..] {
            assert_eq!(value.to_bits(), 0);
        }
    }
}

#[test]
fn integer_precision_conversion_composes_with_src() {
    for (bits, policy) in [
        (24, pcm::PrecisionPolicy::Adaptive),
        (24, pcm::PrecisionPolicy::ForceF64),
        (32, pcm::PrecisionPolicy::Adaptive),
    ] {
        let mut c = config(integer(bits), 44100, 48000);
        c.precision = policy;
        let plan = Plan::new(c).unwrap();
        let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
        let mut p = Pipeline::new(plan.clone()).unwrap();
        let raw: Vec<i32> = (0..1034)
            .map(|i| {
                let v = (i * 9191 % 1000001) - 500000;
                if bits == 24 { v << 8 } else { v }
            })
            .collect();
        let mut values = Vec::new();
        let mut metas = Vec::new();
        for start in [0, 512] {
            let n = 512.min(517 - start);
            p.push(Input {
                samples: NativeSamples::I32(pcm::Samples::Interleaved(
                    &raw[start * 2..(start + n) * 2],
                )),
                frames: n,
                source_start: start as u64,
                spec: c.source,
                identity: c.identity,
            })
            .unwrap();
            drain(&mut p, &mut pool, &mut values, &mut metas);
        }
        for _ in 0..33 {
            let done = p.finish_after_verified_eof(c.identity, 517).unwrap();
            drain(&mut p, &mut pool, &mut values, &mut metas);
            if done {
                break;
            }
        }
        assert!(p.completion().unwrap().is_some());
        c.source.native = if plan.representation() == pcm::Representation::F64 {
            pcm::NativeSample::F64
        } else {
            pcm::NativeSample::F32
        };
        let float: Vec<f64> = raw.iter().map(|n| f64::from(*n) / 2147483648.0).collect();
        let (expected, _, _) = collect(c, &float, &[512], None);
        assert_eq!(values, expected);
    }
}

#[test]
fn zero_short_partial_eof_and_exact_extent_failure() {
    for n in [0, 1, 7, 511, 512, 513] {
        for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
            for (a, b) in [(48000, 48000), (44100, 48000), (384000, 8000)] {
                let mut c = config(native, a, b);
                c.source.exact_presentation_total = Some(n as u64);
                let (out, _, budget) = collect(c, &markers(n, 2), &[123, 512], None);
                assert_eq!(out.len() as u64 / 2, budget.frames);
            }
        }
    }
    let mut c = config(pcm::NativeSample::F64, 48000, 44100);
    c.source.exact_presentation_total = Some(10);
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    assert_eq!(
        p.finish_after_verified_eof(c.identity, 0),
        Err(Error::Extent)
    );
    p.cancel();
    assert_eq!(p.fault(), Some(Error::Extent));
}

#[test]
fn complete_anchor_handoff_reproduces_retained_origin_suffix() {
    let mut c = config(pcm::NativeSample::F64, 384000, 8000);
    c.source.layout = pcm::Conventional::Mono.layout();
    c.output_layout = c.source.layout;
    let mut data = vec![0.0; 8193];
    data[2760] = 0.25;
    let (origin, _, _) = collect(c, &data, &[512], None);
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    let s = p.seek_plan(4840).unwrap();
    assert_eq!(s.source_anchor, 2736);
    assert!(s.preroll_frames <= s.max_preroll_frames);
    let (suffix, metas, budget) = collect(c, &data, &[107, 512], Some(4840));
    assert_eq!(suffix, &origin[s.output_target as usize..]);
    assert_eq!(suffix.len(), 70);
    assert_eq!(metas[0].output_span.start, 100);
    assert_eq!(metas[0].presentation.start, 4800);
    assert_eq!(budget.frames, 170);
    c.identity.output_epoch += 1;
    p.reset_seek(c.identity, 4840).unwrap();
    assert_eq!(
        p.push(input(c, &data[4840..4841], 4840)),
        Err(Error::Discontinuity)
    );
    assert_eq!(p.pending_frames(), 0);
}

#[test]
fn phase_carry_and_explicit_seek_reset_requirements() {
    let a = config(pcm::NativeSample::F64, 44100, 48000);
    let (_, _, first) = collect(a, &markers(37, 2), &[37], None);
    let mut b = config(pcm::NativeSample::F64, 32000, 48000);
    b.phase = first.next;
    let (_, _, second) = collect(b, &markers(19, 2), &[19], None);
    assert_eq!(first.frames + second.frames, 68);
    let mut p = Pipeline::new(Plan::new(b).unwrap()).unwrap();
    b.identity.output_epoch += 1;
    assert_eq!(
        p.reset_seek(b.identity, 3).err(),
        Some(Error::PhaseResetRequiresSetup)
    );
    assert_eq!(p.source_next(), 0);
    let huge = FramePhase::new(1, u128::MAX).unwrap();
    b.phase = huge;
    assert!(matches!(
        Plan::new(b),
        Err(Error::Src(src::Fault::HandoffPhaseLimit))
    ));
    // Identity never constructs a grid or loses a carried phase. This fraction
    // is valid in the accepted identity/count path despite its huge denominator.
    b.source.rate = b.output_rate;
    let huge = FramePhase::new(1, u128::MAX / 2).unwrap();
    b.phase = huge;
    let (out, meta, retained) = collect(b, &[0.25, 0.5], &[1], None);
    assert_eq!(out, [0.25, 0.5]);
    assert_eq!(retained.next, huge);
    assert_eq!(
        meta[0].presentation,
        pcm::FrameSpan {
            start: 0,
            frames: 1
        }
    );
    assert_eq!(meta[0].output_phase, pcm::Fraction::ZERO);
}

#[test]
fn native_planar_shapes_and_integer_normalization_contract() {
    let mut c = config(integer(32), 48000, 48000);
    c.source.organization = pcm::Organization::Planar;
    let plan = Plan::new(c).unwrap();
    let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
    let mut p = Pipeline::new(plan).unwrap();
    let left = [1073741825i32, 536870913];
    let right = [-1073741825, -536870913];
    let planes: [&[i32]; 2] = [&left, &right];
    p.push(Input {
        samples: NativeSamples::I32(pcm::Samples::Planar(&planes)),
        frames: 2,
        source_start: 0,
        spec: c.source,
        identity: c.identity,
    })
    .unwrap();
    let mut values = Vec::new();
    let mut metas = Vec::new();
    drain(&mut p, &mut pool, &mut values, &mut metas);
    assert_eq!(
        values,
        [
            f64::from(left[0]) / 2147483648.0,
            f64::from(right[0]) / 2147483648.0,
            f64::from(left[1]) / 2147483648.0,
            f64::from(right[1]) / 2147483648.0
        ]
    );
    let mut bad = config(integer(24), 48000, 48000);
    bad.source.organization = pcm::Organization::Planar;
    let mut p = Pipeline::new(Plan::new(bad).unwrap()).unwrap();
    assert_eq!(
        p.push(Input {
            samples: NativeSamples::I32(pcm::Samples::Planar(&planes)),
            frames: 2,
            source_start: 0,
            spec: bad.source,
            identity: bad.identity
        }),
        Err(Error::Pcm(pcm::Error::Format))
    );
    assert_eq!(p.pending_frames(), 0);
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    assert_eq!(
        p.push(Input {
            samples: NativeSamples::I32(pcm::Samples::Interleaved(&left)),
            frames: 1,
            source_start: 0,
            spec: c.source,
            identity: c.identity
        }),
        Err(Error::Identity)
    );
}

#[test]
fn cancellation_reset_fences_pending_and_prepared_and_reconfigure() {
    let c = config(pcm::NativeSample::F64, 48000, 48000);
    let plan = Plan::new(c).unwrap();
    let oldpack = plan.pack_plan();
    let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
    let mut p = Pipeline::new(plan).unwrap();
    p.push(input(c, &[0.5, 0.25, 0.125, 0.0625], 0)).unwrap();
    let t = pool.checkout(p.plan().representation()).unwrap();
    p.publish(&mut pool, &t).unwrap();
    p.push(input(c, &[0.4, 0.2], 2)).unwrap();
    assert_eq!(p.pending_frames(), 1);
    p.cancel();
    assert_eq!(p.pending_frames(), 0);
    assert_eq!(p.publish(&mut pool, &t), Err(Error::Canceled));
    let mut new = c;
    new.identity.output_epoch += 1;
    let s = p.reset_seek(new.identity, 1).unwrap();
    assert_eq!(s.source_anchor, 1);
    let mut bytes = [0xa5; 32];
    assert_eq!(
        oldpack.pack(
            pool.prepared(&t, c.identity).unwrap(),
            new.identity,
            pcm::Gain::new(1.0, false).unwrap(),
            false,
            &mut bytes
        ),
        Err(Error::Identity)
    );
    assert_eq!(bytes, [0xa5; 32]);
    pool.recycle(&t).unwrap();
    p.push(input(new, &[0.1, 0.2], 1)).unwrap();
    let u = pool.checkout(p.plan().representation()).unwrap();
    let meta = p.publish(&mut pool, &u).unwrap().unwrap();
    assert_eq!(meta.output_span.start, 1);
    assert!(pool.prepared(&t, c.identity).is_err());
    // Reconfiguration uses a new worker owner/brand after output ACK, not mutation
    // of an active processor or queue-time format substitution.
    let newplan = Plan::new(new).unwrap();
    let mut replacement = BlockPool::new(newplan.pool_plan()).unwrap();
    assert!(replacement.recycle(&u).is_err());
}

#[test]
fn backpressure_pool_mismatch_and_reused_storage_preserve_pending() {
    let mut c = config(integer(24), 48000, 48000);
    c.lossless_integer_decoder = true;
    c.encoding = pcm::Encoding::Pcm32;
    c.slot_frames = 1;
    let plan = Plan::new(c).unwrap();
    let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
    let mut p = Pipeline::new(plan).unwrap();
    let raw = [0x12345600, 0x23456700, 0x34567800, 0x45678900];
    let make = |start| Input {
        samples: NativeSamples::I32(pcm::Samples::Interleaved(&raw)),
        frames: 2,
        source_start: start,
        spec: c.source,
        identity: c.identity,
    };
    p.push(make(0)).unwrap();
    assert_eq!(p.push(make(2)), Err(Error::Busy));
    let tokens: Vec<_> = (0..8)
        .map(|_| pool.checkout(p.plan().representation()).unwrap())
        .collect();
    assert!(matches!(
        pool.checkout(p.plan().representation()),
        Err(pcm::Error::PoolFull)
    ));
    let mut wrong = BlockPool::new(
        pcm::PoolPlan::new(
            c.output_layout,
            c.output_rate,
            [pcm::Representation::I32 { valid_bits: 32 }; 8],
            1,
        )
        .unwrap(),
    )
    .unwrap();
    let bad = wrong
        .checkout(pcm::Representation::I32 { valid_bits: 32 })
        .unwrap();
    assert_eq!(
        p.publish(&mut wrong, &bad),
        Err(Error::Pcm(pcm::Error::Precision))
    );
    assert_eq!(p.pending_frames(), 2);
    assert_eq!(p.output_next(), 0);
    assert!(wrong.prepared(&bad, c.identity).is_err());
    for (i, t) in tokens[..2].iter().enumerate() {
        let meta = p.publish(&mut pool, t).unwrap().unwrap();
        assert_eq!(meta.frames, 1);
        assert_eq!(meta.output_span.start, i as u64);
    }
    assert_eq!(p.pending_frames(), 0);
    for t in &tokens {
        pool.recycle(t).unwrap();
    }
    p.push(make(2)).unwrap();
    let t = pool.checkout(p.plan().representation()).unwrap();
    p.publish(&mut pool, &t).unwrap();
    assert!(pool.prepared(&tokens[0], c.identity).is_err());
}

#[test]
fn budget_format_frame_and_nonfinite_controls() {
    let c = config(pcm::NativeSample::F64, 48000, 48000);
    for mutate in [0, 1, 2, 3, 4] {
        let mut bad = c;
        match mutate {
            0 => bad.slot_frames = usize::MAX,
            1 => bad.native_period_frames = usize::MAX,
            2 => bad.output_rate = 7349,
            3 => bad.ordinary_eq = true,
            _ => bad.identity.spec_revision = 0,
        }
        assert!(Plan::new(bad).is_err());
    }
    let mut eight = c;
    eight.output_layout = pcm::Conventional::SevenOne.layout();
    eight.output_rate = 384000;
    eight.slot_frames = 4096;
    let p = Plan::new(eight).unwrap();
    assert_eq!(p.resources().prepared_pool_bytes, 2 * 1024 * 1024);
    eight.slot_frames = 4097;
    assert!(Plan::new(eight).is_err());
    let mut slow = c;
    slow.output_rate = 8000;
    slow.slot_frames = 501;
    assert!(Plan::new(slow).is_err());
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    assert_eq!(
        p.push(input(c, &[f64::NAN, 0.0], 0)),
        Err(Error::Pcm(pcm::Error::NonFinite))
    );
    assert_eq!(p.pending_frames(), 0);
    assert!(p.push(input(c, &[0.0; 2], 0)).is_err());
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    assert_eq!(
        p.push(input(c, &[0.0; 1026], 0)),
        Err(Error::Src(src::Fault::ChunkLimit))
    );
}

#[test]
fn native_submission_slices_pack_with_fresh_gain_and_epoch() {
    let c = config(pcm::NativeSample::F64, 48000, 48000);
    let plan = Plan::new(c).unwrap();
    let pack = plan.pack_plan();
    let mut p = Pipeline::new(plan.clone()).unwrap();
    let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
    p.push(input(c, &[0.5, 0.25, 0.125, 0.0625], 0)).unwrap();
    let t = pool.checkout(plan.representation()).unwrap();
    p.publish(&mut pool, &t).unwrap();
    let block = pool.prepared(&t, c.identity).unwrap();
    let mut scratch = [0.0; 254];
    let mut bytes = [0xa5; 16];
    pack.pack_range(
        block,
        c.identity,
        1,
        1,
        pcm::StorageMut::F64(&mut scratch),
        pcm::Gain::new(0.5, false).unwrap(),
        false,
        &mut bytes,
    )
    .unwrap();
    assert_eq!(f64::from_le_bytes(bytes[..8].try_into().unwrap()), 0.0625);
    bytes.fill(0xa5);
    assert!(
        pack.pack_range(
            block,
            c.identity,
            usize::MAX,
            1,
            pcm::StorageMut::F64(&mut scratch),
            pcm::Gain::new(1.0, false).unwrap(),
            false,
            &mut bytes
        )
        .is_err()
    );
    assert_eq!(bytes, [0xa5; 16]);
    assert!(
        pack.pack_range(
            block,
            c.identity,
            0,
            1,
            pcm::StorageMut::F64(&mut [0.0; 1]),
            pcm::Gain::new(1.0, false).unwrap(),
            false,
            &mut bytes
        )
        .is_err()
    );
    assert_eq!(bytes, [0xa5; 16]);
}

#[test]
fn steady_operations_allocate_reallocate_and_free_nothing() {
    // Serial test runner required. Setup, assertion formatting, final tokens and
    // pool/processor destruction deliberately happen outside the watched region.
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64, integer(32)] {
        let mut c = config(native, 48000, 44100);
        c.native_period_frames = 128;
        if matches!(native, pcm::NativeSample::Integer(_)) {
            c.output_rate = 48000;
            c.encoding = pcm::Encoding::Pcm32;
            c.lossless_integer_decoder = true;
        }
        let plan = Plan::new(c).unwrap();
        let pack = plan.pack_plan();
        let mut p = Pipeline::new(plan.clone()).unwrap();
        let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
        let f32s = [0.25f32; 1024];
        let f64s = [0.25f64; 1024];
        let ints = [0x40000001i32; 1024];
        let mut bytes = [0u8; 8192];
        let mut scratch32 = [0.0f32; 254];
        let mut scratch64 = [0.0f64; 254];
        let mut scratchint = [0i32; 254];
        let allocation_watch = AllocationWatch::begin();
        for k in 0..12 {
            let samples = match native {
                pcm::NativeSample::F32 => NativeSamples::F32(pcm::Samples::Interleaved(&f32s)),
                pcm::NativeSample::F64 => NativeSamples::F64(pcm::Samples::Interleaved(&f64s)),
                _ => NativeSamples::I32(pcm::Samples::Interleaved(&ints)),
            };
            p.push(Input {
                samples,
                frames: 512,
                source_start: k * 512,
                spec: c.source,
                identity: c.identity,
            })
            .unwrap();
            while p.pending_frames() != 0 {
                let t = pool.checkout(plan.representation()).unwrap();
                let meta = p.publish(&mut pool, &t).unwrap().unwrap();
                let b = pool.prepared(&t, c.identity).unwrap();
                let scratch = match native {
                    pcm::NativeSample::F32 => pcm::StorageMut::F32(&mut scratch32),
                    pcm::NativeSample::F64 => pcm::StorageMut::F64(&mut scratch64),
                    _ => pcm::StorageMut::I32(&mut scratchint),
                };
                pack.pack_range(
                    b,
                    c.identity,
                    0,
                    meta.frames,
                    scratch,
                    pcm::Gain::new(0.2, false).unwrap(),
                    false,
                    &mut bytes[..meta.frames * 2 * c.encoding.bytes()],
                )
                .unwrap();
                pool.recycle(&t).unwrap();
                drop(t);
            }
        }
        // EOF/drain and repeated completed EOF calls also use only fixed storage.
        for _ in 0..33 {
            let done = p.finish_after_verified_eof(c.identity, 12 * 512).unwrap();
            while p.pending_frames() != 0 {
                let t = pool.checkout(plan.representation()).unwrap();
                let meta = p.publish(&mut pool, &t).unwrap().unwrap();
                let b = pool.prepared(&t, c.identity).unwrap();
                pack.pack(
                    b,
                    c.identity,
                    pcm::Gain::new(0.2, false).unwrap(),
                    false,
                    &mut bytes[..meta.frames * 2 * c.encoding.bytes()],
                )
                .unwrap();
                pool.recycle(&t).unwrap();
                drop(t);
            }
            if done {
                break;
            }
        }
        assert!(p.completion().unwrap().is_some());
        assert!(p.finish_after_verified_eof(c.identity, 12 * 512).unwrap());
        p.cancel();
        let mut id = c.identity;
        id.output_epoch += 1;
        p.reset_seek(id, 0).unwrap();
        assert_eq!(allocation_watch.finish(), 0);
    }
}

#[path = "support/gate_b_20261024.rs"]
mod gate_b;
