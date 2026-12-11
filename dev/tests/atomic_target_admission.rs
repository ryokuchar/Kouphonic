// GPL-3.0-only. Production facade/provider/serial worker, generated audio and
// fake output only. No GUI, physical endpoint or personal files.
use super::*;
use crate::{
    playback,
    query::TrackId,
    settings,
    test_support::Sandbox,
    worker::{LibraryResult, LibraryWorker},
};
use std::time::{Duration, Instant};
#[path = "support/application_live_output.rs"]
mod output;

#[track_caller]
fn until<T>(mut action: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(value) = action() {
            return value;
        }
        assert!(Instant::now() < end, "Atomic target owner did not complete");
        std::thread::sleep(Duration::from_millis(1));
    }
}
struct Harness {
    player: DevicePlayback<output::Factory>,
    engine: s::engine::Engine<output::Factory>,
    library: LibraryWorker,
    sources: Vec<LibrarySource>,
    trace: Arc<output::Trace>,
    _release: output::Release,
    _fixture: Sandbox,
}
impl Harness {
    fn new(frames: &[u32]) -> Self {
        let fixture = Sandbox::new("atomic-target");
        let library = LibraryWorker::start(fixture.paths.clone()).unwrap();
        let engine = app_engine::start_with_output::<output::Factory>(
            library.playback_authority(),
            crate::decoder_provider::OptionalRuntime::unavailable("Generated target fixture"),
        )
        .unwrap();
        library
            .install_technical_probe(engine.handle().probe())
            .unwrap();
        let mut sources = Vec::new();
        for (i, frames) in frames.iter().copied().enumerate() {
            let path = fixture.paths.root().join(format!("generated-{i}.wav"));
            let mut bytes = Vec::new();
            bytes.extend(b"RIFF");
            bytes.extend((36 + frames * 16).to_le_bytes());
            bytes.extend(b"WAVEfmt ");
            bytes.extend(16u32.to_le_bytes());
            bytes.extend(3u16.to_le_bytes());
            bytes.extend(2u16.to_le_bytes());
            bytes.extend(48000u32.to_le_bytes());
            bytes.extend(768000u32.to_le_bytes());
            bytes.extend(16u16.to_le_bytes());
            bytes.extend(64u16.to_le_bytes());
            bytes.extend(b"data");
            bytes.extend((frames * 16).to_le_bytes());
            for j in 0..frames * 2 {
                bytes.extend(sample(j).to_le_bytes());
            }
            std::fs::write(&path, bytes).unwrap();
            let import = library.try_import(&path).unwrap();
            until(|| {
                let p = library.import_progress();
                (p.request_id == import && p.finished() && p.completion_fence).then_some(())
            });
            library
                .try_source(TrackId::new(i as i64 + 1).unwrap(), 71)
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
                    output::Factory {
                        trace: sink.clone(),
                        generation,
                    },
                    output::signals(),
                ))
            }),
        )
        .unwrap();
        player.set_gain(0.5).unwrap();
        let release = output::Release(trace.clone());
        Self {
            player,
            engine,
            library,
            sources,
            trace,
            _release: release,
            _fixture: fixture,
        }
    }
    fn admit(
        &mut self,
        source: usize,
        frame: u64,
        desired: DesiredState,
        operation: u64,
    ) -> TargetStamp {
        self.player
            .admit_target(
                &self.sources[source],
                self.request(frame, desired, operation),
            )
            .unwrap()
    }
    fn request(&self, frame: u64, desired: DesiredState, operation: u64) -> TargetRequest {
        let mut settings = AudioSettings::default();
        settings.config.force_f64 = true;
        TargetRequest {
            operation,
            frame,
            desired,
            membership_revision: self.library.database_generation(),
            query_revision: 1,
            reason: TransitionReason::QueueRestore,
            processing: TargetProcessing::Retained(ProcessingCapture {
                settings,
                output: None,
                dsp: None,
                requires_initial_float: false,
            }),
        }
    }
    fn ready(&self, stamp: TargetStamp) {
        until(|| match self.player.target_status(stamp) {
            TargetStatus::Pending => None,
            TargetStatus::Ready { .. } | TargetStatus::Ended { .. } => Some(()),
            other => panic!("Target did not validate: {other:?}"),
        });
    }
    fn retire(&mut self, operation: u64) -> TargetRetirement {
        let generation = self.player.snapshot().generation;
        let stamp = self.player.retire_target(operation, generation).unwrap();
        until(|| self.player.retirement_status(stamp))
    }
}
impl Drop for Harness {
    fn drop(&mut self) {
        self.trace.release.store(true, Ordering::Release);
        self.player.request_close();
        until(|| self.player.workers_finished().then_some(()));
        assert!(self.engine.join());
    }
}
fn sample(index: u32) -> f64 {
    (f64::from(index % 997) / 1024.0 - 0.25) * 0.1
}

#[path = "support/seek_position.rs"]
mod seek_position;
#[path = "support/playback_transition_projection.rs"]
mod transition_projection;

#[test]
fn cutoff_registered_short_target_holds_first_write_until_captured_activation_and_stop_joins() {
    for activate in [true, false] {
        let mut h = Harness::new(&[17]);
        h.player.enable_continuous();
        h.player.require_boundary_registration().unwrap();
        let a = h.admit(0, 0, DesiredState::Playing, 1);
        until(|| h.player.target_prepared(a).then_some(()));
        assert!(matches!(h.player.target_status(a), TargetStatus::Pending));
        let (boundary, identity, expected) = h
            .player
            .capture_boundary_predecessor(&h.sources[0])
            .unwrap();
        assert_eq!(identity.source_generation, a.source_session);
        {
            let records = h.trace.sessions.lock().unwrap();
            let r = records[0].lock().unwrap();
            assert_eq!((r.starts, r.submitted, r.consumed), (0, 0, 0));
        }
        if activate {
            let policy =
                Arc::new(super::super::typed_transport::boundary::Policy::new(1, 0).unwrap());
            boundary
                .activate_captured(expected, policy.clone(), policy.load())
                .unwrap();
            h.player.queue_successor(None, 0, 0).unwrap();
            until(|| h.player.workers_finished().then_some(()));
            assert!(h.player.terminal_failure().is_none());
            let records = h.trace.sessions.lock().unwrap();
            let r = records[0].lock().unwrap();
            assert_eq!((r.starts, r.submitted, r.consumed), (1, 17, 17));
            assert_eq!(r.samples.len(), 34);
        } else {
            boundary.gate.invalidate().unwrap();
            let policy =
                Arc::new(super::super::typed_transport::boundary::Policy::new(1, 0).unwrap());
            assert!(
                boundary
                    .activate_captured(expected, policy.clone(), policy.load())
                    .is_err()
            );
            assert!(!boundary.enabled());
            assert!(h.retire(2).reusable);
            let records = h.trace.sessions.lock().unwrap();
            let r = records[0].lock().unwrap();
            assert_eq!((r.starts, r.submitted, r.consumed), (0, 0, 0));
        }
    }
}

