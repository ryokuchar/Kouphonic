//! Deterministic original A/T/R ownership control. No permission/ID factories.
//! Full DevicePlayback coverage lives in the parent seven facade controls;
//! this control schedules real Worker/Renderer APIs on one explicit owner turn.
use super::*;
use crate::playback::session::transport_plan::{Geometry, TransportPlan};
use crate::{metadata::technical as tech, pcm};
use t::worker::{Clock, Lease, Provider, Read, Segment, Source, SourceFence, Worker};

const TOTAL: u64 = 173;
struct Time;
impl Clock for Time {
    fn now(&self) -> Duration {
        Duration::ZERO
    }
}
struct Pin;
impl Lease for Pin {
    fn validate(&mut self) -> Result<(), t::SourceFault> {
        Ok(())
    }
}
struct Provider173;
impl Provider for Provider173 {
    fn validate(&mut self, _: &Segment) -> Result<(), t::SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &Segment) -> Result<Box<dyn Lease>, t::SourceFault> {
        Ok(Box::new(Pin))
    }
    fn open(
        &mut self,
        segment: &Segment,
        _: t::Cancellation,
    ) -> Result<Box<dyn Source>, t::SourceFault> {
        Ok(Box::new(Input173 {
            segment: segment.clone(),
            next: 0,
            samples: [0; 256],
        }))
    }
}
fn sample(frame: u64, channel: usize) -> i32 {
    let left = 0x20000001i32 + frame as i32 * 37;
    if channel == 0 { left } else { -left + 13 }
}
struct Input173 {
    segment: Segment,
    next: u64,
    samples: [i32; 256],
}
impl Source for Input173 {
    fn decode_generation(&self) -> u64 {
        self.segment.decode_generation
    }
    fn read(&mut self, identity: pcm::Identity) -> Result<Read<'_>, t::SourceFault> {
        assert_eq!(identity, self.segment.identity);
        if self.next == TOTAL {
            return Ok(Read::VerifiedEnd { source_end: TOTAL });
        }
        let start = self.next;
        let frames = (TOTAL - start).min(128) as usize;
        for frame in 0..frames {
            for channel in 0..2 {
                self.samples[frame * 2 + channel] = sample(start + frame as u64, channel);
            }
        }
        self.next += frames as u64;
        Ok(Read::Chunk(crate::processing::Input {
            samples: crate::processing::SuppliedSamples::I32(pcm::Samples::Interleaved(
                &self.samples[..frames * 2],
            )),
            frames,
            source_start: start,
            spec: self.segment.spec,
            identity,
        }))
    }
    fn seek(&mut self, _: SourceFence, _: u64) -> Result<(), t::SourceFault> {
        Err(t::SourceFault::Unsupported)
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        Ok(())
    }
}
#[derive(Default)]
struct Native173 {
    submitted: u64,
    bytes: Vec<u8>,
    writes: Vec<(u64, usize)>,
}
impl t::Device for Native173 {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        Ok((self.submitted, 48000))
    }
    fn write(&mut self, frames: usize, bytes: &[u8]) -> t::Result<()> {
        assert_eq!(bytes.len(), frames * 8);
        // Independent exact integer reference, including low bits, opposite
        // channel signs and terminal padding. No production pack/DSP helper.
        for (frame, data) in bytes.chunks_exact(8).enumerate() {
            let ordinal = self.submitted + frame as u64;
            for channel in 0..2 {
                let expected = if ordinal < TOTAL {
                    sample(ordinal, channel)
                } else {
                    0
                };
                let actual =
                    i32::from_le_bytes(data[channel * 4..channel * 4 + 4].try_into().unwrap());
                assert_eq!(
                    actual, expected,
                    "native ordinal={ordinal}, channel={channel}"
                );
            }
        }
        self.bytes.extend_from_slice(bytes);
        self.writes.push((self.submitted, frames));
        self.submitted += frames as u64;
        Ok(())
    }
    fn halt(&mut self) -> t::Result<()> {
        Ok(())
    }
}
fn held(owner: &Owner, token: c::OperationToken) -> bool {
    owner
        .shared
        .eq
        .lock()
        .unwrap()
        .slots
        .iter()
        .flatten()
        .any(|slot| {
            slot.status.token == token
                && slot.status.owners_pending
                && slot.pipeline_owner != PipelineOwner::None
        })
}
fn drain_actual(owner: &mut Owner, writes: &mut Vec<c::ProcessingWriteObservation>) {
    let lane = owner.eq_runtime.compiler.lane.as_mut().unwrap();
    while let Some(receipt) = lane.take_processing_reply() {
        writes.push(receipt);
    }
    while lane.take_master_reply().is_some() {}
    while lane.take_processing_basis().is_some() {}
    while lane.take_preparation_basis().is_some() {}
}
fn write64(worker: &mut Worker<Provider173>, renderer: &mut t::Renderer, native: &mut Native173) {
    for _ in 0..16 {
        if worker.writer().queued_slots() > 0 {
            break;
        }
        worker.pump(&Time).unwrap();
    }
    assert!(
        renderer
            .begin_assembly(64, pcm::Gain::new(1.0, false).unwrap())
            .unwrap()
    );
    for _ in 0..16 {
        if renderer.assemble_turn(None).unwrap() == t::AssemblyTurn::Ready {
            break;
        }
        worker.pump(&Time).unwrap();
    }
    assert!(renderer.assembly_ready());
    assert_eq!(renderer.submit_assembly(native, 64), Ok(64));
}
#[test]
fn committed_verified_eof_never_writes_old_intent_and_requires_original_box_after_reply() {
    let sandbox = Sandbox::new("a-original-unwritten-eof");
    let mut owner = crate::application::tests::owner(&sandbox);
    let mut old_document = c::EqDocument::default();
    old_document.processing_bypassed = true;
    owner
        .initialize_eq_coordinator(old_document.clone())
        .unwrap();
    let old_token = owner.eq_reserve_preparation().unwrap();
    let layout = pcm::Layout::from_mask(3).unwrap();
    let native_sample = pcm::NativeSample::Integer(
        pcm::IntegerSpec::new(32, 32, true, pcm::Alignment::Left).unwrap(),
    );
    let identity = pcm::Identity {
        source: 1,
        source_generation: 1,
        session: 1,
        spec_revision: 1,
        output_epoch: 1,
        device_generation: 1,
        settings_revision: 1,
        segment: 1,
        ..Default::default()
    };
    let tuple = policy::Tuple::new(
        48000,
        3,
        pcm::Encoding::Pcm32,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let mut decision = policy::shared_decision(
        policy::EndpointKey {
            id: "A deterministic original EOF".into(),
            generation: 1,
        },
        policy::Source {
            rate: 48000,
            layout,
            native: native_sample,
        },
        policy::Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    // Synthetic Exclusive driver gives three exact64-frame native transactions;
    // no OS policy, endpoint or device is changed.
    decision.mode = policy::Mode::Exclusive;
    let plan =
        TransportPlan::for_slot_frames(Geometry::new(48000, 2, 4, 64, 64).unwrap(), 64).unwrap();
    let (mut writer, mut renderer, control) = t::transport(
        &decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 1,
        },
        64,
        64,
    )
    .unwrap();
    writer.install_incremental_plan(plan).unwrap();
    renderer.enable_incremental(plan).unwrap();
    let mut lane = renderer.reserve_dsp(pcm::Precision::F64).unwrap();
    let cutovers = lane.take_worker_cutover_lane().unwrap();
    let mut worker = Worker::new(Provider173, writer);
    worker.install_cutovers(cutovers).unwrap();
    worker
        .start(
            Segment {
                identity,
                decision,
                spec: pcm::StreamSpec {
                    rate: 48000,
                    layout,
                    native: native_sample,
                    organization: pcm::Organization::Interleaved,
                    exact_presentation_total: Some(TOTAL),
                    trim_owner: pcm::TrimOwner::Symphonia,
                    trim: pcm::TrimStatus::Verified {
                        leading: 0,
                        trailing: 0,
                    },
                    timebase: pcm::Rational::new(1, 48000).unwrap(),
                    revision: 1,
                },
                membership_revision: 1,
                query_revision: 1,
                lossless_integer: true,
                decode_generation: 1,
            },
            None,
        )
        .unwrap();
    let actual_worker = worker.incarnation().unwrap();
    let conversion = worker.conversion_facts().unwrap();
    assert!(actual_worker.matches(conversion));
    let captured = Arc::new(c::CapturedLoudness {
        track: crate::query::TrackId::new(1).unwrap(),
        source: c::SourceVersion {
            object_key: c::BoundedVec::new(vec![1]).unwrap(),
            file_bytes: TOTAL * 8 + 44,
            modified_ns: 0,
            stream: tech::Stream {
                backend: tech::Backend::Symphonia,
                container: tech::Container::Wave,
                codec: tech::Codec::Pcm,
                profile: 1,
                stream_id: 0,
                stream_index: 0,
                stream_count: 1,
                default_audio_count: 0,
                sample_rate: 48000,
                channel_mask: 3,
                native: tech::Native::Integer {
                    signed: true,
                    container_bits: 32,
                    valid_bits: 32,
                },
                total_kind: tech::TotalKind::Exact,
                total_frames: Some(TOTAL),
                trim: tech::Trim::None,
                timebase_num: 1,
                timebase_den: 48000,
                capability_revision: 1,
                spec_revision: 1,
            },
        },
        metadata_revision: NonZeroU64::new(1),
        availability: c::LoudnessAvailability::Missing,
        snapshot: None,
    });
    let mut previous = EqCompileContext::from_matrix(
        captured,
        None,
        None,
        identity,
        &pcm::Matrix::<f64>::new(layout, layout, pcm::IncludeLfe::Off).unwrap(),
        48000,
        NonZeroU64::new(1).unwrap(),
        64,
    )
    .unwrap();
    previous.conversion = Some(Arc::new(conversion));
    previous.incarnation = Some(actual_worker);
    previous.negotiated = Some(ReadyGeometry {
        period_frames: 64,
        buffer_frames: 64,
        input_native: native_sample,
        output: tuple,
    });
    let previous = Arc::new(previous);
    let old_intent =
        c::ProcessingIntent::capture(&old_document, c::DspRevision::new(1).unwrap()).unwrap();
    let old_key = previous.key(
        old_token,
        &old_document,
        old_document.active_profile().unwrap(),
        old_intent.stamp().revision,
    );
    let dry = render::ProcessingPrepared::bypassed(
        c::ProcessingDescriptorKey::new(
            old_key,
            old_intent,
            actual_worker.representation(),
            actual_worker.source_binding(),
        )
        .unwrap(),
    )
    .unwrap();
    let dry_view = dry.preparation_view();
    lane.desire_processing(old_intent).unwrap();
    assert!(lane.submit_processing(dry).is_ok());
    owner.eq_runtime.compiler.contexts[0] = Some(previous.clone());
    owner.eq_runtime.compiler.lane_epoch = NonZeroU64::new(1);
    owner.eq_runtime.compiler.lane = Some(lane);
    let mut native = Native173::default();
    let mut writes = Vec::new();
    worker.pump(&Time).unwrap();
    worker.pump(&Time).unwrap();
    write64(&mut worker, &mut renderer, &mut native);
    drain_actual(&mut owner, &mut writes);
    assert!(writes.iter().all(|receipt| receipt.intent() == old_intent));

    let mut desired = old_document.clone();
    desired.revision = c::DocumentRevision::new(2).unwrap();
    desired.processing_bypassed = false;
    let mut profile = desired.active_profile().unwrap().clone();
    profile.rg_mode = c::ReplayGainMode::Disabled;
    profile.preamp_without_db = c::PreampDb::new(-6.0).unwrap();
    desired.profiles = c::BoundedVec::new(vec![profile.clone()]).unwrap();
    owner.view.eq.saved = Arc::new(desired.clone());
    owner.view.eq.desired = owner.view.eq.saved.clone();
    let token = owner.eq_reserve_preparation().unwrap();
    let intent = c::ProcessingIntent::capture(&desired, c::DspRevision::new(2).unwrap()).unwrap();
    let prepared_bridge = worker.prepare_bridge(identity, intent).unwrap();
    let future = prospective_context(&previous, &prepared_bridge, intent).unwrap();
    let key = future.key(token, &desired, &profile, intent.stamp().revision);
    let scalar = p::scalar::ScalarPlan::new(p::scalar::ScalarRequest {
        gain: p::GainInput {
            requested_db: -6.0,
            peak: p::PeakInput::Unknown,
        },
        suppress_boosts: false,
        rate: 48000,
        precision: future.precision,
        matrix: future.matrix,
        basis: future.basis,
    })
    .unwrap();
    let mut candidate = render::ProcessingPrepared::scalar(
        c::ProcessingDescriptorKey::new(
            key.clone(),
            intent,
            prepared_bridge.replacement.representation(),
            prepared_bridge.replacement.source_binding(),
        )
        .unwrap(),
        scalar,
    )
    .unwrap();
    let view = candidate.preparation_view();
    let ticket = candidate
        .reserve_live(&owner.shared.eq_live_fence, dry_view.clone())
        .unwrap();
    assert!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_mut()
            .unwrap()
            .submit_processing(candidate)
            .is_ok()
    );
    write64(&mut worker, &mut renderer, &mut native);
    drain_actual(&mut owner, &mut writes);
    let commit = ticket.grant().unwrap().commit().unwrap();
    owner
        .eq_runtime
        .compiler
        .lane
        .as_mut()
        .unwrap()
        .desire_processing(intent)
        .unwrap();
    owner.eq_runtime.compiler.intent = Some(intent.stamp());
    owner.eq_runtime.compiler.processing_intent = Some(intent);
    owner.eq_runtime.compiler.intent_profile = Some(Arc::new(profile.clone()));
    let id = c::CompileJobId::new(1).unwrap();
    previous.latest_job.store(id.get(), Ordering::Release);
    owner.eq_bridge_start(Job {
        id,
        role: EqSegmentRole::Current,
        intent: intent.stamp(),
        processing_intent: intent,
        key: key.clone(),
        profile: Arc::new(profile),
        context: previous.clone(),
        source: None,
    });
    let (completion_tx, completion_rx) = std::sync::mpsc::sync_channel(1);
    {
        let task = owner.eq_runtime.compiler.bridge.task.as_mut().unwrap();
        task.job = None; // The real numerical candidate is already owned by R.
        task.future = Some(future);
        task.prepared = Some(prepared_bridge.clone());
        task.published = true;
        task.commit_sent = true;
        task.commit = Some(completion_rx);
        task.retirement_view = Some(view.clone());
    }
    assert!(held(&owner, token));
    assert!(
        renderer
            .begin_assembly(64, pcm::Gain::new(1.0, false).unwrap())
            .unwrap()
    );
    worker
        .request_bridge_commit(prepared_bridge.serial)
        .unwrap();
    let mut completion = None;
    for _ in 0..32 {
        worker.pump(&Time).unwrap();
        if let Some(result) = worker.take_bridge_completion() {
            completion = Some(result);
            break;
        }
    }
    let (serial, result) = completion.expect("actual original verified-EOF completion");
    assert_eq!(serial, prepared_bridge.serial);
    assert_eq!(result, Err(t::Error::HandoffNotReady));
    assert!(worker.fault().is_none());
    // Forward only the actual original Worker result, once. This receiver is a
    // scheduled owner boundary, not a synthesized EOF/Applied/cleanup witness.
    completion_tx.send(result.map(|()| true)).unwrap();
    drop(completion_tx);
    owner.eq_bridge_tick();
    assert!(
        owner
            .eq_runtime
            .compiler
            .bridge
            .task
            .as_ref()
            .unwrap()
            .retirement_sent
    );
    assert!(held(&owner, token));
    renderer.poll_control_turn().unwrap();
    owner.eq_bridge_tick(); // Original request reply arrives while Box is held.
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .bridge
            .task
            .as_ref()
            .unwrap()
            .retirement_reply,
        Some(render::ProcessingRetirementDisposition::ReturnedUnwritten)
    );
    let returned = owner
        .eq_runtime
        .compiler
        .lane
        .as_mut()
        .unwrap()
        .take_processing_return()
        .unwrap();
    assert!(Arc::ptr_eq(&returned.prepared.preparation_view(), &view));
    owner.eq_bridge_descriptor_returned(&dry_view); // Foreign owner is not ACK.
    assert!(
        !owner
            .eq_runtime
            .compiler
            .bridge
            .task
            .as_ref()
            .unwrap()
            .descriptor_returned
    );
    owner.eq_retire_compiler_token(token);
    assert!(
        held(&owner, token),
        "reply is not the original Box-return ACK"
    );
    assert!(owner.view.eq.processing_applied.is_none());
    assert!(
        !owner
            .eq_runtime
            .compiler
            .bridge
            .task
            .as_ref()
            .unwrap()
            .worker_applied
    );
    drop(returned); // Only now does A observe the original matching Box drop.
    owner.eq_bridge_descriptor_returned(&view);
    drop(view);
    owner.eq_bridge_tick();
    assert!(owner.eq_runtime.compiler.bridge.task.is_none());
    assert!(!held(&owner, token));
    assert_eq!(
        owner.view.eq.processing_operation.unwrap().phase,
        c::ProcessingOperationPhase::Interrupted
    );
    assert!(owner.view.eq.processing_applied.is_none());
    for _ in 0..16 {
        if renderer.assemble_turn(None).unwrap() == t::AssemblyTurn::Ready {
            break;
        }
    }
    assert!(renderer.assembly_ready());
    assert_eq!(renderer.submit_assembly(&mut native, 64), Ok(64));
    drain_actual(&mut owner, &mut writes);
    assert_eq!(renderer.submissions().content, TOTAL);
    assert_eq!(renderer.submissions().padding, 19);
    assert_eq!(native.submitted, 192);
    assert_eq!(native.bytes.len(), 192 * 8);
    assert_eq!(native.writes, [(0, 64), (64, 64), (128, 64)]);
    assert_eq!(renderer.timeline().submitted(), 192);
    // ProcessingAcceptanceStamp deliberately coalesces unchanged mode/binding/
    // recurrence across native transactions. Native writes above establish all
    // three accepted extents; the status lane emits the first unchanged span.
    assert_eq!(
        writes.len(),
        1,
        "one nonempty canonical unchanged-mode receipt"
    );
    let receipt = writes[0];
    assert_eq!(receipt.intent(), old_intent);
    assert_eq!(
        receipt.phase(),
        c::ProcessingSpanPhase::SettledNewOnly(c::ProcessingMode::Bypassed)
    );
    assert_eq!(
        receipt.content().content_output(),
        pcm::FrameSpan {
            start: 0,
            frames: 64
        }
    );
    assert_eq!(
        receipt.content().physical(),
        pcm::FrameSpan {
            start: 0,
            frames: 64
        }
    );
    assert_eq!(worker.incarnation(), Err(t::Error::HandoffNotReady));
    assert!(writes.iter().all(|receipt| receipt.representation()
        == actual_worker.representation()
        && receipt.source_binding() == actual_worker.source_binding()));
    assert!(worker.fault().is_none() && renderer.fault().is_none());
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        1
    );
    drop(commit);
    ticket.release_after_original_return();
    drop(ticket);
    drop(dry_view);
    drop(prepared_bridge);
    // Cleanup begins only after all no-write/return/PCM assertions above.
    control.request(2).unwrap();
    renderer.quiesce(&mut native).unwrap();
    renderer.finish_source_retirement(true).unwrap();
    worker.retire().unwrap();
    while owner
        .eq_runtime
        .compiler
        .lane
        .as_mut()
        .unwrap()
        .take_processing_return()
        .is_some()
    {}
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .lane
            .as_ref()
            .unwrap()
            .preparation_owners(),
        0
    );
    owner.eq_retire_compiler_token(old_token);
    owner.eq_runtime.compiler.lane = None;
}
