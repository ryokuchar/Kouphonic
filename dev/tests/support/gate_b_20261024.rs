//! GPL-3.0-only. Gate B child of dev/tests/processing_integration.rs; synthetic scope.
//! Uses parent config/integer/drain helpers. No startup admission or audio device.
use super::*;

#[path = "gate_b_imaging_20261024.rs"]
mod imaging;

const ROUTES: [(u32, u8); 2] = [(96000, 24), (44100, 16)];
const LENGTHS: [usize; 14] = [
    0, 1, 2, 7, 146, 147, 148, 255, 256, 257, 511, 512, 513, 10001,
];

fn raw(n: usize, bits: u8) -> Vec<i32> {
    let top = 1_i64 << (bits - 1);
    let edge = [-top, top - 1, -1, 0, 1, -top + 1, top - 2, 0];
    (0..n * 2)
        .map(|j| {
            let i = j / 2;
            let c = j % 2;
            let v = if i < 8 {
                edge[(i + c * 3) % 8]
            } else if [146, 147, 148, 511, 512, 513].contains(&i) || i + 3 >= n {
                (top / 2 - 1) * if (i + c) % 2 == 1 { 1 } else { -1 }
            } else {
                (i as i64 * 104729 + c as i64 * 32452843) % (top * 2) - top
            };
            (v << (32 - bits)) as i32
        })
        .collect()
}

// Independent closed arithmetic for these two ratios, no FramePhase::advance.
fn expected(n: u64, rate: u32, q: FramePhase) -> (u64, u128, u128) {
    let (qn, qd) = q.parts();
    let (a, b) = if rate == 96000 {
        (1_u128, 2_u128)
    } else {
        (160, 147)
    };
    let num = qn * b + u128::from(n) * a * qd;
    let den = qd * b;
    let mut x = num % den;
    let mut y = den;
    while y != 0 {
        (x, y) = (y, x % y);
    }
    ((num / den) as u64, (num % den) / x, den / x)
}

fn run(
    mut c: ConversionConfig,
    data: &[i32],
    chunks: &[usize],
    seek: Option<u64>,
) -> (Vec<f64>, Vec<pcm::BlockMeta>, FrameAdvance) {
    let n = data.len() / 2;
    c.source.exact_presentation_total = Some(n as u64);
    c.encoding = pcm::Encoding::Float32;
    let plan = Plan::new(c).unwrap();
    assert_eq!(plan.representation(), pcm::Representation::F32);
    assert_eq!(plan.config().source.native, c.source.native);
    assert_eq!(plan.config().source.rate, c.source.rate);
    let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
    let mut p = Pipeline::new(plan).unwrap();
    let mut cursor = 0;
    if let Some(k) = seek {
        c.identity.output_epoch += 1;
        cursor = p.reset_seek(c.identity, k).unwrap().source_anchor as usize;
    }
    let mut out = Vec::new();
    let mut metas = Vec::new();
    let mut index = 0;
    while cursor < n {
        let count = chunks[index % chunks.len()].min(n - cursor);
        index += 1;
        p.push(Input {
            samples: NativeSamples::I32(pcm::Samples::Interleaved(
                &data[cursor * 2..(cursor + count) * 2],
            )),
            frames: count,
            source_start: cursor as u64,
            spec: c.source,
            identity: c.identity,
        })
        .unwrap();
        cursor += count;
        drain(&mut p, &mut pool, &mut out, &mut metas);
        assert!(p.completion().unwrap().is_none(), "zero output is not EOF");
    }
    let mut done = false;
    // Pipeline wrapper may require final done poll; accepted core's engine drains
    // remain bounded by its own MAX_DRAIN_CALLS=32, tested separately below.
    for _ in 0..33 {
        done = p.finish_after_verified_eof(c.identity, n as u64).unwrap();
        drain(&mut p, &mut pool, &mut out, &mut metas);
        if done {
            break;
        }
    }
    assert!(done);
    let end = p.completion().unwrap().unwrap();
    assert!(p.finish_after_verified_eof(c.identity, n as u64).unwrap());
    assert_eq!(p.pending_frames(), 0);
    assert_eq!(p.completion().unwrap(), Some(end));
    for pair in metas.windows(2) {
        assert_eq!(
            pair[0].output_span.end().unwrap(),
            pair[1].output_span.start
        );
    }
    assert!(metas.iter().all(|m| m.identity == c.identity
        && m.output_phase == pcm::Fraction::new(c.phase.parts().0, c.phase.parts().1).unwrap()));
    (out, metas, end)
}

