//! GPL-3.0-only. ForceF64 ownership and changing gain/mute on one held block.
use kouphonic_pcm_core as pcm;
use kouphonic_processing::*;

#[test]
fn force_f64_owned_split_ranges_use_current_gain_and_mute() {
    for native in [pcm::NativeSample::F32, pcm::NativeSample::F64] {
        let c = ConversionConfig {
            source: pcm::StreamSpec {
                rate: 48000, layout: pcm::Conventional::Stereo.layout(), native,
                organization: pcm::Organization::Interleaved, exact_presentation_total: Some(5),
                trim_owner: pcm::TrimOwner::Symphonia, trim: pcm::TrimStatus::Unavailable,
                timebase: pcm::Rational::new(1, 48000).unwrap(), revision: 1,
            },
            identity: pcm::Identity { source: 77, spec_revision: 1, output_epoch: 1, ..Default::default() },
            output_rate: 48000, output_layout: pcm::Conventional::Stereo.layout(),
            encoding: pcm::Encoding::Float64, precision: pcm::PrecisionPolicy::ForceF64,
            explicit_f64_stage: false, include_lfe: pcm::IncludeLfe::Off,
            lossless_integer_decoder: true, ordinary_eq: false, phase: FramePhase::ZERO,
            slot_frames: 5, native_period_frames: 1,
        };
        let plan = Plan::new(c).unwrap();
        assert_eq!(plan.representation(), pcm::Representation::F64);
        let pack = plan.pack_plan();
        let mut pipeline = Pipeline::new(plan.clone()).unwrap();
        let mut pool = BlockPool::new(plan.pool_plan()).unwrap();
        let original = [0.5, -0.25, 0.125, -0.0625, 0.75, -0.5, 0.25, -0.125, 0.5 + f64::EPSILON, -0.5 - f64::EPSILON];
        let mut input64 = original;
        let mut input32 = original.map(|v| v as f32);
        let expected = if native == pcm::NativeSample::F32 { input32.map(f64::from) } else { original };
        let samples = if native == pcm::NativeSample::F32 { SuppliedSamples::F32(pcm::Samples::Interleaved(&input32)) } else { SuppliedSamples::F64(pcm::Samples::Interleaved(&input64)) };
        pipeline.push(Input { samples, frames: 5, source_start: 0, spec: c.source, identity: c.identity }).unwrap();
        input32.fill(9.0);
        input64.fill(9.0);
        let token = pool.checkout(plan.representation()).unwrap();
        let published = pipeline.publish(&mut pool, &token).unwrap().unwrap();
        assert_eq!(published.frames, 5);
        let block = pool.prepared(&token, c.identity).unwrap();
        for (offset, gain, muted, ramp) in [(4, 1.0, false, false), (1, 0.5, false, false), (0, 1.0, true, false), (3, 0.25, false, true), (2, 1.0, false, false), (4, 1.0, false, false)] {
            let mut scratch = [99.0; 5];
            let mut bytes = [0xa5; 16];
            pack.pack_range(block, c.identity, offset, 1, pcm::StorageMut::F64(&mut scratch), pcm::Gain::new(gain, muted).unwrap(), ramp, &mut bytes).unwrap();
            let golden = if muted { [0.0f64, 0.0] } else { [expected[offset * 2] * gain, expected[offset * 2 + 1] * gain] };
            assert_eq!(bytes.as_slice(), golden.into_iter().flat_map(f64::to_le_bytes).collect::<Vec<_>>().as_slice());
            assert_eq!(&scratch[2..], &[99.0; 3]);
        }
        pool.recycle(&token).unwrap();
        pipeline.finish_after_verified_eof(c.identity, 5).unwrap();
        println!("FORCE_F64 native={native:?}: exact reordered range bytes, current gain/mute, retained input ownership, EOF=5");
    }
}
