//! Actual I volume consumer -> R output command/receipt. Deterministic endpoint.
use super::*;

fn pending(owner: &Owner) -> render::OutputCommand {
    owner.eq_runtime.compiler.output.pending_command().unwrap()
}
fn no_profile_slots(owner: &Owner) {
    assert!(
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .all(Option::is_none)
    );
    assert_eq!(owner.eq_runtime.compiler.next_job, 0);
    assert_eq!(owner.eq_runtime.compiler.next_intent, 0);
}

#[test]
fn actual_output_busy_latest_volume_and_mute_use_no_dsp_operation_or_double_gain() {
    let sandbox = Sandbox::new("eq-actual-output-volume");
    let mut owner = owner(&sandbox, c::EqDocument::default());
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let mut rig = Rig::new(&mut owner, &ctx);
    rig.service_gain = 0.125; // cannot multiply an authoritative output plan twice
    owner.eq_record_output_intent(0.25, 7).unwrap();
    let first = pending(&owner);
    assert_eq!(
        first
            .plan
            .target_at(first.plan.total_frames().get())
            .unwrap(),
        0.25
    );
    owner.eq_submit_output(QualifiedLiveAdmission(())).unwrap();
    assert!(owner.view.eq.output.accepted.is_none());
    owner.eq_record_output_intent(0.5, 8).unwrap();
    let unsent = pending(&owner);
    assert_eq!(
        owner.eq_submit_output(QualifiedLiveAdmission(())),
        Err(c::DspReason::Busy)
    );
    assert_eq!(pending(&owner).revision, unsent.revision);
    owner.eq_record_output_intent(0.75, 9).unwrap();
    let latest = pending(&owner);
    assert!(latest.revision > unsent.revision);
    assert_eq!(
        owner.eq_submit_output(QualifiedLiveAdmission(())),
        Err(c::DspReason::Busy)
    );
    assert_eq!(pending(&owner).revision, latest.revision);
    rig.drive(&mut owner, 4); // actual first command selection, no fake receipt
    owner.eq_submit_output(QualifiedLiveAdmission(())).unwrap();
    rig.until_output(&mut owner, latest.revision);
    let accepted = owner.view.eq.output.accepted.unwrap();
    assert_eq!(accepted.revision, latest.revision);
    assert_eq!(accepted.span.output_epoch.get(), 1);
    assert!(accepted.span.span.frames > 0);
    assert_eq!(owner.view.eq.output.desired_volume_sequence, 9);
    assert_eq!(
        rig.output.last_sample.unwrap().to_bits(),
        (0.125_f64 * 0.75).to_bits()
    );
    no_profile_slots(&owner);
    owner.eq_record_output_intent(0.0, 10).unwrap();
    let mute = pending(&owner);
    owner.eq_submit_output(QualifiedLiveAdmission(())).unwrap();
    rig.until_output(&mut owner, mute.revision);
    assert_eq!(
        owner.view.eq.output.accepted.unwrap().revision,
        mute.revision
    );
    assert_eq!(
        mute.plan.target_at(mute.plan.total_frames().get()).unwrap(),
        0.0
    );
    no_profile_slots(&owner);
    let actual = owner.view.eq.output.accepted;
    assert_eq!(rig.output.last_sample.unwrap().to_bits(), 0.0_f64.to_bits());
    rig.retire(&mut owner);
    assert_eq!(
        owner.view.eq.output.accepted, actual,
        "accepted evidence survives epoch retirement"
    );
}

