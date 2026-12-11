//! GPL-3.0-only. Predicate controls; no synthetic context is an Application pass.
use super::*;
use crate::{pcm, playback::output_policy as policy};
fn integer_context(bits: u8, rate: u32) -> EqCompileContext {
    let base = context(1, -6.0);
    let mut captured = base.captured().clone();
    let native = pcm::NativeSample::Integer(
        pcm::IntegerSpec::new(32, bits, true, pcm::Alignment::Left).unwrap(),
    );
    captured.source.stream.native = technical::Native::Integer {
        signed: true,
        container_bits: 32,
        valid_bits: bits,
    };
    captured.source.stream.sample_rate = rate;
    captured.source.stream.timebase_den = u64::from(rate);
    let stereo = pcm::Conventional::Stereo.layout();
    let matrix = pcm::Matrix::<f32>::new(stereo, stereo, pcm::IncludeLfe::Off).unwrap();
    let mut ctx = EqCompileContext::from_matrix(
        Arc::new(captured),
        None,
        None,
        base.identity,
        &matrix,
        48000,
        base.revision,
        2400,
    )
    .unwrap();
    let geometry = ReadyGeometry {
        period_frames: 480,
        buffer_frames: 2400,
        input_native: native,
        output: policy::Tuple::new(
            48000,
            3,
            pcm::Encoding::Float32,
            policy::HeaderForm::Extensible,
        )
        .unwrap(),
    };
    let source = pcm::StreamSpec {
        native,
        rate,
        layout: stereo,
        organization: pcm::Organization::Interleaved,
        exact_presentation_total: Some(100),
        trim_owner: pcm::TrimOwner::Symphonia,
        trim: pcm::TrimStatus::Unavailable,
        timebase: pcm::Rational::new(1, u64::from(rate)).unwrap(),
        revision: ctx.identity.spec_revision,
    };
    let config = crate::processing::ConversionConfig {
        source,
        identity: ctx.identity,
        output_rate: 48000,
        output_layout: stereo,
        encoding: pcm::Encoding::Float32,
        precision: pcm::PrecisionPolicy::Adaptive,
        explicit_f64_stage: false,
        include_lfe: pcm::IncludeLfe::Off,
        lossless_integer_decoder: true,
        ordinary_eq: false,
        phase: crate::processing::FramePhase::ZERO,
        slot_frames: 1200,
        native_period_frames: 2400,
    };
    ctx.conversion = Some(Arc::new(
        crate::processing::Pipeline::new(crate::processing::Plan::new(config).unwrap())
            .unwrap()
            .conversion_facts()
            .unwrap(),
    ));
    ctx.negotiated = Some(geometry);
    ctx
}
#[test]
fn integer_actual_facts_required_native_identity_rate_matrix_and_epoch_fenced() {
    // Scope has the existing native/F64 registry. New integer processing is
    // admitted by actual converter facts only, without changing live routes.
    for rate in [48000, 44100] {
        for bits in [8, 16, 24] {
            for variant in 0..13 {
                let mut ctx = integer_context(bits, rate);
                match variant {
                    0 => (),
                    1 => ctx.conversion = None,
                    2 => ctx.identity.output_epoch += 1,
                    3 => ctx.identity.source_generation += 1,
                    4 => ctx.negotiated.as_mut().unwrap().input_native = pcm::NativeSample::F32,
                    5 => ctx.precision = pcm::Precision::F64,
                    6 => ctx.rate = 44100,
                    7 => ctx.layout = pcm::Conventional::Mono.layout(),
                    8 => ctx.horizon = 2399,
                    9 => ctx.negotiated.as_mut().unwrap().period_frames = 481,
                    10 => ctx.negotiated.as_mut().unwrap().buffer_frames = 2401,
                    11 => ctx.retired.store(true, Ordering::Release),
                    _ => {
                        ctx.matrix =
                            integer_context(bits, if rate == 48000 { 44100 } else { 48000 }).matrix
                    }
                }
                assert_eq!(
                    admission::inspect_startup_for_test(&ctx),
                    variant == 0,
                    "rate{rate} bits{bits} variant{variant}"
                );
            }
        }
    }
}