#[test]
fn exact_integer_rows_chunks_counts_phase_and_normalize_once() {
    for (rate, bits) in ROUTES {
        for n in LENGTHS {
            for q in [FramePhase::ZERO, FramePhase::new(13, 147).unwrap()] {
                let mut c = config(integer(bits), rate, 48000);
                c.phase = q;
                let data = raw(n, bits);
                let (a, _, budget) = run(c, &data, &[512], None);
                let (b, _, other) = run(c, &data, &[1, 127, 511, 3, 257], None);
                assert_eq!(a, b);
                assert_eq!(budget, other);
                let (count, pn, pd) = expected(n as u64, rate, q);
                assert_eq!((budget.frames, budget.next.parts()), (count, (pn, pd)));
                assert_eq!(a.len() as u64, count * 2);
                // Conversion-equivalence is exact, but shares SRC; quality test
                // below supplies an independently calculated filter reference.
                c.source.native = pcm::NativeSample::F32;
                c.encoding = pcm::Encoding::Float32;
                let f: Vec<_> = data.iter().map(|x| f64::from(*x) / 2147483648.0).collect();
                let (reference, _, _) = collect(c, &f, &[512], None);
                assert_eq!(a, reference);
            }
        }
    }
}

#[test]
fn exact_integer_rows_seek_full_anchor_matches_origin_suffix() {
    for (rate, bits) in ROUTES {
        let c = config(integer(bits), rate, 48000);
        let data = raw(10001, bits);
        let (origin, _, _) = run(c, &data, &[512], None);
        let p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        let (period, h, max) = if rate == 96000 {
            (2, 262, 263)
        } else {
            (147, 133, 279)
        };
        // Full 147-residue planner sweep; representative PCM seeks below.
        for k in 0_u64..20001 {
            let s = p.seek_plan(k).unwrap();
            let anchor = k.saturating_sub(h) / period * period;
            assert_eq!(s.source_anchor, anchor);
            assert_eq!(s.output_start, anchor * 48000 / u64::from(rate));
            assert_eq!(s.output_target, k * 48000 / u64::from(rate));
            assert_eq!(s.preroll_frames, k - anchor);
            assert_eq!(s.max_preroll_frames, max);
            assert!(s.preroll_frames <= max);
        }
        for k in [
            0, 1, 2, 7, 132, 133, 134, 146, 147, 148, 261, 262, 263, 279, 280, 511, 512, 513, 9999,
            10000, 10001,
        ] {
            let s = p.seek_plan(k).unwrap();
            let (suffix, metas, _) = run(c, &data, &[107, 512, 3], Some(k));
            assert_eq!(suffix, &origin[s.output_target as usize * 2..]);
            if let Some(m) = metas.first() {
                assert_eq!(m.output_span.start, s.output_target);
            }
        }
        let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        let mut next = c.identity;
        next.output_epoch += 1;
        p.reset_seek(next, 513).unwrap();
        assert_eq!(
            p.push(Input {
                samples: NativeSamples::I32(pcm::Samples::Interleaved(&data[..2])),
                frames: 1,
                source_start: 0,
                spec: c.source,
                identity: c.identity
            }),
            Err(Error::Identity)
        );
        assert_eq!(p.pending_frames(), 0);
    }
}

#[test]
fn exact_integer_rows_extent_cancel_and_core_drain_bound() {
    for (rate, bits) in ROUTES {
        let mut c = config(integer(bits), rate, 48000);
        c.source.exact_presentation_total = Some(2);
        let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        assert_eq!(
            p.finish_after_verified_eof(c.identity, 0),
            Err(Error::Extent)
        );
        assert_eq!(p.completion(), Err(Error::Extent));
        let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        p.cancel();
        assert_eq!(
            p.finish_after_verified_eof(c.identity, 0),
            Err(Error::Canceled)
        );
        assert_eq!(p.completion(), Err(Error::Canceled));
        for n in [0, 1, 2, 7, 511, 512] {
            let mut core = src::Core::<f32>::new(
                src::Config {
                    source_rate: rate,
                    output_rate: 48000,
                    channels: 2,
                },
                FramePhase::ZERO,
            )
            .unwrap();
            let values = vec![0.125_f32; n];
            let mut frames = core.push(&[&values, &values]).unwrap().frames;
            let mut done = false;
            for _ in 0..33 {
                let b = core.finish().unwrap();
                frames += b.frames;
                done = b.done;
                if done {
                    break;
                }
            }
            assert!(done);
            assert_eq!(frames as u64, expected(n as u64, rate, FramePhase::ZERO).0);
            let accounting = core.accounting();
            assert_eq!(accounting.source_frames, n as u64);
            assert_eq!(accounting.delivered_frames, frames as u64);
            assert!(accounting.drain_calls <= 32);
            let b = core.finish().unwrap();
            assert!(b.done);
            assert_eq!(b.frames, 0);
        }
    }
}

