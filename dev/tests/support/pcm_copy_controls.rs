//! GPL-3.0-only. Exact copy, ownership, submission and allocation controls.
use super::*;

#[test]
fn view_range_interleaved_planar_and_rejections_are_bounded() {
    let layout = pcm::Conventional::Stereo.layout();
    let interleaved = [1.0, 11.0, -0.0, 12.0, 3.0, 13.0];
    let left = [1.0, -0.0, 3.0];
    let right = [11.0, 12.0, 13.0];
    let planes: [&[f64]; 2] = [&left, &right];
    for samples in [
        pcm::Samples::Interleaved(&interleaved),
        pcm::Samples::Planar(&planes),
    ] {
        let view = pcm::PcmView::new(samples, 3, layout).unwrap();
        for (offset, frames) in [(0, 3), (0, 0), (1, 1), (2, 1), (3, 0)] {
            let mut out = vec![123.0f64; frames * 2];
            view.copy_interleaved_range(offset, frames, &mut out)
                .unwrap();
            assert_eq!(
                out.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                interleaved[offset * 2..(offset + frames) * 2]
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>()
            );
        }
        for (offset, frames, len, expected) in [
            (4, 0, 0, pcm::Error::Capacity),
            (3, 1, 2, pcm::Error::Capacity),
            (usize::MAX, 1, 0, pcm::Error::Overflow),
            (0, 1, 1, pcm::Error::Capacity),
            (0, 1, 3, pcm::Error::Capacity),
        ] {
            let mut out = vec![123.0; len];
            assert_eq!(
                view.copy_interleaved_range(offset, frames, &mut out),
                Err(expected)
            );
            assert!(out.iter().all(|v| *v == 123.0));
        }
    }
}

