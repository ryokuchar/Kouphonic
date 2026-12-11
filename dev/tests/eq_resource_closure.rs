//! Header/container ownership certificate, not decoder/native/timing evidence.
use super::*;
use serde_json::json;
struct NoReads;
impl crate::decoder_provider::Authority for NoReads {
    fn validate(&mut self, _: &worker::Segment) -> crate::decoder_provider::Result<()> {
        panic!("Header memory certificate must not open or decode a source")
    }
}

#[test]
fn header_capture_and_capacity_certificate_closes_i_requested_bounds() {
    let sandbox = Sandbox::new("eq-i-resource-closure");
    let mut owner = owner(&sandbox, c::EqDocument::default());
    let provider =
        crate::playback::session::source::Owner::new(NoReads, crate::playback::runtime::get());
    let mut readies = Vec::new();
    let mut captures = Vec::new();
    for marker in [1, 2] {
        let base = context(marker, -7.0);
        let mut raw = base.captured().clone();
        raw.source.object_key = c::BoundedVec::new(vec![marker; 128]).unwrap();
        raw.source.stream.backend = technical::Backend::OptionalFfmpeg;
        raw.source.stream.container = technical::Container::Opus;
        raw.source.stream.codec = technical::Codec::Opus;
        let policy = c::RuntimePolicyIdentity {
            policy_revision: std::num::NonZeroU32::new(1).unwrap(),
            runtime_set_sha256: [7; 32],
            decoder_policy_sha256: [8; 32],
        };
        let snapshot = raw.snapshot.as_mut().unwrap();
        snapshot.source = raw.source.clone();
        snapshot.opus_header_q78 = Some(1536);
        snapshot.observed_header_policy = Some(policy);
        let header = c::HeaderGainFacts {
            source: raw.source.clone(),
            output_gain_q78: 1536,
            application: c::HeaderApplication::AppliedOnce,
            policy,
        };
        // Supplied memory credentials only. No Opus decoder or header-once
        // qualification is claimed; the accepted 20-case evidence owns that.
        let capture = provider.bind_loudness(u64::from(marker), raw).unwrap();
        captures.push(Arc::downgrade(&capture));
        let facts = Arc::new(crate::playback::session::source::DspFacts {
        seek_supported:true,
            loudness: Some(capture),
            inspection_header: Some(header),
            expected_runtime_policy: Some(policy),
        });
        let layout = pcm::Layout::from_mask(3).unwrap();
        let tuple = policy::Tuple::new(
            48000,
            3,
            pcm::Encoding::Float64,
            policy::HeaderForm::Extensible,
        )
        .unwrap();
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: "I header accounting".into(),
                generation: 1,
            },
            policy::Source {
                rate: 48000,
                layout,
                native: pcm::NativeSample::F64,
            },
            policy::Preferences::default(),
            tuple.wire(),
        )
        .unwrap();
        let ready = crate::playback::session::Ready {
            identity: base.identity,
            spec: pcm::StreamSpec {
                rate: 48000,
                layout,
                native: pcm::NativeSample::F64,
                organization: pcm::Organization::Interleaved,
                exact_presentation_total: Some(100),
                trim_owner: pcm::TrimOwner::Symphonia,
                trim: pcm::TrimStatus::Verified {
                    leading: 0,
                    trailing: 0,
                },
                timebase: pcm::Rational::new(1, 48000).unwrap(),
                revision: 1,
            },
            decision,
            period_frames: 32,
            buffer_frames: 128,
            boundary_trim_unknown: false,
            incarnation: None, // This fixture does not create a decoder worker.
            conversion: None,
            dsp_facts: Some(facts),
        };
        let ctx = Arc::new(
            EqCompileContext::from_ready(&ready, NonZeroU64::new(u64::from(marker)).unwrap())
                .unwrap(),
        );
        let role = if marker == 1 {
            EqSegmentRole::Current
        } else {
            EqSegmentRole::Successor
        };
        install(&mut owner, role, ctx);
        readies.push(ready);
    }
    assert!(!provider.capture_available());
    let third = provider.bind_loudness(3, context(3, -7.0).captured().clone());
    assert!(third.is_err(), "no third admitted raw capture");
    owner.eq_hold_paused_context();
    let runtime = &owner.eq_runtime.compiler;
    let a = runtime.contexts[0].as_ref().unwrap();
    let paused = runtime.paused.context.as_ref().unwrap();
    assert_eq!(a.negotiated, paused.negotiated);
    assert_eq!(a.negotiated.unwrap().period_frames, 32);
    assert_eq!(a.negotiated.unwrap().buffer_frames, 128);
    assert_eq!(a.negotiated.unwrap().input_native, pcm::NativeSample::F64);
    assert!(Arc::ptr_eq(
        a.header.as_ref().unwrap(),
        paused.header.as_ref().unwrap()
    ));
    match (&a.capture, &paused.capture) {
        (CaptureSource::Ready(a), CaptureSource::Ready(b)) => assert!(Arc::ptr_eq(a, b)),
        _ => panic!("actual Ready path"),
    }
    let headers: Vec<_> = runtime
        .contexts
        .iter()
        .flatten()
        .map(|ctx| {
            let CaptureSource::Ready(facts) = &ctx.capture else {
                panic!("Ready")
            };
            let raw = &facts.loudness.as_ref().unwrap().captured;
            let header = ctx.header.as_ref().unwrap();
            assert_eq!(raw.source.object_key.retained_capacity(), 128);
            assert_eq!(
                raw.snapshot
                    .as_ref()
                    .unwrap()
                    .source
                    .object_key
                    .retained_capacity(),
                128
            );
            assert_eq!(header.source.object_key.retained_capacity(), 128);
            assert_eq!(
                facts
                    .inspection_header
                    .as_ref()
                    .unwrap()
                    .source
                    .object_key
                    .retained_capacity(),
                128
            );
            assert_ne!(
                facts
                    .inspection_header
                    .as_ref()
                    .unwrap()
                    .source
                    .object_key
                    .as_slice()
                    .as_ptr(),
                header.source.object_key.as_slice().as_ptr()
            );
            Arc::downgrade(header)
        })
        .collect();
    let mut points = c::EqDocument::default();
    for _ in 0..31 {
        points = points
            .apply_action(&c::ProfileAction::AddPoint {
                profile: points.active_profile_id,
            })
            .unwrap();
    }
    points = points
        .apply_action(&c::ProfileAction::AddPoint {
            profile: points.active_profile_id,
        })
        .unwrap();
    let point_capacity = points.active_profile().unwrap().points.retained_capacity();
    assert!(point_capacity <= 2 * c::MAX_POINTS);
    let mut profiles = c::EqDocument::default();
    for _ in 1..8 {
        profiles = profiles.apply_action(&c::ProfileAction::New).unwrap();
    }
    let profile_capacity = profiles.profiles.retained_capacity();
    assert!(profile_capacity <= 2 * c::MAX_PROFILES);
    owner.eq_close_compiler();
    drop(owner);
    assert!(headers.iter().all(|weak| weak.upgrade().is_none()));
    assert!(captures.iter().all(|weak| weak.upgrade().is_some()));
    drop(readies);
    assert!(captures.iter().all(|weak| weak.upgrade().is_none()));
    assert!(provider.capture_available());
    let report = json!({"scope":"Actual source capture quota/from_ready/context header clone/paused sharing/original compiler close. Supplied header facts, no decoder or timing claim.","header_sources":2,"context_wrappers":3,"header_key_capacity_each":128,"raw_key_capacity_each":128,"snapshot_key_capacity_each":128,"inspection_key_capacity_each":128,"third_capture_refused":true,"headers_retired_after_compiler_close":true,"captures_retired_after_original_ready_disposal":true,"point_capacity_after_31_to_32":point_capacity,"profile_capacity_after_7_to_8":profile_capacity,"normal_and_test_compile_checked_requested_base":accounting::REQUESTED_BASE,"document_heap_upper":accounting::DOCUMENT_HEAP,"metadata_heap_upper":accounting::METADATA_HEAP,"per_external_eq_presentation":accounting::PER_PRESENTATION,"per_external_coefficient_cursor":accounting::PER_CURSOR,"thread_reservation_each":I_THREAD_STACK_RESERVATION,"meaning":"Requested-size envelope, not physical heap/working set or a positive admission witness. Existing maximum/writer receipts were not rerun."});
    println!("closure-control.json {report}");
}

