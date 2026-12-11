//! Real source preparation plus the existing simulated output. No native endpoint.
//! Tests do not construct the changed prepared payload and can run as red controls
//! on the production base with only this module registration applied.
use super::*;

fn tagged_source(path: &std::path::Path, title: &str, artist: &str, frames: u32) -> LibrarySource {
    wave(path, title, 48_000, 2, frames);
    // Add a separate legal INFO list after data. This also checks that labels
    // come from metadata admission rather than the filename or current UI row.
    let mut source = fs::read(path).unwrap();
    let mut value = artist.as_bytes().to_vec();
    value.push(0);
    let mut list = b"INFOIART".to_vec();
    list.extend_from_slice(&(value.len() as u32).to_le_bytes());
    list.extend_from_slice(&value);
    if value.len() & 1 != 0 {
        list.push(0);
    }
    source.extend_from_slice(b"LIST");
    source.extend_from_slice(&(list.len() as u32).to_le_bytes());
    source.extend_from_slice(&list);
    let size = (source.len() - 8) as u32;
    source[4..8].copy_from_slice(&size.to_le_bytes());
    fs::write(path, source).unwrap();
    let identified = import_source::identify(path).unwrap();
    let inspection =
        crate::decoder_provider::inspect(identified.clone(), Default::default()).unwrap();
    let technical = crate::playback::session::source::facts(&identified, &inspection).unwrap();
    LibrarySource {
        anchor: Anchor::new("source", TrackId::new(1).unwrap()).unwrap(),
        path: identified.path,
        path_key: identified.path_key,
        file_bytes: identified.size,
        modified_ns: identified.mtime_ns,
        sample_rate: 48_000,
        channels: 2,
        duration_frames: Some(u64::from(frames)),
        technical: technical.into(),
        title: bounded_transport_text(title, 96),
        artist: bounded_transport_text(artist, 48),
    }
}

fn configured_owner(sandbox: &Sandbox, simulation: &Arc<Simulation>) -> Owner {
    let mut owner = super::super::tests::owner(sandbox);
    let output = simulation.clone();
    owner.playback_factory = Some(Box::new(move |engine, request| {
        create_playback(output.clone(), engine, request)
    }));
    configure_owner(&mut owner, ExclusiveFormat::Pcm16);
    owner.view.gain = 0.0;
    owner
}

fn prepared_by_worker(owner: &mut Owner, source: LibrarySource) -> Prepared {
    // This fixture models an already accepted explicit Play before preparation.
    owner.playback_intent = PlaybackIntent::Playing;
    owner.resolve(source.anchor.id());
    owner.source_retry = false;
    owner
        .preparation
        .submit(owner.epoch, owner.library.database_generation(), source)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let completed = owner.preparation.results.lock().unwrap().take();
        if let Some(prepared) = completed {
            assert!(prepared.result.is_ok());
            return prepared;
        }
        assert!(
            Instant::now() < deadline,
            "source preparation did not complete"
        );
        thread::yield_now();
    }
}

fn close_owner(mut owner: Owner) {
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
}

#[test]
fn offscreen_prepared_labels_follow_source_and_preserve_user_selection() {
    let sandbox = Sandbox::new("prepared-labels-offscreen");
    let music = sandbox.paths.root().join("music");
    fs::create_dir(&music).unwrap();
    // The presentation must be observable before the simulated EOF.
    tagged_source(&music.join("a.wav"), "Actual title 曲", "Actual artist 音", 48_000);
    tagged_source(&music.join("b.wav"), "Other title", "Other artist", 48_000);
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &music, 2);
    let selected = select(&app, &page, 1);
    let target = page.page.as_ref().unwrap().rows()[0].id();
    drop(page);
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Query(Query::new("no matching title", Direction::Ascending).unwrap()));
    wait_view(&app, |v| v.count == 0 && v.page.as_ref().is_some_and(|p| p.rows().is_empty()));
    queue_step(&app, QueueCommand::PlayRow(target));
    let playing = admitted(&app, target);
    assert_eq!(playing.selected, Some(selected));
    assert_eq!(playing.playing_title.as_ref(), "Actual title 曲");
    assert_eq!(playing.playing_artist.as_ref(), "Actual artist 音");
    assert_eq!(playing.count, 0);
    finish(app);
}

#[test]
fn offscreen_prepared_labels_keep_empty_title_fallback_and_bounded_unicode() {
    for (title, artist, expected_title, expected_artist) in [
        (String::new(), "Artist 音".to_owned(), "fallback-name".to_owned(), "Artist 音".to_owned()),
        ("曲".repeat(120), "音".repeat(80), "曲".repeat(96), "音".repeat(48)),
    ] {
        let sandbox = Sandbox::new("prepared-labels-bounds");
        let path = sandbox.paths.root().join("fallback-name.wav");
        tagged_source(&path, &title, &artist, 48_000);
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let page = import(&app, &path, 1);
        let target = page.page.as_ref().unwrap().rows()[0].id();
        drop(page);
        mode_format(&app, ExclusiveFormat::Pcm16);
        command(&app, || Command::Query(Query::new("no matching title", Direction::Ascending).unwrap()));
        wait_view(&app, |v| v.count == 0 && v.page.as_ref().is_some_and(|p| p.rows().is_empty()));
        queue_step(&app, QueueCommand::PlayRow(target));
        let playing = admitted(&app, target);
        assert_eq!(playing.playing_title.as_ref(), expected_title);
        assert_eq!(playing.playing_artist.as_ref(), expected_artist);
        finish(app);
    }
}

