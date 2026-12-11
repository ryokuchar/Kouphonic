//! Synthetic descriptors for the audio ownership refactor's unit controls.
use crate::{
    pcm,
    playback::{output_policy as policy, typed_transport as t},
};
use std::sync::Arc;

pub(super) fn segment() -> t::worker::Segment {
    let spec = pcm::StreamSpec {
        rate: 48000,
        layout: pcm::Layout::from_mask(3).unwrap(),
        native: pcm::NativeSample::F64,
        organization: pcm::Organization::Interleaved,
        exact_presentation_total: Some(256),
        trim_owner: pcm::TrimOwner::Symphonia,
        trim: pcm::TrimStatus::Verified {
            leading: 0,
            trailing: 0,
        },
        timebase: pcm::Rational::new(1, 48000).unwrap(),
        revision: 1,
    };
    let identity = pcm::Identity {
        source: 1,
        source_generation: 2,
        session: 3,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 5,
        settings_revision: 7,
        segment: 11,
        handoff_ticket: 0,
        ..Default::default()
    };
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "synthetic-no-device".into(),
            generation: 5,
        },
        policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        },
        policy::Preferences::default(),
        policy::Tuple::new(
            48000,
            3,
            pcm::Encoding::Float64,
            policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap();
    t::worker::Segment {
        spec,
        identity,
        decision,
        membership_revision: 13,
        query_revision: 17,
        lossless_integer: false,
        decode_generation: 19,
    }
}

pub(super) fn transport(segment: &t::worker::Segment) -> (t::Writer, t::Renderer, Arc<t::Control>) {
    t::transport(
        &segment.decision,
        t::Fence {
            epoch: segment.identity.output_epoch,
            device: segment.identity.device_generation,
            session: segment.identity.session,
            settings: segment.identity.settings_revision,
        },
        128,
        128,
    )
    .unwrap()
}
