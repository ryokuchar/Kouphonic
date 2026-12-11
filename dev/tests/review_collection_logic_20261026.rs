// GPL-3.0-only. Review-only tests appended to the isolated application's existing
// queue test module; never registered in or compiled against the production tree.
#[test]
fn review_logic_unrelated_import_during_resume_cursor_is_recoverable() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    h.send(Command::Pause);
    h.settle();
    h.send(Command::Play);
    until(|| {
        h.tick();
        h.owner.queues.waiting.is_some_and(|(_, p)| p == Phase::Cursor).then_some(())
    });
    let before = h.owner.library.database_generation();
    let path = h._root.paths.root().join("review-unrelated.wav");
    wave(&path, 48000);
    let request = h.owner.library.try_import(&path).unwrap();
    until(|| {
        while h.owner.library.try_result().is_some() {}
        let p = h.owner.library.import_progress();
        (p.request_id == request && p.finished() && p.completion_fence).then_some(())
    });
    let after = h.owner.library.database_generation();
    assert!(after > before);
    // Exact application-loop notification; it currently ignores a busy queue.
    h.owner.queue_library_changed();
    until(|| {
        h.tick();
        (h.owner.queues.halted || (h.owner.queues.phase == Phase::Idle && h.owner.queues.commands.is_empty())).then_some(())
    });
    let halted = h.owner.queues.halted;
    let error = h.owner.view.queues.persistence_error.clone();
    eprintln!("REVIEW unrelated-import resume: library {before}->{after}, halted={halted}, error={error:?}");
    h.close();
    assert!(!halted, "An unrelated successful import permanently disabled queue playback: {error:?}");
}

#[test]
fn review_logic_manual_boundary_play_restores_current_member() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    h.send(Command::Pause);
    h.settle();
    h.send(Command::Next);
    h.settle();
    h.send(Command::Play);
    h.settle();
    let target = h.owner.view.queues.target;
    let state = h.state().state;
    eprintln!("REVIEW manual end then Play: target={target:?}, state={state:?}");
    h.close();
    assert_eq!(target, Some(TrackId::new(1).unwrap()));
    assert_eq!(state, DeviceState::Playing);
}
