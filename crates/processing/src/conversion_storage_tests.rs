//! Actual converter storage must agree with admitted facts at both rates.
use super::*;

fn configuration(native: pcm::NativeSample, rate: u32, layout: pcm::Layout) -> ConversionConfig {
    ConversionConfig {
        source: pcm::StreamSpec {
            rate: 48000,
            layout,
            native,
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: None,
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Unavailable,
            timebase: pcm::Rational::new(1, 48000).unwrap(),
            revision: 1,
        },
        identity: pcm::Identity {
            spec_revision: 1,
            ..Default::default()
        },
        output_rate: rate,
        output_layout: layout,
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

#[test]
fn equal_rate_omits_only_unused_transpose_bank_and_charges_actual_storage() {
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        for mask in [4, 3, 0x63f, pcm::KNOWN_SPEAKER_MASK] {
            let layout = pcm::Layout::from_mask(mask).unwrap();
            let c = configuration(native, 48000, layout);
            let p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
            let facts = p.conversion_facts().unwrap();
            let width = p.plan().representation().bytes();
            let count = src::CHUNK * layout.channels();
            match &p.engine {
                Engine::F32(e) => {
                    assert_eq!(
                        (
                            e.native.len(),
                            e.mapped.len(),
                            e.planes.len(),
                            e.pending.len()
                        ),
                        (count, count, 0, count)
                    );
                }
                Engine::F64(e) => {
                    assert_eq!(
                        (
                            e.native.len(),
                            e.mapped.len(),
                            e.planes.len(),
                            e.pending.len()
                        ),
                        (count, count, 0, count)
                    );
                }
                _ => panic!("float owner"),
            }
            let actual = facts.resources().processing_scratch_bytes;
            assert_eq!(
                actual,
                3 * count * width + facts.resources().src.scratch_bytes
            );
            let prior = 4 * count * width + facts.resources().src.scratch_bytes;
            println!(
                "CONVERSION_STORAGE native={native:?} channels={} before={prior} after={actual} saved={}",
                layout.channels(),
                prior - actual
            );
        }
    }
}

#[test]
fn rate_change_retains_full_transpose_bank_and_actual_facts() {
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        let layout = pcm::Conventional::Stereo.layout();
        let c = configuration(native, 44100, layout);
        let p = Pipeline::new(Plan::new(c).unwrap()).unwrap();
        let facts = p.conversion_facts().unwrap();
        match &p.engine {
            Engine::F32(e) => assert_eq!(e.planes.len(), src::CHUNK * 2),
            Engine::F64(e) => assert_eq!(e.planes.len(), src::CHUNK * 2),
            _ => panic!("float owner"),
        }
        let expected = (src::CHUNK * 6 + facts.resources().src.output_capacity_frames * 2)
            * p.plan().representation().bytes()
            + facts.resources().src.scratch_bytes;
        assert_eq!(facts.resources().processing_scratch_bytes, expected);
    }
}