#[test]
fn exact_integer_rows_source_derived_resource_descriptors() {
    assert_eq!(
        std::mem::size_of::<Vec<f32>>(),
        24,
        "x64 descriptor expectation only"
    );
    for (rate, bits) in ROUTES {
        let mut c = config(integer(bits), rate, 48000);
        c.encoding = pcm::Encoding::Float32;
        let p = Plan::new(c).unwrap();
        let r = p.resources();
        let (taps, capacity, scratch, state, total) = if rate == 96000 {
            (512, 266, 6320, 546864, 20736)
        } else {
            (256, 568, 8736, 280624, 25568)
        };
        assert_eq!(p.representation(), pcm::Representation::F32);
        assert_eq!(r.src.taps, taps);
        assert_eq!(r.src.output_capacity_frames, capacity);
        assert_eq!(r.src.scratch_bytes, scratch);
        assert_eq!(r.filter_state_bytes, state);
        assert_eq!(r.processing_scratch_bytes, total);
        // Descriptors only: not allocator totals, process RAM or native resources.
        Pipeline::new(p).unwrap(); // Constructor independently checks Core admission.
    }
}

#[test]
fn exact_integer_rows_steady_src_publish_finish_reset_no_allocator_events() {
    // Keep setup, collectors and destruction outside the measured interval.
    for (rate, bits) in ROUTES {
        let mut c = config(integer(bits), rate, 48000);
        c.encoding = pcm::Encoding::Float32;
        c.source.exact_presentation_total = Some(6144);
        c.slot_frames = 1200;
        c.native_period_frames = 2400;
        let data = raw(6144, bits);
        let plan = Plan::new(c).unwrap();
        let mut p = Pipeline::new(plan.clone()).unwrap();
        let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
        let mut bytes = [0_u8; 9600];
        let pack = plan.pack_plan();
        let mut delivered = 0_u64;
        let mut publish = |p: &mut Pipeline, pool: &mut BlockPool| {
            while p.pending_frames() != 0 {
                let token = pool.checkout(plan.representation()).unwrap();
                let meta = p.publish(pool, &token).unwrap().unwrap();
                let block = pool.prepared(&token, c.identity).unwrap();
                pack.pack(
                    block,
                    c.identity,
                    pcm::Gain::new(0.2, false).unwrap(),
                    false,
                    &mut bytes[..meta.frames * 8],
                )
                .unwrap();
                delivered += meta.frames as u64;
                pool.recycle(&token).unwrap();
                // A recycled token cannot authenticate a later pool occupant.
                assert!(pool.prepared(&token, c.identity).is_err());
            }
        };
        let allocation_watch = AllocationWatch::begin();
        for start in (0..6144).step_by(512) {
            p.push(Input {
                samples: NativeSamples::I32(pcm::Samples::Interleaved(
                    &data[start * 2..(start + 512) * 2],
                )),
                frames: 512,
                source_start: start as u64,
                spec: c.source,
                identity: c.identity,
            })
            .unwrap();
            publish(&mut p, &mut pool);
        }
        let mut done = false;
        for _ in 0..33 {
            done = p.finish_after_verified_eof(c.identity, 6144).unwrap();
            publish(&mut p, &mut pool);
            if done {
                break;
            }
        }
        assert!(done && p.completion().unwrap().is_some());
        assert!(p.finish_after_verified_eof(c.identity, 6144).unwrap());
        let mut next = c.identity;
        next.output_epoch += 1;
        p.reset_seek(next, 513).unwrap();
        assert_eq!(
            p.push(Input {
                samples: NativeSamples::I32(pcm::Samples::Interleaved(&data[..2])),
                frames: 1,
                source_start: 0,
                spec: c.source,
                identity: c.identity,
            }),
            Err(Error::Identity)
        );
        assert_eq!(allocation_watch.finish(), 0);
        assert_eq!(delivered, expected(6144, rate, FramePhase::ZERO).0);
    }
}

