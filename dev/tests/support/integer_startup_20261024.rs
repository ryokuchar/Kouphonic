//! GPL-3.0-only. Canonical integer capability, exact ingress and resource joins.
use super::*;

fn cfg(native: pcm::NativeSample, rate: u32) -> ConversionConfig {
    let mut c = config(native, rate, 48000);
    c.encoding = pcm::Encoding::Float32;
    c.slot_frames = 1200;
    c.native_period_frames = 2400;
    c
}
fn run(mut c: ConversionConfig, raw: &[i32], chunks: &[usize], seek: Option<u64>) -> Vec<f64> {
    let mut p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
    let mut pool = BlockPool::new(p.plan().pool_plan()).unwrap();
    let mut start = 0;
    if let Some(target) = seek {
        c.identity.output_epoch += 1;
        start = p.reset_seek(c.identity, target).unwrap().source_anchor as usize;
    }
    let mut out = Vec::new();
    let mut metas = Vec::new();
    let mut i = 0;
    while start < raw.len() / 2 {
        let n = chunks[i % chunks.len()].min(raw.len() / 2 - start);
        i += 1;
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
    assert!(done && p.completion().unwrap().is_some());
    if seek.is_none() {
        let budget = p.completion().unwrap().unwrap();
        let frames = raw.len() as u128 / 2;
        assert_eq!(
            budget.frames as u128,
            frames * 48000 / u128::from(c.source.rate)
        );
        assert_eq!(
            budget.next,
            FramePhase::new(
                frames * 48000 % u128::from(c.source.rate),
                u128::from(c.source.rate)
            )
            .unwrap()
        );
    }
    assert_eq!(p.plan().config().source.native, c.source.native);
    out
}

#[test]
fn capability_classes_preserve_original_packing_and_match_f32_resources() {
    for rate in [48000, 44100] {
        let f = Pipeline::new(Plan::new(cfg(pcm::NativeSample::F32, rate)).unwrap())
            .unwrap()
            .conversion_facts()
            .unwrap();
        for (container, valid, signed, alignment) in [
            (8, 8, false, pcm::Alignment::Right),
            (8, 8, true, pcm::Alignment::Left),
            (16, 16, true, pcm::Alignment::Right),
            (24, 24, true, pcm::Alignment::Left),
            (32, 24, true, pcm::Alignment::Left),
            (32, 16, true, pcm::Alignment::Right),
        ] {
            let native = pcm::NativeSample::Integer(
                pcm::IntegerSpec::new(container, valid, signed, alignment).unwrap(),
            );
            let c = cfg(native, rate);
            let p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
            let a = p.conversion_facts().unwrap();
            assert!(a.f32_stereo_startup().is_none());
            let (class, shape) = a.integer_f32_stereo_startup().unwrap();
            assert_eq!(
                class,
                match valid {
                    8 => IntegerF32Class::Valid8,
                    16 => IntegerF32Class::Valid16,
                    _ => IntegerF32Class::Valid24,
                }
            );
            assert_eq!(Some(shape), f.f32_stereo_startup());
            assert_eq!(a.config().source.native, native);
            assert_eq!(a.matrix(), f.matrix());
            assert_eq!(a.representation(), f.representation());
            assert_eq!(
                format!("{:?}", a.resources()),
                format!("{:?}", f.resources())
            );
        }
    }
}

#[test]
fn unproved_bits_and_wrong_operation_shapes_refuse() {
    for bits in 1..=32 {
        let c = cfg(integer(bits), 48000);
        let p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        assert_eq!(
            p.conversion_facts()
                .unwrap()
                .integer_f32_stereo_startup()
                .is_some(),
            matches!(bits, 8 | 16 | 24)
        );
        if bits > 24 {
            assert_eq!(p.plan().representation(), pcm::Representation::F64);
        }
    }
    for variant in 0..8 {
        let mut c = cfg(integer(24), 48000);
        match variant {
            0 => c.precision = pcm::PrecisionPolicy::ForceF64,
            1 => c.explicit_f64_stage = true,
            2 => c.source.rate = 96000,
            3 => c.output_rate = 44100,
            4 => c.source.layout = pcm::Conventional::Mono.layout(),
            5 => c.encoding = pcm::Encoding::Float64,
            6 => c.phase = FramePhase::new(13, 147).unwrap(),
            _ => {
                c.encoding = pcm::Encoding::Pcm32;
                c.lossless_integer_decoder = true;
            }
        }
        let p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        assert!(
            p.conversion_facts()
                .unwrap()
                .integer_f32_stereo_startup()
                .is_none()
        );
    }
}

#[test]
fn exact_once_integer_formula_all_8_16_values_and_24_boundaries() {
    for bits in [8, 16, 24] {
        let range = 1i32 << (bits - 1);
        let values: Vec<i32> = if bits < 24 {
            (-range..range).collect()
        } else {
            let mut v = vec![-range, -range + 1, -1, 0, 1, range - 2, range - 1];
            v.extend((0..10001).map(|i| (i * 7919 % (2 * range)) - range));
            v
        };
        let raw: Vec<i32> = values
            .iter()
            .flat_map(|v| [*v << (32 - bits), -(*v + 1) << (32 - bits)])
            .collect();
        let expected: Vec<f64> = raw.iter().map(|x| f64::from(*x) / 2147483648.0).collect();
        assert_eq!(run(cfg(integer(bits), 48000), &raw, &[512], None), expected);
        let mut invalid = Pipeline::new(Plan::new(cfg(integer(bits), 48000)).unwrap()).unwrap();
        assert_eq!(
            invalid.push(Input {
                samples: SuppliedSamples::I32(pcm::Samples::Interleaved(&[1, 0])),
                frames: 1,
                source_start: 0,
                spec: invalid.plan().config().source,
                identity: invalid.plan().config().identity
            }),
            Err(Error::Pcm(pcm::Error::Format))
        );
    }
}

#[test]
fn chunks_eof_seek_and_src_equal_independent_normalized_f32_ingress() {
    for bits in [8, 16, 24] {
        let range = 1i32 << (bits - 1);
        let raw: Vec<i32> = (0..20002)
            .map(|i| ((i * 73 % (range * 2)) - range) << (32 - bits))
            .collect();
        let normalized: Vec<f64> = raw.iter().map(|x| f64::from(*x) / 2147483648.0).collect();
        for rate in [48000, 44100] {
            let c = cfg(integer(bits), rate);
            let a = run(c, &raw, &[1, 2, 7, 511, 512, 512], None);
            let (reference, _, _) =
                collect(cfg(pcm::NativeSample::F32, rate), &normalized, &[512], None);
            assert_eq!(a, reference);
            assert_eq!(a.len() as u64, (10001u64 * 48000 / u64::from(rate)) * 2);
            for target in [1, 147, 512, 9001] {
                let suffix = run(c, &raw, &[7, 511], Some(target));
                assert_eq!(
                    suffix,
                    &a[(target * 48000 / u64::from(rate)) as usize * 2..]
                );
            }
        }
    }
}

#[test]
fn integer_5009_frames_has_exact_retained_count_and_rational_phase() {
    for bits in [8, 16, 24] {
        let raw: Vec<i32> = (0..10018).map(|i| (((i * 73) % 256) - 128) << 24).collect();
        let out = run(cfg(integer(bits), 44100), &raw, &[1, 2, 7, 511, 512], None);
        assert_eq!(out.len(), 5451 * 2);
        assert_eq!(
            FramePhase::new(5009u128 * 48000 % 44100, 44100)
                .unwrap()
                .parts(),
            (143, 147)
        );
    }
}
