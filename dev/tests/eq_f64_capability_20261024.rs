//! GPL-3.0-only. Actual converter facts joined to captured original provenance.
//! Synthetic contexts test predicates only, never claim an Application result.
use super::*;
use crate::{pcm, playback::output_policy as policy};
fn f64_context(
    native: pcm::NativeSample,
    rate: u32,
    precision: pcm::PrecisionPolicy,
) -> EqCompileContext {
    let base = context(1, -6.);
    let mut capture = base.captured().clone();
    capture.source.stream.native = match native {
        pcm::NativeSample::F32 => technical::Native::F32,
        pcm::NativeSample::F64 => technical::Native::F64,
        pcm::NativeSample::Integer(n) => technical::Native::Integer {
            signed: n.signed(),
            container_bits: n.container_bits(),
            valid_bits: n.valid_bits(),
        },
    };
    capture.source.stream.sample_rate = rate;
    capture.source.stream.timebase_den = u64::from(rate);
    let stereo = pcm::Conventional::Stereo.layout();
    let matrix = pcm::Matrix::<f64>::new(stereo, stereo, pcm::IncludeLfe::Off).unwrap();
    let mut ctx = EqCompileContext::from_matrix(
        Arc::new(capture),
        None,
        None,
        base.identity,
        &matrix,
        48000,
        base.revision,
        2400,
    )
    .unwrap();
    let config = crate::processing::ConversionConfig {
        source: pcm::StreamSpec {
            native,
            rate,
            layout: stereo,
            organization: pcm::Organization::Interleaved,
            exact_presentation_total: Some(5009),
            trim_owner: pcm::TrimOwner::Symphonia,
            trim: pcm::TrimStatus::Unavailable,
            timebase: pcm::Rational::new(1, u64::from(rate)).unwrap(),
            revision: ctx.identity.spec_revision,
        },
        identity: ctx.identity,
        output_rate: 48000,
        output_layout: stereo,
        encoding: pcm::Encoding::Float32,
        precision,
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
    ctx.negotiated = Some(ReadyGeometry {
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
    });
    ctx
}
fn integer(bits: u8) -> pcm::NativeSample {
    pcm::NativeSample::Integer(pcm::IntegerSpec::new(32, bits, true, pcm::Alignment::Left).unwrap())
}
#[test]
fn f64_actual_facts_authenticate_native_policy_matrix_identity_geometry_and_retirement() {
    for native in [
        integer(8),
        integer(16),
        integer(24),
        integer(32),
        pcm::NativeSample::F32,
        pcm::NativeSample::F64,
    ] {
        for rate in [48000, 44100, 96000] {
            for variant in 0..16 {
                let mut ctx = f64_context(native, rate, pcm::PrecisionPolicy::ForceF64);
                match variant {
                    0 => (),
                    1 => ctx.conversion = None,
                    2 => ctx.identity.output_epoch += 1,
                    3 => ctx.identity.source_generation += 1,
                    4 => ctx.negotiated.as_mut().unwrap().input_native = integer(31),
                    5 => ctx.precision = pcm::Precision::F32,
                    6 => ctx.rate = 44100,
                    7 => ctx.layout = pcm::Conventional::Mono.layout(),
                    8 => ctx.horizon = 2399,
                    9 => ctx.negotiated.as_mut().unwrap().period_frames = 481,
                    10 => ctx.negotiated.as_mut().unwrap().buffer_frames = 2401,
                    11 => ctx.retired.store(true, Ordering::Release),
                    12 => {
                        ctx.matrix = f64_context(
                            native,
                            if rate == 48000 { 44100 } else { 48000 },
                            pcm::PrecisionPolicy::ForceF64,
                        )
                        .matrix
                    }
                    13 => ctx.identity.settings_revision += 1,
                    14 => ctx.identity.spec_revision += 1,
                    _ => {
                        ctx.negotiated.as_mut().unwrap().output = policy::Tuple::new(
                            48000,
                            3,
                            pcm::Encoding::Float64,
                            policy::HeaderForm::Extensible,
                        )
                        .unwrap()
                    }
                }
                // The pre-existing native-F64 identity fixture route remains
                // available without conversion facts. It grants no new shape.
                let legacy = variant == 1 && native == pcm::NativeSample::F64 && rate == 48000;
                assert_eq!(
                    admission::inspect_startup_for_test(&ctx),
                    variant == 0 || legacy,
                    "{native:?} {rate} variant{variant}"
                );
            }
        }
    }
}
#[test]
fn f64_adaptive_only_wide_native_and_unsupported_actual_facts_cannot_fall_back() {
    for rate in [48000, 44100, 96000] {
        for native in [
            integer(8),
            integer(16),
            integer(24),
            integer(25),
            integer(31),
            integer(32),
            pcm::NativeSample::F32,
            pcm::NativeSample::F64,
        ] {
            for precision in [
                pcm::PrecisionPolicy::Adaptive,
                pcm::PrecisionPolicy::ForceF64,
            ] {
                let ctx = f64_context(native, rate, precision);
                let expected = match native {
                    pcm::NativeSample::F32 => precision == pcm::PrecisionPolicy::ForceF64,
                    pcm::NativeSample::F64 => true,
                    pcm::NativeSample::Integer(n) => {
                        n.valid_bits() == 32
                            || matches!(n.valid_bits(), 8 | 16 | 24)
                                && precision == pcm::PrecisionPolicy::ForceF64
                    }
                };
                assert_eq!(
                    admission::inspect_startup_for_test(&ctx),
                    expected,
                    "{native:?} {rate} {precision:?}"
                );
            }
        }
    }
    for variant in 0..4 {
        let mut ctx = f64_context(
            pcm::NativeSample::F64,
            48000,
            pcm::PrecisionPolicy::ForceF64,
        );
        let mut cfg = ctx.conversion.unwrap().config();
        match variant {
            0 => cfg.explicit_f64_stage = true,
            1 => cfg.phase = crate::processing::FramePhase::new(1, 2).unwrap(),
            2 => cfg.native_period_frames = 2401,
            _ => cfg.source.rate = 88200,
        }
        ctx.conversion = Some(Arc::new(
            crate::processing::Pipeline::new(crate::processing::Plan::new(cfg).unwrap())
                .unwrap()
                .conversion_facts()
                .unwrap(),
        ));
        assert!(!admission::inspect_startup_for_test(&ctx));
    }
    admission::assert_production_registry_mismatch_controls();
}