#[test]
fn range_pack_matches_whole_block_all_encodings_and_live_gain() {
    for native in [
        pcm::NativeSample::F32,
        pcm::NativeSample::F64,
        integer(16),
        integer(24),
        integer(32),
    ] {
        for encoding in [
            pcm::Encoding::Float32,
            pcm::Encoding::Float64,
            pcm::Encoding::Pcm16,
            pcm::Encoding::Pcm24,
            pcm::Encoding::Pcm24In32,
            pcm::Encoding::Pcm32,
        ] {
            let mut c = config(native, 48000, 48000);
            c.slot_frames = 7;
            c.encoding = encoding;
            c.lossless_integer_decoder = true;
            let plan = Plan::new(c).unwrap();
            let pack = plan.pack_plan();
            let mut p = Pipeline::new(plan.clone()).unwrap();
            let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
            let f64s = [
                -0.0,
                0.5 + 2f64.powi(-40),
                -1.5,
                1.5,
                -1.0,
                1.0,
                -0.5,
                0.5,
                -1.0 / 65536.0,
                1.0 / 65536.0,
                0.0,
                -0.25,
                0.75,
                -0.75,
            ];
            let f32s = f64s.map(|v| v as f32);
            let bits = match native {
                pcm::NativeSample::Integer(s) => s.valid_bits(),
                _ => 32,
            };
            let ints = [
                i32::MIN,
                i32::MAX,
                -0x40000000,
                0x40000100,
                -256,
                256,
                0,
                0x12345678,
                -0x12345678,
                0x10000,
                -0x10000,
                0x7fffff00,
                0x80000000u32 as i32,
                0x20000000,
            ]
            .map(|v| v & (u32::MAX << (32 - bits)) as i32);
            let samples = match native {
                pcm::NativeSample::F32 => NativeSamples::F32(pcm::Samples::Interleaved(&f32s)),
                pcm::NativeSample::F64 => NativeSamples::F64(pcm::Samples::Interleaved(&f64s)),
                _ => NativeSamples::I32(pcm::Samples::Interleaved(&ints)),
            };
            p.push(Input {
                samples,
                frames: 7,
                source_start: 0,
                spec: c.source,
                identity: c.identity,
            })
            .unwrap();
            let token = pool.checkout(plan.representation()).unwrap();
            p.publish(&mut pool, &token).unwrap();
            let block = pool.prepared(&token, c.identity).unwrap();
            let mut scratch32 = [123.0f32; 16];
            let mut scratch64 = [123.0f64; 16];
            let mut scratchint = [123i32; 16];
            for (scalar, muted, ramp) in [
                (1.0, false, false),
                (0.25, false, false),
                (2.5, false, false),
                (1.0, true, false),
                (1.0, false, true),
                (1.0, false, false),
            ] {
                let gain = pcm::Gain::new(scalar, muted).unwrap();
                let mut whole = vec![0; 14 * encoding.bytes()];
                let expected_stats = pack
                    .pack(block, c.identity, gain, ramp, &mut whole)
                    .unwrap();
                let mut stats = pcm::PackStats::default();
                for (offset, frames) in [(0, 0), (0, 1), (1, 3), (4, 2), (6, 1), (7, 0)] {
                    scratch32.fill(123.0);
                    scratch64.fill(123.0);
                    scratchint.fill(123);
                    let scratch = match plan.representation() {
                        pcm::Representation::F32 => pcm::StorageMut::F32(&mut scratch32),
                        pcm::Representation::F64 => pcm::StorageMut::F64(&mut scratch64),
                        _ => pcm::StorageMut::I32(&mut scratchint),
                    };
                    let mut bytes = vec![0xa5; frames * 2 * encoding.bytes()];
                    let got = pack
                        .pack_range(
                            block, c.identity, offset, frames, scratch, gain, ramp, &mut bytes,
                        )
                        .unwrap();
                    assert_eq!(
                        bytes,
                        whole[offset * 2 * encoding.bytes()
                            ..(offset + frames) * 2 * encoding.bytes()]
                    );
                    stats.samples += got.samples;
                    stats.clipped += got.clipped;
                    assert!(scratch32[frames * 2..].iter().all(|v| *v == 123.0));
                    assert!(scratch64[frames * 2..].iter().all(|v| *v == 123.0));
                    assert!(scratchint[frames * 2..].iter().all(|v| *v == 123));
                }
                assert_eq!(stats, expected_stats);
            }
            // A minimal exact-range scratch is sufficient; wrong types/capacity
            // and old owner identity must still refuse without native-byte writes.
            let mut bytes = vec![0xa5; 2 * encoding.bytes()];
            let gain = pcm::Gain::new(1.0, false).unwrap();
            let scratch = match plan.representation() {
                pcm::Representation::F32 => pcm::StorageMut::F32(&mut scratch32[..2]),
                pcm::Representation::F64 => pcm::StorageMut::F64(&mut scratch64[..2]),
                _ => pcm::StorageMut::I32(&mut scratchint[..2]),
            };
            pack.pack_range(block, c.identity, 6, 1, scratch, gain, false, &mut bytes)
                .unwrap();
            for (offset, frames) in [(8, 0), (7, 1), (usize::MAX, 1), (0, 65)] {
                bytes.fill(0xa5);
                assert!(
                    pack.pack_range(
                        block,
                        c.identity,
                        offset,
                        frames,
                        pcm::StorageMut::F64(&mut scratch64),
                        gain,
                        false,
                        &mut bytes
                    )
                    .is_err()
                );
                assert!(bytes.iter().all(|b| *b == 0xa5));
            }
            let mut stale = c.identity;
            stale.output_epoch += 1;
            assert_eq!(
                pack.pack_range(
                    block,
                    stale,
                    0,
                    1,
                    pcm::StorageMut::F64(&mut scratch64),
                    gain,
                    false,
                    &mut bytes
                ),
                Err(Error::Identity)
            );
            assert!(bytes.iter().all(|b| *b == 0xa5));
            pool.recycle(&token).unwrap();
            assert!(pool.prepared(&token, c.identity).is_err());
        }
    }
}

