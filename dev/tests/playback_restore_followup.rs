//! Deterministic startup controls using actual saved cursors and held preparation.
use super::*;

fn saved_position(autoplay: bool, journal: bool) -> Sandbox {
    let mut h = Harness::new();
    let id = h.create("Startup saved position", Some(1));
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    h.send(Command::Pause);
    until(|| {
        h.tick();
        h.state().worker_completed.then_some(())
    });
    let p = h.state();
    h.send(Command::Seek {
        seconds: 0.5,
        track: TrackId::new(1).unwrap(),
        generation: p.generation,
        source_session: p.source_session,
    });
    h.settle();
    until(|| {
        h.tick();
        let p = h.state();
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .settled_checkpoint_origin(&p)
            .filter(|origin| origin.frame == 24000)
            .map(|_| ())
    });
    h.preferences(settings::RepeatMode::Off, autoplay);
    if !journal {
        return h.preserve();
    }
    let stamp = h.stamp(id);
    let intent = h.begin(PreparedDestination::Append(stamp));
    let ticket = intent.ticket();
    let prepared = h.prepared_action_to(3, w::actions::Destination::Append(stamp));
    h.complete(intent, prepared);
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .filter(|(_, phase)| *phase == Phase::Commit)
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert!(matches!(
        reply.result().unwrap(),
        S::Action(w::actions::Response::Published(_))
    ));
    drop(reply);
    h.owner.queues.halted = true;
    h.preserve_lost_reply_failure(ticket, prepared.token)
}

fn startup(autoplay: bool, journal: bool) -> Harness {
    let mut h = before_restore(saved_position(autoplay, journal));
    h.owner.enable_queue_boundary_runtime();
    h
}

// Drive the real owners while withholding only delivery from the one completed
// Preparation mailbox. No fake source/receipt or production scheduling hook.
fn hold_prepared(h: &mut Harness) -> Prepared {
    until(|| {
        h.owner.refresh_playback_snapshot();
        for _ in 0..4 {
            if let Some(r) = h.owner.library.try_result() {
                h.owner.result(r);
            }
        }
        h.owner.retries();
        h.owner.metadata_save_tick();
        h.owner.eq_tick();
        h.owner.queue_tick();
        h.owner.preparation.results.lock().unwrap().take()
    })
}

fn progress_after_control(h: &mut Harness, prepared: Prepared) -> bool {
    assert!(prepared.epoch < h.owner.epoch);
    h.owner.prepared(prepared); // Actual stale completion must not be admitted.
    for _ in 0..8 {
        h.owner.queue_advance();
    }
    h.owner
        .queues
        .job
        .as_ref()
        .is_some_and(|j| j.action == h.owner.action)
        && h.owner
            .source
            .as_ref()
            .is_some_and(|source| source.epoch == h.owner.epoch)
}

fn canceled_preparation(pause: bool) {
    for journal in [false, true] {
        let mut h = startup(true, journal);
        let prepared = hold_prepared(&mut h);
        assert_eq!(h.owner.queues.phase, Phase::Admit);
        assert!(prepared.result.is_ok());
        h.send(if pause { Command::Pause } else { Command::Stop });
        let progressed = progress_after_control(&mut h, prepared);
        if !progressed {
            let detail = format!(
                "phase={:?} source={} prepared={} waiting={:?}",
                h.owner.queues.phase,
                h.owner.source.is_some(),
                h.owner.queues.prepared.is_some(),
                h.owner.queues.waiting
            );
            // Failed baseline cleanup only: capture the stranded state before
            // allowing original-owner shutdown. This is not a restore witness.
            h.owner.queues.phase = Phase::Done;
            h.close();
            panic!("Canceled launch did not request current preparation: {detail}");
        }
        h.settle();
        let p = h.state();
        let starts = h.simulation.output_audit().2;
        let restored = h.owner.view.queues.restored;
        h.close();
        assert_eq!(
            p.state,
            if pause {
                DeviceState::Paused
            } else {
                DeviceState::Stopped
            }
        );
        assert_eq!(p.position_frames, if pause { 24000 } else { 0 });
        assert!(restored);
        assert_eq!(starts, 0);
    }
}

#[test]
fn restore_followup_pause_after_preparation_keeps_saved_origin_and_completes() {
    canceled_preparation(true);
}

#[test]
fn restore_followup_stop_after_preparation_resets_origin_and_completes() {
    canceled_preparation(false);
}

#[test]
fn restore_followup_stop_before_restore_resets_nonzero_cursor_durably() {
    for journal in [false, true] {
        for autoplay in [false, true] {
            let mut h = startup(autoplay, journal);
            h.send(Command::Stop);
            h.settle();
            let p = h.state();
            let root = h.preserve();
            let mut reopened = before_restore(root);
            reopened.send(Command::Pause);
            reopened.settle();
            let saved = reopened.state().position_frames;
            reopened.close();
            assert_eq!(p.state, DeviceState::Stopped);
            assert_eq!(
                p.position_frames, 0,
                "journal={journal} autoplay={autoplay}"
            );
            assert_eq!(saved, 0, "Stop was not durable");
        }
    }
}

