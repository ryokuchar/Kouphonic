//! GPL-3.0-only. Actual-Pipeline facts and provisional processing shape controls.
use super::*;

#[test]
fn actual_pipeline_f32_facts_bind_native_matrix_resources_and_identity() {
    for (rate, expected, taps) in [
        (48000, F32StereoConversion::Identity48, 0),
        (44100, F32StereoConversion::Src441To48, 256),
    ] {
        let mut c = config(pcm::NativeSample::F32, rate, 48000);
        c.encoding = pcm::Encoding::Float32;
        c.slot_frames = 1200;
        c.native_period_frames = 2400;
        let p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        let facts = p.conversion_facts().unwrap();
        assert_eq!(facts.f32_stereo_startup(), Some(expected));
        assert_eq!(facts.config().identity, c.identity);
        assert_eq!(facts.config().source, c.source);
        assert_eq!(facts.representation(), pcm::Representation::F32);
        assert_eq!(facts.resources().src.taps, taps);
        assert_eq!(
            facts.resources().filter_state_bytes,
            p.plan().resources().filter_state_bytes
        );
        let matrix =
            pcm::Matrix::<f32>::new(c.source.layout, c.output_layout, c.include_lfe).unwrap();
        assert_eq!(
            facts.matrix(),
            eq::MatrixBasis::from_matrix(&matrix, rate, 48000).unwrap()
        );
        assert!(std::mem::size_of_val(&facts) < 2048);
        if rate == 44100 {
            assert!(facts.resources().src.reported_delay_frames > 0);
            assert_eq!(p.plan().resources().src.reported_delay_frames, 0);
        }
    }
}

#[test]
fn processing_shape_refuses_other_native_precision_rates_layout_and_phase() {
    for variant in 0..9 {
        let mut c = config(pcm::NativeSample::F32, 48000, 48000);
        c.encoding = pcm::Encoding::Float32;
        match variant {
            0 => c.source.native = integer(24),
            1 => c.source.native = pcm::NativeSample::F64,
            2 => c.precision = pcm::PrecisionPolicy::ForceF64,
            3 => c.explicit_f64_stage = true,
            4 => c.source.rate = 96000,
            5 => c.output_rate = 44100,
            6 => c.source.layout = pcm::Conventional::Mono.layout(),
            7 => c.encoding = pcm::Encoding::Float64,
            8 => c.phase = FramePhase::new(13, 147).unwrap(),
            _ => unreachable!(),
        }
        let p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        assert!(
            p.conversion_facts().unwrap().f32_stereo_startup().is_none(),
            "variant {variant}"
        );
    }
}

#[test]
fn f32_ingress_nonconstant_chunks_exact_counts_and_anchored_suffix() {
    for rate in [48000, 44100] {
        let mut c = config(pcm::NativeSample::F32, rate, 48000);
        c.encoding = pcm::Encoding::Float32;
        for n in [1, 2, 7, 146, 147, 148, 511, 512, 513, 10001] {
            let raw = markers(n, 2);
            let (a, _, end) = collect(c, &raw, &[512], None);
            let (b, _, other) = collect(c, &raw, &[1, 127, 511, 3, 257], None);
            assert_eq!(a, b);
            assert_eq!(end, other);
            assert_eq!(a.len() as u64, (n as u64 * 48000 / rate as u64) * 2);
            if n == 10001 {
                for k in [1, 146, 147, 148, 512, 9001] {
                    let (suffix, _, _) = collect(c, &raw, &[127, 511], Some(k));
                    let j = (k * 48000 / rate as u64) as usize;
                    assert_eq!(suffix, &a[j * 2..]);
                }
            }
        }
    }
}
