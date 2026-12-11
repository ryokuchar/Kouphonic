//! Bounded synthetic controls and exports for an independent exact-rational oracle.
use super::*;
use kouphonic_pcm_core::{Conventional, IncludeLfe, Layout, Speaker};
mod extent;
mod reanchor;

fn nz(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}
fn bits<T: Native>(x: T) -> u64 {
    if T::PRECISION == Precision::F32 {
        (x.to_f64() as f32).to_bits() as u64
    } else {
        x.to_f64().to_bits()
    }
}
fn value<T: Native>(b: u64) -> T {
    T::from_f64(if T::PRECISION == Precision::F32 {
        f32::from_bits(b as u32) as f64
    } else {
        f64::from_bits(b)
    })
}
fn result<T: Native>(r: DspResult<T>) -> String {
    match r {
        Ok(v) => format!("{:x}", bits(v)),
        Err(e) => format!("E{e:?}"),
    }
}
fn width<T: Native>() -> u32 {
    if T::PRECISION == Precision::F32 {
        32
    } else {
        64
    }
}
fn next(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *seed
}

fn export<T: Native>() {
    let w = width::<T>();
    let f = if w == 32 { 23 } else { 52 };
    let bias = if w == 32 { 127 } else { 1023 };
    let hidden = 1_u64 << f;
    let max = if w == 32 {
        f32::MAX.to_bits() as u64
    } else {
        f64::MAX.to_bits()
    };
    let ends = [
        0,
        1,
        2,
        3,
        7,
        hidden - 1,
        hidden,
        hidden + 1,
        (bias << f) - 1,
        bias << f,
        (bias << f) + 1,
        max - 1,
        max,
    ];
    let positions = [
        (1, 2),
        (1, 3),
        (2, 3),
        (3, 7),
        (1, 16777217),
        (16777216, 16777217),
        (1, u32::MAX),
        (u32::MAX - 1, u32::MAX),
    ];
    // Cartesian endpoint/position cases include subnormal ties and very unequal
    // summands; there is no data-dependent retry or search for passing inputs.
    for from in ends {
        for to in ends {
            for (k, n) in positions {
                let plan = prepare_output_gain_ramp(
                    T::PRECISION,
                    value::<T>(from).to_f64(),
                    value::<T>(to).to_f64(),
                    nz(n),
                )
                .unwrap();
                let (a, b) = weights::<T>(k, n);
                println!("W|{w}|{k}|{n}|{:x}|{:x}", bits(a), bits(b));
                println!(
                    "N|{w}|{from:x}|{to:x}|{k}|{n}|{}",
                    result::<T>(plan.target_at(k).map(T::from_f64))
                );
            }
        }
    }
    let mut seed = 0x5dd27a3826a01e33;
    for i in 0..512 {
        let from = next(&mut seed) % (max + 1);
        let to = next(&mut seed) % (max + 1);
        let n = (next(&mut seed) as u32).max(2);
        let k = (next(&mut seed) as u32) % (n - 1) + 1;
        let plan = prepare_output_gain_ramp(
            T::PRECISION,
            value::<T>(from).to_f64(),
            value::<T>(to).to_f64(),
            nz(n),
        )
        .unwrap();
        println!(
            "N|{w}|{from:x}|{to:x}|{k}|{n}|{}",
            result::<T>(plan.target_at(k).map(T::from_f64))
        );
        let a = PlacedScale {
            mantissa: value::<T>((bias << f) | (next(&mut seed) & (hidden - 1))).to_f64(),
            exponent: (next(&mut seed) % 65537) as i32 - 32768,
        };
        let b = PlacedScale {
            mantissa: value::<T>((bias << f) | (next(&mut seed) & (hidden - 1))).to_f64(),
            exponent: (next(&mut seed) % 65537) as i32 - 32768,
        };
        let (x, y) = weights::<T>(k, n);
        let r = interpolate(a, b, x, y, T::PRECISION).unwrap();
        println!(
            "I|{w}|{:x}|{}|{:x}|{}|{k}|{n}|{:x}|{}",
            bits(T::from_f64(a.mantissa)),
            a.exponent,
            bits(T::from_f64(b.mantissa)),
            b.exponent,
            bits(T::from_f64(r.mantissa)),
            r.exponent
        );
        let interior = (i % 65) - 32;
        let r = divide_scale::<T>(a, b, interior).unwrap();
        println!(
            "D|{w}|{:x}|{}|{:x}|{}|{interior}|{:x}|{}",
            bits(T::from_f64(a.mantissa)),
            a.exponent,
            bits(T::from_f64(b.mantissa)),
            b.exponent,
            bits(T::from_f64(r.mantissa)),
            r.exponent
        );
    }
}
#[test]
fn independent_rounding_vectors() {
    export::<f32>();
    export::<f64>();
}

