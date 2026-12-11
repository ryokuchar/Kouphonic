//! Synthetic mute/zero-gain controls; all inputs and expected bytes are local.
use super::*;

const ENCODINGS: [Encoding; 6] = [
    Encoding::Pcm16,
    Encoding::Pcm24,
    Encoding::Pcm24In32,
    Encoding::Pcm32,
    Encoding::Float32,
    Encoding::Float64,
];

fn floats<T: Sample>() {
    let samples = [
        T::from_f64(-0.0),
        T::from_f64(-2.0),
        T::from_f64(2.0),
        T::from_f64(0.25),
    ];
    let left = [samples[0], samples[2]];
    let right = [samples[1], samples[3]];
    let planes: [&[T]; 2] = [&left, &right];
    let planar = PcmView::new(Samples::Planar(&planes), 2, stereo()).unwrap();
    for encoding in ENCODINGS {
        for (scalar, muted, active) in [
            (2.0, true, 3),
            (0.0, false, 3),
            (-0.0, false, 3),
            (2.0, false, 0),
        ] {
            for input in [view(&samples, stereo()), planar] {
                let mut bytes = vec![0x7b; samples.len() * encoding.bytes()];
                let gain = Gain::new(T::from_f64(scalar), muted).unwrap();
                EVENTS.with(|v| v.set(0));
                WATCH.with(|v| v.set(true));
                let result = pack_float(input, encoding, gain, active, &mut bytes);
                WATCH.with(|v| v.set(false));
                assert_eq!(EVENTS.with(Cell::get), 0);
                assert_eq!(
                    result,
                    Ok(PackStats {
                        samples: 4,
                        clipped: 0
                    })
                );
                assert!(bytes.iter().all(|b| *b == 0));

                // A muted or inactive tail must still reject nonfinite source.
                let mut bad = samples;
                bad[3] = T::from_f64(f64::NAN);
                bytes.fill(0x7b);
                assert_eq!(
                    pack_float(view(&bad, stereo()), encoding, gain, active, &mut bytes),
                    Err(Error::NonFinite)
                );
                assert!(bytes.iter().all(|b| *b == 0x7b));
            }
        }
    }
}

#[test]
fn silent_float_pack_validates_all_encodings_storage_and_native_precisions() {
    floats::<f32>();
    floats::<f64>();
}

#[test]
fn silent_integer_pack_preserves_padding_and_scalar_refusals() {
    for valid_bits in [1, 16, 24, 25, 32] {
        let samples = [i32::MIN, 0, i32::MIN, 0];
        for encoding in ENCODINGS {
            let plan = IntegerPack {
                valid_bits,
                policy: PrecisionPolicy::Adaptive,
                encoding,
                active_channels: 3,
                allow_bypass: true,
            };
            for (scalar, muted, active) in [
                (2.0, true, 3),
                (0.0, false, 3),
                (-0.0, false, 3),
                (2.0, false, 0),
            ] {
                let plan = IntegerPack {
                    active_channels: active,
                    ..plan
                };
                let gain = Gain::new(scalar, muted).unwrap();
                let mut bytes = vec![0x7b; samples.len() * encoding.bytes()];
                EVENTS.with(|v| v.set(0));
                WATCH.with(|v| v.set(true));
                let result = pack_integer(view(&samples, stereo()), plan, gain, &mut bytes);
                WATCH.with(|v| v.set(false));
                assert_eq!(EVENTS.with(Cell::get), 0);
                assert_eq!(
                    result,
                    Ok(PackStats {
                        samples: 4,
                        clipped: 0
                    })
                );
                assert!(bytes.iter().all(|b| *b == 0));
                if valid_bits < 32 {
                    let mut bad = samples;
                    bad[3] = 1;
                    bytes.fill(0x7b);
                    assert_eq!(
                        pack_integer(view(&bad, stereo()), plan, gain, &mut bytes),
                        Err(Error::Format)
                    );
                    assert!(bytes.iter().all(|b| *b == 0x7b));
                }
                if valid_bits <= 24 {
                    bytes.fill(0x7b);
                    assert_eq!(
                        pack_integer(
                            view(&samples, stereo()),
                            plan,
                            Gain::new(f64::MAX, true).unwrap(),
                            &mut bytes
                        ),
                        Err(Error::NonFinite)
                    );
                    assert!(bytes.iter().all(|b| *b == 0x7b));
                }
            }
        }
    }
}

#[test]
#[ignore = "explicit Release synthetic timing; no device or deadline claim"]
fn silence_packing_timing() {
    use std::{hint::black_box, time::Instant};
    assert!(!black_box(cfg!(debug_assertions)));
    const FRAMES: usize = 240;
    const ITERATIONS: u128 = 4096;
    let layout = stereo();
    let input = vec![0.75f64; FRAMES * 2];
    let ints = vec![0x60000000; FRAMES * 2];
    for encoding in [Encoding::Float32, Encoding::Pcm24In32] {
        for (name, scalar, muted) in [
            ("mute", 0.875, true),
            ("zero", 0.0, false),
            ("gain", 0.875, false),
        ] {
            for integer in [false, true] {
                let gain = Gain::new(scalar, muted).unwrap();
                let plan = IntegerPack {
                    valid_bits: 24,
                    policy: PrecisionPolicy::Adaptive,
                    encoding,
                    active_channels: 3,
                    allow_bypass: false,
                };
                let mut bytes = vec![0; input.len() * encoding.bytes()];
                let mut run = || {
                    let result = if integer {
                        pack_integer(
                            black_box(view(&ints, layout)),
                            black_box(plan),
                            black_box(gain),
                            black_box(&mut bytes),
                        )
                    } else {
                        pack_float(
                            black_box(view(&input, layout)),
                            black_box(encoding),
                            black_box(gain),
                            black_box(3),
                            black_box(&mut bytes),
                        )
                    };
                    black_box(result.unwrap());
                    black_box(&bytes);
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
                    *trial = start.elapsed().as_nanos() / ITERATIONS;
                }
                let mut sorted = trials;
                sorted.sort_unstable();
                println!(
                    "SILENCE_PACK|integer={integer}|encoding={encoding:?}|mode={name}|ns={trials:?}|median={}",
                    sorted[4]
                );
            }
        }
    }
}
