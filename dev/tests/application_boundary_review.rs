#[test]
fn review_pause_between_b_consumption_and_application_projection_preserves_track() {
    let sandbox = Sandbox::new("review-p5h-pause-consumed");
    let a = sandbox.paths.root().join("review-a.wav");
    let b = sandbox.paths.root().join("review-b.wav");
    wave(&a, "a", 48000, 2, 8193);
    wave(&b, "b", 48000, 2, 8195);
    let mut owner = super::tests::owner(&sandbox);
    owner.query = Query::new("", Direction::Ascending).unwrap();
    owner.token = owner.library.select_query(owner.query.clone()).unwrap();
    let sa = register_test_source(&mut owner, &a, TrackId::new(1).unwrap());
    let sb = register_test_source(&mut owner, &b, TrackId::new(2).unwrap());
    let (_, pin, _) = prepare(&sb, &AtomicBool::new(false)).unwrap();
    let (_, apin, _) = prepare(&sa, &AtomicBool::new(false)).unwrap();
    let simulation = Arc::new(Simulation::default());
    simulation.buffer_frames.store(2048, Ordering::Release);
    let mut player = create_playback(
        simulation.clone(),
        owner.audio_engine.handle(),
        OpenRequest {
            mode: OutputMode::Shared,
            endpoint: EndpointPolicy::Default,
            exclusive_format: None,
        },
    )
    .unwrap();
    player.enable_continuous();
    player.set_gain(0.0).unwrap();
    let format = DecoderFormat {
        sample_rate: 48000,
        channels: 2,
        bits_per_sample: 16,
        total_frames: 8193,
    };
    player
        .play_source(&sa, format, owner.library.database_generation(), 1)
        .unwrap();
    let bsession = player
        .queue_successor(Some(&sb), owner.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    owner.view.playing = Some(sa.anchor.id());
    owner.view.selected = Some(sa.anchor.id());
    owner.frozen = Some((owner.query.clone(), sa.anchor.clone()));
    owner.view.duration_frames = sa.duration_frames;
    owner.view.sample_rate = sa.sample_rate;
    let capture = owner.view.audio.session.begin_explicit().unwrap();
    owner
        .view
        .audio
        .session
        .acknowledge_applied(capture)
        .unwrap();
    owner.view.playback = Some(player.snapshot());
    owner.selected_source = Some((sa, format, apin));
    owner.successor_projection = Some(SuccessorProjection {
        action: owner.action,
        epoch: owner.epoch,
        session: bsession,
        source: sb,
        format,
        pin,
    });
    owner.playback = Some(player);
    // The output and decoder owners advance; the Application owner has not yet
    // executed its consumed-projection section. A queued Pause runs first.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let v = owner.playback.as_ref().unwrap().snapshot();
        assert!(v.failure.is_none(), "{v:?}");
        if v.source_session == bsession && v.played_position_frames > 0 {
            break;
        }
        simulation.credit.fetch_add(128, Ordering::AcqRel);
        assert!(
            Instant::now() < deadline,
            "Boundary precondition failed: {v:?}"
        );
        thread::sleep(Duration::from_millis(2));
    }
    owner.command(Command::Pause);
    let v = owner.playback.as_ref().unwrap().snapshot();
    let projected = owner.view.playing == Some(TrackId::new(2).unwrap());
    let retained = owner
        .successor_projection
        .as_ref()
        .is_some_and(|p| p.session == bsession);
    println!(
        "REVIEW pause_at_B facade_session={} expected_B={} app_playing={:?} projection_retained={}",
        v.source_session, bsession, owner.view.playing, retained
    );
    // Release every owner before the assertion, including a failed control.
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    drop(owner);
    assert!(
        projected || retained,
        "Pause discarded already-consumed B projection while Application still names A"
    );
}
