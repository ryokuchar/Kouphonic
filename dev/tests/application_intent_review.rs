#[test]
fn review_pause_then_seek_while_halt_pending_preserves_paused_intent() {
    let sandbox = Sandbox::new("review-pause-then-seek");
    let (mut owner, simulation, session, frames) = boundary_pair(&sandbox, false);
    let _ = session;
    boundary_before_cross(&mut owner, &simulation, frames);
    let hold = simulation.halt_gate.arm();
    owner.command(Command::Pause);
    let pending = owner.refresh_playback_snapshot().unwrap();
    assert_eq!(pending.state, DeviceState::StoppingIO);
    // This source-stamped seek is allowed by the actual StoppingIO admission
    // path; no Play/Resume command and no A/B consumption crossing occurs.
    owner.command(Command::Seek {
        seconds: 0.01,
        track: owner.view.playing.unwrap(),
        generation: pending.generation,
        source_session: pending.source_session,
    });
    assert!(
        owner.pending_seek.is_some(),
        "Seek must actually be admitted"
    );
    let resume_requested = owner.pending_seek.as_ref().unwrap().resume;
    drop(hold);
    boundary_wait(&mut owner, |s| {
        s.worker_completed && s.output_stop_acknowledged
    });
    owner.retries();
    let settled = boundary_wait(&mut owner, |s| {
        !matches!(s.state, DeviceState::Opening | DeviceState::StoppingIO)
    });
    let state = settled.state;
    let outputs = simulation.records.lock().unwrap().len();
    println!(
        "REVIEW pause_then_seek resume_requested={} state={:?} outputs={} target={:?}",
        resume_requested, state, outputs, settled.requested_position_frames
    );
    boundary_close(owner);
    assert_eq!(
        state,
        DeviceState::Paused,
        "Seek during a pending Pause must not resume playback without explicit Play/Resume"
    );
    assert_eq!(outputs, 1, "Paused seek must not acquire another output");
}
