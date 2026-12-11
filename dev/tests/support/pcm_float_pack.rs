//! Synthetic final-packing controls. No decoder or audio endpoint is involved.
use super::*;

fn check<T: Sample>(layout: Layout) {
    let channels = layout.channels();
    let frames = 257;
    // Exercise clipping, endpoints, signed zero, denormals and F64 low bits.
    let edge = [
        -2.0,
        -1.0,
        -0.0,
        0.0,
        1.0,
        2.0,
        f64::MIN_POSITIVE,
        f32::from_bits(1) as f64,
        -(f32::from_bits(1) as f64),
        f64::from_bits(1),
        -f64::from_bits(1),
        1.0 - 2f64.powi(-40),
        0.375 + 2f64.powi(-40),
    ];
    let samples: Vec<T> = (0..frames * channels)
        .map(|i| {
            T::from_f64(if i % 3 == 0 {
                edge[i / 3 % edge.len()]
            } else {
                ((i * 73 % 1009) as f64 - 504.0) / 271.0
            })
        })
        .collect();
    let planes: Vec<Vec<T>> = (0..channels)
        .map(|c| (0..frames).map(|f| samples[f * channels + c]).collect())
        .collect();
    let refs: Vec<&[T]> = planes.iter().map(Vec::as_slice).collect();
    let planar = PcmView::new(Samples::Planar(&refs), frames, layout).unwrap();
    let all = (1 << channels) - 1;
    for encoding in [Encoding::Float32, Encoding::Float64] {
        for scalar in [0.0, 0.2, 1.0, 1.75] {
            for (muted, active) in [(false, all), (true, all), (false, all & !1), (false, 0)] {
                let gain = Gain::new(T::from_f64(scalar), muted).unwrap();
                // Independent oracle computes gain in the selected precision,
                // counts clipped samples before narrowing, and writes LE bytes.
                let mut expected = Vec::new();
                let mut clipped = 0;
                for (i, sample) in samples.iter().enumerate() {
                    let value = if muted || active & (1 << (i % channels)) == 0 {
                        0.0
                    } else {
                        (*sample * gain.scalar()).to_f64()
                    };
                    clipped += u64::from(value < -1.0 || value > 1.0);
                    let value = if value == 0.0 {
                        0.0
                    } else {
                        value.max(-1.0).min(1.0)
                    };
                    match encoding {
                        Encoding::Float32 => {
                            expected.extend_from_slice(&(value as f32).to_le_bytes())
                        }
                        Encoding::Float64 => expected.extend_from_slice(&value.to_le_bytes()),
                        _ => unreachable!(),
                    }
                }
                for input in [view(&samples, layout), planar] {
                    let mut out = vec![0xa5; expected.len()];
                    WATCH.with(|v| v.set(true));
                    EVENTS.with(|v| v.set(0));
                    let actual = pack_float(input, encoding, gain, active, &mut out);
                    WATCH.with(|v| v.set(false));
                    assert_eq!(EVENTS.with(Cell::get), 0);
                    assert_eq!(
                        actual,
                        Ok(PackStats {
                            samples: samples.len() as u64,
                            clipped
                        })
                    );
                    assert_eq!(out, expected);
                }
            }
        }
    }
}

#[test]
fn float_pack_matches_independent_oracle_all_roles_and_storage() {
    for layout in [
        mono(),
        stereo(),
        Conventional::SevenOne.layout(),
        Layout::from_mask(KNOWN_SPEAKER_MASK).unwrap(),
    ] {
        check::<f32>(layout);
        check::<f64>(layout);
    }
}