#[test]
fn cutoff_registration_uses_original_decoder_and_stale_sql_retire_cannot_clear_renewal() {
    use crate::collections::*;
    use crate::worker::{collections as c, playback_authority::BoundaryProof};
    let mut h = Harness::new(&[4093]);
    let call = |request| {
        h.library
            .try_collection(881, request, c::Cancellation::default())
            .unwrap();
        until(|| h.library.poll_collection())
    };
    let c::Response::Stamp(mut q) = *call(c::Request::CreateQueue(
        CollectionName::new("Runtime authority").unwrap(),
    ))
    .result()
    .unwrap() else {
        panic!()
    };
    let track = TrackId::new(1).unwrap();
    let c::Response::Stamp(next) = *call(c::Request::AppendOne { stamp: q, track })
        .result()
        .unwrap()
    else {
        panic!()
    };
    q = next;
    let c::Response::State(selected) = *call(c::Request::State).result().unwrap() else {
        panic!()
    };
    call(c::Request::Select {
        expected: selected,
        target: q,
        old: None,
    })
    .result()
    .unwrap();
    let c::Response::State(selected) = *call(c::Request::State).result().unwrap() else {
        panic!()
    };
    h.player.enable_continuous();
    let a = h.admit(0, 0, DesiredState::Paused, 1);
    h.ready(a);
    let (boundary, identity, expected) = h
        .player
        .capture_boundary_predecessor(&h.sources[0])
        .unwrap();
    let register = || {
        let (admission, receiver) = h
            .player
            .register_boundary_proof(
                a.generation,
                identity,
                expected,
                track,
                h.sources[0].technical.as_ref().clone(),
                BoundaryProof {
                    session: Arc::downgrade(&boundary),
                    authorization: expected.authorization(),
                    selected,
                    stamp: q,
                    predecessor: CollectionMember { track, ordinal: 0 },
                    candidate: None,
                },
            )
            .unwrap();
        assert_eq!(admission.notification_error, None);
        until(|| receiver.try_recv().ok()).unwrap()
    };
    let first = register();
    let second = register();
    assert_ne!(first.token, second.token);
    assert!(
        !h.library
            .playback_authority()
            .retire_owned_boundary(&boundary, first.token)
    );
    boundary.gate.authorize(expected.authorization()).unwrap();
    let call = |request| {
        h.library
            .try_collection(882, request, c::Cancellation::default())
            .unwrap();
        until(|| h.library.poll_collection())
    };
    call(c::Request::RemoveOne { stamp: q, track })
        .result()
        .unwrap();
    assert!(
        boundary.gate.try_commit(expected.authorization()).is_err(),
        "renewed original SQL registration still fences before publication"
    );
    assert!(
        h.library
            .playback_authority()
            .retire_owned_boundary(&boundary, second.token)
    );
    assert_eq!(
        h.trace.sessions.lock().unwrap()[0].lock().unwrap().starts,
        0
    );
    assert!(h.retire(2).reusable);
}

#[test]
fn cutoff_rebind_before_native_b_ready_updates_only_original_input_and_keeps_gapless_output() {
    let mut h = Harness::new(&[48000, 3071]);
    h.player.enable_continuous();
    h.trace.hold.store(true, Ordering::Release);
    h.trace.hold_origin.store(3000, Ordering::Release);
    let a = h.admit(0, 0, DesiredState::Playing, 1);
    h.ready(a);
    let boundary = h.player.boundary_handle().unwrap();
    let policy = Arc::new(super::super::typed_transport::boundary::Policy::new(100, 0).unwrap());
    h.player
        .activate_boundary_policy(a.generation, policy.clone())
        .unwrap();
    let b = h
        .player
        .queue_authorized_successor(
            &h.sources[1],
            h.library.database_generation(),
            1,
            1,
            policy.load(),
        )
        .unwrap()
        .unwrap();
    let original_receipt = h.player.successor_receipt().unwrap();
    until(|| (h.player.snapshot().played_position_frames >= 3000).then_some(()));
    {
        let state = h.player.state.lock().unwrap();
        let live = state.live.as_ref().unwrap();
        assert!(
            live.successor_ready.is_none(),
            "original B has not been decoded while A remains long"
        );
    }
    let publication = boundary.gate.begin_policy_publication().unwrap();
    policy.publish(policy.prepare(101, 1).unwrap()).unwrap();
    publication.finish().unwrap();
    let serial = boundary.gate.snapshot().authorization();
    let accepted = h
        .player
        .rebind_authorized_successor(
            &h.sources[1],
            h.library.database_generation(),
            1,
            serial,
            policy.load(),
        )
        .unwrap();
    assert_eq!(accepted.source_session, Some(b));
    assert_eq!(accepted.ticket, original_receipt.ticket);
    assert_eq!(accepted.notification_error, None);
    assert_eq!(h.player.snapshot().source_session, a.source_session);
    assert_eq!(
        boundary.gate.snapshot().state(),
        super::super::typed_transport::boundary::State::Ineligible
    );
    h.trace.hold.store(false, Ordering::Release);
    until(|| (h.player.snapshot().source_session == b).then_some(()));
    {
        let state = h.player.state.lock().unwrap();
        assert_eq!(
            Some(
                state
                    .live
                    .as_ref()
                    .unwrap()
                    .ready
                    .as_ref()
                    .unwrap()
                    .identity
                    .handoff_ticket
            ),
            original_receipt.ticket
        );
    }
    until(|| h.player.needs_successor().then_some(()));
    h.player.queue_successor(None, 0, 0).unwrap();
    until(|| h.player.workers_finished().then_some(()));
    assert!(h.player.terminal_failure().is_none());
    assert!(h.player.handoff_interruption().is_none());
    assert_eq!(h.player.snapshot().source_session, b);
    let records = h.trace.sessions.lock().unwrap();
    assert_eq!(records.len(), 1);
    let output = records[0].lock().unwrap();
    assert_eq!(output.starts, 1);
    assert_eq!(h.player.snapshot().starvation_frames, 0);
    assert_eq!(h.player.snapshot().submitted_content_frames, 48000 + 3071);
    assert_eq!(output.submitted, 48000 + 3071);
    assert_eq!(output.samples.len(), (48000 + 3071) * 2);
    assert_eq!(output.samples[48000 * 2], sample(0) * 0.5);
}