#[test]
fn actual_admitted_gain_stages_only_and_same_epoch_context_does_not_restart_output() {
    let sandbox = Sandbox::new("eq-output-real-admitted-gain");
    let mut owner = owner(&sandbox, c::EqDocument::default());
    let app = app(&owner);
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let rig = Rig::new(&mut owner, &ctx);
    let action_epoch = owner.epoch;
    let settings_revision = owner.view.audio.session.saved().revision;
    let sequence = app.try_gain(0.4).unwrap();
    // Real Application command admission path; its independent gain sequence
    // is consumed by Owner and reflected in the bounded output publication.
    let (_, command) = owner.shared.commands.lock().unwrap().pop_front().unwrap();
    owner.command(command);
    let first = pending(&owner);
    assert_eq!(owner.view.gain_processed, sequence);
    assert_eq!(owner.view.eq.output.desired_volume_sequence, sequence);
    assert!(
        !owner.eq_runtime.compiler.output.has_submission(),
        "closed gate never auto-submits"
    );
    assert_eq!(owner.view.audio.session.saved().revision, settings_revision);
    assert_eq!(owner.epoch, action_epoch);
    let mut next = context(2, 3.0);
    Arc::get_mut(&mut next).unwrap().revision = NonZeroU64::new(2).unwrap();
    install(&mut owner, EqSegmentRole::Current, next);
    owner.eq_output_tick();
    assert_eq!(pending(&owner).revision, first.revision);
    assert_eq!(owner.view.eq.output.prepared_revision, Some(first.revision));
    assert_eq!(
        owner.eq_record_output_intent(0.9, sequence.saturating_sub(1)),
        Err(c::ContractError::Identity)
    );
    assert_eq!(pending(&owner).revision, first.revision);
    no_profile_slots(&owner);
    rig.retire(&mut owner);
}

#[test]
fn output_receipt_fences_preserve_actual_accepted_span_and_setup_is_not_late_ready() {
    let sandbox = Sandbox::new("eq-output-receipt-fences");
    let mut owner = owner(&sandbox, c::EqDocument::default());
    owner.view.gain = 0.2;
    owner.view.gain_processed = 0;
    let setup = owner.eq_prepare_output_setup().unwrap();
    assert_eq!(setup.volume_sequence, 0);
    assert_eq!(setup.target, 0.2);
    assert!(owner.view.eq.output.accepted.is_none());
    let ctx = long_context();
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let mut rig = Rig::new(&mut owner, &ctx);
    owner.eq_record_output_intent(0.5, 1).unwrap();
    let command = pending(&owner);
    assert!(command.revision > setup.revision);
    owner.eq_submit_output(QualifiedLiveAdmission(())).unwrap();
    rig.until_output(&mut owner, command.revision);
    let actual = owner.view.eq.output.accepted.unwrap();
    let wrong_epoch = render::OutputReceipt {
        span: c::AcceptedOutputSpan {
            output_epoch: NonZeroU64::new(2).unwrap(),
            ..actual.span
        },
        ..actual
    };
    let future = render::OutputReceipt {
        revision: NonZeroU64::new(command.revision.get() + 10).unwrap(),
        ..actual
    };
    owner.eq_output_reply(wrong_epoch);
    owner.eq_output_reply(future);
    owner.eq_output_reply(actual); // duplicate is not a new accepted event
    assert_eq!(owner.view.eq.output.accepted, Some(actual));
    assert_eq!(
        owner.eq_record_output_intent(f64::NAN, 2),
        Err(c::ContractError::Range)
    );
    assert!(owner.eq_runtime.compiler.output.pending_command().is_none());
    rig.retire(&mut owner);
    assert_eq!(owner.view.eq.output.accepted, Some(actual));
}

