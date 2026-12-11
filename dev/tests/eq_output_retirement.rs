//! Original-owner join/epoch/ACK protocol controls, no native cleanup claim.
use super::*;
use crate::playback::{output_policy as policy, typed_transport as transport};
#[path = "eq_predecessor_retention.rs"]
mod predecessor_retention;

struct Proof {
    epoch: NonZeroU64,
    joined: bool,
    released: bool,
    sources: bool,
    safe: bool,
}
impl EqOutputRetirementProof for Proof {
    fn output_epoch(&self) -> NonZeroU64 {
        self.epoch
    }
    fn owner_joined(&self) -> bool {
        self.joined
    }
    fn output_released(&self) -> bool {
        self.released
    }
    fn sources_retired(&self) -> bool {
        self.sources
    }
    fn cleanup_safe(&self) -> bool {
        self.safe
    }
}
fn proof(epoch: u64) -> Proof {
    Proof {
        epoch: NonZeroU64::new(epoch).unwrap(),
        joined: true,
        released: true,
        sources: true,
        safe: true,
    }
}
fn rig(
    owner: &mut Owner,
    epoch: u64,
) -> (
    transport::Writer,
    transport::Renderer,
    Arc<transport::Control>,
    policy::Decision,
) {
    let tuple = policy::Tuple::new(
        48000,
        3,
        crate::pcm::Encoding::Float64,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "I output retirement fake".into(),
            generation: epoch,
        },
        policy::Source {
            rate: 48000,
            layout: tuple.layout(),
            native: crate::pcm::NativeSample::F64,
        },
        policy::Preferences::default(),
        tuple.wire(),
    )
    .unwrap();
    let (writer, mut renderer, control) = transport::transport(
        &decision,
        transport::Fence {
            epoch,
            device: epoch,
            session: 1,
            settings: 1,
        },
        64,
        128,
    )
    .unwrap();
    let port = renderer.reserve_dsp(crate::pcm::Precision::F64).unwrap();
    assert!(owner.eq_runtime.compiler.lane.is_none());
    owner.eq_runtime.compiler.lane = Some(port);
    owner.eq_runtime.compiler.lane_epoch = NonZeroU64::new(epoch);
    (writer, renderer, control, decision)
}
fn lane(owner: &mut Owner, epoch: u64) -> transport::Renderer {
    rig(owner, epoch).1
}
fn render_fixture(owner: &mut Owner) -> (c::DspKey, Box<render::Prepared>) {
    let candidate = owner.eq_runtime.compiler.ready.take().unwrap();
    let key = candidate.key.clone();
    owner
        .eq_runtime
        .compiler
        .service
        .as_mut()
        .unwrap()
        .release(&key);
    let index = owner
        .eq_runtime
        .compiler
        .render_records
        .iter()
        .position(Option::is_none)
        .unwrap();
    owner.eq_runtime.compiler.render_records[index] = Some(RenderRecord {
        binding: None,
        processing_intent: candidate.processing_intent,
        key: key.clone(),
        preparation: candidate.prepared.preparation_view(),
        profile: candidate.profile,
        coefficients: candidate.coefficients,
        gains: Some(candidate.gains),
    });
    owner
        .shared
        .eq
        .lock()
        .unwrap()
        .slots
        .iter_mut()
        .flatten()
        .find(|s| s.status.token == key.token)
        .unwrap()
        .pipeline_owner = PipelineOwner::Render;
    (key, candidate.prepared)
}

#[test]
fn output_join_detaches_queued_descriptor_before_releasing_its_token_and_is_idempotent() {
    let sandbox = Sandbox::new("eq-output-join");
    let mut owner = owner(&sandbox, document());
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, token);
    let renderer = lane(&mut owner, 1);
    let (key, descriptor) = render_fixture(&mut owner);
    let port = owner.eq_runtime.compiler.lane.as_mut().unwrap();
    port.desire(key.dsp_revision).unwrap();
    port.submit(descriptor)
        .unwrap_or_else(|_| panic!("fixture lane rejected"));
    let before = state(&owner, token).unwrap();
    assert!(before.owners_pending);
    let not_joined = Proof {
        joined: false,
        ..proof(1)
    };
    assert!(owner.eq_output_owner_retired(&not_joined).is_err());
    assert!(owner.eq_runtime.compiler.lane.is_some());
    assert!(state(&owner, token).unwrap().owners_pending);
    // Actual Rust owner join drops the renderer consumer. The unsent queued Box
    // still belongs to the retained producer until the control owner drops it.
    thread::spawn(move || drop(renderer)).join().unwrap();
    assert_eq!(
        owner.eq_output_owner_retired(&proof(1)).unwrap(),
        EqOutputRetirementAck::Retired
    );
    assert!(owner.eq_runtime.compiler.lane.is_none());
    assert!(owner.eq_runtime.compiler.lane_epoch.is_none());
    assert!(state(&owner, token).is_none());
    assert!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .all(Option::is_none)
    );
    assert_eq!(
        owner.eq_output_owner_retired(&proof(1)).unwrap(),
        EqOutputRetirementAck::Retired
    );
}

