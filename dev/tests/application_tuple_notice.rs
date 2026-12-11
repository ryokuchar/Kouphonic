//! Actual Application Queue lineage and friendly-notice join, synthetic source-follow output.
//! No physical endpoint. Three new mathematical F64/WAVE sources; no input rewrite.
use super::*;
use crate::{pcm, playback, settings};
use playback::{output_policy as policy, session as s, typed_transport as t};
use settings::audio::AudioSettings;
#[path = "support/application_live_output.rs"]
mod output;
struct FollowFactory(output::Factory, String);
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
        self.0
            .trace
            .freeze_consumption
            .store(true, Ordering::Release);
        let opened = s::OutputFactory::open(self.0, spec, settings, cancel)?;
        let mut prior = opened.decision;
        prior.endpoint.id = self.1;
        let decision = match plan(&prior, prior.source) {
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

thread_local! {
 static RAW_EVENTS:std::cell::RefCell<Vec<(u64,u64)>>=const{std::cell::RefCell::new(Vec::new())};
 static NOTICES:std::cell::RefCell<Vec<u64>>=const{std::cell::RefCell::new(Vec::new())};
}
fn sample(i: u32) -> f64 {
    (f64::from(i % 997) / 1024.0 - 0.25) * 0.1
}
// Independent linear nominal20ms master start from zero to the captured unity
// target. No production ramp, DSP or packer constructs the expected samples.
fn expected_sample(i: u32, rate: u32) -> f64 {
    let ramp = (rate / 50).max(1);
    sample(i) * (f64::from((i / 2 + 1).min(ramp)) / f64::from(ramp))
}
fn fixture(mode: settings::RepeatMode) -> (
    Harness,
    Arc<output::Trace>,
    output::Release,
    Arc<crate::platform::output_events::SuccessorPlans>,
) {
    RAW_EVENTS.with(|v| *v.borrow_mut() = Vec::with_capacity(3));
    NOTICES.with(|v| *v.borrow_mut() = Vec::with_capacity(3));
    let mut h = Harness::new();
    let eq = h
        .owner
        .view
        .eq
        .saved
        .apply_action(&crate::eq_contract::ProfileAction::SetPreamp {
            profile: h.owner.view.eq.saved.active_profile_id,
            branch: crate::eq_contract::PreampBranch::WithoutGain,
            value: crate::eq_contract::PreampDb::new(0.0).unwrap(),
        })
        .unwrap();
    h.owner.initialize_eq_coordinator(eq).unwrap();
    if mode != settings::RepeatMode::Off {
        h.preferences(mode, false);
    }
    h.owner.view.gain = 1.0;
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    let release = output::Release(trace.clone());
    let sink = trace.clone();
    let plan_scope = Arc::new(crate::platform::output_events::SuccessorPlans::default());
    let plans = plan_scope.clone();
    h.owner.playback_factory = Some(Box::new(move |engine, request| {
        let sink = sink.clone();
        let plans = plans.clone();
        DevicePlayback::with_output_factory(
            engine,
            request.endpoint,
            Box::new(move |_, generation| {
                let signals = output::signals();
                Ok((
                    crate::platform::output_events::Factory::wrap_with_successor_plan(
                        FollowFactory(
                            output::Factory {
                                trace: sink.clone(),
                                generation,
                            },
                            format!("synthetic tuple-notice-{}", std::process::id()),
                        ),
                        plans.clone(),
                    ),
                    signals,
                ))
            }),
        )
    }));
    for (i, (rate, frames)) in [(48000u32, 4093u32), (44100, 3071), (96000, 2053)]
        .into_iter()
        .enumerate()
    {
        let path = h._root.paths.root().join(format!("tuple-notice-{i}.wav"));
        let mut bytes = b"RIFF".to_vec();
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
        fs::write(&path, bytes).unwrap();
        let id = h.owner.library.try_import(&path).unwrap();
        until(|| {
            h.tick();
            let p = h.owner.library.import_progress();
            (p.request_id == id && p.finished() && p.retired).then_some(())
        });
    }
    let id = h.create("Actual tuple notification", Some(4));
    for track in [5, 6] {
        h.queue(QueueCommand::Append {
            stamp: h.stamp(id),
            track: TrackId::new(track).unwrap(),
        });
    }
    h.owner.enable_queue_boundary_runtime();
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    (h, trace, release, plan_scope)
}
fn observe(h: &mut Harness) {
    let before = h.owner.view.error.clone();
    if let Some(snapshot) = h.owner.refresh_playback_snapshot() {
        // Observe the original producer directly before the Application caller.
        if let Some(event) = h.owner.playback.as_ref().and_then(|p| p.terminal_failure()) {
            if let Some(proof) = event.completed_tuple_change {
                assert!(proof.cursor.ended && proof.output_released);
                assert_eq!(proof.cursor.identity, Some(proof.boundary.identity));
                assert_eq!(proof.submissions.content, proof.cursor.source_frame);
                assert!(matches!(proof.cursor.source_frame, 4093 | 3071 | 2053));
                RAW_EVENTS.with(|v| {
                    let mut v = v.borrow_mut();
                    if !v.iter().any(|r| r.0 == event.generation) {
                        assert!(v.len() < 3);
                        v.push((event.generation, proof.boundary.identity.source_generation));
                    }
                });
            }
        }
        let prior_notice = h.owner.view.playback_interruption;
        h.owner.observe_failure(&snapshot);
        if let Some(notice) = h
            .owner
            .view
            .playback_interruption
            .filter(|n| Some(*n) != prior_notice)
        {
            let original_source = RAW_EVENTS.with(|v| {
                v.borrow()
                    .iter()
                    .find(|r| r.0 == notice.generation())
                    .expect("Notice must have directly observed original producer evidence")
                    .1
            });
            assert_ne!(snapshot.source_session, original_source);
            assert!(matches!(
                snapshot.state,
                DeviceState::Playing | DeviceState::Draining
            ));
            assert!(snapshot.output.is_some() && snapshot.submitted_content_frames > 0);
            NOTICES.with(|v| {
                let mut v = v.borrow_mut();
                assert!(
                    !v.contains(&notice.generation()),
                    "Repeated canonical occurrence"
                );
                v.push(notice.generation());
            });
        }
        if before.is_none() && h.owner.view.error.is_some() {
            eprintln!(
                "EXACT_QUEUE_PROJECTION snapshot={snapshot:?} action={} latest={} intent={:?} target={:?} active={:?} current={:?} candidate={:?} continuation={:?} retained={:?} job={:?} commands={:?} phase={:?} terminal={:?}",
                h.owner.action,
                h.owner.shared.latest_action.load(Ordering::Acquire),
                h.owner.playback_intent,
                h.owner.queues.target,
                h.owner.queues.active,
                h.owner.queues.current,
                h.owner.queues.candidate,
                h.owner.queue_continuation_test_observation(),
                h.owner.queue_tuple_notice_test_state(),
                h.owner.queues.job.as_ref().map(|j| (
                    &j.intent,
                    j.operation,
                    j.action,
                    j.desired,
                    j.cancelled,
                    j.failed,
                    j.reason
                )),
                h.owner.queues.commands,
                h.owner.queues.phase,
                h.owner.playback.as_ref().and_then(|p| p.terminal_failure())
            );
        }
    }
}
fn pump(h: &mut Harness) {
    observe(h);
    h.tick();
    observe(h);
}
// Check each observable step, rather than only the eventual wait predicate.
// Other controls deliberately preserve/inject errors and continue using pump().
fn pump_without_error(h: &mut Harness) {
    let check = |h: &Harness| {
        assert!(
            h.owner.view.error.is_none(),
            "No authenticated pending continuation may flash red: {:?}",
            h.owner.view.error
        );
    };
    check(h);
    observe(h);
    check(h);
    h.tick();
    check(h);
    observe(h);
    check(h);
}
fn acknowledge_next_plan(
    h: &mut Harness,
    trace: &output::Trace,
    _plans: &crate::platform::output_events::SuccessorPlans,
    source_frames: usize,
    _calls: usize,
    pump: fn(&mut Harness),
) {
    use s::serial::{DecoderOutcomeKind as Kind, DecoderOutcomeStage as Stage};
    let original = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .decoder_outcome_diagnostic()
        .unwrap();
    let boundary = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    let original_generation = h.state().generation;
    let raw_before = RAW_EVENTS.with(|v| v.borrow().len());
    let notices_before = NOTICES.with(|v| v.borrow().len());
    trace
        .consumption_ceiling
        .store(source_frames - 1, Ordering::Release);
    trace.freeze_consumption.store(false, Ordering::Release);
    until(|| {
        pump(h);
        let observed = h
            .owner
            .playback
            .as_ref()
            .unwrap()
            .decoder_outcome_diagnostic()
            .unwrap();
        assert_eq!(observed.output_epoch, original.output_epoch);
        assert_eq!(observed.source_generation, original.source_generation);
        assert_eq!(observed.decode_generation, original.decode_generation);
        assert_eq!(h.state().generation, original_generation);
        assert!(
            matches!(observed.stage, Stage::Pending | Stage::Draining),
            "Original outcome fixed before consumed EOF: {observed:?}"
        );
        (observed.stage == Stage::Draining && observed.outcome == Some(Kind::IncompatibleTuple))
            .then_some(())
    });
    // Draining is not a final outcome. Arm only after a real successful drain
    // pump retained the actual interruption, then hold its next successful pump.
    let hold = boundary.decoder_terminal_pump_test_gate.arm();
    until(|| {
        pump(h);
        boundary
            .decoder_terminal_pump_test_gate
            .reached
            .load(Ordering::Acquire)
            .then_some(())
    });
    assert!(h.state().played_position_frames < source_frames as u64);
    trace.consumption_ceiling.store(0, Ordering::Release);
    trace.freeze_consumption.store(false, Ordering::Release);
    until(|| {
        pump(h);
        let facade = h.owner.playback.as_ref().unwrap();
        let observed = facade.decoder_outcome_diagnostic().unwrap();
        assert_eq!(observed.output_epoch, original.output_epoch);
        assert_eq!(observed.stage, Stage::Draining);
        assert_eq!(observed.outcome, Some(Kind::IncompatibleTuple));
        (facade.test_render_ended_signal() && observed.canceled).then_some(())
    });
    assert_eq!(
        RAW_EVENTS.with(|v| v.borrow().len()),
        raw_before,
        "A held decoder has not published an original joined terminal event"
    );
    assert_eq!(
        NOTICES.with(|v| v.borrow().len()),
        notices_before,
        "Neither diagnostic stage grants a friendly notice"
    );
    let terminal = h.owner.playback.as_ref().unwrap().terminal_failure();
    assert!(
        terminal
            .as_ref()
            .is_none_or(|event| event.generation != original_generation),
        "Held original task cannot have a joined failure yet; an earlier canonical event remains valid: {terminal:?}"
    );
    drop(hold);
    // Only ordinary original cleanup/output join and fresh successor admission
    // below can turn the actual retained terminal event into one Info occurrence.
}

#[test]
fn queue_tuple_notice_waits_for_original_lineage_and_actual_fresh_content() {
    let (mut h, trace, _release, plans) = fixture(settings::RepeatMode::Off);
    until(|| {
        pump_without_error(&mut h);
        (h.state().submitted_content_frames > 0 && h.owner.successor_projection.is_some())
            .then_some(())
    });
    assert!(h.owner.view.playback_interruption.is_none());
    assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
    let first = h.state();
    acknowledge_next_plan(&mut h, &trace, &plans, 4093, 1, pump_without_error);
    trace.freeze_consumption.store(false, Ordering::Release);
    let mut diagnostic_polls = 0;
    let second = until(|| {
        pump_without_error(&mut h);
        let s = h.state();
        diagnostic_polls += 1;
        if diagnostic_polls == 1000 {
            eprintln!(
                "TUPLE_QUEUE_WAIT snapshot={s:?} notice={:?} error={:?} action={} latest={} phase={:?} current={:?} candidate={:?} target={:?} active={:?} continuation={:?} retained={:?} terminal={:?} fake_sessions={}",
                h.owner.view.playback_interruption,
                h.owner.view.error,
                h.owner.action,
                h.owner.shared.latest_action.load(Ordering::Acquire),
                h.owner.queues.phase,
                h.owner.queues.current,
                h.owner.queues.candidate,
                h.owner.queues.target,
                h.owner.queues.active,
                h.owner.queue_continuation_test_observation(),
                h.owner.queue_tuple_notice_test_state(),
                h.owner.playback.as_ref().and_then(|p| p.terminal_failure()),
                trace.sessions.lock().unwrap().len()
            );
        }
        (s.generation != first.generation
            && s.submitted_content_frames > 0
            && h.owner.view.playback_interruption.is_some())
        .then_some(s)
    });
    let first_notice = h.owner.view.playback_interruption.unwrap();
    assert_eq!(first_notice.generation(), first.generation);
    assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
    assert_ne!(second.source_session, first.source_session);
    let original = trace
        .sessions
        .lock()
        .unwrap()
        .iter()
        .find(|s| s.lock().unwrap().starts == 1)
        .unwrap()
        .clone();
    let writes = original.lock().unwrap().writes.clone();
    // The new source must be consumed before Queue can register its next
    // candidate. Hold it again after that real cursor publication so this test
    // exercises a genuine B->C tuple refusal, rather than a normal drained EOF.
    trace.freeze_consumption.store(false, Ordering::Release);
    until(|| {
        pump_without_error(&mut h);
        let s = h.state();
        (s.source_session == second.source_session && s.played_position_frames > 0).then_some(())
    });
    trace.freeze_consumption.store(true, Ordering::Release);
    until(|| {
        pump_without_error(&mut h);
        h.owner
            .successor_projection
            .as_ref()
            .filter(|p| p.source.anchor.id() == TrackId::new(6).unwrap())
            .map(|_| ())
    });
    acknowledge_next_plan(&mut h, &trace, &plans, 3071, 2, pump_without_error);
    trace.freeze_consumption.store(false, Ordering::Release);
    let third = until(|| {
        pump_without_error(&mut h);
        let s = h.state();
        (s.generation != second.generation
            && s.source_session != second.source_session
            && s.submitted_content_frames > 0
            && h.owner.view.playback_interruption.is_some_and(|n| {
                RAW_EVENTS.with(|v| v.borrow().last().is_some_and(|r| r.0 == n.generation()))
            }))
        .then_some(s)
    });
    assert_ne!(third.source_session, second.source_session);
    assert_eq!(original.lock().unwrap().writes, writes);
    assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
    for _ in 0..8 {
        pump_without_error(&mut h);
    }
    let canonical = h.owner.view.playback_interruption.unwrap();
    assert_eq!(
        canonical.generation(),
        RAW_EVENTS.with(|v| v.borrow().last().unwrap().0)
    );
    trace.freeze_consumption.store(false, Ordering::Release);
    until(|| {
        pump_without_error(&mut h);
        (h.state().state == DeviceState::Ended && h.state().worker_completed).then_some(())
    });
    let sessions = trace.sessions.lock().unwrap().clone();
    println!(
        "QUEUE_NATIVE_OWNERS acquired={} starts={:?}",
        sessions.len(),
        sessions
            .iter()
            .map(|s| s.lock().unwrap().starts)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        sessions.len(),
        4,
        "One stopped-selection preparation plus three actual playback owners"
    );
    let playing = sessions
        .iter()
        .filter(|s| s.lock().unwrap().starts == 1)
        .collect::<Vec<_>>();
    assert_eq!(playing.len(), 3);
    for session in &sessions {
        let s = session.lock().unwrap();
        assert!(s.closed);
        assert!(s.starts <= 1);
    }
    for (session, (rate, frames)) in
        playing
            .into_iter()
            .zip([(48000u32, 4093u32), (44100, 3071), (96000, 2053)])
    {
        let s = session.lock().unwrap();
        // Shared identity output is bounded by queued content. This complete
        // source has no legitimate padding suffix: reject missing, duplicated
        // or extra samples before checking every interleaved scalar below.
        assert_eq!(s.samples.len(), frames as usize * 2, "rate={rate}");
        assert_eq!(s.submitted, u64::from(frames), "rate={rate}");
        println!(
            "QUEUE_EXACT_PCM rate={rate} content_frames={frames} submitted={} checked_samples={} unchecked_suffix=0",
            s.submitted,
            s.samples.len()
        );
        for i in 0..frames * 2 {
            let expected = expected_sample(i, rate);
            let actual = s.samples[i as usize];
            assert_eq!(actual, expected, "rate={rate} sample={i}");
        }
    }
    let prepared = sessions
        .iter()
        .find(|s| s.lock().unwrap().starts == 0)
        .unwrap()
        .lock()
        .unwrap();
    for (i, actual) in prepared.samples.iter().enumerate() {
        assert_eq!(
            *actual,
            expected_sample(i as u32, 48000),
            "prepared sample={i}"
        );
    }
    drop(prepared);
    assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
    assert_eq!(h.owner.view.playback_interruption, Some(canonical));
    let raw = RAW_EVENTS.with(|v| v.borrow().iter().map(|r| r.0).collect::<Vec<_>>());
    assert_eq!(NOTICES.with(|v| v.borrow().clone()), raw);
    // Both capped-clock schedules require a real retained interruption and
    // genuine consumed EOF before ordinary original decoder/task retirement.
    assert_eq!(
        raw.len(),
        2,
        "Both original tuple-changing tasks must publish actual joined failures"
    );
    assert_eq!(raw.first(), Some(&first.generation));
    println!(
        "ACTUAL_QUEUE_TUPLE canonical_occurrences={raw:?} three_sources_exact_pcm=true unchecked_suffix=0 starts_once=true no_red_each_observation=true original_event_joins=true"
    );
    h.close();
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
}

#[test]
fn queue_tuple_notice_repeat_advances_after_library_renewal_and_wraps() {
    fn pump_repeating(h: &mut Harness) {
        pump_without_error(h);
        h.owner.publish();
        assert!(h.app.snapshot().unwrap().transport_stoppable);
    }

    let (mut h, trace, _release, plans) = fixture(settings::RepeatMode::Queue);
    let mut generation = 0;
    for (index, (track, frames, next)) in
        [(4, 4093, 5), (5, 3071, 6), (6, 2053, 4)].into_iter().enumerate()
    {
        let track = TrackId::new(track).unwrap();
        let next = TrackId::new(next).unwrap();
        let before = until(|| {
            pump_repeating(&mut h);
            let s = h.state();
            (s.generation != generation
                && h.owner.view.playing == Some(track)
                && h.owner.successor_projection.as_ref().is_some_and(|p| {
                    p.source.anchor.id() == next
                }))
            .then_some(s)
        });
        generation = before.generation;
        acknowledge_next_plan(&mut h, &trace, &plans, frames, index + 1, pump_repeating);
        if index == 1 {
            // The old tuple has actually drained and its original owners
            // joined. Renew only the library currency before Queue's turn.
            let player = h.owner.playback.as_ref().unwrap();
            until(|| {
                player.snapshot();
                player.terminal_boundary_receipt()
            });
            let old_revision = h.owner.library.database_generation();
            let folder = h._root.paths.root().join("unrelated-library-renewal");
            fs::create_dir(&folder).unwrap();
            let request = h.owner.library.try_import(&folder).unwrap();
            until(|| {
                let p = h.owner.library.import_progress();
                (p.request_id == request && p.finished() && p.retired).then_some(())
            });
            assert!(h.owner.library.database_generation() > old_revision);
            h.owner.queue_library_changed();
            observe(&mut h);
            // Match the production order: Queue runs before the final
            // playback refresh and restart tick of the Application turn.
            h.owner.queue_tick();
            h.owner.queue_restart_tick();
            assert!(h.owner.queues.job.as_ref().is_some_and(|job| {
                matches!(job.intent, Intent::TerminalFallback { .. })
            }));
        }
    }
    until(|| {
        pump_repeating(&mut h);
        let p = h.state();
        (p.generation != generation
            && h.owner.view.playing == Some(TrackId::new(4).unwrap())
            && p.submitted_content_frames > 0
            && p.failure.is_none())
        .then_some(())
    });
    h.close();
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
}

#[test]
fn queue_tuple_notice_preserves_independent_error_and_actual_successor_device_failure() {
    let (mut h, trace, _release, plans) = fixture(settings::RepeatMode::Off);
    let first = until(|| {
        pump(&mut h);
        let s = h.state();
        (s.submitted_content_frames > 0 && h.owner.successor_projection.is_some()).then_some(s)
    });
    acknowledge_next_plan(&mut h, &trace, &plans, 4093, 1, pump);
    trace.freeze_consumption.store(false, Ordering::Release);
    let successor = until(|| {
        pump(&mut h);
        let s = h.state();
        (s.source_session != first.source_session
            && s.submitted_content_frames > 0
            && h.owner.view.playback_interruption.is_some())
        .then(|| {
            trace.freeze_consumption.store(true, Ordering::Release);
            s
        })
    });
    let notice = h.owner.view.playback_interruption.unwrap();
    h.owner
        .fail("Independent command diagnostic must remain visible.");
    let independent = h.owner.view.error.clone().unwrap();
    for _ in 0..8 {
        pump(&mut h);
        assert!(Arc::ptr_eq(
            h.owner.view.error.as_ref().unwrap(),
            &independent
        ));
        assert_eq!(h.owner.view.playback_interruption, Some(notice));
    }
    // Leave a real read/write bookkeeping job outstanding when the output
    // fails. A checkpoint must not keep the central control set to Pause.
    h.owner.queue_checkpoint_later();
    let checkpoint = until(|| {
        pump(&mut h);
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Checkpoint)
    });
    // Return an actual successor output-wait failure after consumed content.
    // This creates a new original terminal report, not a predecessor copy.
    trace.notification_after.store(1, Ordering::Release);
    trace.freeze_consumption.store(false, Ordering::Release);
    let failure = until(|| {
        observe(&mut h);
        h.owner
            .playback
            .as_ref()
            .and_then(|p| p.terminal_failure())
            .filter(|e| e.generation != first.generation)
    });
    assert!(failure.completed_tuple_change.is_none());
    assert_ne!(failure.generation, notice.generation());
    assert_eq!(h.state().source_session, successor.source_session);
    assert_eq!(h.owner.queues.waiting, Some(checkpoint));
    h.owner.publish();
    assert!(!h.app.snapshot().unwrap().transport_stoppable);
    let error = h
        .owner
        .view
        .error
        .clone()
        .expect("New actual failure must stay an error");
    assert!(!Arc::ptr_eq(&error, &independent));
    assert_ne!(
        h.owner.view.playback_interruption.map(|n| n.generation()),
        Some(failure.generation)
    );
    for _ in 0..8 {
        pump(&mut h);
        assert!(Arc::ptr_eq(h.owner.view.error.as_ref().unwrap(), &error));
    }
    h.owner.publish();
    let state = h.app.snapshot().unwrap();
    let play = h
        .app
        .try_play_pause(state.transport_stoppable, state.transport_epoch, None)
        .unwrap();
    h.drain_commands();
    until(|| {
        pump(&mut h);
        let s = h.state();
        (s.generation != failure.generation
            && matches!(s.state, DeviceState::Playing | DeviceState::Draining)
            && s.submitted_content_frames > 0)
        .then_some(())
    });
    h.owner.publish();
    assert!(h.app.snapshot().unwrap().transport_settled(play));
    h.close();
    assert!(
        trace
            .sessions
            .lock()
            .unwrap()
            .iter()
            .all(|s| s.lock().unwrap().closed)
    );
}