struct MasterNative {
    segment: worker::Segment,
    at: usize,
    f32_samples: [f32; 64],
    f64_samples: [f64; 64],
    integer_samples: [i32; 64],
}
impl Source for MasterNative {
    fn decode_generation(&self) -> u64 {
        self.segment.decode_generation
    }
    fn read(
        &mut self,
        identity: crate::pcm::Identity,
    ) -> Result<worker::Read<'_>, transport::SourceFault> {
        assert_eq!(identity, self.segment.identity);
        if self.at == 32768 {
            return Ok(worker::Read::VerifiedEnd { source_end: 32768 });
        }
        let start = self.at;
        self.at += 32;
        let samples = match self.segment.spec.native {
            crate::pcm::NativeSample::F32 => crate::processing::NativeSamples::F32(
                crate::pcm::Samples::Interleaved(&self.f32_samples),
            ),
            crate::pcm::NativeSample::F64 => crate::processing::NativeSamples::F64(
                crate::pcm::Samples::Interleaved(&self.f64_samples),
            ),
            crate::pcm::NativeSample::Integer(_) => crate::processing::NativeSamples::I32(
                crate::pcm::Samples::Interleaved(&self.integer_samples),
            ),
        };
        Ok(worker::Read::Chunk(crate::processing::Input {
            samples,
            frames: 32,
            source_start: start as u64,
            spec: self.segment.spec,
            identity,
        }))
    }
    fn seek(&mut self, _: worker::SourceFence, anchor: u64) -> Result<(), transport::SourceFault> {
        self.at = anchor as usize;
        Ok(())
    }
    fn retire(&mut self) -> Result<(), transport::SourceFault> {
        Ok(())
    }
}
struct MasterFactory;
impl Provider for MasterFactory {
    fn validate(&mut self, _: &worker::Segment) -> Result<(), transport::SourceFault> {
        Ok(())
    }
    fn pin(
        &mut self,
        _: &worker::Segment,
    ) -> Result<Box<dyn worker::Lease>, transport::SourceFault> {
        Ok(Box::new(Pin))
    }
    fn open(
        &mut self,
        segment: &worker::Segment,
        _: transport::Cancellation,
    ) -> Result<Box<dyn Source>, transport::SourceFault> {
        Ok(Box::new(MasterNative {
            segment: segment.clone(),
            at: 0,
            f32_samples: [0.125; 64],
            f64_samples: [0.125; 64],
            integer_samples: [0x1000_0000; 64],
        }))
    }
}
#[derive(Default)]
struct MasterDevice {
    accepted: u64,
    last: f32,
    fail: bool,
}
impl transport::Device for MasterDevice {
    fn clock(&mut self) -> transport::Result<(u64, u64)> {
        Ok((self.accepted, 48000))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> transport::Result<()> {
        if self.fail {
            return Err(transport::Error::Device(-919));
        }
        assert_eq!(bytes.len(), frames * 8);
        if frames > 0 {
            self.last = f32::from_le_bytes(
                bytes[(frames - 1) * 8..(frames - 1) * 8 + 4]
                    .try_into()
                    .unwrap(),
            );
        }
        self.accepted += frames as u64;
        Ok(())
    }
    fn halt(&mut self) -> transport::Result<()> {
        Ok(())
    }
}
struct MasterRig {
    renderer: transport::Renderer,
    worker: worker::Worker<MasterFactory>,
    control: Arc<transport::Control>,
    device: MasterDevice,
}
impl MasterRig {
    fn new(owner: &mut Owner, native: crate::pcm::NativeSample, rate: u32) -> Self {
        let original = long_context();
        let mut captured = original.captured().clone();
        captured.source.stream.sample_rate = rate;
        captured.source.stream.timebase_den = u64::from(rate);
        captured.source.stream.total_frames = Some(32768);
        captured.source.stream.native = match native {
            crate::pcm::NativeSample::F32 => crate::metadata::technical::Native::F32,
            crate::pcm::NativeSample::F64 => crate::metadata::technical::Native::F64,
            crate::pcm::NativeSample::Integer(spec) => {
                crate::metadata::technical::Native::Integer {
                    signed: spec.signed(),
                    container_bits: spec.container_bits(),
                    valid_bits: spec.valid_bits(),
                }
            }
        };
        captured.snapshot.as_mut().unwrap().source = captured.source.clone();
        let captured = Arc::new(captured);
        let ctx = Arc::new(if native == crate::pcm::NativeSample::F64 {
            EqCompileContext::from_matrix(
                captured,
                None,
                None,
                original.identity,
                &crate::pcm::Matrix::<f64>::new(
                    original.layout,
                    original.layout,
                    crate::pcm::IncludeLfe::Off,
                )
                .unwrap(),
                48000,
                NonZeroU64::MIN,
                128,
            )
            .unwrap()
        } else {
            EqCompileContext::from_matrix(
                captured,
                None,
                None,
                original.identity,
                &crate::pcm::Matrix::<f32>::new(
                    original.layout,
                    original.layout,
                    crate::pcm::IncludeLfe::Off,
                )
                .unwrap(),
                48000,
                NonZeroU64::MIN,
                128,
            )
            .unwrap()
        });
        let tuple = policy::Tuple::new(
            48000,
            3,
            crate::pcm::Encoding::Float32,
            policy::HeaderForm::Extensible,
        )
        .unwrap();
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: "master-only-fixture".into(),
                generation: 1,
            },
            policy::Source {
                rate,
                layout: ctx.layout,
                native,
            },
            policy::Preferences::default(),
            tuple.wire(),
        )
        .unwrap();
        assert_eq!(decision.processing_precision, ctx.precision);
        let (writer, mut renderer, control) = transport::transport(
            &decision,
            transport::Fence {
                epoch: 1,
                device: 1,
                session: 1,
                settings: 1,
            },
            64,
            128,
        )
        .unwrap();
        let port = renderer.reserve_dsp(ctx.precision).unwrap();
        install(owner, EqSegmentRole::Current, ctx.clone());
        owner.eq_runtime.compiler.lane = Some(port);
        owner.eq_runtime.compiler.lane_epoch = NonZeroU64::new(1);
        owner.view.gain = 1.0;
        let setup = owner.eq_prepare_output_setup().unwrap();
        owner
            .eq_runtime
            .compiler
            .lane
            .as_mut()
            .unwrap()
            .install_initial_output(setup, NonZeroU64::MIN, 48000)
            .unwrap();
        owner.view.playback = Some(crate::playback::device::DeviceSnapshot {
            generation: 1,
            source_session: ctx.identity.source_generation,
            duration_frames: Some(32768),
            source_sample_rate: rate,
            device_generation: 1,
            state: DeviceState::Playing,
            position_frames: 0,
            played_position_frames: 0,
            requested_position_frames: None,
            preparation: None,
            seek_available: true,
            clock_available: true,
            output_stop_acknowledged: false,
            worker_completed: false,
            failure: None,
            teardown_failure: None,
            output: Some(Arc::new(crate::playback::device::OutputInfo {
                requested_mode: OutputMode::Shared,
                actual_mode: OutputMode::Shared,
                endpoint_id: "master-only-fixture".into(),
                endpoint_policy: crate::playback::device::EndpointPolicy::Default,
                format: crate::playback::conversion::AudioFormat::float32(48000, 2, 3),
                buffer_frames: 128,
                period_frames: 32,
            })),
            silent_frames: 0,
            starvation_frames: 0,
            padding_frames: 0,
            submitted_content_frames: 0,
        });
        let spec = crate::pcm::StreamSpec {
            rate,
            layout: ctx.layout,
            native,
            organization: crate::pcm::Organization::Interleaved,
            exact_presentation_total: Some(32768),
            trim_owner: crate::pcm::TrimOwner::Symphonia,
            trim: crate::pcm::TrimStatus::Verified {
                leading: 0,
                trailing: 0,
            },
            timebase: crate::pcm::Rational::new(1, u64::from(rate)).unwrap(),
            revision: 1,
        };
        let mut worker = worker::Worker::new(MasterFactory, writer);
        worker.set_period_guard(32).unwrap();
        worker
            .start(
                worker::Segment {
                    spec,
                    identity: ctx.identity,
                    decision,
                    membership_revision: 1,
                    query_revision: 1,
                    lossless_integer: matches!(native, crate::pcm::NativeSample::Integer(_)),
                    decode_generation: 1,
                },
                None,
            )
            .unwrap();
        Self {
            renderer,
            worker,
            control,
            device: MasterDevice::default(),
        }
    }
    fn step(&mut self, owner: &mut Owner) {
        for _ in 0..16 {
            self.worker.pump(&worker::Monotonic::default()).unwrap();
        }
        self.renderer
            .service(
                &mut self.device,
                32,
                crate::pcm::Gain::new(0.03125, false).unwrap(),
            )
            .unwrap();
        owner.eq_output_tick();
    }
    fn until(&mut self, owner: &mut Owner, revision: NonZeroU64) {
        for _ in 0..160 {
            if owner
                .view
                .eq
                .output
                .accepted
                .is_some_and(|r| r.revision == revision)
            {
                return;
            }
            self.step(owner);
        }
        panic!("no actual write receipt for master revision {revision}");
    }
    fn retire(mut self, owner: &mut Owner) {
        self.control.request(2).unwrap();
        self.renderer.quiesce(&mut self.device).unwrap();
        self.worker.retire().unwrap();
        self.renderer.finish_source_retirement(true).unwrap();
        let lane = owner.eq_runtime.compiler.lane.as_mut().unwrap();
        let setup = lane.installed_output_setup().unwrap();
        let command = render::OutputCommand {
            revision: NonZeroU64::new(u64::MAX - 1).unwrap(),
            output_epoch: setup.output_epoch,
            plan: p::prepare_output_gain_ramp(
                setup.precision,
                0.0,
                0.5,
                std::num::NonZeroU32::new(960).unwrap(),
            )
            .unwrap(),
        };
        assert!(
            lane.submit_master_output(setup, command).is_err(),
            "closed actual render quota rejects a new valid output command"
        );
        drop(self);
        assert_eq!(
            owner.eq_output_owner_retired(&proof(1)).unwrap(),
            EqOutputRetirementAck::Retired
        );
    }
}