#[test]
fn cutoff_shared_discard_delay_preserves_covered_content_and_consumed_terminal_receipt() {
    for replace_before_drain in [false, true] {
        let mut h = Harness::new(&[4093, 17]);
        h.player.enable_continuous();
        h.trace.hold.store(true, Ordering::Release);
        h.trace.hold_origin.store(3000, Ordering::Release);
        let a = h.admit(0, 0, DesiredState::Playing, 1);
        let boundary = h.player.boundary_handle().unwrap();
        let policy = Arc::new(super::super::typed_transport::boundary::Policy::new(90, 0).unwrap());
        h.player
            .activate_boundary_policy(a.generation, policy.clone())
            .unwrap();
        let b = h
            .player
            .queue_authorized_successor(
                &h.sources[1],
                h.library.database_generation(),
                1,
                1,
                policy.load(),
            )
            .unwrap()
            .unwrap();
        until(|| {
            h.player.snapshot();
            h.player
                .state
                .lock()
                .unwrap()
                .live
                .as_ref()
                .and_then(|l| l.successor_ready.as_ref())
                .map(|_| ())
        });
        let publication = boundary.gate.begin_policy_publication().unwrap();
        policy.publish(policy.prepare(91, 2).unwrap()).unwrap();
        publication.finish().unwrap();
        let discard = h.player.discard_authorized_successor(b).unwrap();
        until(|| match h.player.successor_discard_status(discard.ticket) {
            CandidateDiscardStatus::Pending {
                native_io_retired: true,
                render_returned: true,
                ..
            } => Some(()),
            CandidateDiscardStatus::Pending { .. } => None,
            other => panic!("missing actual discard: {other:?}"),
        });
        until(|| (h.player.snapshot().played_position_frames == 3016).then_some(()));
        // Incremental Shared playback has no universal wall-time preparation
        // deadline. A's actually covered content remains available at a held clock.
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(h.player.snapshot().played_position_frames, 3016);
        assert!(!boundary.physical_finished());
        assert!(h.player.terminal_failure().is_none());
        assert!(h.player.handoff_interruption().is_none());
        // This raw facade fixture has no processing issuer/job or B context.
        assert!(
            h.player
                .acknowledge_successor_processing_cleanup(discard.ticket)
        );
        until(|| {
            matches!(
                h.player.successor_discard_status(discard.ticket),
                CandidateDiscardStatus::Completed
            )
            .then_some(())
        });
        assert!(h.player.acknowledge_successor_discard(discard.ticket));
        let serial = boundary.gate.snapshot().authorization();
        let final_source = if replace_before_drain {
            let c = h
                .player
                .queue_authorized_successor(
                    &h.sources[0],
                    h.library.database_generation(),
                    1,
                    serial,
                    policy.load(),
                )
                .unwrap()
                .unwrap();
            until(|| {
                h.player.snapshot();
                h.player
                    .state
                    .lock()
                    .unwrap()
                    .live
                    .as_ref()
                    .and_then(|live| live.successor_ready.as_ref())
                    .map(|_| ())
            });
            assert_eq!(h.player.snapshot().source_session, a.source_session);
            h.trace.hold.store(false, Ordering::Release);
            until(|| (h.player.snapshot().source_session == c).then_some(()));
            h.player.queue_successor(None, 0, 0).unwrap();
            c
        } else {
            // Without a replacement, actual content coverage drains A and freezes
            // the latest policy. Merely waiting above could not close this gate.
            h.trace.hold.store(false, Ordering::Release);
            a.source_session
        };
        until(|| h.player.workers_finished().then_some(()));
        assert!(
            h.player
                .queue_authorized_successor(
                    &h.sources[0],
                    h.library.database_generation(),
                    1,
                    serial,
                    policy.load(),
                )
                .is_err(),
            "a consumed terminal boundary cannot admit a late candidate"
        );
        assert!(
            h.player
                .rebind_authorized_successor(
                    &h.sources[0],
                    h.library.database_generation(),
                    1,
                    serial,
                    policy.load()
                )
                .is_err()
        );
        let receipt = h
            .player
            .terminal_boundary_receipt()
            .expect("actual consumed terminal and original owner joins");
        assert_eq!(receipt.retirement.consumed_frame, Some(4093));
        assert_eq!(receipt.identity.source_generation, final_source);
        assert_eq!(receipt.policy.mode(), 2);
        assert_eq!(receipt.interruption, None);
        assert_eq!(h.player.snapshot().state, DeviceState::Ended);
        assert!(h.player.terminal_failure().is_none());
        assert!(h.player.handoff_interruption().is_none());
        let snapshot = h.player.snapshot();
        assert_eq!(
            snapshot.submitted_content_frames,
            if replace_before_drain { 8186 } else { 4093 }
        );
        assert_eq!(snapshot.starvation_frames, 0);
        assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
        assert_eq!(
            h.trace.sessions.lock().unwrap()[0].lock().unwrap().starts,
            1
        );
        assert!(
            receipt.retirement.reusable
                && receipt.retirement.io_completed
                && receipt.retirement.output_owner_joined
        );
        assert_eq!(h.trace.active.load(Ordering::Acquire), 0);
        policy.publish(policy.prepare(92, 0).unwrap()).unwrap();
        assert_eq!(h.player.terminal_boundary_receipt(), Some(receipt));
        h.player.stop().unwrap();
        assert!(h.player.terminal_boundary_receipt().is_none());
    }
}

#[test]
fn cutoff_discard_joins_original_b_returns_and_processing_ack_before_reusing_a_output() {
    let mut h = Harness::new(&[4093, 17]);
    h.player.enable_continuous();
    h.trace.hold.store(true, Ordering::Release);
    h.trace.hold_origin.store(3000, Ordering::Release);
    let a = h.admit(0, 0, DesiredState::Playing, 1);
    let boundary = h.player.boundary_handle().unwrap();
    let policy = Arc::new(super::super::typed_transport::boundary::Policy::new(80, 0).unwrap());
    h.player
        .activate_boundary_policy(a.generation, policy.clone())
        .unwrap();
    let b = h
        .player
        .queue_authorized_successor(
            &h.sources[1],
            h.library.database_generation(),
            1,
            1,
            policy.load(),
        )
        .unwrap()
        .unwrap();
    until(|| {
        h.player.snapshot();
        h.player
            .state
            .lock()
            .unwrap()
            .live
            .as_ref()
            .and_then(|l| l.successor_ready.as_ref())
            .map(|_| ())
    });
    let publication = boundary.gate.begin_policy_publication().unwrap();
    policy.publish(policy.prepare(81, 2).unwrap()).unwrap();
    publication.finish().unwrap();
    let admission = h.player.discard_authorized_successor(b).unwrap();
    assert_eq!(admission.ticket.source_session(), b);
    assert!(!h.player.acknowledge_successor_discard(admission.ticket));
    until(
        || match h.player.successor_discard_status(admission.ticket) {
            CandidateDiscardStatus::Pending {
                native_io_retired: true,
                render_returned: true,
                processing_acknowledged: false,
            } => Some(()),
            CandidateDiscardStatus::Pending { .. } => None,
            other => panic!("missing original selective B return: {other:?}"),
        },
    );
    assert_eq!(h.player.snapshot().source_session, a.source_session);
    assert!(!h.player.needs_successor());
    let serial = boundary.gate.snapshot().authorization();
    assert!(
        h.player
            .queue_authorized_successor(
                &h.sources[0],
                h.library.database_generation(),
                1,
                serial,
                policy.load()
            )
            .is_err()
    );
    // This component acquires no B processing job, packet or lifecycle event.
    // The real renderer's empty B processing return is already complete above;
    // only this original no-owner issuer can truthfully acknowledge that fact.
    assert!(
        h.player
            .acknowledge_successor_processing_cleanup(admission.ticket)
    );
    until(
        || match h.player.successor_discard_status(admission.ticket) {
            CandidateDiscardStatus::Completed => Some(()),
            CandidateDiscardStatus::Pending { .. } => None,
            other => panic!("original B binding was not released: {other:?}"),
        },
    );
    assert!(
        !h.player.needs_successor(),
        "root's original projection consumption is a separate ACK"
    );
    assert!(h.player.acknowledge_successor_discard(admission.ticket));
    assert!(h.player.acknowledge_successor_discard(admission.ticket));
    assert!(h.player.needs_successor());
    let c = h
        .player
        .queue_authorized_successor(
            &h.sources[0],
            h.library.database_generation(),
            1,
            serial,
            policy.load(),
        )
        .unwrap()
        .unwrap();
    assert_ne!(c, a.source_session);
    assert_ne!(c, b);
    until(|| {
        h.player.snapshot();
        h.player
            .state
            .lock()
            .unwrap()
            .live
            .as_ref()
            .and_then(|l| l.successor_ready.as_ref())
            .map(|_| ())
    });
    h.trace.hold.store(false, Ordering::Release);
    until(|| (h.player.snapshot().source_session == c).then_some(()));
    h.player.queue_successor(None, 0, 0).unwrap();
    until(|| h.player.workers_finished().then_some(()));
    assert_eq!(h.player.snapshot().submitted_content_frames, 2 * 4093);
    assert_eq!(h.player.snapshot().starvation_frames, 0);
    assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
    assert!(h.player.terminal_failure().is_none());
}