#[test]
fn late_old_retirement_and_receipt_cannot_clear_new_epoch_or_newer_applied() {
    let sandbox = Sandbox::new("eq-output-old-epoch");
    let mut owner = owner(&sandbox, document());
    install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
    let first = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, first);
    let old_renderer = lane(&mut owner, 1);
    let (old_key, old_descriptor) = render_fixture(&mut owner);
    drop(old_descriptor);
    drop(old_renderer);
    assert_eq!(
        owner.eq_output_owner_retired(&proof(1)).unwrap(),
        EqOutputRetirementAck::Retired
    );
    let mut next = context(2, 2.0);
    let ctx = Arc::get_mut(&mut next).unwrap();
    ctx.identity.output_epoch = 2;
    ctx.identity.device_generation = 2;
    install(&mut owner, EqSegmentRole::Current, next);
    let second = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, second);
    let new_renderer = lane(&mut owner, 2);
    let (key, descriptor) = render_fixture(&mut owner);
    let receipt = render::Receipt {
        token: key.token,
        revision: key.dsp_revision,
        identity: key.identity,
        state: c::DspState::Applied,
        span: Some(c::AcceptedOutputSpan {
            output_epoch: NonZeroU64::new(2).unwrap(),
            span: crate::pcm::FrameSpan {
                start: 0,
                frames: 8,
            },
        }),
        reason: None,
    };
    owner.eq_render_reply(render::Reply {
        receipt,
        retired: None,
    });
    let applied = owner.view.eq.applied.clone().unwrap();
    assert_eq!(
        owner.eq_output_owner_retired(&proof(1)).unwrap(),
        EqOutputRetirementAck::Retired
    );
    owner.eq_render_reply(render::Reply {
        receipt: render::Receipt {
            token: old_key.token,
            revision: old_key.dsp_revision,
            identity: old_key.identity,
            ..receipt
        },
        retired: None,
    });
    assert_eq!(owner.eq_runtime.compiler.lane_epoch.unwrap().get(), 2);
    assert!(state(&owner, second).unwrap().owners_pending);
    assert!(Arc::ptr_eq(
        owner.view.eq.applied.as_ref().unwrap(),
        &applied
    ));
    assert!(
        owner
            .view
            .eq
            .coefficients
            .applied()
            .unwrap()
            .matches_applied(&applied)
    );
    drop(descriptor);
    drop(new_renderer);
    assert_eq!(
        owner.eq_output_owner_retired(&proof(2)).unwrap(),
        EqOutputRetirementAck::Retired
    );
    assert!(Arc::ptr_eq(
        owner.view.eq.applied.as_ref().unwrap(),
        &applied
    ));
}

#[test]
fn output_retirement_cancellation_ack_waits_for_real_completion_before_successor_promotion() {
    let sandbox = Sandbox::new("eq-output-cancel-ack");
    let mut owner = owner(&sandbox, document());
    let a = context(1, -7.0);
    install(&mut owner, EqSegmentRole::Current, a.clone());
    let mut b = context(2, 2.0);
    let raw = Arc::get_mut(&mut b).unwrap();
    raw.identity.output_epoch = 2;
    raw.identity.device_generation = 2;
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    let gate = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .gate
        .clone();
    let hold = gate.arm();
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    let renderer = lane(&mut owner, 1);
    drop(renderer);
    assert_eq!(
        owner.eq_output_owner_retired(&proof(1)).unwrap(),
        EqOutputRetirementAck::PendingCompiler
    );
    assert!(owner.eq_runtime.compiler.lane.is_none());
    assert!(state(&owner, token).unwrap().owners_pending);
    assert!(owner.eq_runtime.compiler.contexts[0].is_some());
    assert!(owner.eq_promote_compile_successor(b.identity).is_err());
    drop(hold);
    wait(|| {
        service(&mut owner);
        state(&owner, token).is_none()
    });
    assert_eq!(
        owner.eq_output_owner_retired(&proof(1)).unwrap(),
        EqOutputRetirementAck::Retired
    );
    owner.eq_promote_compile_successor(b.identity).unwrap();
    assert!(Arc::ptr_eq(
        owner.eq_runtime.compiler.contexts[0].as_ref().unwrap(),
        &b
    ));
    assert!(owner.eq_runtime.compiler.contexts[1].is_none());
}