#[test]
fn master_output_independent_admission_writes_f32_f64_integer_and_src_gain_once() {
    use crate::pcm::{Alignment, IntegerSpec, NativeSample as N};
    let int16 = N::Integer(IntegerSpec::new(32, 16, true, Alignment::Left).unwrap());
    let int24 = N::Integer(IntegerSpec::new(32, 24, true, Alignment::Left).unwrap());
    for (native, rate) in [
        (N::F32, 48000),
        (N::F64, 48000),
        (int16, 48000),
        (int24, 96000),
        (int16, 44100),
    ] {
        let sandbox = Sandbox::new("master-output-routes");
        let mut owner = owner(&sandbox, c::EqDocument::default());
        let mut rig = MasterRig::new(&mut owner, native, rate);
        owner.eq_output_tick();
        let initial = owner.view.eq.output.submitted_revision.unwrap();
        rig.until(&mut owner, initial);
        assert!((rig.device.last - 0.125).abs() < 0.0001);
        assert!(
            owner.eq_live_admission().is_none(),
            "master control must not qualify live EQ"
        );
        for (sequence, target) in [(1, 0.5), (2, 0.0), (3, 0.75), (4, 1.0)] {
            owner.eq_record_output_intent(target, sequence).unwrap();
            let revision = pending(&owner).revision;
            let old = owner.view.eq.output.accepted;
            owner.eq_publish_master_output();
            assert_eq!(
                owner.view.eq.output.accepted, old,
                "publication is not a successful write"
            );
            rig.until(&mut owner, revision);
            assert!(
                (f64::from(rig.device.last) - 0.125 * target).abs() < 0.0001,
                "{native:?}/{rate}: {} at {target}",
                rig.device.last
            );
            assert!(owner.eq_live_admission().is_none());
        }
        no_profile_slots(&owner);
        rig.retire(&mut owner);
    }
}