#[test]
fn requested_layout_roots_include_shared_and_actual_capture_allowances() {
    assert!(accounting::ROOTS_USED < accounting::FIXED_ROOTS);
    assert!(
        accounting::ROOTS_USED
            >= std::mem::size_of::<crate::application::Shared>()
                + super::COMPILER_CAPTURE_ALLOWANCE
                + crate::application::settings_writer::EQ_WRITER_CAPTURE_ALLOWANCE
    );
    assert!(
        super::COMPILER_CAPTURE_ALLOWANCE
            >= std::mem::size_of::<std::sync::Weak<crate::application::Shared>>()
    );
    assert!(
        crate::application::settings_writer::EQ_WRITER_CAPTURE_ALLOWANCE
            >= std::mem::size_of::<std::sync::Weak<crate::application::Shared>>()
    );
}

#[test]
fn requested_layout_report_matches_current_i_terms_without_starting_owners() {
    let report = crate::application::Application::eq_requested_resource_accounting();
    assert_eq!(report, accounting::report());
    assert_eq!(report["layout_graph"], "test");
    assert_eq!(report["requested_base_bytes"], accounting::REQUESTED_BASE);
    assert_eq!(report["root_used_bytes"], accounting::ROOTS_USED);
    assert_eq!(
        report["registered_source_diagnostic_root_bytes_once_in_fixed_roots"],
        crate::decoder_provider::REGISTERED_SOURCE_DIAGNOSTIC_ROOT_BYTES
    );
    assert_eq!(crate::decoder_provider::REGISTERED_SOURCE_DIAGNOSTIC_ROOT_BYTES, 6144);
    assert_eq!(
        report["source_provider_probe_diagnostic_root_bytes_once_in_fixed_roots"],
        crate::playback::app_engine::SOURCE_PROVIDER_PROBE_DIAGNOSTIC_BYTES
    );
    assert_eq!(
        crate::playback::app_engine::SOURCE_PROVIDER_PROBE_DIAGNOSTIC_BYTES,
        2048
    );
    assert_eq!(
        report["source_provider_probe_replacement_error_work_bytes_once_in_fixed_roots"],
        crate::playback::app_engine::SOURCE_PROVIDER_PROBE_REPLACEMENT_WORK_BYTES
    );
    assert_eq!(
        crate::playback::app_engine::SOURCE_PROVIDER_PROBE_REPLACEMENT_WORK_BYTES,
        2048
    );
    assert_eq!(
        report["shared_layout_bytes"],
        std::mem::size_of::<crate::application::Shared>()
    );
    assert_eq!(report["completion_weak_handles"], 2);
    assert_eq!(report["shared_live_fence_allocations"], 1);
    assert_eq!(
        report["worker_stack_reservation_each_bytes"],
        I_THREAD_STACK_RESERVATION
    );
}

#[test]
fn requested_layout_r_report_matches_constructor_and_refusals() {
    let tuple = policy::Tuple::new(
        48000,
        3,
        pcm::Encoding::Float64,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        let report =
            render::Facade::requested_resource_accounting(tuple, 2400, precision, 19200).unwrap();
        let charge =
            render::Facade::resource_control_constructor_charge(tuple, 2400, precision, 19200)
                .unwrap();
        assert_eq!(report["charged_bytes"], charge);
        assert_eq!(report["layout_graph"], "test");
        assert_eq!(report["window_frames"], 256);
        assert_eq!(
            report["live_fence_allowance_bytes"],
            accounting::report()["live_fence_allowance_bytes"]
        );
        for (frames, native) in [(0, 19200), (2400, 1024 * 1024)] {
            assert!(
                render::Facade::requested_resource_accounting(tuple, frames, precision, native)
                    .is_err()
            );
            assert!(
                render::Facade::resource_control_constructor_charge(
                    tuple, frames, precision, native
                )
                .is_err()
            );
        }
    }
}