#[test]
fn queue_tuple_notice_does_not_promote_canceled_or_manually_replaced_pending_lineage() {
    for manual_replacement in [false, true] {
        let (mut h, trace, _release, plans) = fixture(settings::RepeatMode::Off);
        until(|| {
            pump(&mut h);
            (h.state().submitted_content_frames > 0 && h.owner.successor_projection.is_some())
                .then_some(())
        });
        let original_action = h.owner.action;
        trace.hold_setup.store(true, Ordering::Release);
        acknowledge_next_plan(&mut h, &trace, &plans, 4093, 1, pump);
        trace.freeze_consumption.store(false, Ordering::Release);
        until(|| {
            pump(&mut h);
            (trace.setup_entered.load(Ordering::Acquire)
                && RAW_EVENTS.with(|v| !v.borrow().is_empty()))
            .then_some(())
        });
        assert!(h.owner.view.playback_interruption.is_none());
        if manual_replacement {
            let stamp = h.owner.queues.active.unwrap();
            h.send(Command::Queue(QueueCommand::PlayMember {
                stamp,
                member: CollectionMember {
                    track: TrackId::new(4).unwrap(),
                    ordinal: 0,
                },
            }));
        } else {
            h.send(Command::Stop);
        }
        assert_ne!(h.owner.action, original_action);
        trace.hold_setup.store(false, Ordering::Release);
        trace.freeze_consumption.store(true, Ordering::Release);
        trace.release.store(true, Ordering::Release);
        until(|| {
            pump(&mut h);
            let settled = h.owner.queues.phase == Phase::Idle && h.owner.queues.job.is_none();
            (settled && (!manual_replacement || h.state().submitted_content_frames > 0))
                .then_some(())
        });
        assert!(NOTICES.with(|v| v.borrow().is_empty()));
        assert!(h.owner.view.playback_interruption.is_none());
        if manual_replacement {
            assert_eq!(
                h.owner.selected_source.as_ref().unwrap().0.anchor.id(),
                TrackId::new(4).unwrap()
            );
        }
        h.close();
        assert!(
            trace
                .sessions
                .lock()
                .unwrap()
                .iter()
                .all(|s| s.lock().unwrap().closed)
        );
    }
}