#[test]
fn master_output_full_latest_pause_stale_retirement_and_failed_write_keep_truthful_receipts() {
    let sandbox = Sandbox::new("master-output-fences");
    let mut owner = owner(&sandbox, c::EqDocument::default());
    let mut rig = MasterRig::new(&mut owner, crate::pcm::NativeSample::F32, 48000);
    owner.eq_output_tick();
    owner.eq_record_output_intent(0.5, 1).unwrap();
    owner.eq_publish_master_output(); // initial setup still fills the fixed slot
    assert!(owner.eq_runtime.compiler.output.has_pending());
    owner.eq_record_output_intent(0.75, 2).unwrap();
    let latest = pending(&owner).revision;
    rig.step(&mut owner);
    owner.view.playback.as_mut().unwrap().state = DeviceState::Paused;
    owner.eq_publish_master_output();
    assert_eq!(pending(&owner).revision, latest);
    owner.view.playback.as_mut().unwrap().state = DeviceState::Playing;
    owner.view.playback.as_mut().unwrap().generation = 2;
    owner.eq_publish_master_output();
    assert_eq!(pending(&owner).revision, latest);
    owner.view.playback.as_mut().unwrap().generation = 1;
    owner.eq_publish_master_output();
    assert!(!owner.eq_runtime.compiler.output.has_pending());
    rig.until(&mut owner, latest);
    assert!((rig.device.last - 0.09375).abs() < 1e-6);
    let accepted = owner.view.eq.output.accepted;
    owner.eq_record_output_intent(0.0, 3).unwrap();
    let command = pending(&owner);
    let lane = owner.eq_runtime.compiler.lane.as_mut().unwrap();
    let setup = lane.installed_output_setup().unwrap();
    assert!(
        lane.submit_master_output(
            render::InstalledOutputSetup {
                rate: 96000,
                ..setup
            },
            command
        )
        .is_err()
    );
    let wrong = render::OutputCommand {
        output_epoch: NonZeroU64::new(2).unwrap(),
        ..command
    };
    assert!(lane.submit_master_output(setup, wrong).is_err());
    let wrong_precision = render::OutputCommand {
        plan: p::prepare_output_gain_ramp(
            crate::pcm::Precision::F64,
            0.0,
            0.5,
            std::num::NonZeroU32::new(960).unwrap(),
        )
        .unwrap(),
        ..command
    };
    assert!(lane.submit_master_output(setup, wrong_precision).is_err());
    let wrong_rate = render::OutputCommand {
        plan: p::prepare_output_gain_ramp(
            setup.precision,
            0.0,
            0.5,
            std::num::NonZeroU32::new(480).unwrap(),
        )
        .unwrap(),
        ..command
    };
    assert!(lane.submit_master_output(setup, wrong_rate).is_err());
    owner.eq_runtime.compiler.contexts[0]
        .as_ref()
        .unwrap()
        .retired
        .store(true, Ordering::Release);
    owner.eq_publish_master_output();
    assert!(owner.eq_runtime.compiler.output.has_pending());
    owner.eq_runtime.compiler.contexts[0]
        .as_ref()
        .unwrap()
        .retired
        .store(false, Ordering::Release);
    owner.eq_publish_master_output();
    rig.device.fail = true;
    for _ in 0..16 {
        rig.worker.pump(&worker::Monotonic::default()).unwrap();
    }
    assert!(
        rig.renderer
            .service(
                &mut rig.device,
                32,
                crate::pcm::Gain::new(1.0, false).unwrap()
            )
            .is_err()
    );
    owner.eq_output_tick();
    assert_eq!(
        owner.view.eq.output.accepted, accepted,
        "failed native-write fixture cannot acknowledge mute"
    );
    rig.device.fail = false;
    rig.retire(&mut owner);
    assert_eq!(owner.view.eq.output.accepted, accepted);
}

