//! Synthetic source-follow output owner, actual provider/facade/retirement.
//! No OS endpoint or Exclusive support claim; generated F64/WAVE sources only.
use super::*;
use crate::{
    query::TrackId,
    test_support::Sandbox,
    worker::{LibraryResult, LibraryWorker},
};
use playback::output_policy as policy;
use std::time::{Duration, Instant};

struct FollowFactory(output::Factory);
struct FollowDevice {
    inner: output::Device,
    rate: u32,
}
fn plan(previous: &policy::Decision, source: policy::Source) -> s::Result<policy::Decision> {
    policy::shared_decision(
        previous.endpoint.clone(),
        source,
        previous.requested,
        policy::Tuple::new(
            source.rate,
            3,
            pcm::Encoding::Float64,
            policy::HeaderForm::Extensible,
        )?
        .wire(),
    )
    .map_err(Into::into)
}
impl s::OutputFactory for FollowFactory {
    type Device = FollowDevice;
    fn successor_plan(
        previous: &policy::Decision,
        source: policy::Source,
        _: &crate::decoder_core::Cancellation,
    ) -> s::Result<policy::Decision> {
        let next = plan(previous, source)?;
        if next.wire.tuple() != previous.wire.tuple() {
            return Err(t::Error::IncompatibleTuple.into());
        }
        Ok(next)
    }
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<Self::Device>, s::OpenFailure> {
        let opened = s::OutputFactory::open(self.0, spec, settings, cancel)?;
        let decision = match plan(&opened.decision, opened.decision.source) {
            Ok(decision) => decision,
            Err(primary) => {
                let close = s::Output::close(opened.device).err();
                return Err(s::OpenFailure {
                    primary,
                    cleanup: None,
                    close,
                });
            }
        };
        Ok(s::Opened {
            device: FollowDevice {
                inner: opened.device,
                rate: decision.wire.tuple().rate(),
            },
            decision,
            buffer_frames: opened.buffer_frames,
            period_frames: opened.period_frames,
        })
    }
}
impl t::Device for FollowDevice {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        t::Device::clock(&mut self.inner).map(|(p, _)| (p, u64::from(self.rate)))
    }
    fn write(&mut self, f: usize, b: &[u8]) -> t::Result<()> {
        t::Device::write(&mut self.inner, f, b)
    }
    fn halt(&mut self) -> t::Result<()> {
        t::Device::halt(&mut self.inner)
    }
}
impl s::Output for FollowDevice {
    fn start(&mut self) -> t::Result<()> {
        s::Output::start(&mut self.inner)
    }
    fn available(&mut self) -> t::Result<usize> {
        s::Output::available(&mut self.inner)
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        s::Output::wait(&mut self.inner, ms)
    }
    fn close(self) -> t::Result<()> {
        s::Output::close(self.inner)
    }
}
#[track_caller]
fn until<T>(mut action: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(value) = action() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "original tuple boundary owner did not complete"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn sample(index: u32) -> f64 {
    (f64::from(index % 997) / 1024.0 - 0.25) * 0.1
}
struct Harness {
    player: DevicePlayback<FollowFactory>,
    engine: s::engine::Engine<FollowFactory>,
    library: LibraryWorker,
    sources: Vec<LibrarySource>,
    trace: Arc<output::Trace>,
    _fixture: Sandbox,
}
impl Harness {
    fn new() -> Self {
        let fixture = Sandbox::new("t-completed-tuple-boundary");
        let library = LibraryWorker::start(fixture.paths.clone()).unwrap();
        let engine = app_engine::start_with_output::<FollowFactory>(
            library.playback_authority(),
            crate::decoder_provider::OptionalRuntime::unavailable(
                "generated tuple boundary fixture",
            ),
        )
        .unwrap();
        library
            .install_technical_probe(engine.handle().probe())
            .unwrap();
        let mut sources = Vec::new();
        for (index, (rate, frames)) in [(48000u32, 4093u32), (44100, 3071)].into_iter().enumerate()
        {
            let path = fixture.paths.root().join(format!("generated-{index}.wav"));
            let mut bytes = Vec::new();
            bytes.extend(b"RIFF");
            bytes.extend((36 + frames * 16).to_le_bytes());
            bytes.extend(b"WAVEfmt ");
            bytes.extend(16u32.to_le_bytes());
            bytes.extend(3u16.to_le_bytes());
            bytes.extend(2u16.to_le_bytes());
            bytes.extend(rate.to_le_bytes());
            bytes.extend((rate * 16).to_le_bytes());
            bytes.extend(16u16.to_le_bytes());
            bytes.extend(64u16.to_le_bytes());
            bytes.extend(b"data");
            bytes.extend((frames * 16).to_le_bytes());
            for j in 0..frames * 2 {
                bytes.extend(sample(j).to_le_bytes());
            }
            std::fs::write(&path, bytes).unwrap();
            let request = library.try_import(&path).unwrap();
            until(|| {
                let p = library.import_progress();
                (p.request_id == request && p.finished() && p.completion_fence).then_some(())
            });
            library
                .try_source(TrackId::new(index as i64 + 1).unwrap(), 71)
                .unwrap();
            sources.push(until(|| match library.try_result() {
                Some(LibraryResult::Source {
                    request_id: 71,
                    source,
                    ..
                }) => source,
                _ => None,
            }));
        }
        let trace = Arc::new(output::Trace::default());
        trace.buffer_frames.store(512, Ordering::Release);
        let sink = trace.clone();
        let player = DevicePlayback::with_output_factory(
            engine.handle(),
            EndpointPolicy::Default,
            Box::new(move |_, generation| {
                Ok((
                    FollowFactory(output::Factory {
                        trace: sink.clone(),
                        generation,
                    }),
                    output::signals(),
                ))
            }),
        )
        .unwrap();
        player.set_gain(1.0).unwrap();
        player.enable_continuous();
        Self {
            player,
            engine,
            library,
            sources,
            trace,
            _fixture: fixture,
        }
    }
    fn admit(&mut self, index: usize, operation: u64) -> TargetStamp {
        let mut settings = AudioSettings::default();
        settings.config.force_f64 = true;
        self.player
            .admit_target(
                &self.sources[index],
                TargetRequest {
                    operation,
                    frame: 0,
                    desired: DesiredState::Playing,
                    membership_revision: self.library.database_generation(),
                    query_revision: 1,
                    reason: TransitionReason::AutomaticSuccessor,
                    processing: TargetProcessing::Retained(ProcessingCapture {
                        settings,
                        output: None,
                        dsp: None,
                        requires_initial_float: false,
                    }),
                },
            )
            .unwrap()
    }
    fn ready(&self, stamp: TargetStamp) {
        until(|| match self.player.target_status(stamp) {
            TargetStatus::Pending => None,
            TargetStatus::Ready { .. } => Some(()),
            other => panic!("target readiness: {other:?}"),
        });
    }
}
impl Drop for Harness {
    fn drop(&mut self) {
        self.trace.release.store(true, Ordering::Release);
        self.trace.hold.store(false, Ordering::Release);
        self.player.request_close();
        until(|| self.player.workers_finished().then_some(()));
        assert!(self.engine.join());
    }
}
#[test]
fn t_joined_tuple_change_attaches_original_completion_and_fresh_next_never_replays_old_write() {
    use s::serial::{DecoderOutcomeKind as Kind, DecoderOutcomeStage as Stage};
    let mut h = Harness::new();
    h.trace.consumption_ceiling.store(4092, Ordering::Release);
    let first = h.admit(0, 1);
    h.ready(first);
    let policy = Arc::new(t::boundary::Policy::new(1, 0).unwrap());
    h.player
        .activate_boundary_policy(first.generation, policy.clone())
        .unwrap();
    h.player
        .queue_authorized_successor(
            &h.sources[1],
            h.library.database_generation(),
            1,
            1,
            policy.load(),
        )
        .unwrap();
    until(|| {
        h.player.snapshot();
        h.player.decoder_outcome_diagnostic().filter(|outcome| {
            outcome.stage == Stage::Draining && outcome.outcome == Some(Kind::IncompatibleTuple)
        })
    });
    h.trace.consumption_ceiling.store(0, Ordering::Release);
    until(|| h.player.workers_finished().then_some(()));
    let failure = h
        .player
        .terminal_failure()
        .unwrap_or_else(|| panic!("Raw incompatibility was lost: {}", h.player.test_terminal_retirement_diagnostic()));
    let evidence = failure
        .completed_tuple_change
        .expect("actual original joined evidence");
    assert_eq!(failure.generation, first.generation);
    assert_eq!(failure.failure, DeviceFailure::Transport);
    assert!(
        failure
            .detail
            .as_ref()
            .unwrap()
            .contains("IncompatibleTuple")
    );
    assert_eq!(
        evidence.boundary.identity.source_generation,
        first.source_session
    );
    assert_eq!(evidence.cursor.source_frame, 4093);
    assert!(evidence.cursor.ended);
    assert_eq!(evidence.submissions.content, 4093);
    assert_eq!(evidence.submissions.starvation, 0);
    assert!(evidence.output_released);
    assert_eq!(h.trace.active.load(Ordering::Acquire), 0);
    let original = h.trace.sessions.lock().unwrap()[0].clone();
    let old_writes = original.lock().unwrap().writes.clone();
    {
        let old = original.lock().unwrap();
        assert_eq!(old.starts, 1);
        assert!(old.closed);
        assert_eq!(
            &old.samples[..4093 * 2],
            &(0..4093 * 2).map(sample).collect::<Vec<_>>()
        );
    }
    let next = h.admit(1, 2);
    assert_ne!(next.generation, first.generation);
    h.ready(next);
    h.player.queue_successor(None, 0, 0).unwrap();
    until(|| h.player.workers_finished().then_some(()));
    assert_eq!(h.trace.sessions.lock().unwrap().len(), 2);
    assert_eq!(
        original.lock().unwrap().writes,
        old_writes,
        "new owner must never replay old writes"
    );
    let retained = h
        .player
        .terminal_failure()
        .expect("original terminal occurrence retained");
    assert_eq!(retained.generation, failure.generation);
    assert_eq!(
        retained.completed_tuple_change,
        Some(evidence),
        "copied old evidence survives a fresh admission"
    );
    let current = h.trace.sessions.lock().unwrap()[1].clone();
    let current = current.lock().unwrap();
    assert!(current.closed);
    assert_eq!(current.starts, 1);
    assert_eq!(
        &current.samples[..3071 * 2],
        &(0..3071 * 2).map(sample).collect::<Vec<_>>()
    );
}

#[test]
fn t_decoder_outcome_real_drain_ack_then_consumed_eof_fixes_original_incompatibility() {
    use s::serial::{DecoderOutcomeKind as Kind, DecoderOutcomeStage as Stage};
    let mut h = Harness::new();
    h.trace.consumption_ceiling.store(4092, Ordering::Release);
    let first = h.admit(0, 101);
    h.ready(first);
    let boundary = h.player.boundary_handle().unwrap();
    let policy = Arc::new(t::boundary::Policy::new(1, 0).unwrap());
    h.player
        .activate_boundary_policy(first.generation, policy.clone())
        .unwrap();
    h.player
        .queue_authorized_successor(
            &h.sources[1],
            h.library.database_generation(),
            1,
            1,
            policy.load(),
        )
        .unwrap();
    let observed = until(|| {
        h.player.snapshot();
        h.player
            .decoder_outcome_diagnostic()
            .filter(|d| d.stage == Stage::Draining)
    });
    assert_eq!(observed.output_epoch, first.generation);
    assert_eq!(observed.source_generation, first.source_session);
    assert_eq!(observed.outcome, Some(Kind::IncompatibleTuple));
    assert!(!observed.canceled);
    // Arm only after the real drain acknowledgement. Earlier normal pump calls
    // use this same existing gate; the interruption branch now passes it AFTER
    // a successful pump, before its next outer cancellation check.
    let hold = boundary.decoder_terminal_pump_test_gate.arm();
    until(|| {
        boundary
            .decoder_terminal_pump_test_gate
            .reached
            .load(Ordering::Acquire)
            .then_some(())
    });
    assert_eq!(
        h.player.decoder_outcome_diagnostic().unwrap().stage,
        Stage::Draining
    );
    assert!(!h.player.test_render_ended_signal());
    assert!(h.player.terminal_failure().is_none());
    assert!(h.player.terminal_boundary_receipt().is_none());
    h.trace.consumption_ceiling.store(0, Ordering::Release);
    until(|| {
        let d = h.player.decoder_outcome_diagnostic()?;
        (h.player.test_render_ended_signal() && d.canceled).then_some(())
    });
    assert!(
        h.player.terminal_boundary_receipt().is_none(),
        "render End/cancel is not original retirement"
    );
    drop(hold);
    let returned = until(|| {
        h.player
            .decoder_outcome_diagnostic()
            .filter(|d| d.stage == Stage::Returned)
    });
    assert_eq!(returned.output_epoch, observed.output_epoch);
    assert_eq!(returned.source_generation, observed.source_generation);
    assert_eq!(returned.decode_generation, observed.decode_generation);
    assert_eq!(returned.outcome, Some(Kind::IncompatibleTuple));
    until(|| h.player.workers_finished().then_some(()));
    let failure = h
        .player
        .terminal_failure()
        .expect("genuine original error must remain nonzero");
    assert_eq!(failure.generation, first.generation);
    let proof = failure
        .completed_tuple_change
        .expect("actual EOF/retirement/ACK/release/join still required");
    assert_eq!(proof.cursor.source_frame, 4093);
    assert!(proof.cursor.ended);
    assert_eq!(proof.submissions.content, 4093);
    assert_eq!(proof.submissions.starvation, 0);
    assert!(proof.output_released && proof.boundary.retirement.output_owner_joined);
    assert_eq!(h.trace.active.load(Ordering::Acquire), 0);
    let original = h.trace.sessions.lock().unwrap()[0].clone();
    let original = original.lock().unwrap();
    assert!(original.closed);
    assert_eq!(original.starts, 1);
    assert_eq!(
        &original.samples[..4093 * 2],
        &(0..4093 * 2).map(sample).collect::<Vec<_>>()
    );
}

#[test]
fn t_decoder_outcome_real_canceled_pump_is_not_promoted_to_incompatible_or_terminal() {
    use s::serial::{DecoderOutcomeKind as Kind, DecoderOutcomeStage as Stage};
    let mut h = Harness::new();
    h.trace.consumption_ceiling.store(4092, Ordering::Release);
    let first = h.admit(0, 102);
    h.ready(first);
    let boundary = h.player.boundary_handle().unwrap();
    let hold = boundary.decoder_terminal_pump_test_gate.arm();
    until(|| {
        boundary
            .decoder_terminal_pump_test_gate
            .reached
            .load(Ordering::Acquire)
            .then_some(())
    });
    assert_eq!(
        h.player.decoder_outcome_diagnostic().unwrap().stage,
        Stage::Pending
    );
    h.player.request_close();
    drop(hold); // this original pump passed its outer check, then sees cancellation
    let returned = until(|| {
        h.player
            .decoder_outcome_diagnostic()
            .filter(|d| d.stage == Stage::Returned)
    });
    assert_eq!(returned.output_epoch, first.generation);
    assert_eq!(returned.outcome, Some(Kind::Canceled));
    until(|| h.player.workers_finished().then_some(()));
    assert!(h.player.terminal_failure().is_none());
    assert!(h.player.terminal_boundary_receipt().is_none());
    assert_eq!(h.trace.active.load(Ordering::Acquire), 0);
}