#[test]
fn consumed_source_ack_waits_for_compiler_then_promotes_b_without_detaching_live_epoch() {
    let sandbox = Sandbox::new("eq-source-cancel-promotion");
    let mut owner = owner(&sandbox, document());
    let a = context(1, -7.0);
    let b = context(2, 2.0);
    install(&mut owner, EqSegmentRole::Current, a.clone());
    install(&mut owner, EqSegmentRole::Successor, b.clone());
    let gate = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .gate
        .clone();
    let hold = gate.arm();
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    let renderer = lane(&mut owner, 1);
    // The R producer must invoke this only for its actual consumed-source event.
    // Its false result is a withheld source ACK, not a delayed cursor label.
    assert!(!owner.eq_retire_compile_segment(a.identity));
    assert!(owner.eq_promote_compile_successor(b.identity).is_err());
    assert_eq!(owner.eq_runtime.compiler.lane_epoch.unwrap().get(), 1);
    assert!(owner.eq_runtime.compiler.contexts[1].is_some());
    drop(hold);
    wait(|| {
        service(&mut owner);
        state(&owner, token).is_none()
    });
    assert!(owner.eq_retire_compile_segment(a.identity));
    owner.eq_promote_compile_successor(b.identity).unwrap();
    assert!(Arc::ptr_eq(
        owner.eq_runtime.compiler.contexts[0].as_ref().unwrap(),
        &b
    ));
    assert_eq!(owner.eq_runtime.compiler.lane_epoch.unwrap().get(), 1);
    drop(renderer);
    assert_eq!(
        owner.eq_output_owner_retired(&proof(1)).unwrap(),
        EqOutputRetirementAck::Retired
    );
}

#[test]
fn close_seek_and_device_failure_require_safe_original_owner_release() {
    for scenario in ["close", "seek", "device-failure"] {
        let sandbox = Sandbox::new("eq-output-cleanup-disposition");
        let mut owner = owner(&sandbox, document());
        install(&mut owner, EqSegmentRole::Current, context(1, -7.0));
        let token = owner
            .eq_prepare_saved_segment(EqSegmentRole::Current)
            .unwrap();
        prepared(&mut owner, token);
        let renderer = lane(&mut owner, 1);
        let (_, descriptor) = render_fixture(&mut owner);
        if scenario == "close" {
            owner.eq_close_compiler();
        }
        let bad = Proof {
            safe: false,
            ..proof(1)
        };
        assert!(owner.eq_output_owner_retired(&bad).is_err(), "{scenario}");
        assert!(owner.eq_runtime.compiler.lane.is_some());
        assert!(state(&owner, token).unwrap().owners_pending);
        let not_released = Proof {
            released: false,
            ..proof(1)
        };
        assert!(owner.eq_output_owner_retired(&not_released).is_err());
        let sources_live = Proof {
            sources: false,
            ..proof(1)
        };
        assert!(owner.eq_output_owner_retired(&sources_live).is_err());
        drop(descriptor);
        drop(renderer);
        assert_eq!(
            owner.eq_output_owner_retired(&proof(1)).unwrap(),
            EqOutputRetirementAck::Retired
        );
        assert!(state(&owner, token).is_none());
        assert!(owner.eq_runtime.compiler.lane.is_none());
    }
}