#[test]
fn master_output_publication_during_profile_preparation_does_not_submit_that_profile() {
    let sandbox = Sandbox::new("master-output-profile-overlap");
    let mut owner = owner(&sandbox, c::EqDocument::default());
    let mut rig = MasterRig::new(&mut owner, crate::pcm::NativeSample::F32, 48000);
    owner.eq_output_tick();
    let initial = owner.view.eq.output.submitted_revision.unwrap();
    rig.until(&mut owner, initial);
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    owner.eq_record_output_intent(0.5, 1).unwrap();
    let half = pending(&owner).revision;
    owner.eq_publish_master_output();
    rig.until(&mut owner, half);
    assert!((rig.device.last - 0.0625).abs() < 1e-6);
    wait(|| {
        owner.eq_compiler_completion_tick();
        owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .is_some_and(|r| r.key.token == token)
    });
    assert!(owner.eq_live_admission().is_none());
    owner.eq_record_output_intent(0.0, 2).unwrap();
    let mute = pending(&owner).revision;
    owner.eq_publish_master_output();
    rig.until(&mut owner, mute);
    assert_eq!(rig.device.last, 0.0);
    assert!(
        owner
            .eq_runtime
            .compiler
            .ready
            .as_ref()
            .is_some_and(|r| r.key.token == token)
    );
    assert!(
        owner.view.eq.applied.is_none(),
        "master admission cannot authorize the prepared profile"
    );
    rig.retire(&mut owner);
}