fn preflight<T: Sample>() {
    let mut samples = [T::from_f64(0.25); 514];
    let all = 3;
    for encoding in [Encoding::Float32, Encoding::Float64] {
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            samples[513] = T::from_f64(invalid);
            for (muted, active) in [(false, all), (true, all), (false, 0), (false, 1)] {
                let mut bytes = vec![0x7b; samples.len() * encoding.bytes()];
                assert_eq!(
                    pack_float(
                        view(&samples, stereo()),
                        encoding,
                        Gain::new(T::from_f64(1.0), muted).unwrap(),
                        active,
                        &mut bytes
                    ),
                    Err(Error::NonFinite)
                );
                assert!(bytes.iter().all(|b| *b == 0x7b));
            }
        }
        samples[513] = T::from_f64(match T::PRECISION {
            Precision::F32 => f32::MAX as f64,
            Precision::F64 => f64::MAX,
        });
        let mut bytes = vec![0x7b; samples.len() * encoding.bytes()];
        assert_eq!(
            pack_float(
                view(&samples, stereo()),
                encoding,
                Gain::new(T::from_f64(2.0), false).unwrap(),
                all,
                &mut bytes
            ),
            Err(Error::NonFinite)
        );
        assert!(bytes.iter().all(|b| *b == 0x7b));
        samples[513] = T::from_f64(0.25);
        for len in [0, bytes.len() - 1, bytes.len() + 1] {
            let mut wrong = vec![0x7b; len];
            assert_eq!(
                pack_float(
                    view(&samples, stereo()),
                    encoding,
                    Gain::new(T::from_f64(1.0), false).unwrap(),
                    all,
                    &mut wrong
                ),
                Err(Error::Capacity)
            );
            assert!(wrong.iter().all(|b| *b == 0x7b));
        }
        assert_eq!(
            pack_float(
                view(&samples, stereo()),
                encoding,
                Gain::new(T::from_f64(1.0), false).unwrap(),
                4,
                &mut bytes
            ),
            Err(Error::Layout)
        );
        assert!(bytes.iter().all(|b| *b == 0x7b));
        assert_eq!(
            pack_float(
                view::<T>(&[], stereo()),
                encoding,
                Gain::new(T::from_f64(1.0), false).unwrap(),
                all,
                &mut []
            ),
            Ok(PackStats::default())
        );
    }
}

#[test]
fn float_pack_preflight_rejects_tail_faults_without_writes() {
    preflight::<f32>();
    preflight::<f64>();
}

fn measured<T: Sample>(layout: Layout, encoding: Encoding) {
    use std::{hint::black_box, time::Instant};
    const FRAMES: usize = 240;
    const ITERATIONS: usize = 8192;
    let samples: Vec<T> = (0..FRAMES * layout.channels())
        .map(|i| T::from_f64(((i * 73 % 1009) as f64 - 504.0) / 471.0))
        .collect();
    let mut out = vec![0; samples.len() * encoding.bytes()];
    let gain = Gain::new(T::from_f64(0.875), false).unwrap();
    let active = (1 << layout.channels()) - 1;
    let input = view(&samples, layout);
    let mut run = || {
        black_box(
            pack_float(
                black_box(input),
                black_box(encoding),
                black_box(gain),
                black_box(active),
                black_box(&mut out),
            )
            .unwrap(),
        );
        black_box(&out);
    };
    for _ in 0..256 {
        run();
    }
    let mut trials = [0u128; 9];
    for trial in &mut trials {
        let start = Instant::now();
        for _ in 0..ITERATIONS {
            run();
        }
        *trial = start.elapsed().as_nanos();
    }
    drop(run);
    let digest = out.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    });
    println!(
        "FLOAT_PACK {{\"scalar\":\"{}\",\"encoding\":\"{:?}\",\"channels\":{},\"frames\":{},\"iterations\":{},\"warmup\":256,\"trials_ns\":{:?},\"digest\":\"{:016x}\"}}",
        std::any::type_name::<T>(),
        encoding,
        layout.channels(),
        FRAMES,
        ITERATIONS,
        trials,
        digest
    );
}

#[test]
#[ignore = "Explicit matched Release synthetic final-pack measurement only"]
fn measured_float_pack() {
    for layout in [
        stereo(),
        Conventional::SevenOne.layout(),
        Layout::from_mask(KNOWN_SPEAKER_MASK).unwrap(),
    ] {
        for encoding in [Encoding::Float32, Encoding::Float64] {
            measured::<f32>(layout, encoding);
            measured::<f64>(layout, encoding);
        }
    }
}
