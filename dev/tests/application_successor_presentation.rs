// GPL-3.0-only. Real automatic drain/readmission, generated sources/fake output.
use super::*;

fn observe(h: &mut Harness) -> ApplicationSnapshot {
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.publish();
    h.app.snapshot().unwrap()
}
fn drain_pair() -> Harness {
    let mut h = Harness::with_default_processing(true);
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Owned successor presentation", Some(1));
    h.queue(QueueCommand::Append { stamp: h.stamp(id), track: TrackId::new(2).unwrap() });
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h
}

#[test]
fn successor_presentation_original_drain_keeps_display_and_navigation_through_opening() {
    let mut h = drain_pair();
    let mut last = None;
    let mut blank = Vec::new();
    let mut disabled = Vec::new();
    let mut phases = Vec::new();
    let mut previous = None;
    let mut opening = 0;
    until(|| {
        h.tick();
        let s = observe(&mut h);
        if s.queues.current.is_some() { last = s.queues.current; }
        let automatic = h.owner.queues.job.as_ref().is_some_and(|job|
            matches!(job.intent, Intent::Automatic(_) | Intent::TerminalFallback { .. }));
        if automatic && last.is_some() {
            let state = (h.owner.queues.phase, s.playback.as_ref().unwrap().state,
                s.queues.current, s.queues.display_current(), s.queues.checkpoint_allows_play);
            if previous != Some(state) { phases.push(format!("{state:?}")); previous = Some(state); }
            if s.queues.display_current() != last { blank.push(format!("{state:?}")); }
            if s.queues.busy && !s.queues.checkpoint_allows_play { disabled.push(format!("{state:?}")); }
            if s.playing == Some(TrackId::new(2).unwrap()) && s.queues.current.is_none() { opening += 1; }
        }
        (s.queues.current.is_some_and(|m| m.track == TrackId::new(2).unwrap())).then_some(())
    });
    let retirement = h.owner.view.queues.last_retirement.unwrap();
    eprintln!("SUCCESSOR_PRESENTATION opening={opening} blank={blank:?} disabled={disabled:?} phases={phases:?} retirement={retirement:?}");
    h.close();
    assert!(opening > 0, "Must exercise actual unconsumed B opening");
    assert!(blank.is_empty(), "Owned handoff lost consumed display: {blank:?}");
    assert!(disabled.is_empty(), "Owned handoff dimmed navigation: {disabled:?}");
    assert!(retirement.reusable && retirement.io_completed && retirement.output_owner_joined && retirement.output_stop_acknowledged);
}

#[test]
fn successor_presentation_opening_keeps_guards_and_actual_pause_stop_cancellation() {
    for stop in [false, true] {
        let mut h = drain_pair();
        until(|| { h.tick(); h.owner.queues.current.map(|_| ()) });
        let old = h.owner.queues.current.unwrap();
        // Keep B behind the original activation gate before its opening can
        // advance to consumed audio during a delayed test observation.
        h.owner.queue_boundary_test_hold_initial_activation(true);
        let deadline = Instant::now() + Duration::from_secs(15);
        until(|| {
            h.tick();
            assert!(Instant::now() < deadline,
                "Successor opening stalled for stop={stop}: playing={:?}, current={:?}, playback={:?}, boundary={}",
                h.owner.view.playing, h.owner.queues.current,
                h.owner.view.playback, h.owner.queue_boundary_wait_diagnostic());
            (h.owner.view.playing == Some(TrackId::new(2).unwrap())
                && h.owner.queues.current.is_none()).then_some(())
        });
        let s = observe(&mut h);
        assert_eq!(s.queues.display_current(), Some(old));
        assert!(s.queues.checkpoint_allows_play);
        assert!(s.queues.current.is_none(), "Retained presentation cannot make B consumed");
        // Classification only: these copied-field injections neither publish
        // a source failure nor alter the real SQL/catalog/decoder authority.
        let rows = h.owner.view.queues.rows.clone();
        let active = h.owner.queues.active;
        Arc::make_mut(&mut h.owner.view.queues.rows).iter_mut().find(|r| Some(r.stamp) == active)
            .unwrap().stamp.revision += 1;
        assert!(!h.owner.queue_checkpoint_allows_play());
        h.owner.view.queues.rows = rows;
        let playback = h.owner.view.playback.clone();
        h.owner.view.playback.as_mut().unwrap().failure = Some(crate::playback::device::DeviceFailure::Transport);
        assert!(!h.owner.queue_checkpoint_allows_play());
        h.owner.view.playback = playback;
        assert!(h.owner.queue_checkpoint_allows_play());
        h.send(if stop { Command::Stop } else { Command::Pause });
        assert!(!h.owner.queue_checkpoint_allows_play());
        h.owner.queue_boundary_test_hold_initial_activation(false);
        until(|| {
            h.tick();
            let p = h.state();
            (p.worker_completed && p.output_stop_acknowledged && !h.owner.view.queues.busy).then_some(())
        });
        let s = observe(&mut h);
        assert!(s.queues.retained_current.is_none());
        assert!(!s.transport_stoppable);
        if stop { assert_eq!(s.playback.as_ref().unwrap().position_frames, 0); }
        h.close();
    }
}

#[test]
fn successor_presentation_genuine_final_exhaustion_settles_without_handoff_or_replay() {
    let mut h = Harness::with_default_processing(true);
    h.owner.enable_queue_boundary_runtime();
    h.row(1);
    until(|| {
        h.tick();
        let s = observe(&mut h);
        (s.playback.as_ref().unwrap().state == DeviceState::Ended && !s.queues.busy).then_some(())
    });
    let s = observe(&mut h);
    let generation = s.playback.as_ref().unwrap().generation;
    assert_eq!(s.playback.as_ref().unwrap().position_frames, 55125);
    assert_eq!(s.playback.as_ref().unwrap().played_position_frames, 55125);
    assert!(!s.transport_stoppable);
    assert!(!s.queues.checkpoint_allows_play);
    assert!(s.queues.current.is_some());
    assert_eq!(s.queues.display_current(), s.queues.current);
    for _ in 0..40 { h.tick(); assert_eq!(h.state().generation, generation); }
    h.owner.queues.checkpoint_at = Instant::now() - Duration::from_secs(6);
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Checkpoint)
    });
    let checkpoint = observe(&mut h);
    assert!(checkpoint.queues.checkpoint_allows_play, "Ordinary terminal checkpoint keeps Play available");
    assert!(!checkpoint.transport_stoppable, "Persistence cannot invent continuation/Pause at final EOF");
    h.close();
}
