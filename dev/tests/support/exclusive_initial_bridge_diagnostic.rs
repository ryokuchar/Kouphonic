//! R273 original-owner binding guard control, not complete startup acceptance.
//! Actual Worker/FloatBridge and pre-Start adoption; no endpoint/file/native IO.
use super::*;

struct SetupFactory;
impl Provider for SetupFactory {
    fn validate(&mut self, _: &Segment) -> std::result::Result<(), SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &Segment) -> std::result::Result<Box<dyn Lease>, SourceFault> {
        Ok(Box::new(Pin))
    }
    fn open(
        &mut self,
        segment: &Segment,
        _: Cancellation,
    ) -> std::result::Result<Box<dyn Source>, SourceFault> {
        Ok(Box::new(SetupSource(segment.clone())))
    }
}
struct SetupSource(Segment);
impl Source for SetupSource {
    fn decode_generation(&self) -> u64 {
        self.0.decode_generation
    }
    fn read(&mut self, _: pcm::Identity) -> std::result::Result<Read<'_>, SourceFault> {
        panic!("initial conversion facts must precede the first source read")
    }
    fn seek(&mut self, fence: SourceFence, _: u64) -> std::result::Result<(), SourceFault> {
        assert_eq!(fence.identity, self.0.identity);
        assert_eq!(fence.decode_generation, self.0.decode_generation);
        Ok(())
    }
    fn retire(&mut self) -> std::result::Result<(), SourceFault> {
        Ok(())
    }
}

#[test]
fn t_r273_initial_processing_constructs_actual_adaptive_i16_float_before_ready_and_preserves_seek()
{
    // Both initial zero-origin and anchored startup must keep the selected
    // floating plan. Ordinary start still constructs the exact integer route.
    for target in [None, Some(100)] {
        for requires_processing in [false, true] {
            let mut segment = fixture::segment();
            segment.identity.output_epoch = 2;
            segment.spec.exact_presentation_total = Some(10000);
            segment.spec.native = pcm::NativeSample::Integer(
                pcm::IntegerSpec::new(16, 16, true, pcm::Alignment::Left).unwrap(),
            );
            segment.lossless_integer = true;
            segment.decision = crate::playback::output_policy::shared_decision(
                segment.decision.endpoint.clone(),
                crate::playback::output_policy::Source {
                    rate: 48000,
                    layout: segment.spec.layout,
                    native: segment.spec.native,
                },
                Preferences::default(),
                Tuple::new(
                    48000,
                    3,
                    pcm::Encoding::Pcm16,
                    crate::playback::output_policy::HeaderForm::Extensible,
                )
                .unwrap()
                .wire(),
            )
            .unwrap();
            segment.decision.mode = Mode::Exclusive;
            let identity = segment.identity;
            let plan = TransportPlan::from_layout(
                48000,
                segment.spec.layout,
                pcm::Encoding::Pcm16,
                2880,
                480,
            )
            .unwrap();
            let (mut writer, mut renderer, control) = transport(
                &segment.decision,
                Fence {
                    epoch: 2,
                    device: 5,
                    session: 3,
                    settings: 7,
                },
                plan.slot_frames(),
                2880,
            )
            .unwrap();
            writer.install_incremental_plan(plan).unwrap();
            renderer.enable_incremental(plan).unwrap();
            let mut worker = Worker::new(SetupFactory, writer);
            if requires_processing {
                worker.start_for_processing(segment, target).unwrap();
            } else {
                worker.start(segment, target).unwrap();
            }
            let actual = worker.incarnation().unwrap();
            let facts = worker.conversion_facts().unwrap();
            assert!(actual.matches(facts));
            assert_eq!(actual.identity(), identity);
            assert_eq!(
                actual.supplied(),
                if requires_processing {
                    pcm::Representation::F32
                } else {
                    pcm::Representation::I32 { valid_bits: 16 }
                }
            );
            assert_eq!(facts.integer_bridge_required(), !requires_processing);
            assert_eq!(worker.writer().queued_slots(), 0);
            assert_eq!(control.queued_content_frames(), 0);
            assert_eq!(renderer.timeline.submitted(), 0);
            let mut native = Driver {
                rate: 48000,
                ..Default::default()
            };
            control.request(3).unwrap();
            renderer.quiesce(&mut native).unwrap();
            worker.retire().unwrap();
            assert_eq!(control.acknowledged(), 3);
            assert!(native.writes.is_empty());
        }
    }
}

