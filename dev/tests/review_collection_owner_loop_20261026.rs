// GPL-3.0-only. Confirm the source-loss finding through the real owner loop.
fn review_owner_command(app: &Application, mut c: impl FnMut() -> Command) {
    until(|| match app.try_command(c()) {
        Ok(()) => Some(()), Err(CommandAdmission::Busy) => None, e => panic!("{e:?}")
    });
}
#[test]
fn review_logic_real_owner_source_loss_cannot_start_another_member() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Append { stamp: h.stamp(a), track: TrackId::new(2).unwrap() });
    h.queue(QueueCommand::Select(a));
    let root = h.preserve();
    let simulation = Arc::new(correction_tests::Simulation::default());
    let sink = simulation.clone();
    let app = Application::spawn_with_factory(root.paths.clone(), move |engine, request| {
        correction_tests::create_playback(sink.clone(), engine, request)
    }).unwrap();
    until(|| app.snapshot().filter(|s| s.queues.restored && !s.queues.busy));
    eprintln!("REVIEW owner startup ready");
    review_owner_command(&app, || Command::Play);
    until(|| app.snapshot().filter(|s| !s.queues.busy && s.playback.as_ref().is_some_and(|p| p.state == DeviceState::Playing)));
    eprintln!("REVIEW owner Playing ready");
    let previous = until(|| app.snapshot().filter(|s| {
        s.sources.catalog.is_some() && !s.sources.pending
    })).sources.page_request;
    review_owner_command(&app, || Command::ListSources { after: 0 });
    let page = until(|| app.snapshot().filter(|s| s.sources.page_request > previous && !s.sources.pending && s.sources.page.is_some()));
    eprintln!("REVIEW owner fresh source page ready");
    let id = page.sources.page.as_ref().unwrap().sources.iter().find(|s| s.path.ends_with("generated-1.wav")).unwrap().id;
    review_owner_command(&app, || Command::RequestSourceRemoval { id, page_request: page.sources.page_request });
    let confirm = until(|| app.snapshot().filter(|s| s.sources.confirmation.is_some()));
    let token = confirm.sources.confirmation.as_ref().unwrap().token;
    eprintln!("REVIEW owner source confirmation ready");
    let operation = confirm.queues.operation;
    review_owner_command(&app, || Command::ConfirmSourceRemoval { token });
    let deadline = Instant::now() + Duration::from_secs(5);
    let final_view = loop {
        let s = until(|| app.snapshot());
        if (!s.sources.pending && !s.sources.removing && s.queues.operation > operation && !s.queues.busy
            && s.sources.page.as_ref().is_some_and(|p| !p.sources.iter().any(|r| r.id == id))) || Instant::now() >= deadline {
            break s;
        }
        thread::sleep(Duration::from_millis(1));
    };
    let playing = final_view.playing;
    let target = final_view.queues.target;
    let state = final_view.playback.as_ref().map(|p| p.state);
    eprintln!("REVIEW real owner final-source loss: selected={:?}, target={target:?}, playing={playing:?}, state={state:?}, error={:?}", final_view.queues.selected, final_view.error);
    app.request_close();
    until(|| app.is_finished().then_some(()));
    app.join().unwrap();
    assert_eq!(playing, None, "Final source loss must stop/clear, with no automatic successor");
    assert_eq!(target, None);
    assert!(!matches!(state, Some(DeviceState::Playing | DeviceState::Draining)));
}