#[test]
fn restore_followup_silent_default_and_pause_preserve_nonzero_cursor() {
    for pause in [false, true] {
        let mut h = startup(false, false);
        if pause {
            h.send(Command::Pause);
        }
        h.settle();
        assert_eq!(
            h.state().state,
            if pause {
                DeviceState::Paused
            } else {
                DeviceState::Stopped
            }
        );
        assert_eq!(h.state().position_frames, 24000);
        assert_eq!(h.simulation.output_audit().2, 0);
        h.send(Command::Play);
        h.settle();
        assert_eq!(h.state().state, DeviceState::Playing);
        assert_eq!(h.state().position_frames, 24000);
        h.close();
    }
}

#[test]
fn restore_followup_stop_then_play_during_preparation_uses_zero() {
    let mut h = startup(true, false);
    let prepared = hold_prepared(&mut h);
    h.send(Command::Stop);
    h.send(Command::Play);
    if !progress_after_control(&mut h, prepared) {
        h.owner.queues.phase = Phase::Done;
        h.close();
        panic!("New Play was fenced behind canceled launch preparation");
    }
    h.settle();
    let p = h.state();
    let audit = h.simulation.output_audit();
    let retirement = h.owner.view.queues.last_retirement;
    h.close();
    assert_eq!(p.state, DeviceState::Playing);
    assert_eq!(p.position_frames, 0);
    assert_eq!(
        audit.2, 1,
        "one Play must issue exactly one output Start: {audit:?}"
    );
    assert_eq!(
        audit.1, 1,
        "one Play must acquire exactly one output: {audit:?}"
    );
    assert_eq!(
        audit.5, 0,
        "the playing output must not retire before Close: {audit:?}"
    );
    assert!(
        retirement.is_none(),
        "a consumed launch Play was retired by a second Resume"
    );
}

#[test]
fn restore_followup_later_seek_on_admitted_launch_keeps_its_position() {
    let mut h = startup(true, false);
    until(|| {
        h.tick();
        (h.owner.queues.phase == Phase::Target).then_some(())
    });
    let p = until(|| {
        let p = h.state();
        (p.seek_available && matches!(p.state, DeviceState::Opening | DeviceState::Playing))
            .then_some(p)
    });
    h.send(Command::Seek {
        seconds: 0.25,
        track: TrackId::new(1).unwrap(),
        generation: p.generation,
        source_session: p.source_session,
    });
    until(|| {
        h.tick();
        let p = h.state();
        (h.owner.pending_seek.is_none()
            && p.position_frames == 12000
            && p.state == DeviceState::Playing
            && h.owner.queues.phase == Phase::Idle)
            .then_some(())
    });
    h.send(Command::Pause);
    h.settle();
    h.close();
}

#[test]
fn restore_followup_stop_then_pause_before_restore_keeps_zero() {
    let mut h = startup(false, false);
    h.send(Command::Stop);
    h.send(Command::Pause);
    h.settle();
    let p = h.state();
    h.close();
    assert_eq!(p.state, DeviceState::Paused);
    assert_eq!(p.position_frames, 0);
}

#[test]
fn restore_fifo_select_before_play_keeps_destination_and_original_acknowledgment() {
    for plays in [1, 3] {
        let mut h = startup(true, false);
        // Add a real independent destination before the first restoration tick.
        let stamp = h.sql(
            R::CreateQueue(CollectionName::new("Startup FIFO B").unwrap()),
            |r| match r {
                S::Stamp(stamp) => *stamp,
                _ => panic!("Queue stamp expected"),
            },
        );
        h.sql(
            R::AppendOne {
                stamp,
                track: TrackId::new(2).unwrap(),
            },
            |_| (),
        );
        let CollectionId::Queue(destination) = stamp.id else {
            panic!()
        };
        let prepared = hold_prepared(&mut h);
        h.send(Command::Stop);
        let ticket = h
            .app
            .try_queue_command(QueueCommand::Select(destination))
            .unwrap();
        h.drain_commands();
        for _ in 0..plays {
            h.send(Command::Play);
        }
        assert!(progress_after_control(&mut h, prepared));
        h.settle();
        let p = h.state();
        let selected = h.owner.view.queues.selected;
        let target = h.owner.view.queues.target;
        let acknowledgment = h.owner.view.queues.acknowledgment;
        let audit = h.simulation.output_audit();
        let retired_started = h.simulation.retired_started_outputs();
        println!(
            "RESTORE_FIFO plays={plays} selected={selected:?} target={target:?} state={:?} audit={audit:?} retired_started={retired_started} acknowledgment={acknowledgment:?}",
            p.state
        );
        h.close();
        assert_eq!(selected, Some(destination));
        assert_eq!(target, Some(TrackId::new(2).unwrap()));
        assert_eq!(p.state, DeviceState::Playing);
        assert_eq!(p.position_frames, 0);
        assert_eq!(
            audit.2, 1,
            "Play overtook Select or an older Resume started: {audit:?}"
        );
        // Launch and Select each validate a silent target before the FIFO Play.
        // Those two outputs retire without Start; the playing B owner survives.
        assert_eq!(audit.1, 3);
        assert_eq!(
            audit.5, 2,
            "unexpected validation/output retirement: {audit:?}"
        );
        assert_eq!(retired_started, 0, "a started output retired before Close");
        let acknowledgment = acknowledgment.expect("the actual Select ticket needs its outcome");
        assert_eq!(acknowledgment.ticket, ticket);
        // Existing committed-Select semantics: later transport supersedes its
        // restore continuation, while its actual committed destination survives.
        assert_eq!(acknowledgment.outcome, QueueOutcome::Superseded);
    }
}