#[test]
fn cutoff_exhaustion_can_be_replaced_before_first_b_processing_without_output_reopen() {
    let mut h = Harness::new(&[4093, 3071]);
    h.player.enable_continuous();
    h.trace.hold.store(true, Ordering::Release);
    h.trace.hold_origin.store(3000, Ordering::Release);
    let a = h.admit(0, 0, DesiredState::Playing, 1);
    let boundary = h.player.boundary_handle().unwrap();
    let policy = Arc::new(super::super::typed_transport::boundary::Policy::new(50, 0).unwrap());
    h.player
        .activate_boundary_policy(a.generation, policy.clone())
        .unwrap();
    assert_eq!(h.player.queue_successor(None, 0, 0).unwrap(), None);
    assert!(!h.player.needs_successor());
    // Change after accepted logical exhaustion, before the bounded native
    // preparation window opens. Deliberately waiting until the held tail can
    // exhaust the existing ProducedEnd budget; that belongs to late fallback.
    boundary.gate.invalidate().unwrap();
    policy.publish(policy.prepare(51, 1).unwrap()).unwrap();
    assert!(
        h.player.needs_successor(),
        "logical Off exhaustion is revocable"
    );
    let b = until(|| {
        match h.player.queue_authorized_successor(
            &h.sources[1],
            h.library.database_generation(),
            1,
            2,
            policy.load(),
        ) {
            Ok(Some(id)) => Some(id),
            Err(DeviceControlError::SuccessorQueue(s::Fault::Transport(
                super::super::typed_transport::Error::Busy,
            ))) => None,
            other => panic!("timely replacement admission: {other:?}"),
        }
    });
    until(|| {
        h.player.snapshot();
        if h.trace.entered.load(Ordering::Acquire) {
            h.trace.release.store(true, Ordering::Release);
            until(|| h.player.workers_finished().then_some(()));
            panic!(
                "replacement retired before Ready: {:?}; {:?}; {:?}",
                h.player.snapshot(),
                h.player.terminal_failure(),
                h.player.handoff_interruption()
            );
        }
        h.player
            .state
            .lock()
            .unwrap()
            .live
            .as_ref()
            .and_then(|l| l.successor_ready.as_ref())
            .map(|_| ())
    });
    until(|| (h.player.snapshot().played_position_frames >= 3016).then_some(()));
    assert_eq!(h.player.snapshot().source_session, a.source_session);
    h.trace.hold.store(false, Ordering::Release);
    until(|| (h.player.snapshot().source_session == b).then_some(()));
    h.player.queue_successor(None, 0, 0).unwrap();
    until(|| h.player.workers_finished().then_some(()));
    assert_eq!(h.player.snapshot().submitted_content_frames, 4093 + 3071);
    assert_eq!(h.player.snapshot().starvation_frames, 0);
    assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
    assert!(h.player.terminal_failure().is_none());
}

#[test]
fn cutoff_terminal_freezes_latest_policy_and_exposes_only_actual_joined_retirement() {
    for stop_after in [false, true] {
        let mut h = Harness::new(&[4093]);
        h.player.enable_continuous();
        h.trace.hold.store(true, Ordering::Release);
        h.trace.hold_origin.store(3000, Ordering::Release);
        let a = h.admit(0, 0, DesiredState::Playing, 1);
        let boundary = h.player.boundary_handle().unwrap();
        let policy = Arc::new(super::super::typed_transport::boundary::Policy::new(60, 0).unwrap());
        h.player
            .activate_boundary_policy(a.generation, policy.clone())
            .unwrap();
        h.player.queue_successor(None, 0, 0).unwrap();
        until(|| (h.player.snapshot().played_position_frames >= 3016).then_some(()));
        assert!(h.player.terminal_boundary_receipt().is_none());
        boundary.gate.invalidate().unwrap();
        policy.publish(policy.prepare(61, 1).unwrap()).unwrap();
        // No B is prepared: finish A truthfully, then expose one fallback fact.
        h.trace.hold.store(false, Ordering::Release);
        until(|| h.player.workers_finished().then_some(()));
        assert!(h.player.terminal_failure().is_none());
        let receipt = h
            .player
            .terminal_boundary_receipt()
            .expect("actual terminal and join");
        assert_eq!(receipt.policy.mode(), 1);
        assert_eq!(receipt.identity.source_generation, a.source_session);
        assert_eq!(receipt.retirement.consumed_frame, Some(4093));
        assert!(
            receipt.retirement.reusable
                && receipt.retirement.io_completed
                && receipt.retirement.output_owner_joined
        );
        assert_eq!(h.trace.active.load(Ordering::Acquire), 0);
        policy.publish(policy.prepare(62, 2).unwrap()).unwrap();
        assert_eq!(
            h.player.terminal_boundary_receipt(),
            Some(receipt),
            "later save belongs to the next boundary"
        );
        if stop_after {
            h.player.stop().unwrap();
            assert!(
                h.player.terminal_boundary_receipt().is_none(),
                "explicit Stop cannot auto-resume"
            );
        }
    }
}

