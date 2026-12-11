// GPL-3.0-only. Original Queue/SQL/decoder/frontend activation composition.
use super::*;
#[path = "application_play_pause.rs"]
mod play_pause_tests;

#[test]
fn boundary_runtime_accepted_activation_notification_failure_keeps_original_registration_and_retires()
 {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    h.owner.queue_boundary_test_hold_activation(true);
    let failed = Arc::new(AtomicBool::new(false));
    h.simulation
        .boundary_notification_failure
        .set(failed.clone())
        .unwrap();
    h.send(Command::Queue(QueueCommand::PlayRow(
        TrackId::new(1).unwrap(),
    )));
    let (original, original_sql) = until(|| {
        h.tick();
        h.owner.queue_boundary_test_candidate_token()
    });
    assert!(!original.enabled());
    assert!(h.owner.queue_boundary_test_registered_token().is_none());
    assert!(
        h.owner
            .library
            .playback_authority()
            .test_has_owned_boundary(&original, original_sql)
    );
    let halt = h.simulation.halt_gate.arm();
    failed.store(true, Ordering::Release);
    h.owner.queue_boundary_test_hold_activation(false);
    h.tick();
    assert!(!failed.load(Ordering::Acquire));
    assert!(original.enabled());
    assert_eq!(
        original.activation_notification_error(),
        Some(crate::playback::typed_transport::Error::Device(-8137))
    );
    let (retained, retained_sql) = h.owner.queue_boundary_test_registered_token().unwrap();
    assert!(Arc::ptr_eq(&retained, &original));
    assert_eq!(retained_sql, original_sql);
    assert_eq!(h.owner.playback_intent, PlaybackIntent::Paused);
    assert!(h.owner.view.error.as_deref().is_some_and(|error| {
        error.contains("Boundary activation was committed") && error.contains("-8137")
    }));
    until(|| {
        h.tick();
        h.simulation
            .halt_gate
            .reached
            .load(Ordering::Acquire)
            .then_some(())
    });
    assert!(
        !h.state().worker_completed,
        "halt request is not original output join"
    );
    drop(halt);
    until(|| {
        h.tick();
        let state = h.state();
        (state.worker_completed && state.output_stop_acknowledged).then_some(())
    });
    let submitted = h.state().submitted_content_frames;
    for _ in 0..8 {
        h.tick();
    }
    assert_eq!(h.state().submitted_content_frames, submitted);
    assert_eq!(
        h.simulation.output_audit().0,
        1,
        "notification failure cannot readmit/replay"
    );
    drop(retained);
    drop(original);
    h.close();
}
#[test]
fn boundary_runtime_render_end_before_output_join_cannot_supply_terminal_receipt() {
    let mut h = Harness::with_passthrough();
    h.owner.enable_queue_boundary_runtime();
    h.row(1);
    until(|| {
        h.tick();
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_receipt()
            .filter(|r| r.source_session.is_none())
            .map(|_| ())
    });
    let a = h.state();
    // Hold the output owner's halt before allowing the renderer to reach EOF.
    let hold = h.simulation.halt_gate.arm();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.owner
            .playback
            .as_ref()
            .unwrap()
            .test_render_ended_signal()
            && h.simulation.halt_gate.reached.load(Ordering::Acquire))
        .then_some(())
    });
    assert_eq!(h.state().generation, a.generation);
    assert_ne!(
        h.state().state,
        DeviceState::Ended,
        "the facade does not substitute the render signal for join"
    );
    assert!(!h.state().worker_completed);
    assert!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .terminal_boundary_receipt()
            .is_none()
    );
    drop(hold);
    let deadline = Instant::now() + Duration::from_secs(15);
    let receipt = until(|| {
        h.tick();
        assert!(
            Instant::now() < deadline,
            "render-end join receipt: {}",
            h.owner.queue_boundary_wait_diagnostic()
        );
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .terminal_boundary_receipt()
    });
    assert!(
        receipt.retirement.io_completed
            && receipt.retirement.output_owner_joined
            && receipt.retirement.output_stop_acknowledged
            && receipt.retirement.reusable
    );
    assert_eq!(receipt.retirement.retired_generation, a.generation);
    assert_eq!(receipt.retirement.consumed_frame, Some(48000));
    h.close();
}
#[test]
fn boundary_runtime_original_prepared_result_blocks_duplicate_successor_job_after_done() {
    let mut h = Harness::with_passthrough();
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Prepared owner admission", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    // Stop at the original initial Playing/RecordPlaying phase, before settle
    // can finish the automatically scheduled first Successor job as well.
    until(|| {
        h.tick();
        (h.state().state == DeviceState::Playing && h.owner.queues.phase == Phase::Playing)
            .then_some(())
    });
    until(|| {
        tick_holding_prepared(&mut h);
        (h.owner.queues.phase == Phase::Done && h.owner.successor.is_some()).then_some(())
    });
    // Finish the real source query/preparer without releasing its original Done
    // job. This is the owner-loop ordering of a fast completion at this seam.
    until(|| {
        h.owner.retries();
        for _ in 0..4 {
            if let Some(r) = h.owner.library.try_result() {
                h.owner.result(r);
            }
        }
        h.owner.eq_tick();
        h.owner
            .preparation
            .results
            .lock()
            .unwrap()
            .as_ref()
            .map(|_| ())
    });
    let prepared = h.owner.preparation.results.lock().unwrap().take().unwrap();
    assert!(prepared.result.is_ok());
    h.owner.prepared(prepared);
    assert!(h.owner.queue_boundary_unresolved_candidate());
    assert!(h.owner.successor.is_none());
    h.owner.queue_tick();
    assert!(
        !h.owner
            .queues
            .job
            .as_ref()
            .is_some_and(|j| matches!(j.intent, Intent::Successor)),
        "a retained original prepared result cannot admit another source job: {}",
        h.owner.queue_boundary_wait_diagnostic()
    );
    until(|| {
        h.tick();
        h.owner
            .successor_projection
            .as_ref()
            .filter(|p| p.source.anchor.id() == TrackId::new(2).unwrap())
            .map(|_| ())
    });
    assert!(!h.owner.queue_boundary_unresolved_candidate());
    h.close();
}
fn assert_registered_same_source_repeat(
    h: &mut Harness,
    a: &crate::playback::device::DeviceSnapshot,
) {
    let fresh = h.state();
    assert!(fresh.generation > a.generation);
    assert_eq!(fresh.source_session, a.source_session);
    assert_eq!(fresh.state, DeviceState::Playing);
    assert_eq!(
        h.app.test_active_boundary_generation(),
        Some(fresh.generation)
    );
    let target = h.owner.queues.target.unwrap();
    assert_eq!(target.generation, fresh.generation);
    assert_eq!(
        h.owner.playback.as_ref().unwrap().target_status(target),
        TargetStatus::Ready {
            frame: 0,
            desired: DesiredState::Playing
        }
    );
    let retired = h.owner.view.queues.last_retirement.unwrap();
    assert_eq!(retired.retired_generation, a.generation);
    assert_eq!(
        retired.consumed_identity.unwrap().source_generation,
        a.source_session
    );
    assert!(
        retired.reusable
            && retired.io_completed
            && retired.output_owner_joined
            && retired.output_stop_acknowledged
    );
    assert!(h.owner.queue_boundary_cleanup_ticket().is_none());
    assert_eq!(
        h.owner.selected_source.as_ref().unwrap().0.anchor.id(),
        TrackId::new(1).unwrap()
    );
    // Retained old consumed history is not proof of this output's consumption.
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        let s = h.state();
        (s.generation == fresh.generation
            && s.clock_available
            && s.played_position_frames > 0
            && s.played_position_frames < a.duration_frames.unwrap()
            && h.owner.queues.current
                == Some(CollectionMember {
                    track: TrackId::new(1).unwrap(),
                    ordinal: 0,
                }))
        .then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    h.send(Command::Pause);
    h.settle();
    assert_eq!(h.owner.playback_intent, PlaybackIntent::Paused);
    until(|| {
        h.tick();
        h.state().worker_completed.then_some(())
    });
}
#[test]
fn boundary_runtime_pending_candidate_proof_retirement_preserves_off_next_obligation() {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Held candidate proof", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    h.owner.queue_boundary_test_hold_activation(true);
    until(|| {
        h.tick();
        h.owner
            .queue_boundary_test_candidate_registration()
            .then_some(())
    });
    let a = h.state();
    let (original_session, original_token) = h.owner.queue_boundary_test_candidate_token().unwrap();
    assert!(
        h.owner
            .library
            .playback_authority()
            .test_has_owned_boundary(&original_session, original_token)
    );
    // The original owner drained the real successful SQL receipt, retaining its
    // exact activation token and known prepared result. Only hardware progresses.
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        thread::sleep(Duration::from_millis(3));
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .snapshot()
            .worker_completed
            .then_some(())
    });
    assert!(h.owner.queue_boundary_test_candidate_registration());
    assert!(h.owner.successor_projection.is_none());
    let receipt = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .terminal_boundary_receipt()
        .unwrap_or_else(|| {
            panic!(
                "no safe terminal after held registration: {}",
                h.owner.queue_boundary_wait_diagnostic()
            )
        });
    assert_eq!(receipt.policy.mode(), 0);
    assert!(
        receipt.retirement.reusable
            && receipt.retirement.output_owner_joined
            && receipt.retirement.io_completed
            && receipt.retirement.output_stop_acknowledged
    );
    assert_eq!(receipt.retirement.consumed_frame, Some(48000));
    h.owner.queue_boundary_test_hold_activation(false);
    h.tick();
    assert!(
        !h.owner.playback.as_ref().unwrap().eq_lifecycle_pending(),
        "original whole-output processing ACK must precede fresh admission"
    );
    assert!(
        !h.owner
            .library
            .playback_authority()
            .test_has_owned_boundary(&original_session, original_token),
        "only the exact stale SQL token must be retired"
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    until(|| {
        h.tick();
        assert!(
            Instant::now() < deadline,
            "held candidate retirement: {}",
            h.owner.queue_boundary_wait_diagnostic()
        );
        let selected = h
            .owner
            .selected_source
            .as_ref()
            .filter(|s| s.0.anchor.id() == TrackId::new(2).unwrap())
            .is_some();
        let s = h.state();
        (selected
            && s.state == DeviceState::Playing
            && h.app.test_active_boundary_generation() == Some(s.generation))
        .then_some(())
    });
    assert!(h.state().generation > a.generation);
    assert_eq!(
        h.app.test_active_boundary_generation(),
        Some(h.state().generation)
    );
    assert_eq!(
        original_session.observed_terminal_policy(),
        Some(receipt.policy)
    );
    assert_eq!(
        original_session.gate.snapshot().state(),
        crate::playback::typed_transport::boundary::State::ClosedAtTerminal
    );
    h.close();
}
#[test]
fn boundary_runtime_rapid_modes_forced_terminal_retirement_repeat_one_keeps_source_identity() {
    use crate::playback::device::CandidateDiscardStatus as D;
    let (mut h, hold) = uncommitted_native();
    let a = h.state();
    let ticket = h.owner.queue_boundary_cleanup_ticket().unwrap();
    for mode in [
        settings::RepeatMode::Queue,
        settings::RepeatMode::Off,
        settings::RepeatMode::One,
    ] {
        h.preferences(mode, false);
    }
    until(|| {
        h.tick();
        matches!(
            h.owner
                .playback
                .as_ref()
                .unwrap()
                .successor_discard_status(ticket),
            D::Pending {
                native_io_retired: true,
                render_returned: false,
                ..
            }
        )
        .then_some(())
    });
    drop(hold);
    // Complete processing cleanup while holding the Queue's next preparation turn.
    // This drives the original output to its terminal receipt.
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.owner.refresh_playback_snapshot();
        h.owner.eq_tick();
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .snapshot()
            .worker_completed
            .then_some(())
    });
    let receipt = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .terminal_boundary_receipt()
        .unwrap_or_else(|| {
            panic!(
                "forced terminal receipt: {}",
                h.owner.queue_boundary_wait_diagnostic()
            )
        });
    assert_eq!(receipt.policy.mode(), 2);
    let deadline = Instant::now() + Duration::from_secs(15);
    until(|| {
        h.tick();
        assert!(
            Instant::now() < deadline,
            "forced repeat retirement: {}",
            h.owner.queue_boundary_wait_diagnostic()
        );
        let s = h.state();
        (s.generation > a.generation && s.state == DeviceState::Playing).then_some(())
    });
    assert_eq!(
        h.owner.selected_source.as_ref().unwrap().0.anchor.id(),
        TrackId::new(1).unwrap()
    );
    assert_registered_same_source_repeat(&mut h, &a);
    h.close();
}
fn tick_holding_prepared(h: &mut Harness) {
    h.owner.refresh_playback_snapshot();
    h.owner.queue_restart_tick();
    for _ in 0..4 {
        if let Some(r) = h.owner.library.try_result() {
            h.owner.result(r);
        }
    }
    // Leave the actual completed result in the original one-slot mailbox.
    h.owner.retries();
    h.owner.metadata_save_tick();
    h.owner.eq_tick();
    h.owner.queue_tick();
    h.owner.refresh_playback_snapshot();
}
fn uncommitted_native() -> (Harness, impl Drop) {
    let mut h = pair_frames(48017);
    until(|| {
        h.tick();
        h.owner
            .eq_candidate_cleanup_test_worker_idle()
            .then_some(())
    });
    let b = h.owner.successor_projection.as_ref().unwrap().session;
    let boundary = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    let hold = boundary.successor_commit_test_gate.arm();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        h.owner.eq_candidate_cleanup_test_contexts()[1].filter(|context| {
            context.0.source_generation == b
                && boundary
                    .successor_commit_test_gate
                    .reached
                    .load(Ordering::Acquire)
        })
    });
    h.simulation.credit.store(0, Ordering::Release);
    h.preferences(settings::RepeatMode::One, false);
    until(|| {
        h.tick();
        h.owner.queue_boundary_cleanup_ticket()
    });
    (h, hold)
}
#[test]
fn boundary_runtime_cleanup_explicit_pause_stop_seek_next_and_close_keep_original_control_authority()
 {
    for action in 0..5 {
        let (mut h, hold) = uncommitted_native();
        let a = h.state();
        let b = h.owner.successor_projection.as_ref().unwrap().session;
        if action == 4 {
            h.app.request_close();
            assert!(h.owner.shared.closing.load(Ordering::Acquire));
        } else {
            let command = match action {
                0 => Command::Pause,
                1 => Command::Stop,
                2 => Command::Seek {
                    seconds: 0.25,
                    track: TrackId::new(1).unwrap(),
                    generation: a.generation,
                    source_session: a.source_session,
                },
                _ => Command::Next,
            };
            h.send(command);
        }
        drop(hold);
        if action == 4 {
            h.close();
            continue;
        }
        h.settle();
        until(|| {
            h.tick();
            h.owner
                .queue_boundary_cleanup_ticket()
                .is_none()
                .then_some(())
        });
        let s = h.state();
        assert!(
            h.owner
                .successor_projection
                .as_ref()
                .is_none_or(|p| p.session != b)
        );
        match action {
            0 => assert_eq!(h.owner.playback_intent, PlaybackIntent::Paused),
            1 => {
                assert_eq!(h.owner.playback_intent, PlaybackIntent::Paused);
                assert_eq!(s.position_frames, 0);
            }
            2 => {
                until(|| {
                    h.tick();
                    let s = h.state();
                    (s.state == DeviceState::Playing && s.position_frames == 12000).then_some(())
                });
                let sought = h.state();
                assert!(sought.generation > a.generation);
                assert_eq!(sought.source_session, a.source_session);
            }
            _ => {
                assert!(s.generation > a.generation);
                assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
            }
        }
        h.close();
    }
}
#[test]
fn boundary_runtime_rapid_saved_modes_during_cleanup_resolve_only_latest_after_original_ack() {
    let (mut h, hold) = uncommitted_native();
    let a = h.state();
    let old_boundary = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    let ticket = h.owner.queue_boundary_cleanup_ticket().unwrap();
    for mode in [
        settings::RepeatMode::Queue,
        settings::RepeatMode::Off,
        settings::RepeatMode::One,
    ] {
        h.preferences(mode, false);
        assert_eq!(h.owner.queue_boundary_cleanup_ticket(), Some(ticket));
        assert_eq!(
            h.owner.successor_projection.as_ref().unwrap().session,
            ticket.source_session()
        );
        assert_eq!(h.state().source_session, a.source_session);
    }
    drop(hold);
    let deadline = Instant::now() + Duration::from_secs(15);
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        assert!(
            Instant::now() < deadline,
            "rapid mode wait: {}",
            h.owner.queue_boundary_wait_diagnostic()
        );
        let s = h.state();
        (s.source_session != a.source_session
            || (s.generation > a.generation
                && s.state == DeviceState::Playing
                && h.app.test_active_boundary_generation() == Some(s.generation)))
        .then_some(())
    });
    assert_eq!(
        h.owner.selected_source.as_ref().unwrap().0.anchor.id(),
        TrackId::new(1).unwrap()
    );
    assert!(h.owner.queue_boundary_cleanup_ticket().is_none());
    if h.state().generation > a.generation {
        assert_eq!(old_boundary.observed_terminal_policy().unwrap().mode(), 2);
        assert_registered_same_source_repeat(&mut h, &a);
    } else {
        assert_eq!(
            h.owner.queues.current,
            Some(CollectionMember {
                track: TrackId::new(1).unwrap(),
                ordinal: 0
            })
        );
    }
    h.close();
}
#[test]
fn boundary_runtime_late_original_prepared_result_uses_actual_terminal_retirement_and_frozen_queue_fallback()
 {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    h.preferences(settings::RepeatMode::Queue, false);
    let id = h.create("Late original result", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    let a = h.state();
    until(|| {
        tick_holding_prepared(&mut h);
        h.owner
            .preparation
            .results
            .lock()
            .unwrap()
            .as_ref()
            .map(|_| ())
    });
    assert!(h.owner.successor_projection.is_none());
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        tick_holding_prepared(&mut h);
        (h.state().played_position_frames == 48000).then_some(())
    });
    until(|| {
        tick_holding_prepared(&mut h);
        h.state().worker_completed.then_some(())
    });
    let receipt = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .terminal_boundary_receipt()
        .unwrap();
    assert_eq!(receipt.policy.mode(), 1);
    assert!(
        receipt.interruption.is_none()
            || receipt.interruption
                == Some(crate::playback::typed_transport::Error::HandoffNotReady)
    );
    assert!(
        h.owner
            .preparation
            .results
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .result
            .is_ok()
    );
    until(|| {
        h.tick();
        let s = h.state();
        (s.generation > a.generation && s.state == DeviceState::Playing).then_some(())
    });
    assert_eq!(
        h.owner.selected_source.as_ref().unwrap().0.anchor.id(),
        TrackId::new(2).unwrap()
    );
    h.close();
}
fn pair() -> Harness {
    pair_frames(48000)
}
fn pair_frames(frames: u32) -> Harness {
    let mut h = Harness::with_passthrough_frames(frames);
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Boundary pair", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.tick();
        h.owner.successor_projection.as_ref().map(|p| p.session)
    });
    h
}
#[test]
fn boundary_runtime_none_choice_cancels_unopened_wrap_and_finishes_original_last_track() {
    let mut h = Harness::with_passthrough();
    h.owner.enable_queue_boundary_runtime();
    h.preferences(settings::RepeatMode::Queue, false);
    let id = h.create("No successor choice", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(id));
    h.queue(QueueCommand::PlayMember {
        stamp: h.stamp(id),
        member: CollectionMember {
            track: TrackId::new(2).unwrap(),
            ordinal: 1,
        },
    });
    until(|| {
        h.tick();
        h.owner.successor_projection.as_ref().map(|_| ())
    });
    let a = h.state();
    let b = h.owner.successor_projection.as_ref().unwrap().session;
    assert!(h.owner.eq_candidate_cleanup_test_contexts()[1].is_none());
    h.preferences(settings::RepeatMode::Off, false);
    until(|| {
        h.tick();
        (h.owner.successor_projection.is_none()
            && h.owner.queue_boundary_cleanup_ticket().is_none()
            && h.owner
                .playback
                .as_ref()
                .unwrap()
                .successor_receipt()
                .is_some_and(|r| r.source_session.is_none()))
        .then_some(())
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        assert!(
            Instant::now() < deadline,
            "None choice retirement: {}",
            h.owner.queue_boundary_wait_diagnostic()
        );
        let s = h.state();
        (s.state == DeviceState::Ended
            && s.worker_completed
            && s.output_stop_acknowledged
            && h.owner
                .playback
                .as_ref()
                .unwrap()
                .terminal_boundary_receipt()
                .is_some())
        .then_some(())
    });
    assert_eq!(h.state().generation, a.generation);
    assert_eq!(h.state().source_session, a.source_session);
    assert_ne!(h.state().source_session, b);
    assert_eq!(h.state().submitted_content_frames, 48000);
    assert!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .handoff_interruption()
            .is_none()
    );
    assert_eq!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .terminal_boundary_receipt()
            .unwrap()
            .policy
            .mode(),
        0
    );
    h.close();
}
#[test]
fn boundary_runtime_existing_unqualified_processing_drain_resolves_next_only_after_real_retirement()
{
    let mut h = Harness::with_default_processing(true);
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Existing processing drain", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    let a = h.state();
    let deadline = Instant::now() + Duration::from_secs(15);
    until(|| {
        h.tick();
        assert!(
            Instant::now() < deadline,
            "processing drain wait: {}",
            h.owner.queue_boundary_wait_diagnostic()
        );
        h.owner
            .selected_source
            .as_ref()
            .filter(|s| s.0.anchor.id() == TrackId::new(2).unwrap())
            .map(|_| ())
    });
    let b = h.state();
    assert!(
        b.generation > a.generation,
        "the existing unqualified source-dependent processing still requires a separate output"
    );
    let retired = h.owner.view.queues.last_retirement.unwrap();
    assert!(
        retired.io_completed
            && retired.output_owner_joined
            && retired.output_stop_acknowledged
            && retired.reusable
    );
    assert_eq!(retired.retired_generation, a.generation);
    h.close();
}
#[test]
fn boundary_runtime_affected_current_source_removal_retires_a_without_consuming_old_b() {
    let mut h = pair();
    let a = h.state();
    let b = h.owner.successor_projection.as_ref().unwrap().session;
    let result = source_disposition::request(&mut h, 1);
    h.owner.source_result(result);
    until(|| {
        h.tick();
        (h.state().worker_completed && h.owner.playback_intent == PlaybackIntent::Paused)
            .then_some(())
    });
    assert_eq!(h.state().source_session, a.source_session);
    assert_ne!(h.state().source_session, b);
    assert_eq!(h.state().played_position_frames, 0);
    assert!(h.owner.view.queues.target.is_none());
    assert!(h.owner.successor_projection.is_none());
    h.close();
}
#[test]
fn boundary_runtime_active_b_job_blocks_whole_retirement_ack_then_uses_frozen_terminal_policy() {
    use crate::playback::device::CandidateDiscardStatus as D;
    let mut h = pair();
    until(|| {
        h.tick();
        h.owner
            .eq_candidate_cleanup_test_worker_idle()
            .then_some(())
    });
    let a = h.state();
    let b = h.owner.successor_projection.as_ref().unwrap().session;
    let boundary = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    let render_hold = boundary.successor_commit_test_gate.arm();
    let gate = h.owner.eq_composition_compiler_gate();
    let compiler_hold = gate.arm();
    until(|| {
        if !gate.reached.load(Ordering::Acquire) {
            h.simulation.credit.store(128, Ordering::Release);
        }
        h.tick();
        gate.reached.load(Ordering::Acquire).then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    let active = h.owner.eq_candidate_cleanup_test_active().unwrap();
    assert_eq!(active.source_generation, b);
    // The compiler may start before the renderer finishes submitting A.
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.state().submitted_content_frames == 48000).then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    h.preferences(settings::RepeatMode::One, false);
    let ticket = until(|| {
        h.tick();
        h.owner.queue_boundary_cleanup_ticket()
    });
    drop(render_hold);
    until(|| {
        h.tick();
        h.state().worker_completed.then_some(())
    });
    assert!(
        matches!(h.owner.playback.as_ref().unwrap().successor_discard_status(ticket),D::TaskRetired(r) if r.reusable && r.output_owner_joined && r.io_completed)
    );
    assert_eq!(h.owner.eq_candidate_cleanup_test_active(), Some(active));
    assert_eq!(h.owner.successor_projection.as_ref().unwrap().session, b);
    assert_eq!(h.owner.queue_boundary_cleanup_ticket(), Some(ticket));
    let frozen = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .terminal_boundary_receipt()
        .unwrap();
    assert_eq!(frozen.policy.mode(), 2);
    h.preferences(settings::RepeatMode::Off, false);
    assert_eq!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .terminal_boundary_receipt()
            .unwrap()
            .policy,
        frozen.policy
    );
    assert_eq!(
        h.state().generation,
        a.generation,
        "a held original B worker cannot be treated as joined"
    );
    drop(compiler_hold);
    until(|| {
        h.tick();
        let s = h.state();
        (s.generation > a.generation && s.state == DeviceState::Playing).then_some(())
    });
    assert_eq!(
        h.owner.selected_source.as_ref().unwrap().0.anchor.id(),
        TrackId::new(1).unwrap(),
        "already frozen One resolves A, not the discarded B or later Off"
    );
    assert!(
        h.owner
            .eq_candidate_cleanup_test_contexts()
            .iter()
            .flatten()
            .all(|c| c.0 != active)
    );
    assert!(
        h.owner
            .successor_projection
            .as_ref()
            .is_none_or(|p| p.session != b)
    );
    h.close();
}
#[test]
fn boundary_runtime_valid_unrelated_and_overlapping_source_removal_preserve_original_a_and_b() {
    for overlap in [false, true] {
        let mut h = source_disposition::live_pair_mode(overlap, false, true);
        let a = h.state();
        let epoch = h.owner.epoch;
        let b = h.owner.successor_projection.as_ref().unwrap().session;
        let ticket = h
            .owner
            .playback
            .as_ref()
            .unwrap()
            .successor_receipt()
            .unwrap()
            .ticket;
        let result = source_disposition::request(&mut h, if overlap { 1 } else { 3 });
        h.owner.source_result(result);
        h.settle();
        if overlap {
            until(|| {
                h.tick();
                (h.owner.queue_boundary_test_rebind_source() == Some(b)).then_some(())
            });
        }
        assert_eq!(h.owner.epoch, epoch);
        assert_eq!(h.state().generation, a.generation);
        assert_eq!(h.state().source_session, a.source_session);
        assert_eq!(h.owner.successor_projection.as_ref().unwrap().session, b);
        assert_eq!(
            h.owner
                .playback
                .as_ref()
                .unwrap()
                .successor_receipt()
                .unwrap()
                .ticket,
            ticket
        );
        until(|| {
            h.simulation.credit.store(128, Ordering::Release);
            h.tick();
            (h.state().source_session == b).then_some(())
        });
        assert_eq!(h.state().generation, a.generation);
        assert!(
            h.owner
                .playback
                .as_ref()
                .unwrap()
                .handoff_interruption()
                .is_none()
        );
        h.close();
    }
}
#[test]
fn boundary_runtime_last_track_off_to_queue_revokes_logical_exhaustion_and_wraps_gaplessly() {
    let mut h = Harness::with_passthrough();
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Last boundary", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(id));
    h.queue(QueueCommand::PlayMember {
        stamp: h.stamp(id),
        member: CollectionMember {
            track: TrackId::new(2).unwrap(),
            ordinal: 1,
        },
    });
    until(|| {
        h.tick();
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_receipt()
            .filter(|r| r.source_session.is_none())
    });
    let a = h.state();
    let boundary = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    assert!(
        !boundary.physical_finished(),
        "logical Finish must still be revocable"
    );
    h.preferences(settings::RepeatMode::Queue, false);
    until(|| {
        h.tick();
        h.owner
            .successor_projection
            .as_ref()
            .filter(|p| p.source.anchor.id() == TrackId::new(1).unwrap())
            .map(|_| ())
    });
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.owner
            .queues
            .current
            .is_some_and(|m| m.track == TrackId::new(1).unwrap()))
        .then_some(())
    });
    assert_eq!(h.state().generation, a.generation);
    assert_eq!(h.state().starvation_frames, 0);
    assert!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .handoff_interruption()
            .is_none()
    );
    h.close();
}
#[test]
fn boundary_runtime_changed_pre_ready_b_releases_only_original_input_and_resolves_latest_choice() {
    let mut h = pair();
    let a = h.state();
    let b = h.owner.successor_projection.as_ref().unwrap().session;
    assert!(h.owner.eq_candidate_cleanup_test_contexts()[1].is_none());
    h.preferences(settings::RepeatMode::One, false);
    let by = Instant::now() + Duration::from_secs(3);
    until(|| {
        h.tick();
        let snapshot = h.state();
        assert!(
            !matches!(snapshot.state, DeviceState::Error | DeviceState::Ended),
            "pre-Ready input cancellation must preserve A: {snapshot:?}"
        );
        assert!(
            Instant::now() < by,
            "original pending input not discharged: ticket={:?}",
            h.owner.queue_boundary_cleanup_ticket()
        );
        h.owner
            .successor_projection
            .as_ref()
            .filter(|p| p.session != b && p.source.anchor.id() == TrackId::new(1).unwrap())
            .map(|_| ())
    });
    assert_eq!(h.state().generation, a.generation);
    assert_eq!(h.state().source_session, a.source_session);
    assert!(h.owner.eq_candidate_cleanup_test_contexts()[1].is_none());
    h.close();
}
#[test]
fn boundary_runtime_changed_b_retires_original_context_and_preserves_unconsumed_a() {
    use crate::playback::device::CandidateDiscardStatus as D;
    let mut h = pair_frames(48017);
    until(|| {
        h.tick();
        h.owner
            .eq_candidate_cleanup_test_worker_idle()
            .then_some(())
    });
    let a = h.state();
    assert_eq!(a.duration_frames, Some(48017));
    let b = h.owner.successor_projection.as_ref().unwrap().session;
    let original_a = h.owner.eq_candidate_cleanup_test_contexts()[0].unwrap();
    let boundary = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    let render_hold = boundary.successor_commit_test_gate.arm();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        h.owner.eq_candidate_cleanup_test_contexts()[1].filter(|context| {
            context.0.source_generation == b
                && boundary
                    .successor_commit_test_gate
                    .reached
                    .load(Ordering::Acquire)
        })
    });
    h.simulation.credit.store(0, Ordering::Release);
    let retained_b = h.owner.eq_candidate_cleanup_test_contexts()[1].unwrap();
    assert_eq!(retained_b.0.source_generation, b);
    assert!(h.state().submitted_content_frames <= 48017);
    h.preferences(settings::RepeatMode::One, false);
    let ticket = until(|| {
        h.tick();
        h.owner.queue_boundary_cleanup_ticket()
    });
    assert_eq!(ticket.source_session(), b);
    until(|| {
        h.tick();
        matches!(
            h.owner
                .playback
                .as_ref()
                .unwrap()
                .successor_discard_status(ticket),
            D::Pending {
                native_io_retired: true,
                render_returned: false,
                ..
            }
        )
        .then_some(())
    });
    assert_eq!(
        h.owner.eq_candidate_cleanup_test_contexts()[0],
        Some(original_a)
    );
    assert_eq!(
        h.owner.eq_candidate_cleanup_test_contexts()[1],
        Some(retained_b)
    );
    assert!(
        !retained_b.1,
        "cancellation cannot forge actual provider retirement"
    );
    assert_ne!(
        h.owner.eq_candidate_cleanup_test_pending(),
        Some(retained_b.0)
    );
    assert_eq!(h.owner.successor_projection.as_ref().unwrap().session, b);
    assert_eq!(h.state().source_session, a.source_session);
    assert!(
        !h.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_discard_acknowledged(ticket)
    );
    drop(render_hold);
    until(|| {
        h.tick();
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_discard_acknowledged(ticket)
            .then_some(())
    });
    assert!(
        h.owner
            .eq_candidate_cleanup_test_contexts()
            .iter()
            .flatten()
            .all(|c| c.0 != retained_b.0)
    );
    assert_eq!(
        h.owner.eq_candidate_cleanup_test_contexts()[0],
        Some(original_a)
    );
    assert!(
        h.owner
            .successor_projection
            .as_ref()
            .is_none_or(|p| p.session != b)
    );
    assert_eq!(h.state().source_session, a.source_session);
    assert!(h.state().played_position_frames < 48017);
    h.close();
}
#[test]
fn boundary_runtime_saved_same_b_rebind_keeps_original_input_ticket_and_consumed_queue_member() {
    let mut h = pair();
    let original = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .successor_receipt()
        .unwrap();
    let a = h.state();
    assert_ne!(original.source_session, Some(a.source_session));
    h.preferences(settings::RepeatMode::Queue, false);
    until(|| {
        h.tick();
        (h.owner.queue_boundary_test_rebind_source() == original.source_session).then_some(())
    });
    let rebound = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .successor_receipt()
        .unwrap();
    assert_eq!(rebound.source_session, original.source_session);
    assert_eq!(rebound.ticket, original.ticket);
    assert_eq!(rebound.notification_error, None);
    assert_eq!(h.state().generation, a.generation);
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.owner
            .queues
            .current
            .is_some_and(|m| m.track == TrackId::new(2).unwrap()))
        .then_some(())
    });
    assert_eq!(
        h.state().generation,
        a.generation,
        "ordinary prepared B stays on the original output"
    );
    assert_eq!(h.state().starvation_frames, 0);
    assert!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .handoff_interruption()
            .is_none()
    );
    h.close();
}
fn pending_initial() -> Harness {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    h.send(Command::Queue(QueueCommand::PlayRow(
        TrackId::new(1).unwrap(),
    )));
    until(|| {
        h.tick();
        (h.owner.queues.phase == Phase::BoundaryRegister).then_some(())
    });
    h
}
#[test]
fn boundary_runtime_pause_before_original_sql_completion_never_starts_old_task() {
    let mut h = pending_initial();
    let session = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    assert!(!session.enabled());
    assert_eq!(h.state().submitted_content_frames, 0);
    h.send(Command::Pause);
    h.settle();
    assert!(
        !session.enabled(),
        "a newer explicit action refuses the original retained capture"
    );
    assert_eq!(h.state().submitted_content_frames, 0);
    assert_ne!(h.owner.playback_intent, PlaybackIntent::Playing);
    let sim = h.simulation.clone();
    h.close();
    assert!(sim.first_samples().is_empty());
}
#[test]
fn boundary_runtime_close_with_original_registration_receiver_retains_real_join_and_zero_writes() {
    let h = pending_initial();
    let session = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    assert!(!session.enabled());
    let sim = h.simulation.clone();
    h.close();
    assert!(!session.enabled());
    assert!(sim.first_samples().is_empty());
}
#[test]
fn boundary_runtime_initial_queue_uses_original_sql_and_frontend_before_start_then_closes() {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    h.row(1);
    let snapshot = h.state();
    assert_eq!(snapshot.state, DeviceState::Playing);
    let session = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .boundary_handle()
        .unwrap();
    assert!(session.enabled());
    let policy = h.owner.queue_repeat_policy().unwrap();
    assert!(std::ptr::eq(session.policy().unwrap(), policy.as_ref()));
    assert_eq!(session.policy().unwrap().load().mode(), 0);
    assert!(h.owner.shared.active_boundary.lock().unwrap().is_some());
    assert!(h.owner.view.queues.restored);
    assert_eq!(
        h.owner.selected_source.as_ref().unwrap().0.anchor.id(),
        TrackId::new(1).unwrap()
    );
    h.close();
}