#[test]
fn restore_fifo_repeated_play_drops_older_resume_before_it_can_retire_output() {
    for plays in [2, 4] {
        let mut h = startup(true, false);
        let prepared = hold_prepared(&mut h);
        h.send(Command::Stop);
        for _ in 0..plays {
            h.send(Command::Play);
        }
        assert!(progress_after_control(&mut h, prepared));
        h.settle();
        let p = h.state();
        let target = h.owner.view.queues.target;
        let audit = h.simulation.output_audit();
        let retirement = h.owner.view.queues.last_retirement;
        println!(
            "RESTORE_FIFO repeated={plays} target={target:?} state={:?} audit={audit:?} retirement={retirement:?}",
            p.state
        );
        h.close();
        assert_eq!(target, Some(TrackId::new(1).unwrap()));
        assert_eq!(p.state, DeviceState::Playing);
        assert_eq!(p.position_frames, 0);
        assert_eq!(audit.2, 1);
        assert_eq!(audit.1, 1);
        assert_eq!(audit.5, 0);
        assert!(
            retirement.is_none(),
            "an obsolete Resume retired the adopted Play"
        );
    }
}

#[test]
fn restore_autoplay_select_then_play_without_stop_starts_only_destination() {
    for plays in [1, 3] {
        let mut h = startup(true, false);
        let stamp = h.sql(
            R::CreateQueue(CollectionName::new("Autoplay FIFO B").unwrap()),
            |r| match r {
                S::Stamp(stamp) => *stamp,
                _ => panic!("Queue stamp expected"),
            },
        );
        h.sql(
            R::AppendOne {
                stamp,
                track: TrackId::new(2).unwrap(),
            },
            |_| (),
        );
        let CollectionId::Queue(destination) = stamp.id else {
            panic!()
        };
        let prepared = hold_prepared(&mut h);
        let departing = h.owner.queues.active.unwrap();
        let epoch = h.owner.epoch;
        let ticket = h
            .app
            .try_queue_command(QueueCommand::Select(destination))
            .unwrap();
        h.drain_commands();
        for _ in 0..plays {
            h.send(Command::Play);
        }
        // No Stop/Pause or epoch retirement precedes these intents. Deliver the
        // real held result; the current FIFO gate must still suppress autoplay.
        assert_eq!(epoch, h.owner.epoch);
        assert_eq!(prepared.epoch, epoch);
        h.owner.prepared(prepared);
        h.settle();
        let p = h.state();
        let selected = h.owner.view.queues.selected;
        let target = h.owner.view.queues.target;
        let acknowledgment = h.owner.view.queues.acknowledgment;
        let audit = h.simulation.output_audit();
        let retired_started = h.simulation.retired_started_outputs();
        let saved = h.sql(R::Cursor(departing), |r| match r {
            S::Cursor(Some(cursor)) => cursor.consumed_frames,
            _ => panic!("the departing saved cursor must survive"),
        });
        println!(
            "RESTORE_AUTOPLAY plays={plays} selected={selected:?} target={target:?} state={:?} audit={audit:?} retired_started={retired_started} saved_departing={saved} acknowledgment={acknowledgment:?}",
            p.state
        );
        h.close();
        assert_eq!(selected, Some(destination));
        assert_eq!(target, Some(TrackId::new(2).unwrap()));
        assert_eq!(p.state, DeviceState::Playing);
        assert_eq!(p.position_frames, 0);
        assert_eq!(
            audit.2, 1,
            "saved autoplay overtook the FIFO Play: {audit:?}"
        );
        assert_eq!(
            audit.1, 3,
            "two silent validations precede the single Playing target"
        );
        assert_eq!(audit.5, 2);
        assert_eq!(retired_started, 0, "an output started before its FIFO Play");
        assert_eq!(
            saved, 24000,
            "absence of Stop must preserve A's saved origin"
        );
        let acknowledgment = acknowledgment.expect("Select needs its original outcome");
        assert_eq!(acknowledgment.ticket, ticket);
        assert_eq!(acknowledgment.outcome, QueueOutcome::Superseded);
    }
}