macro_rules! convex_vectors {
    ($name:ident,$t:ty,$mix:ident) => {
        #[test]
        fn $name() {
            let f = if width::<$t>() == 32 { 23 } else { 52 };
            let sign = 1_u64 << (width::<$t>() - 1);
            let normal = 1_u64 << f;
            let one = bits(1.0 as $t);
            let max = bits(<$t>::MAX);
            for old in [1, 3, normal - 1, normal, one, max] {
                for new in [1, normal, one, max] {
                    for negative in [false, true] {
                        for (k, n) in [(1, 2), (1, 3), (2, 3), (6, 7), (7, 7)] {
                            let nb = new | if negative { sign } else { 0 };
                            let p = prepare_mix(<$t as Sample>::PRECISION, nz(n)).unwrap();
                            let mut out = [0.0 as $t];
                            match $mix(
                                &p,
                                k - 1,
                                1,
                                &[value::<$t>(old)],
                                &[value::<$t>(nb)],
                                &mut out,
                            ) {
                                Ok(b) => println!(
                                    "X|{}|{k}|{n}|{old:x}|{nb:x}|{:x}|{:016x}|{:016x}|{:016x}",
                                    width::<$t>(),
                                    bits(out[0]),
                                    b.old_product.to_bits(),
                                    b.new_product.to_bits(),
                                    b.sum.to_bits()
                                ),
                                Err(e) => {
                                    assert_eq!(bits(out[0]), 0);
                                    println!(
                                        "X|{}|{k}|{n}|{old:x}|{nb:x}|E{e:?}|0|0|0",
                                        width::<$t>()
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    };
}
convex_vectors!(convex_products_oracle_f32, f32, mix_f32);
convex_vectors!(convex_products_oracle_f64, f64, mix_f64);

macro_rules! output_vectors {
    ($name:ident,$t:ty,$apply:ident) => {
        #[test]
        fn $name() {
            let gains = [
                0.0 as $t,
                value::<$t>(1),
                0.5 as $t,
                1.0 as $t,
                2.0 as $t,
                <$t>::MAX,
            ];
            let samples = [
                value::<$t>(1),
                value::<$t>(3),
                <$t>::MIN_POSITIVE,
                1.0 as $t,
                <$t>::MAX,
                -<$t>::MAX,
            ];
            for from in gains {
                for to in gains {
                    for sample in samples {
                        let p = prepare_output_gain_ramp(
                            <$t as Sample>::PRECISION,
                            from as f64,
                            to as f64,
                            nz(7),
                        )
                        .unwrap();
                        let mut out = [sample];
                        let r = $apply(&p, 2, 1, &mut out);
                        match r {
                            Ok(b) => println!(
                                "Y|{}|{:x}|{:x}|3|7|{:x}|{:x}|{:016x}",
                                width::<$t>(),
                                bits(from),
                                bits(to),
                                bits(sample),
                                bits(out[0]),
                                b.output.to_bits()
                            ),
                            Err(e) => {
                                assert_eq!(bits(out[0]), 0);
                                println!(
                                    "Y|{}|{:x}|{:x}|3|7|{:x}|E{e:?}|0",
                                    width::<$t>(),
                                    bits(from),
                                    bits(to),
                                    bits(sample)
                                );
                            }
                        }
                    }
                }
            }
        }
    };
}
output_vectors!(output_products_oracle_f32, f32, apply_output_gain_ramp_f32);
output_vectors!(output_products_oracle_f64, f64, apply_output_gain_ramp_f64);

fn request<T: Native>(
    bands: &[BandSpec],
    db: f64,
    on: bool,
    source: Layout,
    target: Layout,
) -> CompileRequest<'_> {
    CompileRequest {
        profile: ProfileDspSpec {
            enabled: true,
            bands,
            suppress_boosts: on,
        },
        gain: GainInput {
            requested_db: db,
            peak: PeakInput::Unknown,
        },
        rate: 48000,
        precision: T::PRECISION,
        matrix: MatrixBasis::from_matrix(
            &Matrix::<T>::new(source, target, IncludeLfe::Off).unwrap(),
            48000,
            48000,
        )
        .unwrap(),
        basis: InputBasis {
            source: 1,
            header_policy: 2,
            matrix: 3,
            src: 4,
        },
        horizon: 4096,
    }
}
fn band() -> BandSpec {
    BandSpec {
        id: 1,
        frequency_hz: 20.0,
        gain_db: 3.0,
        q: 1.0,
    }
}

macro_rules! controls {
    ($name:ident,$t:ty,$process:ident,$check:ident,$hold:ident,$static:ident,$mix:ident,$apply:ident) => {
        #[test]
        fn $name() {
            let mut count = 0;
            for source in Conventional::ALL {
                for target in Conventional::ALL {
                    let source = source.layout();
                    let target = target.layout();
                    let mut c = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
                    let bands = [band()];
                    let old = c
                        .compile(request::<$t>(&bands, -2.0, true, source, target), || false)
                        .unwrap();
                    let new = c
                        .compile(request::<$t>(&bands, 0.0, true, source, target), || false)
                        .unwrap();
                    let guard = transition_guard_targets(&old, &new).unwrap();
                    let down =
                        prepare_gain_ramp(&old, &old.gain_target(), &guard.old, nz(17)).unwrap();
                    let restore =
                        prepare_gain_ramp(&old, &guard.old, &old.gain_target(), nz(17)).unwrap();
                    let channels = target.channels();
                    let mut s = DspState::new(&old);
                    let input = vec![0.01 as $t; 33 * channels];
                    let mut output = vec![0.0 as $t; 33 * channels];
                    s.$static(&old, &input, &mut output).unwrap(); // nonzero actual histories
                    let checked = s.$check(&old, &down, 0, &input[..17 * channels]).unwrap();
                    let got = s
                        .$process(
                            &old,
                            &down,
                            0,
                            &input[..17 * channels],
                            &mut output[..17 * channels],
                        )
                        .unwrap();
                    assert_eq!(checked.final_output, got.final_output);
                    s.$hold(&old, &guard.old, &input, &mut output).unwrap();
                    s.$process(
                        &old,
                        &restore,
                        0,
                        &input[..17 * channels],
                        &mut output[..17 * channels],
                    )
                    .unwrap();
                    for (ch, speaker) in target.speakers().iter().enumerate() {
                        let v = output[ch];
                        if old.matrix.active & (1 << ch) == 0 {
                            assert_eq!(bits(v), 0);
                        } else if *speaker == Speaker::Lfe {
                            let p = restore.at(1).unwrap();
                            assert_eq!(bits(v), bits((0.01 as $t).scale_exact(p.global).unwrap()));
                        }
                    }
                    count += 1;
                }
            }
            assert_eq!(count, 225);
            // Actual same-bank guard down/hold/restore, with a higher-H partner.
            let layout = Conventional::Stereo.layout();
            let mut c = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
            let a = c
                .compile(request::<$t>(&[band()], 0.0, true, layout, layout), || {
                    false
                })
                .unwrap();
            let b = c
                .compile(
                    request::<$t>(
                        &[BandSpec {
                            gain_db: 12.0,
                            ..band()
                        }],
                        0.0,
                        true,
                        layout,
                        layout,
                    ),
                    || false,
                )
                .unwrap();
            let g = transition_guard_targets(&a, &b).unwrap();
            assert!(g.old.amplitude_db() < a.gain_target().amplitude_db());
            let down = prepare_gain_ramp(&a, &a.gain_target(), &g.old, nz(513)).unwrap();
            let up = prepare_gain_ramp(&a, &g.old, &a.gain_target(), nz(513)).unwrap();
            let input: Vec<$t> = (0..1026)
                .map(|i| (((i * 11 % 127) as f64 - 63.0) / 2000.0) as $t)
                .collect();
            let mut out = vec![0.0 as $t; 1026];
            let mut split = out.clone();
            let mut s = DspState::new(&a);
            let mut t = DspState::new(&a);
            for plan in [&down, &up] {
                let bound = s.$check(&a, plan, 0, &input).unwrap();
                s.$process(&a, plan, 0, &input, &mut out).unwrap();
                t.$process(&a, plan, 0, &input[..510], &mut split[..510])
                    .unwrap();
                t.$process(&a, plan, 255, &input[510..], &mut split[510..])
                    .unwrap();
                assert_eq!(out, split);
                assert!(out.iter().all(|x| x.abs() as f64 <= bound.final_output));
                s.$hold(&a, &g.old, &input, &mut out).unwrap();
                t.$hold(&a, &g.old, &input, &mut split).unwrap();
                assert_eq!(out, split);
            }
            // Topology mix and final output progression both split identically.
            let m = prepare_mix(<$t as Sample>::PRECISION, nz(513)).unwrap();
            let mut mixed = out.clone();
            $mix(&m, 0, 2, &input, &out, &mut mixed).unwrap();
            $mix(&m, 0, 2, &input[..510], &out[..510], &mut split[..510]).unwrap();
            $mix(&m, 255, 2, &input[510..], &out[510..], &mut split[510..]).unwrap();
            assert_eq!(mixed, split);
            let master =
                prepare_output_gain_ramp(<$t as Sample>::PRECISION, 0.75, 0.0, nz(513)).unwrap();
            $apply(&master, 0, 2, &mut mixed).unwrap();
            $apply(&master, 0, 2, &mut split[..510]).unwrap();
            $apply(&master, 255, 2, &mut split[510..]).unwrap();
            assert_eq!(mixed, split);
            assert_eq!(bits(mixed[1025]), 0);
            println!(
                "MASKS|{}|{count}|guard_down_hold_restore_split=pass",
                width::<$t>()
            );
        }
    };
}
controls!(
    mask_history_f32,
    f32,
    process_gain_ramp_f32,
    check_gain_ramp_f32,
    process_gain_target_f32,
    process_f32,
    mix_f32,
    apply_output_gain_ramp_f32
);
controls!(
    mask_history_f64,
    f64,
    process_gain_ramp_f64,
    check_gain_ramp_f64,
    process_gain_target_f64,
    process_f64,
    mix_f64,
    apply_output_gain_ramp_f64
);

macro_rules! trace {
    ($name:ident,$t:ty,$process:ident,$static:ident,$variant:ident) => {
        #[test]
        fn $name() {
            let layout = Conventional::Stereo.layout();
            let mut c = DspCompiler::new(DspCompiler::CACHE_BYTES).unwrap();
            let bands = [BandSpec { q: 20.0, ..band() }];
            let a = c
                .compile(request::<$t>(&bands, -3.0, false, layout, layout), || false)
                .unwrap();
            let b = c
                .compile(request::<$t>(&bands, -9.0, false, layout, layout), || false)
                .unwrap();
            let ramp = prepare_gain_ramp(&a, &a.gain_target(), &b.gain_target(), nz(64)).unwrap();
            let mut state = DspState::new(&a);
            let mut warm = [0.0 as $t; 128];
            state.$static(&a, &[0.01 as $t; 128], &mut warm).unwrap();
            let s = match &state.histories {
                Histories::$variant(h) => h[0],
                _ => unreachable!(),
            };
            let co = a.sections[0].as_ref().unwrap().coefficients;
            println!(
                "T|{}|{:x}|{:x}|{:x}|{:x}|{:x}|{:x}|{:x}|{:x}|{:x}",
                width::<$t>(),
                bits(co.b0 as $t),
                bits(co.b1 as $t),
                bits(co.b2 as $t),
                bits(co.a1 as $t),
                bits(co.a2 as $t),
                bits(s.x1),
                bits(s.x2),
                bits(s.y1),
                bits(s.y2)
            );
            let input: Vec<$t> = (0..128)
                .map(|i| (((i * 73 % 109) as f64 - 54.0) / 9000.0) as $t)
                .collect();
            let mut out = vec![0.0 as $t; 128];
            let bound = state.$process(&a, &ramp, 0, &input, &mut out).unwrap();
            for frame in 0..64 {
                let p = ramp.at(frame + 1).unwrap();
                let x = input[frame as usize * 2].scale_exact(p.input).unwrap();
                println!(
                    "F|{}|{frame}|{:x}|{:x}|{}|{:x}|{:016x}|{:016x}|{:016x}",
                    width::<$t>(),
                    bits(x),
                    bits(p.post.mantissa as $t),
                    p.post.exponent,
                    bits(out[frame as usize * 2]),
                    bound.section_output[0].to_bits(),
                    bound.section_accumulator[0].to_bits(),
                    bound.final_output.to_bits()
                );
            }
        }
    };
}
trace!(
    retained_history_oracle_f32,
    f32, process_gain_ramp_f32, process_f32, F32
);
trace!(
    retained_history_oracle_f64,
    f64, process_gain_ramp_f64, process_f64, F64
);
