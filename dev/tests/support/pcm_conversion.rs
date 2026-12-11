//! Synthetic ingress arithmetic, transactional refusal and scoped cost controls.
use super::*;

fn layouts() -> [Layout; 4] {
    [
        mono(),
        stereo(),
        Layout::from_mask(0x63f).unwrap(),
        Layout::from_mask(KNOWN_SPEAKER_MASK).unwrap(),
    ]
}
fn planes<T: Copy>(data: &[T], channels: usize) -> Vec<Vec<T>> {
    (0..channels)
        .map(|c| data.chunks_exact(channels).map(|r| r[c]).collect())
        .collect()
}
fn observed<T>(f: impl FnOnce() -> T) -> T {
    EVENTS.set(0);
    WATCH.set(true);
    let result = f();
    WATCH.set(false);
    assert_eq!(EVENTS.get(), 0);
    result
}

#[test]
fn integer_ingress_all_depths_exact_and_transactional() {
    for layout in layouts() {
        for frames in [0, 1, 17, 512] {
            for bits in 1..=32 {
                let shift = 32 - bits;
                let data: Vec<i32> = (0..frames * layout.channels())
                    .map(|i| {
                        let value = [i32::MIN, i32::MAX, 1, -1, 0, 0x40000001][i % 6];
                        (value >> shift) << shift
                    })
                    .collect();
                let owned = planes(&data, layout.channels());
                let borrowed: Vec<&[i32]> = owned.iter().map(Vec::as_slice).collect();
                for samples in [Samples::Interleaved(&data), Samples::Planar(&borrowed)] {
                    let input = PcmView::new(samples, frames, layout).unwrap();
                    let mut out = vec![123.0f64; data.len()];
                    observed(|| integer_to_float(input, bits, PrecisionPolicy::ForceF64, &mut out))
                        .unwrap();
                    for (actual, raw) in out.iter().zip(&data) {
                        assert_eq!(
                            actual.to_bits(),
                            (f64::from(*raw) * 2f64.powi(-31)).to_bits()
                        );
                    }
                    if bits <= 24 {
                        let mut narrow = vec![123.0f32; data.len()];
                        observed(|| {
                            integer_to_float(input, bits, PrecisionPolicy::Adaptive, &mut narrow)
                        })
                        .unwrap();
                        for (actual, raw) in narrow.iter().zip(&data) {
                            assert_eq!(
                                actual.to_bits(),
                                ((f64::from(*raw) * 2f64.powi(-31)) as f32).to_bits()
                            );
                        }
                    }
                }
            }
        }
        for index in [0, 8, 16 * layout.channels() - 1] {
            let mut data = vec![0i32; 17 * layout.channels()];
            data[index] = 1;
            let owned = planes(&data, layout.channels());
            let borrowed: Vec<&[i32]> = owned.iter().map(Vec::as_slice).collect();
            for samples in [Samples::Interleaved(&data), Samples::Planar(&borrowed)] {
                let input = PcmView::new(samples, 17, layout).unwrap();
                let mut out = vec![123.0f64; data.len()];
                assert_eq!(
                    observed(|| integer_to_float(input, 24, PrecisionPolicy::ForceF64, &mut out)),
                    Err(Error::Format)
                );
                assert!(out.iter().all(|x| *x == 123.0));
                assert_eq!(
                    integer_to_float(input, 0, PrecisionPolicy::Adaptive, &mut out),
                    Err(Error::Format)
                );
                assert_eq!(
                    integer_to_float(input, 24, PrecisionPolicy::Adaptive, &mut out),
                    Err(Error::Precision)
                );
                assert_eq!(
                    integer_to_float(input, 24, PrecisionPolicy::ForceF64, &mut out[..1]),
                    Err(Error::Capacity)
                );
            }
        }
    }
}

