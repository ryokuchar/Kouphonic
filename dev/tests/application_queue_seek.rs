// GPL-3.0-only. Original Queue/SQL/provider owners with generated PCM/fake output.
use super::*;

fn member(track: i64) -> CollectionMember {
    CollectionMember { track: TrackId::new(track).unwrap(), ordinal: (track - 1) as u64 }
}
fn three() -> (Harness, QueueId) {
    start_three(Harness::new())
}
fn start_three(mut h: Harness) -> (Harness, QueueId) {
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Registered seek", Some(1));
    for track in [2, 3] {
        h.queue(QueueCommand::Append { stamp: h.stamp(id), track: member(track).track });
    }
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    consume(&mut h, 1);
    (h, id)
}
fn consume(h: &mut Harness, track: i64) {
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.owner.queues.current == Some(member(track))).then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
}
fn seek(h: &mut Harness, frame: u64) {
    let p = h.state();
    h.send(Command::Seek { seconds: frame as f64 / 48000.0,
        track: h.owner.view.playing.unwrap(), generation: p.generation,
        source_session: p.source_session });
}
fn sought(h: &mut Harness, frame: u64) -> DeviceSnapshot {
    until(|| {
        h.tick();
        let p = h.state();
        assert!(p.failure.is_none(), "{}", h.owner.queue_boundary_wait_diagnostic());
        (h.owner.pending_seek.is_none() && p.state == DeviceState::Playing
            && p.position_frames == frame && h.owner.queues.target.is_some_and(|t| t.generation == p.generation))
            .then_some(p)
    })
}

#[test]
fn queue_seek_early_member_mailbox_rejects_old_publication_before_owner_runs() {
    let (mut h, id) = three();
    h.owner.publish();
    let old = h.app.snapshot().unwrap().playback.unwrap();
    assert!(old.seek_available);
    let action = h.app.admit_command(Command::Queue(QueueCommand::PlayMember {
        stamp: h.stamp(id), member: member(2),
    }), false).unwrap();
    assert!(!h.app.snapshot().unwrap().playback.unwrap().seek_available);
    assert_eq!(h.app.admit_command(Command::Seek { seconds: 0.5, track: member(1).track,
        generation: old.generation, source_session: old.source_session }, false),
        Err(CommandAdmission::Superseded));
    assert_eq!(h.owner.shared.latest_action.load(Ordering::Acquire), action);
    assert_eq!(h.owner.shared.commands.lock().unwrap().len(), 1);
    h.drain_commands();
    h.settle();
    consume(&mut h, 2);
    h.close();
}

#[test]
fn queue_seek_early_member_opening_accepts_destination_before_consumption() {
    let (mut h, id) = three();
    let gate = h.simulation.setup_gate.arm();
    h.send(Command::Queue(QueueCommand::PlayMember { stamp: h.stamp(id), member: member(2) }));
    until(|| {
        h.tick();
        (h.owner.view.playing == Some(member(2).track) && h.state().state == DeviceState::Opening
            && h.simulation.setup_gate.reached.load(Ordering::Acquire)).then_some(())
    });
    assert!(h.owner.queues.current.is_none());
    h.owner.publish();
    let opening = h.app.snapshot().unwrap();
    assert!(opening.playback.as_ref().unwrap().seek_available);
    assert_eq!(opening.queues.display_current(), Some(member(1)));
    seek(&mut h, 24000);
    assert!(h.owner.pending_seek.is_some());
    drop(gate);
    sought(&mut h, 24000);
    consume(&mut h, 2);
    consume(&mut h, 3);
    h.close();
}

#[test]
fn queue_seek_early_member_same_source_mailbox_edits_coalesce_without_publication() {
    let (mut h, _) = three();
    h.owner.publish();
    let p = h.app.snapshot().unwrap().playback.unwrap();
    let command = |seconds| Command::Seek { seconds, track: member(1).track,
        generation: p.generation, source_session: p.source_session };
    let first = h.app.admit_command(command(0.25), false).unwrap();
    let second = h.app.admit_command(command(0.5), false).unwrap();
    assert_ne!(first, second);
    assert_eq!(h.owner.shared.commands.lock().unwrap().len(), 1);
    h.drain_commands();
    sought(&mut h, 24000);
    consume(&mut h, 1);
    consume(&mut h, 2);
    h.close();
}