#[test]
fn t_r273_future_scalar_requires_initial_worker_join_without_dropping_pre_W_integer_slots() {
    use crate::{eq_contract as c, playback::session::source};
    let (mut worker, mut renderer, mut port, control, identity) = bridge_rig();
    let original = worker.incarnation().unwrap();
    // Model Current Ready's real first-queued-slot requirement. No renderer
    // transaction, clock, native write or Start has occurred.
    for _ in 0..16 {
        worker.pump(&Time).unwrap();
        if worker.writer().queued_slots() > 0 {
            break;
        }
    }
    assert!(worker.writer().queued_slots() > 0);
    assert_eq!(renderer.timeline.submitted(), 0);
    let document = c::EqDocument::default();
    assert_eq!(
        document.active_profile().unwrap().rg_mode,
        c::ReplayGainMode::TrackFallbackAlbum
    );
    assert!(!document.processing_bypassed);
    let desired = c::ProcessingIntent::capture(&document, c::DspRevision::new(1).unwrap()).unwrap();
    port.install_initial_processing_intent(desired).unwrap();
    let future = worker.prepare_bridge(identity, desired).unwrap();
    // Let the original worker finish its actual pending old block and publish W.
    // The queued pre-W content is intentionally retained, never relabeled/deleted.
    worker.request_bridge_commit(future.serial).unwrap();
    let mut committed = false;
    for _ in 0..32 {
        worker.pump(&Time).unwrap();
        if let Some((serial, result)) = worker.take_bridge_completion() {
            assert_eq!(serial, future.serial);
            assert_eq!(result, Ok(()));
            committed = true;
            break;
        }
    }
    assert!(committed, "bounded original commit did not publish W");
    assert_eq!(worker.incarnation().unwrap(), future.replacement);
    assert_ne!(
        original.representation(),
        future.replacement.representation()
    );
    assert_eq!(
        original.source_binding(),
        future.replacement.source_binding()
    );

    let mut key = control_key(future.replacement, 10000, 1);
    key.source.stream.native = crate::metadata::technical::Native::Integer {
        signed: true,
        container_bits: 32,
        valid_bits: 32,
    };
    let captured_source = key.source.clone();
    let captured_revision = key.metadata_revision;
    let descriptor = c::ProcessingDescriptorKey::new(
        key,
        desired,
        future.replacement.representation(),
        future.replacement.source_binding(),
    )
    .unwrap();
    let scalar = processing::eq::scalar::ScalarPlan::new(processing::eq::scalar::ScalarRequest {
        gain: processing::eq::GainInput {
            requested_db: 0.0,
            peak: processing::eq::PeakInput::Unknown,
        },
        suppress_boosts: false,
        rate: 48000,
        precision: future.conversion.selected_precision(),
        matrix: future.conversion.matrix(),
        basis: processing::eq::InputBasis {
            source: 1,
            header_policy: 0,
            matrix: 1,
            src: 1,
        },
    })
    .unwrap();
    assert!(
        port.submit_processing(dsp::ProcessingPrepared::scalar(descriptor, scalar).unwrap())
            .is_ok()
    );
    struct Allow;
    impl crate::decoder_provider::Authority for Allow {
        fn validate(&mut self, _: &worker::Segment) -> crate::decoder_provider::Result<()> {
            Ok(())
        }
    }
    let capture_owner = source::Owner::new(
        Allow,
        crate::decoder_provider::OptionalRuntime::unavailable("R273 in-memory diagnostic only"),
    );
    let captured = capture_owner
        .bind_loudness(
            1,
            c::CapturedLoudness {
                track: crate::query::TrackId::new(1).unwrap(),
                source: captured_source,
                metadata_revision: captured_revision,
                availability: c::LoudnessAvailability::Missing,
                snapshot: None,
            },
        )
        .unwrap();
    let setup = dsp::InitialDspSetup {
        intent: desired,
        facts: Arc::new(source::DspFacts {
        seek_supported:true,
            loudness: Some(captured),
            inspection_header: None,
            expected_runtime_policy: None,
        }),
        active_channels: 3,
    };
    renderer
        .install_preparation_worker(identity, original)
        .unwrap();
    let mut native = Driver {
        rate: 48000,
        ..Default::default()
    };
    let before = control.queued_content_frames();
    for _ in 0..8 {
        // R's joined guard must not adopt this future scalar as if Ready had
        // originally published its worker. Production stays in the initial
        // preparation loop; it must not bypass that loop to drain dry old PCM.
        assert_eq!(renderer.prepare_initial_dsp(&setup, identity), Ok(false));
        assert_eq!(control.queued_content_frames(), before);
        assert!(renderer.current.is_none());
        assert_eq!(renderer.offset, 0);
        assert!(!renderer.assembly_active());
        assert!(
            renderer
                .dsp()
                .unwrap()
                .startup_diagnostic()
                .active
                .is_none()
        );
        assert_eq!(renderer.timeline.submitted(), 0);
        assert_eq!(renderer.submit_assembly(&mut native, 2880), Ok(0));
    }
    assert!(native.writes.is_empty());
    assert!(port.take_processing_reply().is_none());
    // Preserve actual cancellation, original slot returns and worker retirement.
    control.request(2).unwrap();
    renderer.quiesce(&mut native).unwrap();
    renderer.retire_source_bindings(true).unwrap();
    worker.retire().unwrap();
    assert_eq!(control.acknowledged(), 2);
}