#[test]
fn stale_successful_prepared_labels_never_publish_or_open_output() {
    for stale in 0..4 {
        let sandbox = Sandbox::new("prepared-labels-stale");
        let source = tagged_source(
            &sandbox.paths.root().join("stale.wav"),
            "Must not publish",
            "Must not publish artist",
            64,
        );
        let simulation = Arc::new(Simulation::default());
        let mut owner = configured_owner(&sandbox, &simulation);
        let mut prepared = prepared_by_worker(&mut owner, source);
        owner.view.playing_title = "Previous title".into();
        owner.view.playing_artist = "Previous artist".into();
        let selected = TrackId::new(2).unwrap();
        owner.view.selected = Some(selected);
        match stale {
            0 => owner.command(Command::Stop),
            1 => {
                owner.retire();
                owner.resolve(selected);
            }
            2 => prepared.revision += 1,
            _ => owner.shared.closing.store(true, Ordering::Release),
        }
        owner.prepared(prepared);
        assert_eq!(owner.view.playing_title.as_ref(), "Previous title");
        assert_eq!(owner.view.playing_artist.as_ref(), "Previous artist");
        assert_eq!(owner.view.selected, Some(selected));
        assert!(owner.view.playing.is_none());
        assert!(simulation.attempts.lock().unwrap().is_empty());
        close_owner(owner);
    }
}

#[test]
fn pending_exclusive_owner_retirement_keeps_prepared_source_labels() {
    let sandbox = Sandbox::new("prepared-labels-retirement");
    let music = sandbox.paths.root().join("music");
    fs::create_dir(&music).unwrap();
    tagged_source(&music.join("a.wav"), "Alpha title", "Alpha artist", 64);
    tagged_source(
        &music.join("b.wav"),
        "Title after retirement",
        "Artist after retirement",
        64,
    );
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    let page = import(&app, &music, 2);
    let first = select(&app, &page, 0);
    let second = page.page.as_ref().unwrap().rows()[1].id();
    let stamp = page.page.as_ref().unwrap().stamp();
    mode_format(&app, ExclusiveFormat::Float32);
    command(&app, || Command::Play);
    admitted(&app, first);
    let gate = simulation.halt_gate.clone();
    let hold = gate.arm();
    // Durable Save alone retains the original output. Explicit activation then
    // captures the new encoding and owns the pending replacement labels.
    save_audio(&app, OutputMode::Exclusive, ExclusiveFormat::Pcm16);
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    command(&app, || Command::Activate {
        track: second,
        stamp,
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    let pending = current_view(&app);
    assert_eq!(pending.selected, Some(second));
    // F3 keeps consumed identity and its labels together until final retirement.
    // A prepared replacement is selected, but is not yet the playing source.
    assert_eq!(pending.playing, Some(first));
    assert_eq!(pending.playing_title.as_ref(), "Alpha title");
    assert_eq!(pending.playing_artist.as_ref(), "Alpha artist");
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    drop(hold);
    let admitted = admitted(&app, second);
    assert_eq!(admitted.playing_title.as_ref(), "Title after retirement");
    assert_eq!(admitted.playing_artist.as_ref(), "Artist after retirement");
    assert_actual(&admitted, expected(48_000, 2, 16, 16, false));
    assert_eq!(simulation.attempts.lock().unwrap().len(), 2);
    finish(app);
}

#[test]
fn next_and_eof_with_different_displayed_query_use_offscreen_tags() {
    for automatic in [false, true] {
        let sandbox = Sandbox::new("prepared-labels-next");
        let music = sandbox.paths.root().join("music");
        fs::create_dir(&music).unwrap();
        tagged_source(&music.join("a-file.wav"), "Alpha title", "Alpha artist", 64);
        tagged_source(&music.join("z-file.wav"), "Beta title", "Beta artist", 64);
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let page = import(&app, &music, 2);
        let first = select(&app, &page, 0);
        let second = page.page.as_ref().unwrap().rows()[1].id();
        drop(page);
        mode_format(&app, ExclusiveFormat::Pcm16);
        select_fixture_queue(&app, [first, second]);
        command(&app, || Command::Play);
        admitted(&app, first);
        command(&app, || {
            Command::Query(Query::new("no matches here", Direction::Ascending).unwrap())
        });
        wait_view(&app, |view| {
            view.count == 0
                && view
                    .page
                    .as_ref()
                    .is_some_and(|page| page.rows().is_empty())
        });
        if automatic {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if app.snapshot().is_some_and(|v| v.playing == Some(second)) {
                    break;
                }
                simulation.credit.fetch_add(PERIOD, Ordering::AcqRel);
                assert!(Instant::now() < deadline, "automatic next did not advance");
                thread::sleep(Duration::from_millis(1));
            }
        } else {
            command(&app, || Command::Next);
        }
        let advanced = admitted(&app, second);
        assert_eq!(advanced.count, 0);
        assert_eq!(advanced.playing_title.as_ref(), "Beta title");
        assert_eq!(advanced.playing_artist.as_ref(), "Beta artist");
        finish(app);
    }
}