fn reference(data: &[f64], j: usize, rate: u32) -> f64 {
    let t = j as f64 * f64::from(rate) / 48000.;
    let cut = (48000. / f64::from(rate)).min(1.);
    let half = (128. / cut).ceil();
    let (mut sum, mut norm) = (0., 0.);
    for i in (t - half).ceil() as i64..=(t + half).floor() as i64 {
        let x = t - i as f64;
        let a = std::f64::consts::PI * x / half;
        let z = std::f64::consts::PI * cut * x;
        let sinc = if z.abs() < 1e-15 { 1. } else { z.sin() / z };
        let k = cut
            * sinc
            * (0.35875 + 0.48829 * a.cos() + 0.14128 * (2. * a).cos() + 0.01168 * (3. * a).cos());
        norm += k;
        if i >= 0 && (i as usize) < data.len() {
            sum += k * data[i as usize];
        }
    }
    sum / norm
}

fn fit(points: impl Iterator<Item = (usize, f64)>, frequency: f64) -> f64 {
    let (mut ss, mut cc, mut sc, mut ys, mut yc) = (0., 0., 0., 0., 0.);
    for (i, y) in points {
        let a = std::f64::consts::TAU * frequency * i as f64 / 48000.;
        let (s, c) = a.sin_cos();
        ss += s * s;
        cc += c * c;
        sc += s * c;
        ys += y * s;
        yc += y * c;
    }
    let d = ss * cc - sc * sc;
    ((ys * cc - yc * sc) / d).hypot((yc * ss - ys * sc) / d)
}

#[test]
fn exact_integer_rows_independent_scalar_quality_points() {
    for (rate, bits) in ROUTES {
        let n = 8193;
        let nyquist = f64::from(rate.min(48000)) / 2.;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for fraction in [0.02, 0.1, 0.5, 0.8, 0.88, 0.9] {
            let scale = (1_i64 << (bits - 1)) as f64;
            let mono: Vec<i32> = (0..n)
                .map(|i| {
                    let x = (std::f64::consts::TAU * fraction * nyquist * i as f64
                        / f64::from(rate)
                        + 0.371)
                        .sin();
                    ((x * (scale - 1.)).round() as i32) << (32 - bits)
                })
                .collect();
            let stereo: Vec<_> = mono.iter().flat_map(|x| [*x, *x]).collect();
            let normalized: Vec<_> = mono.iter().map(|x| f64::from(*x) / 2147483648.).collect();
            let (y, _, _) = run(config(integer(bits), rate, 48000), &stereo, &[512], None);
            let total = y.len() / 2;
            let a = total / 4;
            let b = total * 3 / 4;
            let frequency = fraction * nyquist;
            let amplitude = fit((a..b).map(|j| (j, y[j * 2])), frequency);
            let reference_amplitude = fit(
                (0..48).map(|k| {
                    let j = a + k * (b - a - 1) / 47;
                    (j, reference(&normalized, j, rate))
                }),
                frequency,
            );
            let gain_db = 20. * (amplitude / reference_amplitude).log10();
            assert!(gain_db.is_finite() && gain_db.abs() <= 0.05);
            lo = lo.min(gain_db);
            hi = hi.max(gain_db);
            for k in 0..48 {
                let j = a + k * (b - a - 1) / 47;
                let r = reference(&normalized, j, rate);
                assert!(
                    (y[j * 2] - r).abs() <= 0.02,
                    "rate={rate} fraction={fraction} index={j}"
                );
            }
        }
        assert!(hi - lo <= 0.05, "rate={rate} ripple={}", hi - lo);
        if rate == 96000 {
            for frequency in [26400., 28800., 36000., 45600.] {
                let scale = (1_i64 << (bits - 1)) as f64;
                let stereo: Vec<_> = (0..n)
                    .flat_map(|i| {
                        let x = (std::f64::consts::TAU * frequency * i as f64 / f64::from(rate)
                            + 0.371)
                            .sin();
                        let q = ((x * (scale - 1.)).round() as i32) << (32 - bits);
                        [q, q]
                    })
                    .collect();
                let (y, _, _) = run(config(integer(bits), rate, 48000), &stereo, &[512], None);
                let total = y.len() / 2;
                let a = total / 4;
                let b = total * 3 / 4;
                let amplitude =
                    ((a..b).map(|j| y[j * 2] * y[j * 2]).sum::<f64>() * 2. / (b - a) as f64).sqrt();
                let attenuation = -20. * amplitude.max(1e-300).log10();
                assert!(
                    attenuation >= 90.,
                    "alias {frequency} attenuation {attenuation}"
                );
            }
        }
        // The old imaging branch is N/A for 160/147. No imaging PASS is emitted.
    }
}