#[test]
fn queue_seek_early_member_retirement_rejects_departing_seek_without_cancelling_destination() {
    let (mut h, id) = three();
    let gate = h.simulation.halt_gate.arm();
    h.send(Command::Queue(QueueCommand::PlayMember { stamp: h.stamp(id), member: member(2) }));
    until(|| { h.tick(); h.simulation.halt_gate.reached.load(Ordering::Acquire).then_some(()) });
    h.owner.publish();
    let before = h.app.snapshot().unwrap();
    let old = before.playback.as_ref().unwrap();
    assert_eq!(before.playing, Some(member(1).track));
    assert_eq!(old.state, DeviceState::StoppingIO);
    let action = h.owner.shared.latest_action.load(Ordering::Acquire);
    let admission = h.app.admit_command(Command::Seek { seconds: 0.5, track: member(1).track,
        generation: old.generation, source_session: old.source_session }, false);
    let after_action = h.owner.shared.latest_action.load(Ordering::Acquire);
    h.drain_commands();
    let pending_after_input = h.owner.pending_seek.is_some();
    drop(gate);
    let mut trace = Vec::new();
    let mut previous = None;
    until(|| {
        h.tick();
        let p = h.state();
        let point = (h.owner.queues.phase, h.owner.action, p.state, h.owner.view.playing,
            p.generation, p.source_session, h.owner.pending_seek.is_some());
        if previous != Some(point) && trace.len() < 35 { trace.push(format!("{point:?}")); previous = Some(point); }
        (!h.owner.view.queues.busy && h.owner.pending_seek.is_none()).then_some(())
    });
    let after = h.state();
    let destination = h.owner.view.playing;
    eprintln!("EARLY_MEMBER_SEEK admission={admission:?} action={action}->{after_action} advertised={} pending_after_input={pending_after_input} destination={destination:?} state={after:?} trace={trace:?} error={:?}",old.seek_available,h.owner.view.error);
    if admission.is_err() {
        assert_eq!(destination, Some(member(2).track));
        // One new, explicitly B-stamped user seek after real destination admission;
        // never replay or silently retarget the rejected departing-A command.
        seek(&mut h, 24000);
        sought(&mut h, 24000);
        consume(&mut h, 2);
        consume(&mut h, 3);
    }
    h.close();
    assert!(matches!(admission, Err(CommandAdmission::Superseded | CommandAdmission::Busy)), "Departing A seek must not cancel pending B");
    assert_eq!(after_action, action, "Rejected seek must not revoke B's original action");
}

#[test]
fn queue_seek_repeated_latest_target_and_stale_generation_do_not_reopen() {
    let (mut h, _) = three();
    let original = h.state();
    seek(&mut h, 12000);
    seek(&mut h, 24000);
    let latest = sought(&mut h, 24000);
    assert_eq!(latest.source_session, original.source_session);
    let starts = h.simulation.output_audit().2;
    h.owner.publish();
    assert_eq!(h.app.admit_command(Command::Seek { seconds: 0.1, track: member(1).track,
        generation: original.generation, source_session: original.source_session }, false),
        Err(CommandAdmission::Superseded));
    for _ in 0..40 { h.tick(); }
    assert_eq!(h.state().generation, latest.generation);
    assert_eq!(h.simulation.output_audit().2, starts);
    h.close();
}

#[test]
fn queue_seek_cancel_pause_stop_and_close_keep_original_ownership() {
    for control in 0..3 {
        let (mut h, _) = three();
        let gate = h.simulation.halt_gate.arm();
        seek(&mut h, 24000);
        until(|| { h.tick(); h.simulation.halt_gate.reached.load(Ordering::Acquire).then_some(()) });
        let starts = h.simulation.output_audit().2;
        match control { 0 => h.send(Command::Pause), 1 => h.send(Command::Stop),
            _ => {} }
        assert!(h.state().failure.is_none());
        drop(gate);
        if control == 2 { h.close(); continue; }
        h.settle();
        let p = until(|| {
            h.tick();
            let p = h.state();
            (p.worker_completed && p.output_stop_acknowledged).then_some(p)
        });
        assert_eq!(h.simulation.output_audit().2, starts);
        assert!(p.worker_completed && p.output_stop_acknowledged);
        assert!(h.owner.pending_seek.is_none());
        if control == 1 { assert_eq!(p.position_frames, 0); }
        h.close();
    }
}

