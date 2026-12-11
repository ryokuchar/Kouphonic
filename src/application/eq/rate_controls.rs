//! Application context-rate join controls. Constructed fixture matrices/facts
//! grant no decoder, initialized-output, native-write or AAC admission.
use super::*;
use crate::{metadata::technical as tech, pcm};

fn capture<T: pcm::Sample>(source_rate: u32) -> Arc<c::CapturedLoudness> {
    let facts = tech::Facts {
        format_revision: tech::FORMAT_REVISION,
        object_key: b"A finite context-rate fixture".to_vec(),
        file_bytes: 1024,
        modified_ns: 0,
        stream: tech::Stream {
            backend: tech::Backend::Symphonia,
            container: tech::Container::Wave,
            codec: tech::Codec::Pcm,
            profile: 0,
            stream_id: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            sample_rate: source_rate,
            channel_mask: 3,
            native: match T::PRECISION {
                pcm::Precision::F32 => tech::Native::F32,
                pcm::Precision::F64 => tech::Native::F64,
            },
            total_kind: tech::TotalKind::Exact,
            total_frames: Some(128),
            trim: tech::Trim::None,
            timebase_num: 1,
            timebase_den: u64::from(source_rate),
            capability_revision: 1,
            spec_revision: 1,
        },
    };
    Arc::new(c::CapturedLoudness {
        track: crate::query::TrackId::new(1).unwrap(),
        source: c::SourceVersion::from_facts(&facts).unwrap(),
        metadata_revision: NonZeroU64::new(1),
        availability: c::LoudnessAvailability::Missing,
        snapshot: None,
    })
}
fn identity() -> pcm::Identity {
    pcm::Identity {
        source: 1,
        stream: 0,
        source_generation: 1,
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: 1,
        segment: 1,
        handoff_ticket: 0,
    }
}
fn context<T: pcm::Sample>(
    source_rate: u32,
    output_rate: u32,
) -> Result<EqCompileContext, c::ContractError> {
    let layout = pcm::Layout::from_mask(3).unwrap();
    let matrix = pcm::Matrix::<T>::new(layout, layout, pcm::IncludeLfe::Off).unwrap();
    EqCompileContext::from_matrix(
        capture::<T>(source_rate),
        None,
        None,
        identity(),
        &matrix,
        output_rate,
        NonZeroU64::new(1).unwrap(),
        128,
    )
}
fn accepts<T: pcm::Sample>() {
    for output_rate in [7350, 7351, 7999, 8000, 48000, 384000] {
        let ctx = context::<T>(48000, output_rate).unwrap();
        assert_eq!(ctx.rate, output_rate);
        assert_eq!(ctx.precision, T::PRECISION);
        assert_eq!(ctx.captured().source.stream.sample_rate, 48000);
        assert_eq!(ctx.matrix.source_rate(), 48000);
        assert_eq!(ctx.matrix.output_rate(), output_rate);
        assert!(
            ctx.conversion.is_none() && ctx.incarnation.is_none() && ctx.negotiated.is_none(),
            "context-rate acceptance alone cannot invent actual runtime witnesses"
        );
    }
    // A low-rate source may target the actual selected 48k output. This does
    // not assume that any endpoint implements 7350Hz output or that AAC opens.
    for source_rate in [7350, 7351, 7999] {
        let ctx = context::<T>(source_rate, 48000).unwrap();
        assert_eq!(ctx.rate, 48000);
        assert_eq!(ctx.captured().source.stream.sample_rate, source_rate);
        assert_eq!(ctx.matrix.source_rate(), source_rate);
        assert_eq!(ctx.matrix.output_rate(), 48000);
    }
}
#[test]
fn compiler_context_joins_shared_finite_rate_envelope_in_both_precisions() {
    accepts::<f32>();
    accepts::<f64>();
}
#[test]
fn compiler_context_refuses_outside_envelope_and_preserves_actual_fact_identity_and_horizon_checks()
{
    for rate in [0, 1, 7349, 384001, u32::MAX] {
        assert!(matches!(
            context::<f32>(48000, rate),
            Err(c::ContractError::Identity)
        ));
        assert!(matches!(
            context::<f64>(48000, rate),
            Err(c::ContractError::Identity)
        ));
    }
    let layout = pcm::Layout::from_mask(3).unwrap();
    let matrix = pcm::Matrix::<f64>::new(layout, layout, pcm::IncludeLfe::Off).unwrap();
    let facts = capture::<f64>(7350);
    for horizon in [0, p::MAX_HORIZON + 1] {
        assert!(matches!(
            EqCompileContext::from_matrix(
                facts.clone(),
                None,
                None,
                identity(),
                &matrix,
                7350,
                NonZeroU64::new(1).unwrap(),
                horizon
            ),
            Err(c::ContractError::Identity)
        ));
    }
    let mut foreign = identity();
    foreign.spec_revision = 2;
    assert!(matches!(
        EqCompileContext::from_matrix(
            facts.clone(),
            None,
            None,
            foreign,
            &matrix,
            7350,
            NonZeroU64::new(1).unwrap(),
            128
        ),
        Err(c::ContractError::Identity)
    ));
    foreign = identity();
    foreign.output_epoch = 0;
    assert!(matches!(
        EqCompileContext::from_matrix(
            facts.clone(),
            None,
            None,
            foreign,
            &matrix,
            7350,
            NonZeroU64::new(1).unwrap(),
            128
        ),
        Err(c::ContractError::Identity)
    ));
    let mut malformed = (*facts).clone();
    malformed.source.stream.capability_revision = 0;
    assert!(matches!(
        EqCompileContext::from_matrix(
            Arc::new(malformed),
            None,
            None,
            identity(),
            &matrix,
            7350,
            NonZeroU64::new(1).unwrap(),
            128
        ),
        Err(c::ContractError::Identity)
    ));
    let other = pcm::Layout::from_mask(4).unwrap();
    let foreign_matrix = pcm::Matrix::<f64>::new(other, layout, pcm::IncludeLfe::Off).unwrap();
    assert!(matches!(
        EqCompileContext::from_matrix(
            facts,
            None,
            None,
            identity(),
            &foreign_matrix,
            7350,
            NonZeroU64::new(1).unwrap(),
            128
        ),
        Err(c::ContractError::Identity)
    ));
}