#[test]
fn same_rate_exact_bits_counts_seek_suffix_and_owned_backpressure() {
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        for layout in [
            pcm::Conventional::Mono.layout(),
            pcm::Conventional::Stereo.layout(),
            pcm::Conventional::SevenOne.layout(),
        ] {
            let channels = layout.channels();
            let data: Vec<f64> = (0..1031 * channels)
                .map(|i| match i % 6 {
                    0 => -0.0,
                    1 => 0.5 + 2f64.powi(-40),
                    2 => -1.5,
                    3 => f64::from(f32::from_bits(1)),
                    4 => 0.0,
                    _ => -0.125,
                })
                .collect();
            let expected: Vec<f64> = data
                .iter()
                .map(|v| {
                    if native == pcm::NativeSample::F32 {
                        f64::from(*v as f32)
                    } else {
                        *v
                    }
                })
                .collect();
            let mut c = config(native, 48000, 48000);
            c.source.layout = layout;
            c.output_layout = layout;
            c.source.exact_presentation_total = Some(1031);
            for phase in [FramePhase::ZERO, FramePhase::new(1, 3).unwrap()] {
                c.phase = phase;
                let (out, metas, budget) = collect(c, &data, &[0, 1, 511, 7, 512], None);
                assert_eq!(
                    out.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                );
                assert_eq!(budget.frames, 1031);
                assert_eq!(budget.next, phase);
                assert!(
                    metas.iter().all(|m| m.output_phase == pcm::Fraction::ZERO
                        && m.presentation == m.output_span)
                );
            }
            c.phase = FramePhase::ZERO;
            for target in [0, 1, 512, 1030, 1031] {
                let (suffix, metas, budget) = collect(c, &data, &[0, 7, 512], Some(target));
                assert_eq!(
                    suffix.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    expected[target as usize * channels..]
                        .iter()
                        .map(|v| v.to_bits())
                        .collect::<Vec<_>>()
                );
                assert_eq!(budget.frames, 1031);
                if target < 1031 {
                    assert_eq!(metas[0].output_span.start, target);
                }
            }
            // Mutation after push cannot change pending ownership. Busy push/EOF
            // consume nothing, including when publication is split across slots.
            let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
            let mut pool = BlockPool::new(p.plan().pool_plan()).unwrap();
            let mut borrowed = data[..512 * channels].to_vec();
            let mut borrowed32: Vec<f32> = borrowed.iter().map(|v| *v as f32).collect();
            let samples = if native == pcm::NativeSample::F32 {
                NativeSamples::F32(pcm::Samples::Interleaved(&borrowed32))
            } else {
                NativeSamples::F64(pcm::Samples::Interleaved(&borrowed))
            };
            p.push(Input {
                samples,
                frames: 512,
                source_start: 0,
                spec: c.source,
                identity: c.identity,
            })
            .unwrap();
            borrowed.fill(7.0);
            borrowed32.fill(7.0);
            assert_eq!(
                p.push(Input {
                    samples: NativeSamples::F64(pcm::Samples::Interleaved(&[])),
                    frames: 0,
                    source_start: 512,
                    spec: c.source,
                    identity: c.identity
                }),
                Err(Error::Busy)
            );
            assert_eq!(
                p.finish_after_verified_eof(c.identity, 512),
                Err(Error::Busy)
            );
            assert_eq!(p.source_next(), 512);
            let mut actual = Vec::new();
            let mut metas = Vec::new();
            drain(&mut p, &mut pool, &mut actual, &mut metas);
            assert_eq!(
                actual.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                expected[..512 * channels]
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                p.finish_after_verified_eof(c.identity, 512),
                Err(Error::Extent)
            );
        }
    }
}

#[test]
fn same_rate_push_publish_subranges_finish_reset_allocate_nothing() {
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        for layout in [
            pcm::Conventional::Mono.layout(),
            pcm::Conventional::Stereo.layout(),
            pcm::Conventional::SevenOne.layout(),
        ] {
            let channels = layout.channels();
            let mut c = config(native, 48000, 48000);
            c.source.layout = layout;
            c.output_layout = layout;
            c.slot_frames = 512;
            let plan = Plan::new(c).unwrap();
            let pack = plan.pack_plan();
            let mut p = Pipeline::new(plan.clone()).unwrap();
            let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
            let f32s = vec![0.25f32; 512 * channels];
            let f64s = vec![0.25f64; 512 * channels];
            let mut scratch32 = vec![0.0f32; 64 * channels];
            let mut scratch64 = vec![0.0f64; 64 * channels];
            let mut bytes = vec![0; 64 * channels * c.encoding.bytes()];
            let allocation_watch = AllocationWatch::begin();
            for k in 0..4 {
                let samples = if native == pcm::NativeSample::F32 {
                    NativeSamples::F32(pcm::Samples::Interleaved(&f32s))
                } else {
                    NativeSamples::F64(pcm::Samples::Interleaved(&f64s))
                };
                p.push(Input {
                    samples,
                    frames: 512,
                    source_start: k * 512,
                    spec: c.source,
                    identity: c.identity,
                })
                .unwrap();
                let token = pool.checkout(plan.representation()).unwrap();
                p.publish(&mut pool, &token).unwrap();
                let block = pool.prepared(&token, c.identity).unwrap();
                for offset in (0..512).step_by(64) {
                    let scratch = if native == pcm::NativeSample::F32 {
                        pcm::StorageMut::F32(&mut scratch32)
                    } else {
                        pcm::StorageMut::F64(&mut scratch64)
                    };
                    pack.pack_range(
                        block,
                        c.identity,
                        offset,
                        64,
                        scratch,
                        pcm::Gain::new(0.25, offset % 128 == 0).unwrap(),
                        false,
                        &mut bytes,
                    )
                    .unwrap();
                }
                pool.recycle(&token).unwrap();
                drop(token);
            }
            assert!(p.finish_after_verified_eof(c.identity, 2048).unwrap());
            assert!(p.finish_after_verified_eof(c.identity, 2048).unwrap());
            assert_eq!(p.completion().unwrap().unwrap().frames, 2048);
            let mut id = c.identity;
            id.output_epoch += 1;
            p.reset_seek(id, 513).unwrap();
            p.cancel();
            assert_eq!(allocation_watch.finish(), 0);
        }
    }
}