#[test]
fn queue_seek_original_registration_drains_before_new_target_and_preparation_settles() {
    let (mut h, _) = start_three(Harness::with_passthrough());
    h.owner.queue_boundary_test_hold_activation(true);
    // Invalidate the current policy through the real accepted seek. The new
    // target must wait for its own original registration before first Start.
    seek(&mut h, 12000);
    until(|| {
        h.tick();
        h.owner.queue_boundary_test_candidate_token().map(|_| ())
    });
    let first = h.state();
    let starts = h.simulation.output_audit().2;
    seek(&mut h, 24000);
    for _ in 0..20 { h.tick(); }
    assert_eq!(h.simulation.output_audit().2, starts);
    h.owner.queue_boundary_test_hold_activation(false);
    let p = sought(&mut h, 24000);
    assert_ne!(p.generation, first.generation);
    until(|| {
        h.tick();
        let admitted = h.owner.playback.as_ref().unwrap().successor_receipt()
            .filter(|r| r.output_generation == p.generation)
            .and_then(|r| r.source_session);
        (admitted.is_some() && h.owner.successor_projection.as_ref()
            .is_some_and(|projection| Some(projection.session) == admitted && projection.epoch == h.owner.epoch)
            && (h.owner.queue_boundary_test_rebind_source() == admitted
                || h.owner.playback.as_ref().unwrap().boundary_handle().is_some_and(|boundary|
                    boundary.gate.snapshot().state() == crate::playback::typed_transport::boundary::State::Eligible))
            && !h.owner.view.queues.busy).then_some(())
    });
    let sequence = h.owner.queues.sequence;
    for _ in 0..400 {
        h.tick();
        assert_eq!(h.owner.queues.sequence, sequence, "{}", h.owner.queue_boundary_wait_diagnostic());
        assert!(!h.owner.view.queues.busy);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(h.state().failure.is_none());
    consume(&mut h, 2);
    h.close();
}

#[test]
fn queue_seek_same_queue_rapid_members_retain_only_actual_consumed_display() {
    let (mut h, id) = three();
    let old = member(1);
    for track in [2, 3] {
        h.send(Command::Queue(QueueCommand::PlayMember { stamp: h.stamp(id), member: member(track) }));
        until(|| {
            h.tick(); h.owner.publish();
            assert_eq!(h.owner.view.queues.display_current(), Some(old));
            assert_ne!(h.owner.queues.current, Some(member(track)));
            (!h.owner.view.queues.busy && h.owner.queues.commands.is_empty()).then_some(())
        });
    }
    assert!(h.owner.queues.current.is_none());
    let prepared = h.state();
    seek(&mut h, 24000);
    let p = sought(&mut h, 24000);
    assert_eq!(p.source_session, prepared.source_session);
    h.owner.publish();
    assert_eq!(h.owner.view.queues.display_current(), Some(old));
    assert!(h.owner.queues.current.is_none());
    consume(&mut h, 3);
    h.owner.publish();
    assert_eq!(h.owner.view.queues.display_current(), Some(member(3)));
    assert!(h.owner.view.queues.retained_current.is_none());
    h.close();
}

#[test]
fn queue_seek_exact_eof_does_not_fabricate_consumption_or_replay() {
    let (mut h, _) = three();
    let before = h.state();
    seek(&mut h, 48000);
    until(|| {
        h.tick();
        let p = h.state();
        assert!(p.failure.is_none(), "{}", h.owner.queue_boundary_wait_diagnostic());
        (h.owner.pending_seek.is_none() && p.state == DeviceState::Ended).then_some(())
    });
    let p = h.state();
    assert!(!p.clock_available);
    assert_eq!(p.played_position_frames, 0);
    assert_eq!(p.source_session, before.source_session);
    assert!(h.owner.playback.as_ref().unwrap().terminal_boundary_receipt().is_none());
    let opens = h.simulation.output_audit().0;
    for _ in 0..50 { h.tick(); }
    assert_eq!(h.simulation.output_audit().0, opens);
    h.close();
}

#[test]
fn queue_seek_switch_immediate_seek_registers_actual_task_and_consumes_successor() {
    let (mut h, id) = three();
    h.queue(QueueCommand::PlayMember { stamp: h.stamp(id), member: member(2) });
    consume(&mut h, 2);
    seek(&mut h, 24000);
    let mut trace = Vec::new();
    let mut last = None;
    for _ in 0..700 {
        h.tick();
        let p = h.state();
        let observation = (h.owner.queues.phase, h.owner.queues.waiting,
            h.owner.queues.target.map(|t| t.generation), p.generation,
            h.owner.queues.sequence, h.owner.view.queues.busy);
        if last != Some(observation) && trace.len() < 24 {
            trace.push(format!("{observation:?}"));
            last = Some(observation);
        }
        if h.owner.pending_seek.is_none() && p.state == DeviceState::Playing {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let sought = h.state();
    let target = h.owner.queues.target;
    let mut reached = false;
    for _ in 0..3000 {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        if h.owner.queues.current == Some(member(3)) { reached = true; break; }
        if h.state().failure.is_some() { break; }
        std::thread::sleep(Duration::from_millis(1));
    }
    h.simulation.credit.store(0, Ordering::Release);
    let terminal = h.state();
    let diagnostic = h.owner.playback.as_ref().unwrap().test_terminal_retirement_diagnostic();
    eprintln!("QUEUE_SEEK target={target:?} sought={sought:?} reached_c={reached} terminal={terminal:?} phases={trace:?} retirement={diagnostic}");
    h.close();
    assert_eq!(target.map(|t| t.generation), Some(sought.generation), "Seek must retain a real registered Queue target");
    assert!(reached, "Seek must actually consume C; {diagnostic}");
    assert!(terminal.failure.is_none());
}
