// GPL-3.0-only. Isolated queue integration discriminator, generated sources only.
#[test]
fn review_logic_source_removal_does_not_autoselect_remaining_member() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Append { stamp: h.stamp(a), track: TrackId::new(2).unwrap() });
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    let source = listed_track_one_source(&mut h);
    h.owner.request_source_removal(source, h.owner.view.sources.page_request);
    let token = h.owner.view.sources.confirmation.as_ref().unwrap().token;
    h.owner.confirm_source_removal(token);
    let reply = until(|| h.owner.library.poll_source_result());
    // Same ordering as Owner::run: revision notification precedes source reply.
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
    h.owner.refresh_page();
    h.owner.source_result(reply);
    until(|| {
        h.owner.poll_retirement();
        h.tick();
        (h.owner.queues.halted || (h.owner.queues.phase == Phase::Idle
            && h.owner.queues.commands.is_empty() && h.owner.retiring.is_none())).then_some(())
    });
    let target = h.owner.view.queues.target;
    let current = h.owner.view.queues.current;
    let playing = h.owner.view.playing;
    let halted = h.owner.queues.halted;
    let state = h.owner.view.playback.as_ref().map(|s| s.state);
    eprintln!("REVIEW final source loss: target={target:?}, current={current:?}, playing={playing:?}, halted={halted}, state={state:?}, error={:?}", h.owner.view.error);
    h.close();
    assert!(!halted, "Ordinary source loss must remain a recoverable stopped state");
    assert_eq!(target, None, "Source loss cannot implicitly select another queue member");
    assert_eq!(playing, None);
    assert!(!matches!(state, Some(DeviceState::Playing | DeviceState::Draining)));
}