#[test]
fn float_ingress_native_bits_headroom_and_transactional_refusal() {
    for layout in layouts() {
        for frames in [0, 1, 17, 512] {
            let data: Vec<f64> = (0..frames * layout.channels())
                .map(|i| {
                    [
                        -0.0,
                        0.0,
                        f64::from_bits(1),
                        -f64::from_bits(1),
                        1.0 + 2f64.powi(-40),
                        -2.5,
                        f64::MAX,
                    ][i % 7]
                })
                .collect();
            let small: Vec<f32> = data
                .iter()
                .enumerate()
                .map(|(i, x)| match i % 7 {
                    2 => f32::from_bits(1),
                    3 => -f32::from_bits(1),
                    6 => f32::MAX,
                    _ => *x as f32,
                })
                .collect();
            let owned = planes(&data, layout.channels());
            let borrowed: Vec<&[f64]> = owned.iter().map(Vec::as_slice).collect();
            let owned32 = planes(&small, layout.channels());
            let borrowed32: Vec<&[f32]> = owned32.iter().map(Vec::as_slice).collect();
            for samples in [Samples::Interleaved(&data), Samples::Planar(&borrowed)] {
                let mut out = vec![123.0f64; data.len()];
                observed(|| {
                    copy_float(
                        NativeFloatView::F64(PcmView::new(samples, frames, layout).unwrap()),
                        PrecisionPolicy::Adaptive,
                        false,
                        &mut out,
                    )
                })
                .unwrap();
                assert_eq!(
                    out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                    data.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
                );
            }
            for samples in [Samples::Interleaved(&small), Samples::Planar(&borrowed32)] {
                let input = PcmView::new(samples, frames, layout).unwrap();
                let mut out = vec![123.0f32; small.len()];
                observed(|| {
                    copy_float(
                        NativeFloatView::F32(input),
                        PrecisionPolicy::Adaptive,
                        false,
                        &mut out,
                    )
                })
                .unwrap();
                assert_eq!(
                    out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                    small.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
                );
                let mut wide = vec![123.0f64; small.len()];
                observed(|| {
                    copy_float(
                        NativeFloatView::F32(input),
                        PrecisionPolicy::ForceF64,
                        false,
                        &mut wide,
                    )
                })
                .unwrap();
                assert_eq!(
                    wide.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                    small
                        .iter()
                        .map(|x| f64::from(*x).to_bits())
                        .collect::<Vec<_>>()
                );
            }
        }
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for index in [0, 8, 17 * layout.channels() - 1] {
                let mut data = vec![0.25; 17 * layout.channels()];
                data[index] = bad;
                let owned = planes(&data, layout.channels());
                let borrowed: Vec<&[f64]> = owned.iter().map(Vec::as_slice).collect();
                let small: Vec<f32> = data.iter().map(|x| *x as f32).collect();
                let owned32 = planes(&small, layout.channels());
                let borrowed32: Vec<&[f32]> = owned32.iter().map(Vec::as_slice).collect();
                for samples in [Samples::Interleaved(&data), Samples::Planar(&borrowed)] {
                    let input = PcmView::new(samples, 17, layout).unwrap();
                    let mut out = vec![123.0f64; data.len()];
                    assert_eq!(
                        observed(|| copy_float(
                            NativeFloatView::F64(input),
                            PrecisionPolicy::Adaptive,
                            false,
                            &mut out
                        )),
                        Err(Error::NonFinite)
                    );
                    assert!(out.iter().all(|x| *x == 123.0));
                    assert_eq!(
                        copy_float(
                            NativeFloatView::F64(input),
                            PrecisionPolicy::Adaptive,
                            false,
                            &mut out[..1]
                        ),
                        Err(Error::Capacity)
                    );
                }
                for samples in [Samples::Interleaved(&small), Samples::Planar(&borrowed32)] {
                    let input = PcmView::new(samples, 17, layout).unwrap();
                    let mut out = vec![123.0f64; data.len()];
                    assert_eq!(
                        observed(|| copy_float(
                            NativeFloatView::F32(input),
                            PrecisionPolicy::ForceF64,
                            false,
                            &mut out
                        )),
                        Err(Error::NonFinite)
                    );
                    assert!(out.iter().all(|x| *x == 123.0));
                    assert_eq!(
                        copy_float(
                            NativeFloatView::F32(input),
                            PrecisionPolicy::Adaptive,
                            false,
                            &mut out
                        ),
                        Err(Error::Precision)
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "Explicit synthetic ingress timing, no player or device"]
fn measured_ingress() {
    use std::{hint::black_box, time::Instant};
    for layout in layouts() {
        let count = 512 * layout.channels();
        let integers: Vec<i32> = (0..count)
            .map(|i| (i as i32).wrapping_mul(7387392) & !255)
            .collect();
        let f32s: Vec<f32> = integers.iter().map(|x| *x as f32 / 2147483648.0).collect();
        let f64s: Vec<f64> = integers
            .iter()
            .map(|x| f64::from(*x) / 2147483648.0 + 2f64.powi(-40))
            .collect();
        let mut out32 = vec![0.0f32; count];
        let mut out64 = vec![0.0f64; count];
        let iv = PcmView::new(Samples::Interleaved(&integers), 512, layout).unwrap();
        let v32 = PcmView::new(Samples::Interleaved(&f32s), 512, layout).unwrap();
        let v64 = PcmView::new(Samples::Interleaved(&f64s), 512, layout).unwrap();
        for mode in 0..5 {
            let mut run = || match mode {
                0 => integer_to_float(
                    black_box(iv),
                    24,
                    PrecisionPolicy::Adaptive,
                    black_box(&mut out32),
                )
                .unwrap(),
                1 => integer_to_float(
                    black_box(iv),
                    24,
                    PrecisionPolicy::ForceF64,
                    black_box(&mut out64),
                )
                .unwrap(),
                2 => copy_float(
                    NativeFloatView::F32(black_box(v32)),
                    PrecisionPolicy::Adaptive,
                    false,
                    black_box(&mut out32),
                )
                .unwrap(),
                3 => copy_float(
                    NativeFloatView::F32(black_box(v32)),
                    PrecisionPolicy::ForceF64,
                    false,
                    black_box(&mut out64),
                )
                .unwrap(),
                _ => copy_float(
                    NativeFloatView::F64(black_box(v64)),
                    PrecisionPolicy::Adaptive,
                    false,
                    black_box(&mut out64),
                )
                .unwrap(),
            };
            for _ in 0..256 {
                run();
            }
            let trials: Vec<u128> = (0..7)
                .map(|_| {
                    let start = Instant::now();
                    for _ in 0..4096 {
                        run();
                    }
                    start.elapsed().as_nanos()
                })
                .collect();
            drop(run);
            let digest = if mode == 0 || mode == 2 {
                out32
                    .iter()
                    .fold(0u64, |h, x| h.rotate_left(7) ^ u64::from(x.to_bits()))
            } else {
                out64
                    .iter()
                    .fold(0u64, |h, x| h.rotate_left(7) ^ x.to_bits())
            };
            println!(
                "INGRESS {{\"channels\":{},\"mode\":{},\"iterations\":4096,\"trials_ns\":{:?},\"digest\":\"{:016x}\"}}",
                layout.channels(),
                mode,
                trials,
                digest
            );
        }
    }
}