#[test]
fn cutoff_rebind_reuses_original_candidate_and_advances_only_after_matching_consumption() {
    let mut h = Harness::new(&[4093, 3071]);
    h.player.enable_continuous();
    h.trace.hold.store(true, Ordering::Release);
    h.trace.hold_origin.store(3000, Ordering::Release);
    let a = h.admit(0, 0, DesiredState::Playing, 1);
    let boundary = h.player.boundary_handle().unwrap();
    let policy = Arc::new(super::super::typed_transport::boundary::Policy::new(40, 0).unwrap());
    // This is the facade/serial component proof. Full Queue/root registration
    // remains a separate integration requirement; no production activation.
    h.player
        .activate_boundary_policy(a.generation, policy.clone())
        .unwrap();
    let b = h
        .player
        .queue_authorized_successor(
            &h.sources[1],
            h.library.database_generation(),
            1,
            1,
            policy.load(),
        )
        .unwrap()
        .unwrap();
    until(|| {
        h.player.snapshot();
        h.player
            .state
            .lock()
            .unwrap()
            .live
            .as_ref()
            .and_then(|live| live.successor_ready.as_ref())
            .map(|_| ())
    });
    assert_eq!(h.player.snapshot().source_session, a.source_session);
    assert_eq!(
        boundary.gate.snapshot().state(),
        super::super::typed_transport::boundary::State::Eligible
    );
    boundary.gate.invalidate().unwrap();
    policy.publish(policy.prepare(41, 1).unwrap()).unwrap();
    assert!(
        h.player
            .rebind_authorized_successor(
                &h.sources[0],
                h.library.database_generation(),
                1,
                2,
                policy.load()
            )
            .is_err(),
        "same authorization cannot retarget the existing B"
    );
    let receipt = h
        .player
        .rebind_authorized_successor(
            &h.sources[1],
            h.library.database_generation(),
            1,
            2,
            policy.load(),
        )
        .unwrap();
    assert_eq!(receipt.source_session, Some(b));
    until(|| {
        (boundary.gate.snapshot().state()
            == super::super::typed_transport::boundary::State::Eligible)
            .then_some(())
    });
    assert_eq!(boundary.gate.snapshot().authorization(), 2);
    assert_eq!(h.player.snapshot().source_session, a.source_session);
    assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
    h.trace.hold.store(false, Ordering::Release);
    until(|| (h.player.snapshot().source_session == b).then_some(()));
    assert_eq!(boundary.gate.snapshot().authorization(), 3);
    assert_eq!(
        boundary.gate.snapshot().state(),
        super::super::typed_transport::boundary::State::Ineligible
    );
    assert!(h.player.needs_successor());
    h.player.queue_successor(None, 0, 0).unwrap();
    until(|| h.player.workers_finished().then_some(()));
    assert_eq!(h.player.snapshot().submitted_content_frames, 4093 + 3071);
    assert_eq!(h.player.snapshot().starvation_frames, 0);
    assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
    assert!(h.player.terminal_failure().is_none());
}