#[test]
fn accepted_real_lane_reply_is_drained_before_joined_epoch_records_retire() {
    use transport::worker::{self, Provider, Source};
    struct Pin;
    impl worker::Lease for Pin {
        fn validate(&mut self) -> Result<(), transport::SourceFault> {
            Ok(())
        }
    }
    struct Native {
        segment: worker::Segment,
        position: usize,
        data: [f64; 200],
    }
    impl Source for Native {
        fn decode_generation(&self) -> u64 {
            1
        }
        fn read(
            &mut self,
            identity: crate::pcm::Identity,
        ) -> Result<worker::Read<'_>, transport::SourceFault> {
            assert_eq!(identity, self.segment.identity);
            if self.position == 100 {
                return Ok(worker::Read::VerifiedEnd { source_end: 100 });
            }
            let start = self.position;
            self.position = (self.position + 32).min(100);
            Ok(worker::Read::Chunk(crate::processing::Input {
                samples: crate::processing::NativeSamples::F64(crate::pcm::Samples::Interleaved(
                    &self.data[start * 2..self.position * 2],
                )),
                frames: self.position - start,
                source_start: start as u64,
                spec: self.segment.spec,
                identity,
            }))
        }
        fn seek(
            &mut self,
            _: worker::SourceFence,
            anchor: u64,
        ) -> Result<(), transport::SourceFault> {
            self.position = anchor as usize;
            Ok(())
        }
        fn retire(&mut self) -> Result<(), transport::SourceFault> {
            Ok(())
        }
    }
    struct Factory;
    impl Provider for Factory {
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
            s: &worker::Segment,
            _: transport::Cancellation,
        ) -> Result<Box<dyn Source>, transport::SourceFault> {
            Ok(Box::new(Native {
                segment: s.clone(),
                position: 0,
                data: [0.25; 200],
            }))
        }
    }
    #[derive(Default)]
    struct Output {
        writes: usize,
    }
    impl transport::Device for Output {
        fn clock(&mut self) -> transport::Result<(u64, u64)> {
            Ok((0, 48000))
        }
        fn write(&mut self, frames: usize, bytes: &[u8]) -> transport::Result<()> {
            assert_eq!(bytes.len(), frames * 16);
            self.writes += 1;
            Ok(())
        }
        fn halt(&mut self) -> transport::Result<()> {
            Ok(())
        }
    }
    let sandbox = Sandbox::new("eq-output-real-reply-drain");
    let mut owner = owner(&sandbox, document());
    let ctx = context(1, -7.0);
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    prepared(&mut owner, token);
    let (writer, mut renderer, control, decision) = rig(&mut owner, 1);
    let (key, descriptor) = render_fixture(&mut owner);
    let port = owner.eq_runtime.compiler.lane.as_mut().unwrap();
    port.desire(key.dsp_revision).unwrap();
    port.submit(descriptor)
        .unwrap_or_else(|_| panic!("fixture submit refused"));
    let spec = crate::pcm::StreamSpec {
        rate: 48000,
        layout: key.layout,
        native: crate::pcm::NativeSample::F64,
        organization: crate::pcm::Organization::Interleaved,
        exact_presentation_total: Some(100),
        trim_owner: crate::pcm::TrimOwner::Symphonia,
        trim: crate::pcm::TrimStatus::Verified {
            leading: 0,
            trailing: 0,
        },
        timebase: crate::pcm::Rational::new(1, 48000).unwrap(),
        revision: 1,
    };
    let mut worker = worker::Worker::new(Factory, writer);
    worker.set_period_guard(8).unwrap();
    worker
        .start(
            worker::Segment {
                spec,
                identity: ctx.identity,
                decision,
                membership_revision: 1,
                query_revision: 1,
                lossless_integer: false,
                decode_generation: 1,
            },
            None,
        )
        .unwrap();
    let clock = worker::Monotonic::default();
    for _ in 0..8 {
        worker.pump(&clock).unwrap();
    }
    let output_control = control.clone();
    let writes = thread::spawn(move || {
        let mut output = Output::default();
        renderer
            .service(&mut output, 8, crate::pcm::Gain::new(1.0, false).unwrap())
            .unwrap();
        assert_eq!(renderer.submissions().content, 8);
        output_control.request(2).unwrap();
        renderer.quiesce(&mut output).unwrap();
        drop(renderer);
        output.writes
    })
    .join()
    .unwrap();
    assert_eq!(writes, 1);
    worker.retire().unwrap();
    assert!(
        owner.view.eq.applied.is_none(),
        "R reply has not yet been consumed by Application"
    );
    assert_eq!(
        owner.eq_output_owner_retired(&proof(1)).unwrap(),
        EqOutputRetirementAck::Retired
    );
    let applied = owner.view.eq.applied.as_ref().unwrap();
    assert_eq!(applied.key, key);
    assert_eq!(
        applied.accepted_span.span,
        crate::pcm::FrameSpan {
            start: 0,
            frames: 8
        }
    );
    assert!(
        owner
            .view
            .eq
            .coefficients
            .applied()
            .unwrap()
            .matches_applied(applied)
    );
    assert!(owner.eq_runtime.compiler.lane.is_none());
    assert!(state(&owner, token).is_none());
}

pub(super) fn accounting_maximum() -> serde_json::Value {
    predecessor_retention::accounting_maximum()
}