#[test]
fn shuffle_drain_keeps_current_until_original_join_and_revalidates_next_target() {
    let mut h = Harness::new(&[4093, 3071]);
    h.player.enable_continuous();
    let a = h.admit(0, 0, DesiredState::Playing, 1);
    let b = h
        .player
        .queue_successor_after_drain(&h.sources[1], h.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    until(|| h.player.workers_finished().then_some(()));
    let snapshot = h.player.snapshot();
    assert_eq!(snapshot.state, DeviceState::Ended);
    assert_eq!(snapshot.source_session, a.source_session);
    assert_ne!(snapshot.source_session, b);
    assert_eq!(snapshot.played_position_frames, 4093);
    assert_eq!(snapshot.submitted_content_frames, 4093);
    assert!(h.player.terminal_failure().is_none());
    assert!(h.player.handoff_interruption().is_some());
    assert_eq!(h.trace.active.load(Ordering::Acquire), 0);
    assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
    let retired = h.retire(2);
    assert!(retired.reusable && retired.io_completed && retired.output_owner_joined);
    assert_eq!(retired.source_session, a.source_session);
    assert_eq!(retired.consumed_frame, Some(4093));
    let next = h.admit(1, 997, DesiredState::Paused, 3);
    h.ready(next);
    assert_eq!(h.player.snapshot().position_frames, 997);
    assert!(h.player.handoff_interruption().is_none());
    assert_eq!(
        h.trace.sessions.lock().unwrap()[1].lock().unwrap().starts,
        0
    );
}

#[test]
fn shuffle_drain_preserves_actual_device_failure_without_restart_permission() {
    let mut h = Harness::new(&[4093, 3071]);
    h.player.enable_continuous();
    h.trace.notification_after.store(128, Ordering::Release);
    let a = h.admit(0, 0, DesiredState::Playing, 1);
    h.player
        .queue_successor_after_drain(&h.sources[1], h.library.database_generation(), 1)
        .unwrap();
    until(|| h.player.workers_finished().then_some(()));
    let snapshot = h.player.snapshot();
    assert_eq!(snapshot.source_session, a.source_session);
    assert_eq!(snapshot.state, DeviceState::DeviceLost);
    assert!(snapshot.failure.is_some());
    assert!(h.player.terminal_failure().is_some());
    assert!(h.player.handoff_interruption().is_none());
    assert_eq!(h.trace.active.load(Ordering::Acquire), 0);
    assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
}

#[test]
fn review_hold_paused_seek_then_switch_keeps_requested_origin_distinct() {
    let mut h = Harness::new(&[4093]);
    let admitted = h.admit(0, 997, DesiredState::Paused, 1);
    h.ready(admitted);
    let seek = h.player.seek(2000).unwrap();
    until(|| h.player.workers_finished().then_some(()));
    let receipt = h.retire(2);
    assert_eq!(
        receipt.control_origin,
        Some(ControlOrigin {
            generation: seek,
            source_session: admitted.source_session,
            frame: 2000,
            kind: ControlOriginKind::RequestedPosition,
        })
    );
    // The old seek succeeded only at997; accepting2000 is not validation.
    assert_eq!(receipt.validated_frame, Some(997));
    assert_eq!(receipt.consumed_frame, None);
    let repeated = h.retire(3);
    assert_eq!(repeated.control_origin, receipt.control_origin);
    let restored = h.admit(
        0,
        receipt.control_origin.unwrap().frame,
        DesiredState::Paused,
        4,
    );
    h.ready(restored);
    assert_eq!(h.player.snapshot().position_frames, 2000);
    assert_eq!(h.retire(5).control_origin, None);
    assert!(
        h.trace
            .sessions
            .lock()
            .unwrap()
            .iter()
            .all(|s| s.lock().unwrap().starts == 0)
    );
}

#[test]
fn review_hold_stop_then_switch_preserves_zero_over_historical_consumption() {
    let mut h = Harness::new(&[4093, 3071]);
    h.player.enable_continuous();
    h.trace.hold.store(true, Ordering::Release);
    // A starts at997: its remaining3096 frames end between the held pre-stop
    // clock3094 and final halt3102. Final consumption must belong to B at6.
    h.trace.hold_origin.store(3078, Ordering::Release);
    let admitted = h.admit(0, 997, DesiredState::Playing, 1);
    let successor = h
        .player
        .queue_successor(Some(&h.sources[1]), h.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    h.ready(admitted);
    until(|| (h.player.snapshot().played_position_frames == 4091).then_some(()));
    let stop = h.player.stop().unwrap();
    until(|| h.trace.entered.load(Ordering::Acquire).then_some(()));
    h.trace.release.store(true, Ordering::Release);
    until(|| h.player.workers_finished().then_some(()));
    assert_eq!(h.player.snapshot().position_frames, 0);
    let receipt = h.retire(2);
    assert_eq!(receipt.consumed_frame, Some(6));
    assert_eq!(receipt.source_session, successor);
    assert_eq!(
        receipt.control_origin,
        Some(ControlOrigin {
            generation: stop,
            source_session: successor,
            frame: 0,
            kind: ControlOriginKind::Stop,
        })
    );
    let restored = h.admit(
        1,
        receipt.control_origin.unwrap().frame,
        DesiredState::Stopped,
        3,
    );
    h.ready(restored);
    assert_eq!(h.player.snapshot().position_frames, 0);
}

#[test]
fn review_hold_atomic_continuous_initial_eof_needs_no_successor_decision() {
    for frames in [0, 37] {
        let mut h = Harness::new(&[frames]);
        h.player.enable_continuous();
        let admitted = h.admit(0, u64::from(frames), DesiredState::Playing, 1);
        until(|| match h.player.target_status(admitted) {
            TargetStatus::Pending => None,
            TargetStatus::Ended { frame } => {
                assert_eq!(frame, u64::from(frames));
                Some(())
            }
            other => panic!("Initial atomic EOF must end independently: {other:?}"),
        });
        assert!(h.player.handoff_interruption().is_none());
        assert!(h.player.snapshot().failure.is_none());
        let sessions = h.trace.sessions.lock().unwrap();
        let stats = sessions[0].lock().unwrap();
        assert_eq!((stats.starts, stats.submitted), (0, 0));
        assert!(stats.closed);
    }
}

#[test]
fn review_hold_atomic_continuous_initial_eof_retires_an_already_accepted_next() {
    let mut h = Harness::new(&[37, 3071]);
    h.player.enable_continuous();
    h.trace.hold_setup.store(true, Ordering::Release);
    let admitted = h.admit(0, 37, DesiredState::Playing, 1);
    until(|| h.trace.setup_entered.load(Ordering::Acquire).then_some(()));
    let queued = h
        .player
        .queue_successor(Some(&h.sources[1]), h.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    h.trace.release.store(true, Ordering::Release);
    until(|| match h.player.target_status(admitted) {
        TargetStatus::Pending => None,
        TargetStatus::Ended { frame: 37 } => Some(()),
        other => panic!("Accepted Next cannot turn initial EOF into capacity failure: {other:?}"),
    });
    assert!(h.player.handoff_interruption().is_none());
    assert_eq!(h.player.snapshot().source_session, admitted.source_session);
    assert_ne!(queued, admitted.source_session);
    assert!(h.player.snapshot().failure.is_none());
    assert!(h.retire(2).reusable);
    let replacement = h.admit(1, 31, DesiredState::Paused, 3);
    h.ready(replacement);
    let sessions = h.trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions.iter().all(|s| {
        let s = s.lock().unwrap();
        s.starts == 0 && s.submitted == 0
    }));
}

#[test]
fn paused_nonzero_validates_before_write_start_and_resumes_exactly_once() {
    let mut h = Harness::new(&[4093]);
    let stamp = h.admit(0, 997, DesiredState::Paused, 1);
    h.ready(stamp);
    assert_eq!(h.player.snapshot().state, DeviceState::Paused);
    assert!(!h.player.snapshot().clock_available);
    {
        let records = h.trace.sessions.lock().unwrap();
        let r = records[0].lock().unwrap();
        assert_eq!((r.starts, r.submitted, r.consumed), (0, 0, 0));
        assert_eq!(r.revision, 1);
        assert_eq!(r.precision, pcm::Precision::F64);
        assert!(r.samples.is_empty());
    }
    h.player.play_admitted_target(stamp).unwrap();
    h.ready(stamp);
    assert!(h.player.play_admitted_target(stamp).is_err());
    let receipt = h.retire(2);
    assert!(
        receipt.reusable
            && receipt.output_stop_acknowledged
            && receipt.io_completed
            && receipt.output_owner_joined
    );
    let records = h.trace.sessions.lock().unwrap();
    let r = records[0].lock().unwrap();
    assert_eq!(r.starts, 1);
    assert_eq!(r.samples[0], sample(997 * 2) * 0.5);
}
#[test]
fn repeated_paused_and_stopped_zero_late_and_eof_have_no_audio() {
    let mut h = Harness::new(&[4093]);
    h.player.enable_continuous();
    let mut old = None;
    for (index, frame) in [0, 997, 4093, 31, 0].into_iter().enumerate() {
        let desired = if index % 2 == 0 {
            DesiredState::Stopped
        } else {
            DesiredState::Paused
        };
        let stamp = h.admit(0, frame, desired, index as u64 * 2 + 1);
        h.ready(stamp);
        assert!(!h.player.needs_successor());
        assert!(h.player.queue_successor(None, 0, 0).is_err());
        if let Some(old) = old {
            assert_eq!(h.player.target_status(old), TargetStatus::Superseded);
        }
        assert_eq!(h.player.snapshot().position_frames, frame);
        let retirement = h.retire(index as u64 * 2 + 2);
        assert!(retirement.reusable && retirement.output_owner_joined);
        assert_eq!(retirement.consumed_frame, None);
        assert_eq!(retirement.validated_frame, Some(frame));
        assert!(h.player.play_admitted_target(stamp).is_err());
        old = Some(stamp);
    }
    for r in h.trace.sessions.lock().unwrap().iter() {
        let r = r.lock().unwrap();
        assert_eq!((r.starts, r.submitted), (0, 0));
        assert!(r.closed);
    }
}
#[test]
fn invalid_seek_and_processing_reason_are_rejected_without_acquisition() {
    let mut h = Harness::new(&[4093]);
    let invalid = h.request(4094, DesiredState::Paused, 1);
    assert!(h.player.admit_target(&h.sources[0], invalid).is_err());
    let mut launch = h.request(7, DesiredState::Paused, 2);
    launch.reason = TransitionReason::LaunchRestore;
    assert!(matches!(
        h.player.admit_target(&h.sources[0], launch),
        Err(DeviceControlError::StaleDspIntent)
    ));
    assert!(h.trace.sessions.lock().unwrap().is_empty());
    let TargetProcessing::Retained(capture) = launch.processing else {
        unreachable!()
    };
    launch.processing = TargetProcessing::Fresh(capture);
    let stamp = h.player.admit_target(&h.sources[0], launch).unwrap();
    h.ready(stamp);
}
#[test]
fn output_initialization_failure_never_reports_ready_or_falls_back() {
    let mut h = Harness::new(&[4093]);
    let mut request = h.request(997, DesiredState::Paused, 1);
    if let TargetProcessing::Retained(ref mut capture) = request.processing {
        capture.settings.config.mode = crate::settings::audio::AudioMode::Exclusive;
    }
    let stamp = h.player.admit_target(&h.sources[0], request).unwrap();
    until(|| match h.player.target_status(stamp) {
        TargetStatus::Pending => None,
        TargetStatus::Failed(_) => Some(()),
        other => panic!("{other:?}"),
    });
    assert!(h.trace.sessions.lock().unwrap().is_empty());
}
#[test]
fn replacement_waits_for_actual_halt_and_owner_join_and_rejects_stale_completion() {
    let mut h = Harness::new(&[4093, 3071]);
    h.trace.hold.store(true, Ordering::Release);
    let old = h.admit(0, 997, DesiredState::Playing, 1);
    h.ready(old);
    let retirement = h.player.retire_target(2, old.generation).unwrap();
    until(|| h.trace.entered.load(Ordering::Acquire).then_some(()));
    assert!(h.player.retirement_status(retirement).is_none());
    let request = h.request(37, DesiredState::Paused, 3);
    assert!(h.player.admit_target(&h.sources[1], request).is_err());
    assert!(h.player.resume().is_err());
    assert_eq!(h.player.snapshot().source_session, old.source_session);
    assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
    h.trace.release.store(true, Ordering::Release);
    let receipt = until(|| h.player.retirement_status(retirement));
    assert!(receipt.reusable && receipt.output_owner_joined);
    assert_eq!(receipt.source_session, old.source_session);
    assert_eq!(receipt.consumed_frame, Some(1021));
    let new = h.player.admit_target(&h.sources[1], request).unwrap();
    h.ready(new);
    assert_eq!(h.player.target_status(old), TargetStatus::Superseded);
    assert!(h.player.retire_target(4, old.generation).is_err());
    assert_eq!(h.player.snapshot().source_session, new.source_session);
}
#[test]
fn cancellation_during_setup_has_no_success_and_late_completion_cannot_start_audio() {
    let mut h = Harness::new(&[4093]);
    h.trace.hold_setup.store(true, Ordering::Release);
    let old = h.admit(0, 997, DesiredState::Paused, 1);
    until(|| h.trace.setup_entered.load(Ordering::Acquire).then_some(()));
    let retirement = h.player.retire_target(2, old.generation).unwrap();
    assert_eq!(h.player.target_status(old), TargetStatus::Superseded);
    assert!(h.player.retirement_status(retirement).is_none());
    h.trace.release.store(true, Ordering::Release);
    let receipt = until(|| h.player.retirement_status(retirement));
    assert!(receipt.reusable && receipt.io_completed && receipt.output_owner_joined);
    assert!(h.trace.sessions.lock().unwrap().is_empty());
}
#[test]
fn queued_unconsumed_successor_is_retired_before_replacement() {
    let mut h = Harness::new(&[4093, 3071]);
    h.player.enable_continuous();
    h.trace.hold.store(true, Ordering::Release);
    let a = h.admit(0, 0, DesiredState::Playing, 1);
    h.ready(a);
    let b = h
        .player
        .queue_successor(Some(&h.sources[1]), h.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    assert_ne!(a.source_session, b);
    let retirement = h.player.retire_target(2, a.generation).unwrap();
    until(|| h.trace.entered.load(Ordering::Acquire).then_some(()));
    h.trace.release.store(true, Ordering::Release);
    let receipt = until(|| h.player.retirement_status(retirement));
    assert_eq!(receipt.source_session, a.source_session);
    assert_eq!(receipt.retired_generation, a.generation);
    assert_eq!(receipt.consumed_frame, Some(24));
    assert!(receipt.reusable);
    let next = h.admit(1, 31, DesiredState::Paused, 3);
    h.ready(next);
    assert_ne!(next.source_session, b);
    let records = h.trace.sessions.lock().unwrap();
    let r = records[1].lock().unwrap();
    assert_eq!((r.starts, r.submitted), (0, 0));
}

#[test]
fn already_consumed_successor_is_reconciled_in_final_retirement_receipt() {
    let mut h = Harness::new(&[4093, 3071]);
    h.player.enable_continuous();
    h.trace.hold.store(true, Ordering::Release);
    h.trace.hold_origin.store(4090, Ordering::Release);
    let a = h.admit(0, 0, DesiredState::Playing, 1);
    let b = h
        .player
        .queue_successor(Some(&h.sources[1]), h.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    until(|| (h.player.snapshot().source_session == b).then_some(()));
    let retiring = h.player.retire_target(2, a.generation).unwrap();
    until(|| h.trace.entered.load(Ordering::Acquire).then_some(()));
    assert!(h.player.retirement_status(retiring).is_none());
    h.trace.release.store(true, Ordering::Release);
    let receipt = until(|| h.player.retirement_status(retiring));
    assert_eq!(receipt.source_session, b);
    assert_eq!(receipt.consumed_identity.unwrap().source_generation, b);
    assert_eq!(receipt.consumed_frame, Some(21));
    assert!(receipt.reusable && receipt.output_owner_joined);
    let records = h.trace.sessions.lock().unwrap();
    let r = records[0].lock().unwrap();
    assert_eq!(r.starts, 1);
    assert_eq!(r.samples[4093 * 2 - 1], sample(4093 * 2 - 1) * 0.5);
    assert_eq!(r.samples[4093 * 2], sample(0) * 0.5);
}

#[test]
fn zero_and_exact_eof_playing_targets_end_without_start_or_false_playing_success() {
    for frames in [0, 37] {
        let mut h = Harness::new(&[frames]);
        let stamp = h.admit(0, u64::from(frames), DesiredState::Playing, 1);
        until(|| match h.player.target_status(stamp) {
            TargetStatus::Pending => None,
            TargetStatus::Ended { frame } => {
                assert_eq!(frame, u64::from(frames));
                Some(())
            }
            other => panic!("EOF is not Playing admission: {other:?}"),
        });
        assert!(!h.player.snapshot().clock_available);
        let receipt = h.retire(2);
        assert_eq!(receipt.consumed_frame, None);
        assert_eq!(receipt.validated_frame, Some(u64::from(frames)));
        let records = h.trace.sessions.lock().unwrap();
        let r = records[0].lock().unwrap();
        assert_eq!((r.starts, r.submitted, r.consumed), (0, 0, 0));
        assert!(r.closed);
    }
}

#[test]
fn device_lost_is_reported_without_automatic_endpoint_replacement() {
    let mut h = Harness::new(&[4093]);
    h.trace.notification_after.store(32, Ordering::Release);
    let stamp = h.admit(0, 997, DesiredState::Playing, 1);
    until(|| match h.player.target_status(stamp) {
        TargetStatus::Pending | TargetStatus::Ready { .. } => None,
        TargetStatus::Failed(DeviceFailure::Native(NativeError::DeviceLost)) => Some(()),
        other => panic!("DeviceLost was not retained: {other:?}"),
    });
    assert_eq!(h.player.snapshot().state, DeviceState::DeviceLost);
    assert_eq!(h.trace.sessions.lock().unwrap().len(), 1);
}

#[test]
fn each_destination_and_restore_recaptures_its_own_loudness_facts() {
    let mut h = Harness::new(&[4093, 3071]);
    h.player.enable_eq_lifecycle().unwrap();
    let profile = crate::eq_contract::EqDocument::default()
        .profiles
        .as_slice()[0]
        .clone();
    for (index, source) in [0, 1, 0].into_iter().enumerate() {
        let stamp = h.admit(source, 997, DesiredState::Paused, index as u64 * 2 + 1);
        let event = until(|| {
            h.player.snapshot();
            h.player.take_eq_event()
        });
        let facts = match event.kind() {
            EqPlaybackEventKind::Ready {
                role: EqReadyRole::Current,
                ready,
            } => {
                assert_eq!(ready.identity.source_generation, stamp.source_session);
                ready.dsp_facts.as_ref().unwrap().clone()
            }
            other => panic!("Unexpected capture: {other:?}"),
        };
        let raw = &facts.loudness.as_ref().unwrap().captured;
        assert_eq!(raw.track.get(), source as i64 + 1);
        assert!(raw.source.matches_facts(&h.sources[source].technical));
        assert!(facts.inspection_header.is_none());
        assert_eq!(facts.resolve_gain(&profile).unwrap().requested_db, -10.0);
        h.player.ack_eq_event(event.key()).unwrap();
        drop(event);
        drop(facts);
        h.ready(stamp);
        assert!(h.retire(index as u64 * 2 + 2).reusable);
        until(|| {
            if let Some(event) = h.player.take_eq_event() {
                h.player.ack_eq_event(event.key()).unwrap();
            }
            (!h.player.eq_lifecycle_pending()).then_some(())
        });
    }
}

#[test]
fn retirement_without_acquisition_does_not_forge_an_original_owner_join() {
    let mut h = Harness::new(&[37]);
    let receipt = h.retire(1);
    assert!(receipt.reusable && receipt.io_completed && receipt.output_stop_acknowledged);
    assert!(!receipt.output_owner_joined);
    assert!(receipt.consumed_identity.is_none() && receipt.validated_frame.is_none());
}

#[test]
fn failed_cancel_notification_is_retained_until_actual_safe_retirement() {
    struct BrokenWake {
        signal: output::Signal,
        armed: Arc<std::sync::atomic::AtomicBool>,
        failures: Arc<AtomicU64>,
    }
    impl super::super::typed_transport::Wake for BrokenWake {
        fn wake(&self) -> super::super::typed_transport::Result<()> {
            super::super::typed_transport::Wake::wake(&self.signal)?;
            if self.armed.swap(false, Ordering::AcqRel) {
                self.failures.fetch_add(1, Ordering::Release);
                Err(super::super::typed_transport::Error::Device(-777))
            } else {
                Ok(())
            }
        }
    }
    impl s::Signal for BrokenWake {
        fn wait(&self, ms: u32) -> super::super::typed_transport::Result<bool> {
            s::Signal::wait(&self.signal, ms)
        }
    }
    let mut h = Harness::new(&[4093]);
    let trace = h.trace.clone();
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let failures = Arc::new(AtomicU64::new(0));
    let wake_armed = armed.clone();
    let wake_failures = failures.clone();
    h.player.state.lock().unwrap().open = Box::new(move |_, generation| {
        Ok((
            output::Factory {
                trace: trace.clone(),
                generation,
            },
            s::Signals {
                decoder: Arc::new(BrokenWake {
                    signal: output::Signal::default(),
                    armed: wake_armed.clone(),
                    failures: wake_failures.clone(),
                }),
                output: Arc::new(output::Signal::default()),
            },
        ))
    });
    let stamp = h.admit(0, 997, DesiredState::Paused, 1);
    h.ready(stamp);
    assert_eq!(failures.load(Ordering::Acquire), 0);
    assert!(h.player.terminal_failure().is_none());
    armed.store(true, Ordering::Release);
    let receipt = h.retire(2);
    assert_eq!(failures.load(Ordering::Acquire), 1);
    assert_eq!(
        receipt.notification_error,
        Some(super::super::typed_transport::Error::Device(-777))
    );
    assert!(receipt.reusable && receipt.io_completed && receipt.output_owner_joined);
    assert_eq!(receipt.validated_frame, Some(997));
    assert_eq!(receipt.consumed_frame, None);
}

#[test]
fn failed_prepared_release_notification_never_becomes_playing_success() {
    struct BrokenRelease {
        signal: output::Signal,
        trace: Arc<output::Trace>,
        armed: Arc<std::sync::atomic::AtomicBool>,
        failures: Arc<AtomicU64>,
    }
    impl super::super::typed_transport::Wake for BrokenRelease {
        fn wake(&self) -> super::super::typed_transport::Result<()> {
            let fail = self.armed.swap(false, Ordering::AcqRel);
            super::super::typed_transport::Wake::wake(&self.signal)?;
            // Force a real Start to win the race before notification reports its
            // error. No fabricated applied/owner-completion flag is injected.
            if fail {
                until(|| {
                    self.trace
                        .sessions
                        .lock()
                        .unwrap()
                        .first()
                        .is_some_and(|stats| stats.lock().unwrap().starts == 1)
                        .then_some(())
                });
                self.failures.fetch_add(1, Ordering::Release);
                Err(super::super::typed_transport::Error::Device(-778))
            } else {
                Ok(())
            }
        }
    }
    impl s::Signal for BrokenRelease {
        fn wait(&self, ms: u32) -> super::super::typed_transport::Result<bool> {
            s::Signal::wait(&self.signal, ms)
        }
    }
    let mut h = Harness::new(&[4093]);
    let trace = h.trace.clone();
    h.trace.hold.store(true, Ordering::Release);
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let armed_signal = armed.clone();
    let failures = Arc::new(AtomicU64::new(0));
    let wake_failures = failures.clone();
    h.player.state.lock().unwrap().open = Box::new(move |_, generation| {
        Ok((
            output::Factory {
                trace: trace.clone(),
                generation,
            },
            s::Signals {
                decoder: Arc::new(output::Signal::default()),
                output: Arc::new(BrokenRelease {
                    signal: output::Signal::default(),
                    trace: trace.clone(),
                    armed: armed_signal.clone(),
                    failures: wake_failures.clone(),
                }),
            },
        ))
    });
    let stamp = h.admit(0, 997, DesiredState::Paused, 1);
    h.ready(stamp);
    assert_eq!(failures.load(Ordering::Acquire), 0);
    assert_eq!(
        h.trace.sessions.lock().unwrap()[0].lock().unwrap().starts,
        0
    );
    armed.store(true, Ordering::Release);
    assert!(h.player.play_admitted_target(stamp).is_err());
    assert_eq!(failures.load(Ordering::Acquire), 1);
    assert_eq!(
        h.trace.sessions.lock().unwrap()[0].lock().unwrap().starts,
        1
    );
    until(|| h.trace.entered.load(Ordering::Acquire).then_some(()));
    assert!(matches!(
        h.player.target_status(stamp),
        TargetStatus::Failed(_)
    ));
    assert_eq!(h.player.snapshot().state, DeviceState::Error);
    assert!(!h.player.workers_finished());
    h.trace.release.store(true, Ordering::Release);
    until(|| {
        assert!(matches!(
            h.player.target_status(stamp),
            TargetStatus::Failed(_)
        ));
        assert_ne!(h.player.snapshot().state, DeviceState::Playing);
        h.player.workers_finished().then_some(())
    });
    let receipt = h.retire(2);
    assert!(receipt.reusable && receipt.output_owner_joined);
    assert_eq!(
        receipt.notification_error,
        Some(super::super::typed_transport::Error::Device(-778))
    );
}
