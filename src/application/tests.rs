use super::*;
use crate::{database::Database, query::Direction, test_support::Sandbox};
use std::{fs, time::Instant};

fn tracked_app(owner: &Owner) -> Application {
    Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    }
}
fn drain_one(owner: &mut Owner) {
    let (action, command) = owner.shared.commands.lock().unwrap().pop_front().unwrap();
    owner.process_command(action, command);
    owner.publish();
}
#[test]
fn coalesced_command_survives_action_counter_exhaustion() {
    let app = Application {
        shared: shared(),
        owner: std::sync::Mutex::new((None, false)),
    };
    app.shared
        .latest_action
        .store(u64::MAX - 1, Ordering::Release);
    app.try_command(Command::Mode(OutputMode::Shared)).unwrap();
    let epoch = app.shared.eq_probe_epoch.load(Ordering::Acquire);
    assert_eq!(
        app.try_command(Command::Mode(OutputMode::Exclusive)),
        Err(CommandAdmission::Closed)
    );
    let queue = app.shared.commands.lock().unwrap();
    assert_eq!(queue.len(), 1);
    assert!(matches!(
        queue.front(),
        Some((u64::MAX, Command::Mode(OutputMode::Shared)))
    ));
    assert_eq!(app.shared.latest_action.load(Ordering::Acquire), u64::MAX);
    assert_eq!(app.shared.eq_probe_epoch.load(Ordering::Acquire), epoch);
}
#[test]
fn coalescing_at_full_capacity_commits_only_after_successful_admission() {
    let app = Application {
        shared: shared(),
        owner: std::sync::Mutex::new((None, false)),
    };
    app.try_command(Command::Mode(OutputMode::Shared)).unwrap();
    for _ in 1..ACTION_CAPACITY {
        app.try_command(Command::Stop).unwrap();
    }
    app.try_command(Command::Mode(OutputMode::Exclusive))
        .unwrap();
    let mut queue = app.shared.commands.lock().unwrap();
    assert_eq!(queue.len(), ACTION_CAPACITY);
    assert!(
        queue
            .iter()
            .take(ACTION_CAPACITY - 1)
            .all(|(_, command)| matches!(command, Command::Stop))
    );
    assert!(matches!(
        queue.pop_back(),
        Some((_, Command::Mode(OutputMode::Exclusive)))
    ));
}
#[test]
fn transport_ticket_admission_preserves_bounds_and_returns_no_ticket_on_failure() {
    let app = Application {
        shared: shared(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let first = app.try_play_pause(false, 0, None).unwrap();
    assert_eq!(first, TransportTicket(1));
    assert!(!app.snapshot().unwrap().transport_settled(first));
    let guard = app.shared.commands.lock().unwrap();
    assert_eq!(
        app.try_play_pause(true, 0, Some(first)),
        Err(CommandAdmission::Busy)
    );
    drop(guard);
    assert_eq!(
        app.try_command(Command::TrackedPlayPause {
            pause: false,
            expected_epoch: 0,
            predecessor: None
        }),
        Err(CommandAdmission::Invalid)
    );
    assert_eq!(
        app.try_play_pause(false, 0, Some(TransportTicket(0))),
        Err(CommandAdmission::Superseded)
    );
    for _ in 1..ACTION_CAPACITY {
        app.try_command(Command::Stop).unwrap();
    }
    assert_eq!(
        app.try_play_pause(true, 0, None),
        Err(CommandAdmission::Full)
    );
    assert_eq!(app.shared.latest_action.load(Ordering::Acquire), 16);
    app.request_close();
    assert_eq!(
        app.try_play_pause(false, 0, None),
        Err(CommandAdmission::Closed)
    );
    // Exhaustion also fails closed without wrapping the existing sequence.
    let exhausted = Application {
        shared: shared(),
        owner: std::sync::Mutex::new((None, false)),
    };
    exhausted
        .shared
        .latest_action
        .store(u64::MAX, Ordering::Release);
    assert_eq!(
        exhausted.try_play_pause(false, 0, None),
        Err(CommandAdmission::Closed)
    );
    assert!(exhausted.shared.commands.lock().unwrap().is_empty());
}
#[test]
fn transport_held_owner_preserves_eight_admitted_alternating_requests_and_outcomes() {
    let sandbox = Sandbox::new("transport-held-chain");
    let mut owner = owner(&sandbox);
    owner.view.selected = Some(TrackId::new(1).unwrap());
    let app = tracked_app(&owner);
    owner.publish();
    let stale = app.snapshot().unwrap();
    let mut predecessor = None;
    let mut tickets = Vec::new();
    for stop in [false, true, false, true, false, true, false, true] {
        let ticket = app
            .try_play_pause(stop, stale.transport_epoch, predecessor)
            .unwrap();
        tickets.push(ticket);
        predecessor = Some(ticket);
        assert!(!stale.transport_settled(ticket));
        assert_eq!(app.snapshot().unwrap().transport_processed, 0);
    }
    for (index, ticket) in tickets.into_iter().enumerate() {
        drain_one(&mut owner);
        let snapshot = app.snapshot().unwrap();
        assert_eq!(snapshot.transport_ack.unwrap().ticket, ticket);
        assert_eq!(
            snapshot.transport_ack.unwrap().outcome,
            TransportOutcome::Accepted
        );
        assert!(snapshot.transport_settled(ticket));
        assert_eq!(
            owner.playback_intent,
            if index % 2 == 0 {
                PlaybackIntent::Playing
            } else {
                PlaybackIntent::Paused
            }
        );
        assert_eq!(snapshot.transport_processed, ticket.0);
        assert_eq!(owner.action, ticket.0);
        assert_eq!(app.shared.latest_action.load(Ordering::Acquire), 8);
        // Queue preparation is deliberately held. Earlier queued Play intents
        // cannot become actionable under the already admitted final Pause.
        assert!(!snapshot.transport_stoppable);
        // Fake held application never consumes source results or acquires output.
        assert!(snapshot.playback.is_none());
    }
    assert!(owner.source.is_none());
    // Once the held chain has drained, a fresh latest Play must expose its
    // pending Queue intent immediately; a subsequent Pause clears it again.
    for pause in [false, true] {
        let ticket = app
            .try_play_pause(pause, stale.transport_epoch, predecessor)
            .unwrap();
        predecessor = Some(ticket);
        drain_one(&mut owner);
        let snapshot = app.snapshot().unwrap();
        assert_eq!(snapshot.transport_ack.unwrap().ticket, ticket);
        assert_eq!(
            snapshot.transport_ack.unwrap().outcome,
            TransportOutcome::Accepted
        );
        assert!(snapshot.transport_settled(ticket));
        assert_eq!(snapshot.transport_stoppable, !pause);
        assert!(snapshot.playback.is_none());
        assert!(owner.source.is_none());
    }
}
#[test]
fn transport_chain_survives_mailbox_drain_boundary_and_nontransport_commands() {
    let sandbox = Sandbox::new("transport-drain-boundary");
    let mut owner = owner(&sandbox);
    owner.view.selected = Some(TrackId::new(1).unwrap());
    let app = tracked_app(&owner);
    let mut predecessor = None;
    for index in 0..ACTION_CAPACITY {
        predecessor = Some(app.try_play_pause(index % 2 == 1, 0, predecessor).unwrap());
    }
    for _ in 0..ACTION_CAPACITY {
        drain_one(&mut owner);
    }
    app.try_command(Command::Gain(0.5)).unwrap();
    let next = app.try_play_pause(false, 0, predecessor).unwrap();
    drain_one(&mut owner);
    drain_one(&mut owner);
    assert_eq!(
        app.snapshot().unwrap().transport_ack.unwrap().outcome,
        TransportOutcome::Accepted
    );
    assert!(app.snapshot().unwrap().transport_settled(next));
    assert_eq!(app.snapshot().unwrap().gain, 0.5);
}
#[test]
fn transport_rejection_noop_and_unrelated_supersession_are_explicit() {
    let sandbox = Sandbox::new("transport-outcomes");
    let mut owner = owner(&sandbox);
    let app = tracked_app(&owner);
    let missing = app.try_play_pause(false, 0, None).unwrap();
    drain_one(&mut owner);
    assert_eq!(
        app.snapshot().unwrap().transport_ack.unwrap().outcome,
        TransportOutcome::Rejected(TransportRejection::NoSelection)
    );
    assert!(app.snapshot().unwrap().transport_settled(missing));
    let noop = app.try_play_pause(true, 99, None).unwrap();
    drain_one(&mut owner);
    assert_eq!(
        app.snapshot().unwrap().transport_ack.unwrap().outcome,
        TransportOutcome::Accepted
    );
    owner.view.selected = Some(TrackId::new(1).unwrap());
    // A later non-central transport control invalidates both admission and
    // owner processing of a chain. Same-mode coalescing does not hide this.
    for make in [
        || Command::Pause,
        || Command::Mode(OutputMode::Shared),
        || Command::Next,
    ] {
        let stop = app.try_play_pause(true, 0, None).unwrap();
        let command = make();
        let coalesced = matches!(command, Command::Mode(_));
        app.try_command(command).unwrap();
        if coalesced {
            app.try_command(Command::Mode(OutputMode::Shared)).unwrap();
            assert_eq!(app.shared.commands.lock().unwrap().len(), 2);
        }
        assert_eq!(
            app.try_play_pause(false, 0, Some(stop)),
            Err(CommandAdmission::Superseded)
        );
        drain_one(&mut owner);
        drain_one(&mut owner);
        assert_eq!(
            app.snapshot().unwrap().transport_ack.unwrap().outcome,
            TransportOutcome::Superseded
        );
        assert!(app.snapshot().unwrap().transport_settled(stop));
    }
    let stale = app.try_play_pause(false, 0, None).unwrap();
    drain_one(&mut owner);
    assert_eq!(
        app.snapshot().unwrap().transport_ack.unwrap().outcome,
        TransportOutcome::Rejected(TransportRejection::Stale)
    );
    assert!(app.snapshot().unwrap().transport_settled(stale));
    assert!(noop.0 < stale.0);
}
#[test]
fn transport_predecessor_cannot_cross_unrelated_epoch_or_rejected_request() {
    let sandbox = Sandbox::new("transport-predecessor-guard");
    let mut owner = owner(&sandbox);
    let app = tracked_app(&owner);
    let stop = app.try_play_pause(true, 0, None).unwrap();
    drain_one(&mut owner);
    owner.retire(); // An owner terminal/navigation transition without admission.
    let play = app.try_play_pause(false, 0, Some(stop)).unwrap();
    drain_one(&mut owner);
    assert_eq!(
        app.snapshot().unwrap().transport_ack.unwrap().outcome,
        TransportOutcome::Rejected(TransportRejection::Stale)
    );
    app.try_play_pause(false, 0, Some(play)).unwrap();
    drain_one(&mut owner);
    assert_eq!(
        app.snapshot().unwrap().transport_ack.unwrap().outcome,
        TransportOutcome::Rejected(TransportRejection::Stale)
    );
}
#[test]
fn transport_terminal_publication_retires_admitted_horizon_and_clears_queued_work() {
    for state in [
        ApplicationState::Error,
        ApplicationState::Closing,
        ApplicationState::Closed,
    ] {
        let sandbox = Sandbox::new("transport-terminal");
        let mut owner = owner(&sandbox);
        let app = tracked_app(&owner);
        let ticket = app.try_play_pause(false, 0, None).unwrap();
        owner.view.state = state;
        owner.publish();
        let snapshot = app.snapshot().unwrap();
        assert!(snapshot.transport_settled(ticket));
        assert_eq!(
            snapshot.transport_ack.unwrap().outcome,
            TransportOutcome::Cancelled
        );
        assert!(!snapshot.transport_stoppable);
        assert!(app.shared.commands.lock().unwrap().is_empty());
        // Processing acknowledgment makes no claim about physical Stop.
        assert!(snapshot.playback.is_none());
    }
}
#[test]
fn transport_fatal_library_failure_cancels_pending_and_rejects_retry_play() {
    let sandbox = Sandbox::new("transport-library-terminal");
    let mut owner = owner(&sandbox);
    let app = tracked_app(&owner);
    let ticket = app.try_play_pause(false, 0, None).unwrap();
    owner.library_terminated("Generated fatal library failure".into());
    owner.publish();
    assert!(app.snapshot().unwrap().transport_settled(ticket));
    assert_eq!(
        app.snapshot().unwrap().transport_ack.unwrap().outcome,
        TransportOutcome::Cancelled
    );
    assert_eq!(
        owner.tracked_play_pause(false, true),
        TransportOutcome::Rejected(TransportRejection::Unavailable)
    );
}
#[test]
fn transport_stop_cancels_preparation_and_late_result_without_restarting() {
    let sandbox = Sandbox::new("transport-preparation-cancel");
    let mut owner = owner(&sandbox);
    let source = wav(&sandbox.paths.root().join("generated.wav"));
    let import = owner.library.try_import(&source.path).unwrap();
    let started = Instant::now();
    loop {
        while owner.library.try_result().is_some() {}
        let progress = owner.library.import_progress();
        if progress.request_id == import && progress.finished() && progress.completion_fence {
            assert_eq!(progress.errors, 0);
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    owner.view.selected = Some(TrackId::new(1).unwrap());
    let app = tracked_app(&owner);
    let play = app.try_play_pause(false, 0, None).unwrap();
    drain_one(&mut owner);
    assert!(
        owner.source.is_none(),
        "Play first queues asynchronous work"
    );
    let started = Instant::now();
    while owner.source.is_none() {
        owner.queue_tick();
        assert!(owner.view.error.is_none(), "{:?}", owner.view.error);
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    let epoch = owner.epoch;
    assert!(owner.source.is_some());
    let request = owner.source.as_ref().unwrap().request;
    assert_eq!(
        owner.source.as_ref().unwrap().track,
        owner.view.selected.unwrap()
    );
    // Dispatch the actual SQL lookup, but hold its original successful reply
    // until the newer control has cancelled this exact source epoch.
    let late_source = loop {
        owner.retries();
        if let Some(result) = owner.library.try_result() {
            if matches!(&result, LibraryResult::Source { request_id, source: Some(_), .. } if *request_id == request) {
                break result;
            }
            owner.result(result);
        }
        assert!(owner.view.error.is_none(), "{:?}", owner.view.error);
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    };
    let revision = owner.library.database_generation();
    let LibraryResult::Source {
        db_generation,
        source: Some(resolved),
        ..
    } = &late_source else {
        unreachable!()
    };
    assert_eq!(*db_generation, revision);
    assert_eq!(resolved.anchor.id(), owner.view.selected.unwrap());
    assert_eq!(resolved.path, source.path);
    assert!(!owner.source_retry);
    assert!(owner.preparation.cancel.is_none());
    assert!(owner.playback.is_none());
    let stop = app.try_play_pause(true, 0, Some(play)).unwrap();
    drain_one(&mut owner);
    assert!(owner.epoch > epoch);
    assert!(owner.source.is_none());
    owner.result(late_source);
    owner.prepared(Prepared {
        epoch,
        revision,
        result: Err("Late cancelled preparation"),
    });
    owner.publish();
    let snapshot = app.snapshot().unwrap();
    assert!(snapshot.transport_settled(stop));
    assert_eq!(
        snapshot.transport_ack.unwrap().outcome,
        TransportOutcome::Accepted
    );
    assert!(!snapshot.transport_stoppable);
    assert!(owner.source.is_none());
    assert!(owner.playback.is_none());
    assert!(snapshot.error.is_none());
    assert!(
        owner.preparation.cancel.is_none(),
        "late SQL reply cannot enqueue preparation"
    );
    assert!(owner.preparation.results.lock().unwrap().is_none());
}
#[test]
fn transport_output_unavailable_has_bounded_explicit_rejection() {
    let sandbox = Sandbox::new("transport-output-reject");
    let mut owner = owner(&sandbox);
    owner.view.selected = Some(TrackId::new(1).unwrap());
    owner
        .playback_join_failures
        .record(1, DeviceControlError::WorkerPanicked, None);
    let app = tracked_app(&owner);
    let ticket = app.try_play_pause(false, 0, None).unwrap();
    drain_one(&mut owner);
    let snapshot = app.snapshot().unwrap();
    assert!(snapshot.transport_settled(ticket));
    assert_eq!(
        snapshot.transport_ack.unwrap().outcome,
        TransportOutcome::Rejected(TransportRejection::Unavailable)
    );
    assert!(owner.source.is_none());
    assert!(snapshot.error.is_some());
}
#[test]
fn transport_top_level_panic_cancels_ticket_admitted_during_blocked_factory() {
    let sandbox = Sandbox::new("transport-top-panic");
    let path = sandbox.paths.root().join("generated.wav");
    wav(&path);
    let (entered, at_factory) = mpsc::sync_channel(1);
    let (release, released) = mpsc::sync_channel(1);
    let app = Application::spawn_with_factory(sandbox.paths.clone(), move |_, _| {
        entered.send(()).unwrap();
        released.recv_timeout(Duration::from_secs(10)).unwrap();
        panic!("injected tracked application factory panic");
    })
    .unwrap();
    wait_view(&app, |s| s.state == ApplicationState::Ready);
    submit(&app, Command::Import(path));
    let imported = wait_view(&app, |s| s.count == 1 && s.page.is_some());
    let id = imported.page.as_ref().unwrap().rows()[0].id();
    submit(
        &app,
        Command::Select {
            track: id,
            query_generation: imported.query_generation,
        },
    );
    let selected = wait_view(&app, |s| s.selected == Some(id));
    let first = loop {
        match app.try_play_pause(false, selected.transport_epoch, None) {
            Ok(ticket) => break ticket,
            Err(CommandAdmission::Busy) => thread::yield_now(),
            other => panic!("unexpected admission {other:?}"),
        }
    };
    at_factory.recv_timeout(Duration::from_secs(10)).unwrap();
    let pending = app.try_play_pause(true, 0, Some(first)).unwrap();
    release.send(()).unwrap();
    let started = Instant::now();
    while !app.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
    let snapshot = app.snapshot().unwrap();
    assert_eq!(snapshot.state, ApplicationState::Error);
    assert!(snapshot.transport_settled(pending));
    assert_eq!(
        snapshot.transport_ack.unwrap().outcome,
        TransportOutcome::Cancelled
    );
    assert!(!snapshot.transport_stoppable);
    assert_eq!(
        app.try_play_pause(false, 0, None),
        Err(CommandAdmission::Closed)
    );
    assert!(matches!(
        app.join(),
        Err(ApplicationCloseError::Shutdown(_))
    ));
}

pub(super) fn shared() -> Arc<Shared> {
    let work_pending = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(owner_wake::OwnerWake::new(work_pending.clone()));
    Arc::new(Shared {
        prepared_artwork:Mutex::new(None),
        active_boundary: Mutex::new(None),
        collections: Mutex::new(Default::default()),
        eq_live_fence: Arc::new(crate::playback::typed_transport::dsp::LiveFence::default()),
        commands: Mutex::new(VecDeque::with_capacity(ACTION_CAPACITY)),
        wake,
        work_pending,
        render_work_callback: std::sync::OnceLock::new(),
        eq_probe_epoch: Arc::new(AtomicU64::new(0)),
        closing: Arc::new(AtomicBool::new(false)),
        latest_action: AtomicU64::new(0),
        next_command: AtomicU64::new(0),
        queue_preparation: Mutex::new(None),
        latest_row: AtomicU64::new(0),
        latest_gain: AtomicU64::new(0),
        snapshot: Mutex::new(ApplicationSnapshot::default()),
        presentation: Mutex::new(None),
        presentation_speed: Mutex::new(None),
        presentation_preferences: Mutex::new(None),
        lyric_preferences: Mutex::new(None),
        metadata_save: Mutex::new(Default::default()),
        eq: Mutex::new(Default::default()),
        #[cfg(test)]
        metadata_write_gate: Arc::default(),
        field_mirror_test_gate: std::sync::OnceLock::new(),
        prepared_command_test_gate: Arc::default(),
        boundary_activation_test_gate: Arc::default(),
        count_stamp: Mutex::new(None),
        closing_publications: AtomicU64::new(0),
        gain_admission_gate: Arc::default(),
    })
}
pub(super) fn owner(sandbox: &Sandbox) -> Owner {
    owner_with_runtime(
        sandbox,
        crate::decoder_provider::OptionalRuntime::unavailable("Synthetic application unit tests"),
    )
}
pub(super) fn owner_with_runtime(
    sandbox: &Sandbox,
    runtime: Arc<crate::decoder_provider::OptionalRuntime>,
) -> Owner {
    let installation = Arc::new(InstallationGuard::acquire(&sandbox.paths).unwrap());
    let library = LibraryWorker::start_owned(sandbox.paths.clone(), installation.clone()).unwrap();
    let query = Query::new("first", Direction::Ascending).unwrap();
    let token = library.select_query(query.clone()).unwrap();
    let audio_engine =
        crate::playback::app_engine::start(library.playback_authority(), runtime).unwrap();
    library
        .install_technical_probe(audio_engine.handle().probe())
        .unwrap();
    let owner = Owner {
        queues: Default::default(),
        shared: shared(),
        audio_engine,
        audio_capture: None,
        automatic_settings: None,
        successor: None,
        successor_projection: None,
        pending_seek: None,
        playback_intent: PlaybackIntent::Paused,
        playback_operation: None,
        terminal_generation: 0,
        library,
        preparation: Preparation::new().unwrap(),
        playback: None,
        retiring: None,
        pending_start: None,
        engine_format: None,
        playback_factory: None,
        view: ApplicationSnapshot {
            state: ApplicationState::Ready,
            query_generation: token.generation(),
            ..Default::default()
        },
        query,
        token,
        frozen: None,
        selected_query: None,
        epoch: 0,
        action: 0,
        request: 0,
        source: None,
        navigation: None,
        source_retry: false,
        nav_retry: false,
        page_retry: false,
        viewport: None,
        viewport_inflight: None,
        count_retry: false,
        settled_count: None,
        count_reuse: None,
        eof_generation: None,
        selected_source: None,
        artwork_serial: 0,
        failure_seen: None,
        terminal_error_projection: None,
        teardown_seen: None,
        playback_join_failures: PlaybackJoinFailures::default(),
        paths: sandbox.paths.clone(),
        installation,
        maintenance: None,
        sources_dirty: false,
        source_window_waiting: None,
        source_confirm_waiting: None,
        metadata: Default::default(),
        settings_writer: Default::default(),
        eq_runtime: Default::default(),
        processing_resource_owners: Default::default(),
        lyrics: Default::default(),
    };
    owner
        .audio_engine
        .handle()
        .install_construction_gate(owner.eq_session_construction_gate())
        .unwrap();
    owner
}
fn wait_view(
    app: &Application,
    predicate: impl Fn(&ApplicationSnapshot) -> bool,
) -> ApplicationSnapshot {
    let started = Instant::now();
    loop {
        if let Some(view) = app.snapshot() {
            if predicate(&view) {
                return view;
            }
            assert_ne!(view.state, ApplicationState::Error, "{:?}", view.error);
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
}
fn submit(app: &Application, command: Command) {
    // The short accounting critical section can contend; preserve a command
    // when retried, as a real frontend does for transient Busy admission.
    let mut command = Some(command);
    let started = Instant::now();
    loop {
        if let Ok(mut queue) = app.shared.commands.try_lock() {
            let value = command.take().unwrap();
            let action = if value.fences_playback() {
                app.shared.latest_action.fetch_add(1, Ordering::AcqRel) + 1
            } else {
                0
            };
            queue.push_back((action, value));
            app.shared.wake.notify_one();
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
}
pub(super) fn wav(path: &std::path::Path) -> LibrarySource {
    let frames = 64u32;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + frames * 4).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&48000u32.to_le_bytes());
    bytes.extend_from_slice(&192000u32.to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(frames * 4).to_le_bytes());
    bytes.resize(44 + (frames * 4) as usize, 0);
    fs::write(path, bytes).unwrap();
    let source = import_source::identify(path).unwrap();
    let inspection = crate::decoder_provider::inspect(source.clone(), Default::default()).unwrap();
    let technical = crate::playback::session::source::facts(&source, &inspection).unwrap();
    LibrarySource {
        anchor: Anchor::new("a", TrackId::new(1).unwrap()).unwrap(),
        path: source.path,
        path_key: source.path_key,
        file_bytes: source.size,
        modified_ns: source.mtime_ns,
        sample_rate: 48000,
        channels: 2,
        duration_frames: Some(64),
        technical: technical.into(),
        title: "".into(),
        artist: "".into(),
    }
}

#[test]
fn mailbox_is_bounded_coalesces_and_close_bypasses_full_queue() {
    let app = Application {
        shared: shared(),
        owner: std::sync::Mutex::new((None, false)),
    };
    for value in 0..100 {
        app.try_command(Command::Gain(value as f64 / 100.0))
            .unwrap();
    }
    assert_eq!(app.shared.commands.lock().unwrap().len(), 1);
    for _ in 1..ACTION_CAPACITY {
        app.try_command(Command::Stop).unwrap();
    }
    assert_eq!(app.try_command(Command::Play), Err(CommandAdmission::Full));
    assert_eq!(
        app.try_command(Command::Gain(f64::NAN)),
        Err(CommandAdmission::Invalid)
    );
    let guard = app.shared.commands.lock().unwrap();
    assert_eq!(app.try_command(Command::Stop), Err(CommandAdmission::Busy));
    app.request_close();
    drop(guard);
    assert_eq!(
        app.try_command(Command::Play),
        Err(CommandAdmission::Closed)
    );
}

#[test]
fn gain_intent_admission_orders_legacy_and_tracked_gain_without_transport_fencing() {
    let app = Application {
        shared: shared(),
        owner: std::sync::Mutex::new((None, false)),
    };
    assert_eq!(app.try_gain(0.25), Ok(1));
    app.try_command(Command::Gain(0.5)).unwrap();
    assert_eq!(app.try_gain(0.75), Ok(3));
    let queue = app.shared.commands.lock().unwrap();
    assert_eq!(queue.len(), 1);
    assert!(
        matches!(queue.front(), Some((0, Command::AdmittedGain { gain, sequence: 3 })) if *gain == 0.75)
    );
    assert_eq!(app.shared.latest_action.load(Ordering::Acquire), 0);
    assert_eq!(app.shared.latest_gain.load(Ordering::Acquire), 3);
}

#[test]
fn gain_intent_rejection_and_exhaustion_preserve_the_previous_admitted_payload() {
    let app = Application {
        shared: shared(),
        owner: std::sync::Mutex::new((None, false)),
    };
    for gain in [f64::NAN, -0.1, 1.1] {
        assert_eq!(app.try_gain(gain), Err(CommandAdmission::Invalid));
    }
    assert_eq!(app.shared.latest_gain.load(Ordering::Acquire), 0);
    for _ in 0..ACTION_CAPACITY {
        app.try_command(Command::Stop).unwrap();
    }
    assert_eq!(app.try_gain(0.5), Err(CommandAdmission::Full));
    app.shared.commands.lock().unwrap().clear();
    assert_eq!(app.try_gain(0.25), Ok(1));
    {
        let _queue = app.shared.commands.lock().unwrap();
        assert_eq!(app.try_gain(0.75), Err(CommandAdmission::Busy));
    }
    assert_eq!(
        app.try_command(Command::AdmittedGain {
            gain: 0.5,
            sequence: 99
        }),
        Err(CommandAdmission::Invalid)
    );
    app.shared.latest_gain.store(u64::MAX, Ordering::Release);
    assert_eq!(app.try_gain(0.75), Err(CommandAdmission::Closed));
    {
        let queue = app.shared.commands.lock().unwrap();
        assert_eq!(queue.len(), 1);
        assert!(
            matches!(queue.front(), Some((0, Command::AdmittedGain { gain, sequence: 1 })) if *gain == 0.25)
        );
    }
    app.request_close();
    assert_eq!(app.try_gain(0.75), Err(CommandAdmission::Closed));
}

#[test]
fn gain_intent_owner_ack_is_preference_processing_even_on_control_error() {
    let sandbox = Sandbox::new("gain-intent-control-error");
    let mut owner = owner(&sandbox);
    let error = apply_gain_preference(&mut owner.view, 0.75, 7, |gain| {
        assert_eq!(gain, 0.75);
        Err(DeviceControlError::Closed)
    })
    .unwrap_err();
    owner.fail(&error.to_string());
    owner.publish();
    let snapshot = owner.shared.snapshot.lock().unwrap();
    assert_eq!(snapshot.gain, 0.75);
    assert_eq!(snapshot.gain_processed, 7);
    assert!(snapshot.error.as_deref().unwrap().contains("Closed"));
    assert!(snapshot.playback.is_none());
}

#[test]
fn gain_intent_processed_watermark_follows_actual_owner_command_and_library_failure() {
    let sandbox = Sandbox::new("gain-intent-owner");
    let mut owner = owner(&sandbox);
    owner.view.library_failure = Some("Generated library failure".into());
    owner.view.state = ApplicationState::Error;
    let app = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let sequence = app.try_gain(0.5).unwrap();
    assert_eq!(owner.view.gain_processed, 0, "Admission is not processing");
    let (action, command) = app.shared.commands.lock().unwrap().pop_front().unwrap();
    owner.process_command(action, command);
    assert_eq!(owner.view.gain, 0.5);
    assert_eq!(owner.view.gain_processed, sequence);
    assert_eq!(owner.view.state, ApplicationState::Error);
    assert!(owner.view.library_failure.is_some());
    assert!(owner.playback.is_none());
}

#[test]
fn exclusive_choice_coalesces_and_fences_without_unbounded_mailbox_growth() {
    let app = Application {
        shared: shared(),
        owner: std::sync::Mutex::new((None, false)),
    };
    for index in 0..100 {
        app.try_command(Command::ExclusiveFormat(if index % 2 == 0 {
            ExclusiveFormat::Pcm24
        } else {
            ExclusiveFormat::Pcm24In32
        }))
        .unwrap();
    }
    assert_eq!(app.shared.commands.lock().unwrap().len(), 1);
    assert_eq!(app.shared.latest_action.load(Ordering::Acquire), 100);
}

#[test]
fn shutdown_phase_failures_retain_first_error_and_unicode_with_fixed_bound() {
    let sandbox = Sandbox::new("application-close-errors-bound");
    let mut owner = owner(&sandbox);
    for phase in [
        "Playback owner",
        "Source owner",
        "Library owner",
        "Settings save",
    ] {
        owner.fail_shutdown(phase, &"音".repeat(1000));
    }
    let error = owner.view.shutdown_error.as_deref().unwrap();
    for phase in [
        "Playback owner",
        "Source owner",
        "Library owner",
        "Settings save",
    ] {
        assert!(error.contains(phase));
    }
    assert!(error.len() <= 2048);
    assert!(Arc::ptr_eq(
        owner.view.error.as_ref().unwrap(),
        owner.view.shutdown_error.as_ref().unwrap()
    ));
}
#[test]
fn source_and_preparation_results_are_fenced_before_newer_play_is_drained() {
    let sandbox = Sandbox::new("application-stale-play");
    let mut owner = owner(&sandbox);
    let id = TrackId::new(1).unwrap();
    owner.view.selected = Some(id);
    owner.resolve(id);
    let old_request = owner.source.as_ref().unwrap().request;
    owner.source_retry = false;
    // New Play is already admitted, but command processing has not run yet.
    // A different explicit target supersedes preparation; same-target Play
    // is now deliberately idempotent rather than a restart command.
    owner.view.selected = Some(TrackId::new(2).unwrap());
    owner.shared.latest_action.store(1, Ordering::Release);
    owner.result(LibraryResult::Source {
        request_id: old_request,
        db_generation: 0,
        source: None,
    });
    owner.prepared(Prepared {
        epoch: owner.epoch,
        revision: 0,
        result: Err("obsolete"),
    });
    assert!(owner.view.error.is_none());
    assert!(owner.source.is_some());
    owner.action = 1;
    assert_eq!(owner.play_selected_outcome(), TransportOutcome::Accepted);
    assert_eq!(owner.playback_intent, PlaybackIntent::Playing);
    assert!(owner.source_retry);
    assert_eq!(owner.source.as_ref().unwrap().request, old_request);
    assert!(owner.playback.is_none());
}

fn prepared_hook_successor(owner: &mut Owner, request: u64) {
    owner.successor = Some(PendingSuccessor {
        action: owner.action,
        epoch: owner.epoch,
        request,
        track: Some(TrackId::new(1).unwrap()),
        retry: false,
    });
}

#[test]
fn interaction_prepared_hook_disabled_retains_original_legacy_error_path() {
    let sandbox = Sandbox::new("prepared-hook-disabled");
    let mut owner = owner(&sandbox);
    owner.use_legacy_raw_source_fixture();
    prepared_hook_successor(&mut owner, 1);
    owner.prepared(Prepared {
        epoch: owner.epoch,
        revision: owner.library.database_generation(),
        result: Err("Original disabled preparation error"),
    });
    assert!(
        owner
            .view
            .error
            .as_deref()
            .unwrap()
            .contains("Original disabled preparation error")
    );
    assert!(owner.successor.is_none());
    assert!(owner.playback.is_none());
    tracked_app(&owner).request_close();
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
}

#[test]
fn interaction_prepared_hook_enabled_transfers_result_before_legacy_handling() {
    let sandbox = Sandbox::new("prepared-hook-enabled");
    let mut owner = owner(&sandbox);
    owner.enable_queue_boundary_runtime(); // This synthetic Owner selects the Queue route explicitly.
    prepared_hook_successor(&mut owner, 1);
    owner.prepared(Prepared {
        epoch: owner.epoch,
        revision: owner.library.database_generation(),
        result: Err("Retained original preparer result"),
    });
    assert!(
        owner.view.error.is_none(),
        "The Queue owns this result before legacy error handling"
    );
    assert!(owner.successor.is_none());
    assert!(owner.playback.is_none());
    // The existing Queue port's duplicate discriminator proves that the first
    // exact result remains owned. No second result can replace it or fall into
    // legacy handoff. No source, decoder facts or physical output is invented.
    prepared_hook_successor(&mut owner, 2);
    owner.prepared(Prepared {
        epoch: owner.epoch,
        revision: owner.library.database_generation(),
        result: Err("Duplicate must not enter legacy handling"),
    });
    let error = owner.view.error.as_deref().unwrap();
    assert!(error.contains("duplicate unadmitted successor preparation"));
    assert!(!error.contains("Duplicate must not enter legacy handling"));
    assert!(owner.successor.is_none());
    assert!(owner.playback.is_none());
    tracked_app(&owner).request_close();
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
}

#[test]
fn interaction_prepared_hook_original_action_close_revision_and_epoch_guards_precede_transfer() {
    for case in 0..4 {
        let sandbox = Sandbox::new("prepared-hook-original-guards");
        let mut owner = owner(&sandbox);
        owner.enable_queue_boundary_runtime();
        prepared_hook_successor(&mut owner, 1);
        owner.prepared(Prepared {
            epoch: owner.epoch,
            revision: owner.library.database_generation(),
            result: Err("First retained result"),
        });
        assert!(owner.view.error.is_none());
        prepared_hook_successor(&mut owner, 2);
        let mut epoch = owner.epoch;
        let mut revision = owner.library.database_generation();
        match case {
            0 => tracked_app(&owner).try_command(Command::Pause).unwrap(),
            1 => tracked_app(&owner).request_close(),
            2 => revision = revision.checked_add(1).unwrap(),
            3 => epoch = epoch.checked_add(1).unwrap(),
            _ => unreachable!(),
        }
        owner.prepared(Prepared {
            epoch,
            revision,
            result: Err("Stale result must not transfer"),
        });
        assert!(
            owner.view.error.is_none(),
            "Original guard must precede the Queue duplicate/error path: case {case}"
        );
        assert!(owner.successor.is_some());
        assert_eq!(owner.successor.as_ref().unwrap().retry, case == 2);
        assert!(owner.playback.is_none());
        tracked_app(&owner).request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
}
#[test]
fn ignored_mode_and_stale_selection_fences_leave_bounded_retry_intent() {
    let sandbox = Sandbox::new("application-noop-fence");
    let mut owner = owner(&sandbox);
    let id = TrackId::new(1).unwrap();
    owner.view.selected = Some(id);
    owner.resolve(id);
    owner.source_retry = false;
    let request = owner.source.as_ref().unwrap().request;
    owner.shared.latest_action.store(1, Ordering::Release);
    owner.result(LibraryResult::Source {
        request_id: request,
        db_generation: 0,
        source: None,
    });
    assert!(owner.source_retry);
    owner.action = 1;
    owner.command(Command::Mode(OutputMode::Shared));
    let mode_refusal = owner.view.error.clone().unwrap();
    assert!(mode_refusal.starts_with("Edit Audio settings and Save"));
    assert!(owner.source_retry);
    assert_eq!(owner.source.as_ref().unwrap().request, request);
    owner.source_retry = false;
    owner.shared.latest_action.store(2, Ordering::Release);
    owner.result(LibraryResult::Source {
        request_id: request,
        db_generation: 0,
        source: None,
    });
    assert!(owner.source_retry);
    owner.action = 2;
    owner.command(Command::Select {
        track: id,
        query_generation: 99,
    });
    assert!(owner.source_retry);
    assert_eq!(owner.view.selected, Some(id));
    assert_eq!(owner.source.as_ref().unwrap().request, request);
    assert!(Arc::ptr_eq(owner.view.error.as_ref().unwrap(), &mode_refusal));
}
#[test]
fn final_preparation_fence_preserves_target_during_noop_action_and_revision_change() {
    let sandbox = Sandbox::new("application-final-fence");
    let mut owner = owner(&sandbox);
    let target = TrackId::new(2).unwrap();
    owner.view.selected = Some(TrackId::new(1).unwrap());
    owner.resolve(target);
    owner.source_retry = false;
    let epoch = owner.epoch;
    let request = owner.source.as_ref().unwrap().request;
    // Model admission during the old Exclusive owner's asynchronous close/join.
    owner.shared.latest_action.store(1, Ordering::Release);
    assert!(!owner.preparation_fence(epoch, 0));
    assert!(owner.source_retry);
    assert_eq!(owner.source.as_ref().unwrap().track, target);
    assert_eq!(owner.source.as_ref().unwrap().request, request);
    owner.action = 1;
    owner.command(Command::Mode(OutputMode::Shared));
    owner.source_retry = false;
    assert!(!owner.preparation_fence(epoch, 99));
    assert!(owner.source_retry);
    assert_eq!(owner.source.as_ref().unwrap().track, target);
    assert!(owner.preparation_fence(epoch, 0));
    owner.command(Command::Stop);
    assert!(!owner.preparation_fence(epoch, 0));
}
#[test]
fn newer_stop_selection_and_close_retire_prepared_source_without_autoplay() {
    let sandbox = Sandbox::new("application-stale-stop");
    let mut owner = owner(&sandbox);
    let id = TrackId::new(1).unwrap();
    owner.view.selected = Some(id);
    owner.resolve(id);
    let epoch = owner.epoch;
    owner.command(Command::Stop);
    owner.prepared(Prepared {
        epoch,
        revision: 0,
        result: Err("obsolete"),
    });
    assert!(owner.playback.is_none());
    assert!(owner.source.is_none());
    assert!(owner.view.error.is_none());
    owner.resolve(id);
    owner.shared.closing.store(true, Ordering::Release);
    owner.prepared(Prepared {
        epoch: owner.epoch,
        revision: 0,
        result: Err("obsolete"),
    });
    assert!(owner.playback.is_none());
    assert!(owner.view.error.is_none());
}
#[test]
fn play_pause_toggle_retires_pending_source_and_fences_late_preparation() {
    let sandbox = Sandbox::new("ui-toggle-pending");
    let mut owner = owner(&sandbox);
    let target = TrackId::new(1).unwrap();
    owner.view.selected = Some(target);
    let app = tracked_app(&owner);
    owner.publish();
    app.try_command(Command::PlayPause {
        pause: false,
        expected_epoch: owner.epoch,
    })
    .unwrap();
    drain_one(&mut owner);
    let epoch = owner.epoch;
    assert!(owner.transport_stoppable());
    owner.publish();
    assert!(owner.shared.snapshot.lock().unwrap().transport_stoppable);
    app.try_command(Command::PlayPause {
        pause: true,
        expected_epoch: epoch,
    })
    .unwrap();
    drain_one(&mut owner);
    assert!(!owner.transport_stoppable());
    assert!(owner.source.is_none());
    assert!(owner.epoch > epoch);
    owner.prepared(Prepared {
        epoch,
        revision: 0,
        result: Err("retired preparation"),
    });
    assert!(owner.playback.is_none());
    assert!(owner.view.error.is_none());
    app.try_command(Command::PlayPause {
        pause: false,
        expected_epoch: epoch,
    })
    .unwrap();
    drain_one(&mut owner);
    assert!(
        owner.source.is_none(),
        "A stale Play cannot revive stopped preparation"
    );
    app.try_command(Command::PlayPause {
        pause: true,
        expected_epoch: epoch,
    })
    .unwrap();
    drain_one(&mut owner);
    assert!(owner.source.is_none(), "A stale Stop never turns into Play");
}

#[test]
fn motion_preference_final_slot_and_restoration_survive_close() {
    let sandbox = Sandbox::new("ui-motion-final-slot");
    settings::save_settings(
        &sandbox.paths,
        &Settings {
            motion_speed: settings::MotionSpeed::VeryFast,
            ..Settings::default()
        },
    )
    .unwrap();
    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    assert_eq!(
        wait_view(&app, |v| v.state == ApplicationState::Ready).motion_speed,
        settings::MotionSpeed::VeryFast
    );
    app.set_motion_speed(settings::MotionSpeed::Disabled);
    app.request_close();
    wait_view(&app, |v| v.state == ApplicationState::Closed);
    app.join().unwrap();
    assert_eq!(
        settings::load_settings(&sandbox.paths)
            .unwrap()
            .motion_speed,
        settings::MotionSpeed::Disabled
    );
}
#[test]
fn source_lookup_retries_retired_read_and_keeps_frozen_query() {
    let sandbox = Sandbox::new("application-source-revision");
    let mut owner = owner(&sandbox);
    let id = TrackId::new(1).unwrap();
    owner.view.selected = Some(id);
    owner.resolve(id);
    owner.query = Query::new("later", Direction::Descending).unwrap();
    assert_eq!(owner.source.as_ref().unwrap().query.search(), "first");
    owner.source_retry = false;
    owner.result(LibraryResult::NavigationRetired {
        request_id: owner.source.as_ref().unwrap().request,
        db_generation: owner.library.database_generation(),
        current_db_generation: owner.library.database_generation(),
    });
    assert!(owner.source_retry);
    assert!(owner.view.error.is_none());
    owner.frozen = Some((
        Query::new("frozen", Direction::Ascending).unwrap(),
        Anchor::new("a", id).unwrap(),
    ));
    let next = TrackId::new(2).unwrap();
    owner.resolve(next);
    assert_eq!(owner.source.as_ref().unwrap().track, next);
    assert_eq!(owner.source.as_ref().unwrap().query.search(), "frozen");
    assert_eq!(owner.view.selected, Some(id)); // changes only when source accepted
}
#[test]
fn generated_source_checks_database_identity_hints_and_retains_read_only_pin() {
    let sandbox = Sandbox::new("application-source-pin");
    let source = wav(&sandbox.paths.root().join("generated-曲.wav"));
    let cancel = AtomicBool::new(false);
    let (format, pin, _labels) = prepare(&source, &cancel).unwrap();
    assert_eq!(format.total_frames, 64);
    assert_eq!(format.bits_per_sample, 16);
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(&source.path)
            .is_err()
    );
    drop(pin);
    let mut changed = source;
    changed.file_bytes += 1;
    assert!(prepare(&changed, &cancel).is_err());
    cancel.store(true, Ordering::Release);
    assert!(prepare(&changed, &cancel).is_err());
}
#[test]
fn actual_library_source_resolution_is_revision_stamped_and_retired_after_import() {
    let sandbox = Sandbox::new("application-worker-source");
    let source = wav(&sandbox.paths.root().join("generated.wav"));
    let library = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let mut audio_engine = crate::playback::app_engine::start(
        library.playback_authority(),
        crate::decoder_provider::OptionalRuntime::unavailable("Source identity unit control"),
    )
    .unwrap();
    library
        .install_technical_probe(audio_engine.handle().probe())
        .unwrap();
    library.try_import(&source.path).unwrap();
    let started = Instant::now();
    while !library.import_progress().finished() || !library.import_progress().completion_fence {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(library.import_progress().errors, 0);
    let id = TrackId::new(1).unwrap();
    library.try_source(id, 41).unwrap();
    let resolved = loop {
        if let Some(LibraryResult::Source {
            request_id: 41,
            db_generation,
            source: Some(source),
        }) = library.try_result()
        {
            assert_eq!(db_generation, library.database_generation());
            break source;
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(resolved.path, source.path);
    assert_eq!(resolved.path_key, source.path_key);
    assert_eq!(resolved.file_bytes, source.file_bytes);
    let prior = library.metrics().completed_requests;
    library.try_source(id, 42).unwrap();
    while library.metrics().completed_requests == prior {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
    let second = wav(&sandbox.paths.root().join("second.wav"));
    library.try_import(&second.path).unwrap();
    while !library.import_progress().finished() || !library.import_progress().completion_fence {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(1));
    }
    assert!(matches!(
        library.try_result(),
        Some(LibraryResult::NavigationRetired { request_id: 42, .. })
    ));
    assert!(audio_engine.join());
    library.shutdown().unwrap();
}
#[test]
fn eof_advances_exactly_once_after_actual_ended_state_per_generation() {
    let mut snapshot = DeviceSnapshot {
        generation: 7,
        source_session: 1,
        duration_frames: None,
        source_sample_rate: 44100,
        device_generation: 0,
        state: DeviceState::Draining,
        position_frames: 64,
        played_position_frames: 64,
        requested_position_frames: None,
        preparation: None,
        seek_available: true,
        clock_available: true,
        output_stop_acknowledged: true,
        worker_completed: true,
        failure: None,
        teardown_failure: None,
        output: None,
        silent_frames: 0,
        starvation_frames: 0,
        padding_frames: 0,
        submitted_content_frames: 64,
    };
    let mut seen = None;
    assert!(!take_eof(&mut seen, &snapshot, true));
    snapshot.state = DeviceState::Ended;
    assert!(!take_eof(&mut seen, &snapshot, false));
    assert!(take_eof(&mut seen, &snapshot, true));
    assert!(!take_eof(&mut seen, &snapshot, true));
    snapshot.generation = 8;
    assert!(take_eof(&mut seen, &snapshot, true));
}
#[test]
fn repeated_playback_failure_keeps_same_bounded_error_identity() {
    let sandbox = Sandbox::new("application-error-once");
    let mut owner = owner(&sandbox);
    let mut snapshot = DeviceSnapshot {
        generation: 7,
        source_session: 1,
        duration_frames: None,
        source_sample_rate: 44100,
        device_generation: 0,
        state: DeviceState::Error,
        position_frames: 0,
        played_position_frames: 0,
        requested_position_frames: None,
        preparation: None,
        seek_available: true,
        clock_available: true,
        output_stop_acknowledged: true,
        worker_completed: true,
        failure: Some(DeviceFailure::Conversion),
        teardown_failure: None,
        output: None,
        silent_frames: 0,
        starvation_frames: 0,
        padding_frames: 0,
        submitted_content_frames: 0,
    };
    owner.observe_failure(&snapshot);
    let first = owner.view.error.clone().unwrap();
    owner.observe_failure(&snapshot);
    assert!(Arc::ptr_eq(&first, owner.view.error.as_ref().unwrap()));
    snapshot.generation = 8;
    owner.observe_failure(&snapshot);
    assert!(!Arc::ptr_eq(&first, owner.view.error.as_ref().unwrap()));
    owner.command(Command::Mode(OutputMode::Exclusive));
    owner.view.error = None;
    // A new engine's local generation can reuse its predecessor's number.
    snapshot.generation = 7;
    owner.observe_failure(&snapshot);
    assert!(owner.view.error.is_some());
    assert!(!Arc::ptr_eq(&first, owner.view.error.as_ref().unwrap()));
}
#[test]
fn seek_policy_rejects_stop_error_navigation_old_track_and_old_generation() {
    let mut snapshot = DeviceSnapshot {
        generation: 7,
        source_session: 1,
        duration_frames: None,
        source_sample_rate: 44100,
        device_generation: 0,
        state: DeviceState::Playing,
        position_frames: 12,
        played_position_frames: 12,
        requested_position_frames: None,
        preparation: None,
        seek_available: true,
        clock_available: true,
        output_stop_acknowledged: false,
        worker_completed: false,
        failure: None,
        teardown_failure: None,
        output: None,
        silent_frames: 0,
        starvation_frames: 0,
        padding_frames: 0,
        submitted_content_frames: 12,
    };
    let id = TrackId::new(1).unwrap();
    let other = TrackId::new(2).unwrap();
    assert!(seek_is_current(&snapshot, Some(id), id, 7, 1, true));
    snapshot.state = DeviceState::Paused;
    assert!(seek_is_current(&snapshot, Some(id), id, 7, 1, true));
    for state in [
        DeviceState::Stopped,
        DeviceState::Error,
        DeviceState::DeviceLost,
        DeviceState::Ended,
        DeviceState::Closing,
        DeviceState::Closed,
    ] {
        snapshot.state = state;
        assert!(!seek_is_current(&snapshot, Some(id), id, 7, 1, true));
    }
    for state in [
        DeviceState::Opening,
        DeviceState::StoppingIO,
        DeviceState::Draining,
    ] {
        snapshot.state = state;
        assert!(seek_is_current(&snapshot, Some(id), id, 7, 1, true));
        snapshot.seek_available = false;
        assert!(!seek_is_current(&snapshot, Some(id), id, 7, 1, true));
        snapshot.seek_available = true;
    }
    snapshot.state = DeviceState::Playing;
    assert!(!seek_is_current(&snapshot, Some(other), id, 7, 1, true));
    assert!(!seek_is_current(&snapshot, Some(id), id, 6, 1, true));
    assert!(!seek_is_current(&snapshot, Some(id), id, 7, 1, false));
    assert!(!seek_is_current(&snapshot, Some(id), id, 7, 2, true));
    snapshot.source_session = 2; // Same track/generation, recreated owner.
    assert!(!seek_is_current(&snapshot, Some(id), id, 7, 1, true));
}
#[test]
fn terminal_page_errors_have_generation_and_clear_on_new_page_request() {
    let sandbox = Sandbox::new("application-page-error");
    let mut owner = owner(&sandbox);
    let generation = owner.view.query_generation;
    let request = owner.page_request(0);
    owner.viewport_inflight = Some(request);
    owner.result(LibraryResult::PageFailure {
        stamp: request.stamp,
        offset: 0,
        error: crate::worker::LibraryError::InvalidOffset,
    });
    assert_eq!(owner.view.page_error_generation, Some(generation));
    owner.command(Command::Page {
        offset: 128,
        query_generation: generation,
    });
    assert_eq!(owner.view.page_error_generation, None);
    assert!(owner.view.query_generation > generation);
    owner.result(LibraryResult::PageFailure {
        stamp: request.stamp,
        offset: 0,
        error: crate::worker::LibraryError::InvalidOffset,
    });
    assert_eq!(owner.view.page_error_generation, None);
}
#[test]
fn async_initial_page_page_step_and_import_refresh_publish_matching_stamps() {
    let sandbox = Sandbox::new("application-pages");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 260).unwrap();
    db.close().unwrap();
    let source = wav(&sandbox.paths.root().join("generated.wav"));
    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    let initial = wait_view(&app, |v| v.page.is_some() && v.count == 260);
    assert!(initial.playback.is_none());
    assert_eq!(initial.gain, 0.6);
    assert_eq!(
        initial.page.as_ref().unwrap().stamp().query_generation,
        initial.query_generation
    );
    let old_generation = initial.query_generation;
    drop(initial);
    submit(
        &app,
        Command::Page {
            offset: 128,
            query_generation: old_generation,
        },
    );
    let page = wait_view(&app, |v| {
        v.page_offset == 128 && v.query_generation > old_generation && v.page.is_some()
    });
    assert_eq!(
        page.page.as_ref().unwrap().stamp().query_generation,
        page.query_generation
    );
    assert_eq!(page.page.as_ref().unwrap().rows().len(), 128);
    let prior = page.query_generation;
    drop(page);
    submit(&app, Command::Import(source.path));
    let imported = wait_view(&app, |v| {
        v.count == 261 && v.query_generation > prior && v.page.is_some()
    });
    assert_eq!(
        imported.page.as_ref().unwrap().stamp().query_generation,
        imported.query_generation
    );
    assert_eq!(
        imported.page.as_ref().unwrap().stamp().db_generation,
        imported.database_generation
    );
    assert!(imported.playback.is_none());
    drop(imported);
    app.request_close();
    wait_view(&app, |v| v.state == ApplicationState::Closed);
    let started = Instant::now();
    while !app.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    app.join().unwrap();
}
#[test]
fn gain_close_batch_keeps_latest_accepted_gain_without_draining_transport() {
    let sandbox = Sandbox::new("gain-close-held");
    let mut owner = owner(&sandbox);
    owner.view.gain = 0.2;
    owner.view.selected = Some(TrackId::new(1).unwrap());
    let original_mode = owner.view.requested_mode;
    assert_eq!(original_mode, OutputMode::Shared);
    let created = Arc::new(AtomicU64::new(0));
    let observed = created.clone();
    owner.playback_factory = Some(Box::new(move |_, _| {
        observed.fetch_add(1, Ordering::Relaxed);
        panic!("Close must not execute queued Play");
    }));
    // Admit against a held owner so Close deterministically wins the next turn.
    let frontend = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    frontend.try_command(Command::Gain(0.31)).unwrap();
    frontend.try_command(Command::Play).unwrap();
    // A missing source cannot prove Play was skipped. Mode provides an
    // independent state-change oracle even when no playback owner is created.
    frontend
        .try_command(Command::Mode(OutputMode::Exclusive))
        .unwrap();
    frontend.try_command(Command::Gain(0.87)).unwrap();
    frontend.request_close();
    assert_eq!(
        frontend.try_command(Command::Gain(0.99)),
        Err(CommandAdmission::Closed)
    );
    let (app, _) = super::settled_count_tests::launch(owner);
    let closed = wait_view(&app, |v| v.state == ApplicationState::Closed);
    assert_eq!(closed.gain, 0.87);
    assert_eq!(closed.gain_processed, 2);
    assert_eq!(closed.requested_mode, original_mode);
    assert!(closed.playback.is_none());
    assert!(closed.shutdown_error.is_none());
    let started = Instant::now();
    while !app.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    app.join().unwrap();
    assert_eq!(created.load(Ordering::Relaxed), 0);
    assert_eq!(
        settings::load_settings(&sandbox.paths)
            .unwrap()
            .volume_percent,
        87
    );
}

#[test]
fn gain_close_batch_concurrent_cutoff_keeps_admitted_gain_and_rejects_later_updates() {
    let sandbox = Sandbox::new("gain-close-cutoff");
    let mut owner = owner(&sandbox);
    owner.view.gain = 0.2;
    let gate = owner.shared.gain_admission_gate.clone();
    let frontend = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let admitted = thread::scope(|scope| {
        // Hold drops before the scoped thread is joined on assertion unwind.
        let hold = gate.arm();
        let admission = scope.spawn(|| frontend.try_command(Command::Gain(0.73)));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !gate.reached.load(Ordering::Acquire) {
            assert!(
                Instant::now() < deadline,
                "Gain admission did not reach cutoff"
            );
            thread::yield_now();
        }
        // The writer holds commands and has passed the actual closing check,
        // but has not enqueued or returned. Close must not wait for that mutex.
        assert!(!admission.is_finished());
        frontend.request_close();
        assert!(frontend.shared.closing.load(Ordering::Acquire));
        assert_eq!(
            frontend.try_command(Command::Gain(0.99)),
            Err(CommandAdmission::Closed)
        );
        assert!(!admission.is_finished());
        drop(hold);
        admission.join().unwrap()
    });
    assert_eq!(admitted, Ok(()));
    assert_eq!(
        frontend.try_command(Command::Gain(0.91)),
        Err(CommandAdmission::Closed)
    );
    // Run the original owner only after the admitted writer completes. Its
    // graceful Close must preserve that pre-cutoff intent without running Play.
    let (app, _) = super::settled_count_tests::launch(owner);
    let closed = wait_view(&app, |v| v.state == ApplicationState::Closed);
    assert_eq!(closed.gain, 0.73);
    assert_eq!(closed.gain_processed, 1);
    assert_eq!(closed.requested_mode, OutputMode::Shared);
    assert!(closed.playback.is_none() && closed.shutdown_error.is_none());
    let started = Instant::now();
    while !app.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    app.join().unwrap();
    assert_eq!(
        settings::load_settings(&sandbox.paths)
            .unwrap()
            .volume_percent,
        73
    );
}

#[test]
fn gain_close_batch_rejected_updates_do_not_replace_processed_gain() {
    let sandbox = Sandbox::new("gain-close-rejected");
    let mut owner = owner(&sandbox);
    owner.command(Command::Gain(0.42));
    let frontend = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    assert_eq!(
        frontend.try_command(Command::Gain(f64::NAN)),
        Err(CommandAdmission::Invalid)
    );
    for _ in 0..ACTION_CAPACITY {
        frontend.try_command(Command::Stop).unwrap();
    }
    assert_eq!(
        frontend.try_command(Command::Gain(0.88)),
        Err(CommandAdmission::Full)
    );
    frontend.request_close();
    assert_eq!(
        frontend.try_command(Command::Gain(0.93)),
        Err(CommandAdmission::Closed)
    );
    let (app, _) = super::settled_count_tests::launch(owner);
    let closed = wait_view(&app, |v| v.state == ApplicationState::Closed);
    assert_eq!(closed.gain, 0.42);
    assert!(closed.playback.is_none() && closed.shutdown_error.is_none());
    let started = Instant::now();
    while !app.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    app.join().unwrap();
    assert_eq!(
        settings::load_settings(&sandbox.paths)
            .unwrap()
            .volume_percent,
        42
    );
}

#[test]
fn closing_batch_seeded_ready_without_play_joins_actual_owners() {
    let sandbox = Sandbox::new("closing-batch-seeded");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1002).unwrap();
    db.close().unwrap();
    let saved = Settings {
        volume_percent: 1,
        window: settings::WindowGeometry {
            width: 1000,
            height: 900,
            maximized: false,
        },
        motion_speed: settings::MotionSpeed::Disabled,
        ..Settings::default()
    };
    settings::save_settings(&sandbox.paths, &saved).unwrap();
    let factories = Arc::new(AtomicU64::new(0));
    let observed = factories.clone();
    let app = Application::spawn_with_factory(sandbox.paths.clone(), move |_, _| {
        observed.fetch_add(1, Ordering::Relaxed);
        panic!("Ready-to-close without Play must not create a playback owner");
    })
    .unwrap();
    let ready = wait_view(&app, |v| {
        v.state == ApplicationState::Ready && v.count == 1002 && v.page.is_some()
    });
    assert_eq!(ready.gain, 0.01);
    assert_eq!(ready.window_geometry, saved.window);
    assert_eq!(ready.motion_speed, saved.motion_speed);
    assert!(ready.playback.is_none() && !ready.transport_stoppable);
    assert_eq!(ready.import.request_id, 0);
    assert_eq!(
        ready.page.as_ref().unwrap().stamp(),
        PageStamp {
            query_generation: ready.query_generation,
            db_generation: ready.database_generation,
        }
    );
    drop(ready);
    app.request_close();
    let closed = wait_view(&app, |v| v.state == ApplicationState::Closed);
    assert!(closed.playback.is_none());
    assert!(
        closed.shutdown_error.is_none(),
        "{:?}",
        closed.shutdown_error
    );
    drop(closed);
    // A Closed snapshot alone does not establish thread exit or owner joining.
    let started = Instant::now();
    while !app.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    assert!(app.owner.lock().unwrap().0.as_ref().unwrap().is_finished());
    app.join().unwrap();
    assert_eq!(factories.load(Ordering::Relaxed), 0);
    assert_eq!(settings::load_settings(&sandbox.paths).unwrap(), saved);
    // The original installation owner must also have released its lock.
    drop(InstallationGuard::acquire(&sandbox.paths).unwrap());
}

#[test]
fn portable_settings_restore_saved_gain_without_autoplay_and_save_on_close() {
    let sandbox = Sandbox::new("application-settings");
    let presentation = settings::PresentationSettings {
        color_theme: settings::ColorTheme::Dark,
        ..Default::default()
    };
    settings::save_settings(
        &sandbox.paths,
        &Settings {
            volume_percent: 100,
            ..Settings::default()
        },
    )
    .unwrap();
    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    let ready = wait_view(&app, |v| v.state == ApplicationState::Ready);
    assert_eq!(ready.gain, 1.0);
    assert!(ready.playback.is_none());
    assert_eq!(ready.presentation.color_theme, settings::ColorTheme::System);
    app.set_presentation_preferences(presentation);
    submit(&app, Command::Gain(0.23));
    wait_view(&app, |v| v.gain == 0.23);
    app.request_close();
    wait_view(&app, |v| v.state == ApplicationState::Closed);
    app.join().unwrap();
    let saved = settings::load_settings(&sandbox.paths).unwrap();
    assert_eq!(saved.volume_percent, 23);
    assert_eq!(saved.presentation, presentation);
    let reopened = Application::start_at(sandbox.paths.clone()).unwrap();
    let ready = wait_view(&reopened, |v| v.state == ApplicationState::Ready);
    assert_eq!(ready.presentation.color_theme, settings::ColorTheme::Dark);
    reopened.request_close();
    wait_view(&reopened, |v| v.state == ApplicationState::Closed);
    reopened.join().unwrap();
}
#[test]
fn source_check_panic_becomes_visible_failure_and_owner_remains_joinable() {
    let sandbox = Sandbox::new("application-source-panic");
    let mut owner = owner(&sandbox);
    let source = wav(&sandbox.paths.root().join("generated.wav"));
    owner.preparation.panic_next.store(true, Ordering::Release);
    let app = Application {
        shared: owner.shared.clone(),
        owner: Mutex::new((Some(thread::spawn(move || owner.run())), false)),
    };
    submit(&app, Command::Query(Query::new("", Direction::Ascending).unwrap()));
    submit(&app, Command::Import(source.path));
    let imported = wait_view(&app, |s| {
        s.import.request_id != 0 && s.import.retired
            && s.page.as_ref().is_some_and(|p| p.rows().len() == 1)
    });
    assert_eq!(imported.import.committed, 1);
    let page = imported.page.unwrap();
    submit(&app, Command::Activate { track: page.rows()[0].id(), stamp: page.stamp() });
    let failed = wait_view(&app, |s| s.error.is_some() && !s.queues.busy);
    assert!(failed.error.as_ref().unwrap().contains("Source check failed"), "{:?}", failed.error);
    assert!(failed.playback.is_none());
    app.join().unwrap();
}
#[test]
fn source_owner_join_stays_visibly_closing_during_unwind() {
    let sandbox = Sandbox::new("application-unwind");
    let mut owner = owner(&sandbox);
    let shared = owner.shared.clone();
    let app = tracked_app(&owner);
    let pending = app.try_play_pause(false, 0, None).unwrap();
    // Replace idle preparation owner with a deterministic nonresponsive owner.
    owner.preparation.jobs.take();
    owner.preparation.owner.take().unwrap().join().unwrap();
    let (release, wait) = mpsc::sync_channel::<()>(1);
    owner.preparation.owner = Some(thread::spawn(move || {
        wait.recv().unwrap();
    }));
    let thread = thread::spawn(move || {
        let _owner = owner;
        panic!("injected application panic");
    });
    let started = Instant::now();
    loop {
        if shared.snapshot.lock().unwrap().state == ApplicationState::Closing {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    assert!(!thread.is_finished());
    let closing = app.snapshot().unwrap();
    assert!(closing.transport_settled(pending));
    assert_eq!(
        closing.transport_ack.unwrap().outcome,
        TransportOutcome::Cancelled
    );
    assert_eq!(
        app.try_play_pause(true, 0, None),
        Err(CommandAdmission::Closed)
    );
    release.send(()).unwrap();
    assert!(thread.join().is_err());
}

fn activation_page(owner: &mut Owner) -> (TrackId, TrackId, PageStamp) {
    let first = TrackId::new(1).unwrap();
    let second = TrackId::new(2).unwrap();
    let budget = crate::page::PageBudget::new();
    let mut builder = budget.reserve().unwrap();
    builder.push_projection(first, "a", "", "").unwrap();
    builder.push_projection(second, "b", "", "").unwrap();
    let stamp = PageStamp {
        query_generation: owner.view.query_generation,
        db_generation: owner.library.database_generation(),
    };
    owner.view.page = Some(builder.finish(stamp));
    (first, second, stamp)
}

#[test]
fn activation_rejects_obsolete_stamps_nonmembers_not_ready_and_closing_atomically() {
    let sandbox = Sandbox::new("m4-activation-validation");
    let mut owner = owner(&sandbox);
    let (first, second, stamp) = activation_page(&mut owner);
    owner.view.selected = Some(first);
    for obsolete in [
        PageStamp {
            query_generation: stamp.query_generation + 1,
            ..stamp
        },
        PageStamp {
            db_generation: stamp.db_generation + 1,
            ..stamp
        },
    ] {
        owner.command(Command::Activate {
            track: second,
            stamp: obsolete,
        });
        assert_eq!(owner.view.selected, Some(first));
        assert!(owner.source.is_none());
    }
    owner.command(Command::Activate {
        track: TrackId::new(3).unwrap(),
        stamp,
    });
    assert_eq!(owner.view.selected, Some(first));
    assert!(owner.source.is_none());
    for state in [
        ApplicationState::Starting,
        ApplicationState::Closing,
        ApplicationState::Closed,
        ApplicationState::Error,
    ] {
        owner.view.state = state;
        owner.command(Command::Activate {
            track: second,
            stamp,
        });
        assert_eq!(owner.view.selected, Some(first));
        assert!(owner.source.is_none());
    }
    owner.view.state = ApplicationState::Ready;
    owner.shared.closing.store(true, Ordering::Release);
    owner.command(Command::Activate {
        track: second,
        stamp,
    });
    assert_eq!(owner.view.selected, Some(first));
    assert!(owner.source.is_none());
    owner.shared.closing.store(false, Ordering::Release);
    owner.view.page = None;
    owner.command(Command::Activate {
        track: second,
        stamp,
    });
    assert_eq!(owner.view.selected, Some(first));
    assert!(owner.source.is_none());
}

#[test]
fn activation_keeps_one_pending_intent_replaces_explicit_target_and_stop_cancels() {
    let sandbox = Sandbox::new("m4-activation-pending");
    let mut owner = owner(&sandbox);
    let app = tracked_app(&owner);
    let (first, second, stamp) = activation_page(&mut owner);
    for _ in 0..ACTION_CAPACITY * 2 {
        submit(&app, Command::Activate { track: first, stamp });
        drain_one(&mut owner);
        assert_eq!(owner.queued_row_activation(), Some(first));
        assert!(owner.view.error.is_none());
    }
    owner.command(Command::Select {
        track: second,
        query_generation: stamp.query_generation,
    });
    assert_eq!(owner.view.selected, Some(second));
    assert_eq!(owner.queued_row_activation(), Some(first));
    submit(&app, Command::Activate { track: second, stamp });
    drain_one(&mut owner);
    assert_eq!(owner.queued_row_activation(), Some(second));
    owner.command(Command::Activate {
        track: first,
        stamp: PageStamp {
            query_generation: stamp.query_generation + 1,
            ..stamp
        },
    });
    assert_eq!(owner.queued_row_activation(), Some(second));
    assert_eq!(owner.view.selected, Some(second));
    submit(&app, Command::Stop);
    drain_one(&mut owner);
    assert_eq!(owner.queued_row_activation(), None);
    assert!(owner.source.is_none() && owner.navigation.is_none());
    assert!(owner.playback.is_none());
    assert!(owner.view.error.is_none());
    assert!(owner.playback.is_none());
}

#[test]
fn activation_full_busy_and_closed_admission_never_enqueue_partial_play() {
    let app = Application {
        shared: shared(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let track = TrackId::new(2).unwrap();
    let activate = || Command::Activate {
        track,
        stamp: PageStamp {
            query_generation: 1,
            db_generation: 1,
        },
    };
    {
        let queue = app.shared.commands.lock().unwrap();
        assert_eq!(app.try_command(activate()), Err(CommandAdmission::Busy));
        assert!(queue.is_empty());
        assert_eq!(app.shared.latest_action.load(Ordering::Acquire), 0);
    }
    for _ in 0..ACTION_CAPACITY {
        app.try_command(Command::Stop).unwrap();
    }
    assert_eq!(app.try_command(activate()), Err(CommandAdmission::Full));
    assert_eq!(app.shared.commands.lock().unwrap().len(), ACTION_CAPACITY);
    assert_eq!(
        app.shared.latest_action.load(Ordering::Acquire),
        ACTION_CAPACITY as u64
    );
    app.request_close();
    assert_eq!(app.try_command(activate()), Err(CommandAdmission::Closed));
}

#[test]
fn activation_live_import_revision_rejects_still_displayed_page_before_owner_refresh() {
    let sandbox = Sandbox::new("m4-activation-live-revision");
    let mut owner = owner(&sandbox);
    let (first, second, stamp) = activation_page(&mut owner);
    owner.view.selected = Some(first);
    let path = sandbox.paths.root().join("generated.wav");
    wav(&path);
    owner.command(Command::Import(path));
    let start = Instant::now();
    while owner.library.database_generation() == stamp.db_generation {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
    // The worker has committed while this owner's UI generation/page is still old.
    assert_eq!(owner.view.query_generation, stamp.query_generation);
    assert_eq!(owner.view.page.as_ref().unwrap().stamp(), stamp);
    owner.command(Command::Activate {
        track: second,
        stamp,
    });
    assert_eq!(owner.view.selected, Some(first));
    assert!(owner.source.is_none() && owner.playback.is_none());
}
#[test]
fn parity_viewport_coalesces_fast_jumps_and_rejects_evicted_stamped_rows() {
    for count in [1000, 100_000] {
        let sandbox = Sandbox::new("viewport-scale");
        let db = Database::open(sandbox.paths.clone()).unwrap();
        crate::database::tests::seed(&db, count).unwrap();
        db.close().unwrap();
        let mut o = owner(&sandbox);
        o.command(Command::Query(
            Query::new("", Direction::Ascending).unwrap(),
        ));
        let generation = o.view.query_generation;
        for offset in (0..count).step_by(128).take(128) {
            o.command(Command::Viewport {
                offsets: [offset as u64, offset as u64 + 128],
                query_generation: generation,
            });
        }
        let last = (count as u64 - 1) / 128 * 128;
        o.command(Command::Viewport {
            offsets: [last, last + 128],
            query_generation: generation,
        });
        let start = Instant::now();
        while o.view.viewport_pages.len() != 2 {
            o.retries();
            while let Some(r) = o.library.try_result() {
                o.result(r);
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(o.view.query_generation, generation);
        assert!(
            o.view
                .viewport_pages
                .iter()
                .all(|p| [last, last + 128].contains(&p.offset()))
        );
        let page = o
            .view
            .viewport_pages
            .iter()
            .find(|p| p.offset() == last)
            .unwrap()
            .clone();
        let id = page.rows().last().unwrap().id();
        let stamp = page.stamp();
        o.command(Command::SelectStamped { track: id, stamp });
        assert_eq!(o.view.selected, Some(id));
        assert!(o.activation_is_current(id, stamp));
        o.command(Command::Viewport {
            offsets: [0, 128],
            query_generation: generation,
        });
        assert!(!o.activation_is_current(id, stamp));
        let old_selected = o.view.selected;
        o.command(Command::Activate { track: id, stamp });
        assert_eq!(o.view.selected, old_selected);
        assert!(o.source.is_none());
        drop(page);
        let start = Instant::now();
        while o.view.viewport_pages.len() != 2 {
            o.retries();
            while let Some(r) = o.library.try_result() {
                o.result(r);
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(1));
        }
        let metrics = o.library.page_metrics();
        assert!(metrics.high_used_slots <= 4);
        assert!(metrics.high_reserved_bytes <= 1024 * 1024);
        let page = o.view.viewport_pages[0].clone();
        let id = page.rows()[0].id();
        let stale = page.stamp();
        o.command(Command::Query(
            Query::new("no matches", Direction::Ascending).unwrap(),
        ));
        assert!(!o.activation_is_current(id, stale));
        println!(
            "PARITY_OWNER {{\"total_rows\":{count},\"high_page_slots\":{},\"high_reserved_bytes\":{}}}",
            metrics.high_used_slots, metrics.high_reserved_bytes
        );
    }
}

#[test]
fn parity_correction_row_mailbox_stays_bounded_and_latest_ack_is_not_overwritten() {
    let sandbox = Sandbox::new("row-ack-owner");
    let mut o = owner(&sandbox);
    let app = Application {
        shared: o.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let stamp = PageStamp {
        query_generation: o.view.query_generation,
        db_generation: o.view.database_generation,
    };
    let id = TrackId::new(1).unwrap();
    let older = app.begin_row(false).unwrap();
    let latest = app.begin_row(false).unwrap();
    o.command(Command::Row {
        ticket: latest,
        track: id,
        stamp,
    });
    assert_eq!(o.view.row_ack.unwrap().outcome, RowOutcome::Rejected);
    o.command(Command::Row {
        ticket: older,
        track: id,
        stamp,
    });
    assert_eq!(o.view.row_ack.unwrap().ticket, latest);
    assert_eq!(
        app.row_outcome(older, &o.view),
        Some(RowOutcome::Superseded)
    );
    let mut latest = None;
    for _ in 0..ACTION_CAPACITY {
        let ticket = app.begin_row(false).unwrap();
        latest = Some(app.try_row(ticket, id, stamp).unwrap());
    }
    let next = app.begin_row(false).unwrap();
    assert_eq!(app.try_row(next, id, stamp), Err(CommandAdmission::Full));
    assert_eq!(o.shared.commands.lock().unwrap().len(), ACTION_CAPACITY);
    assert_eq!(
        app.row_outcome(latest.unwrap(), &o.view),
        Some(RowOutcome::Superseded)
    );
}

#[test]
fn parity_r5_page_failures_block_work_until_explicit_retry_then_complete_both_pages() {
    let sandbox = Sandbox::new("r5-bounded-page-retry");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1000).unwrap();
    db.close().unwrap();
    let mut o = owner(&sandbox);
    o.command(Command::Query(
        Query::new("", Direction::Ascending).unwrap(),
    ));
    o.view.database_generation = o.library.database_generation();
    o.count_retry = false;
    o.command(Command::Viewport {
        offsets: [128, 256],
        query_generation: o.view.query_generation,
    });
    let app = Application {
        shared: o.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let stamp = o.page_request(128).stamp;
    let mut pending = RowIntent::new(128, stamp, app.begin_row(true).unwrap());
    for offset in [128, 256] {
        let request = o.page_request(offset);
        o.viewport_inflight = Some(request);
        o.result(LibraryResult::PageFailure {
            stamp,
            offset,
            error: crate::worker::LibraryError::InvalidOffset,
        });
    }
    assert_eq!(o.view.page_failures.iter().flatten().count(), 2);
    assert!(matches!(
        pending.advance(&app, &o.view, 128, None),
        RowProgress::Finished(RowOutcome::Rejected)
    ));
    let generation = o.view.page_request_generation;
    let completed = o.library.metrics().completed_requests;
    for _ in 0..1000 {
        o.command(Command::Viewport {
            offsets: [128, 256],
            query_generation: stamp.query_generation,
        });
        o.retries();
    }
    assert_eq!(o.view.page_request_generation, generation);
    assert!(o.viewport_inflight.is_none());
    assert_eq!(o.library.metrics().completed_requests, completed);
    o.command(Command::RetryPages {
        query_generation: stamp.query_generation,
        request_generation: generation,
    });
    assert_eq!(o.view.page_request_generation, generation + 1);
    assert!(o.view.page_failures.iter().all(Option::is_none));
    assert!(o.view.error.is_none());
    // A duplicate/stale retry cannot clear a newer failure scope.
    o.command(Command::RetryPages {
        query_generation: stamp.query_generation,
        request_generation: generation,
    });
    assert_eq!(o.view.page_request_generation, generation + 1);
    let started = Instant::now();
    while o.view.viewport_pages.len() != 2 {
        o.retries();
        if let Some(result) = o.library.try_result() {
            o.result(result);
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    assert_eq!(o.library.metrics().completed_requests, completed + 2);
    assert!(o.library.page_metrics().high_used_slots <= 4);
    assert_eq!(
        pending.advance(&app, &o.view, 128, None),
        RowProgress::Finished(RowOutcome::Rejected)
    );
    let id = o
        .view
        .viewport_pages
        .iter()
        .find(|p| p.offset() == 128)
        .unwrap()
        .rows()[0]
        .id();
    let mut fresh = RowIntent::new(128, stamp, app.begin_row(false).unwrap());
    assert_eq!(
        fresh.advance(&app, &o.view, 128, Some((id, stamp))),
        RowProgress::Submitted(id)
    );
    let (_, command) = app.shared.commands.lock().unwrap().pop_front().unwrap();
    o.command(command);
    assert_eq!(
        fresh.advance(&app, &o.view, 128, Some((id, stamp))),
        RowProgress::Finished(RowOutcome::Accepted)
    );
    assert_eq!(o.view.selected, Some(id));
    assert!(o.source.is_none());
}

#[test]
fn parity_r5_obsolete_page_errors_do_not_clear_or_poison_new_viewport_retry_query() {
    let sandbox = Sandbox::new("r5-page-attribution");
    let mut o = owner(&sandbox);
    let query_generation = o.view.query_generation;
    o.command(Command::Viewport {
        offsets: [128, 256],
        query_generation,
    });
    let old = o.page_request(128);
    o.viewport_inflight = Some(old);
    o.command(Command::Viewport {
        offsets: [768, 896],
        query_generation,
    });
    for stamp in [
        PageStamp {
            query_generation: old.stamp.query_generation + 1,
            ..old.stamp
        },
        PageStamp {
            db_generation: old.stamp.db_generation + 1,
            ..old.stamp
        },
    ] {
        o.result(LibraryResult::PageFailure {
            stamp,
            offset: 128,
            error: crate::worker::LibraryError::InvalidOffset,
        });
        assert_eq!(o.viewport_inflight, Some(old));
    }
    o.result(LibraryResult::Failure {
        query_generation,
        db_generation: old.stamp.db_generation,
        request_id: None,
        error: crate::worker::LibraryError::InvalidOffset,
    });
    assert_eq!(o.viewport_inflight, Some(old));
    assert!(o.view.page_failures.iter().all(Option::is_none));
    let count_error = o.view.error.clone().unwrap();
    o.result(LibraryResult::PageFailure {
        stamp: old.stamp,
        offset: 128,
        error: crate::worker::LibraryError::Closed,
    });
    assert!(o.viewport_inflight.is_none());
    assert!(o.view.page_failures.iter().all(Option::is_none));
    assert!(Arc::ptr_eq(o.view.error.as_ref().unwrap(), &count_error));
    o.command(Command::Viewport {
        offsets: [128, 256],
        query_generation,
    });
    let prior_retry = o.page_request(128);
    o.viewport_inflight = Some(prior_retry);
    o.command(Command::RetryPages {
        query_generation,
        request_generation: prior_retry.generation,
    });
    o.result(LibraryResult::PageFailure {
        stamp: prior_retry.stamp,
        offset: 128,
        error: crate::worker::LibraryError::Closed,
    });
    assert!(o.viewport_inflight.is_none());
    assert!(o.view.page_failures.iter().all(Option::is_none));
    let prior_query = o.page_request(128);
    o.viewport_inflight = Some(prior_query);
    o.command(Command::Query(
        Query::new("new", Direction::Ascending).unwrap(),
    ));
    o.result(LibraryResult::PageFailure {
        stamp: prior_query.stamp,
        offset: 128,
        error: crate::worker::LibraryError::Closed,
    });
    assert!(o.view.page_failures.iter().all(Option::is_none));
    assert!(Arc::ptr_eq(o.view.error.as_ref().unwrap(), &count_error));
}

#[test]
fn parity_r5_submitted_rejection_waits_for_ack_and_fresh_activation_recovers() {
    let sandbox = Sandbox::new("r5-submitted-row");
    let mut o = owner(&sandbox);
    let (a, b, stamp) = activation_page(&mut o);
    o.view.selected = Some(a);
    let app = Application {
        shared: o.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let mut pending = RowIntent::new(1, stamp, app.begin_row(true).unwrap());
    assert_eq!(
        pending.advance(&app, &o.view, 1, Some((b, stamp))),
        RowProgress::Submitted(b)
    );
    assert!(!pending.displace([768, 896]));
    let page = o.view.page.take();
    let (_, command) = app.shared.commands.lock().unwrap().pop_front().unwrap();
    o.command(command);
    assert_eq!(
        pending.advance(&app, &o.view, 1, None),
        RowProgress::Finished(RowOutcome::Rejected)
    );
    assert_eq!(o.view.selected, Some(a));
    assert!(o.source.is_none());
    o.view.page = page;
    assert_eq!(
        pending.advance(&app, &o.view, 1, Some((b, stamp))),
        RowProgress::Finished(RowOutcome::Rejected)
    );
    assert!(app.shared.commands.lock().unwrap().is_empty());
    let mut fresh = RowIntent::new(1, stamp, app.begin_row(true).unwrap());
    assert_eq!(
        fresh.advance(&app, &o.view, 1, Some((b, stamp))),
        RowProgress::Submitted(b)
    );
    drain_one(&mut o);
    assert_eq!(
        fresh.advance(&app, &o.view, 1, Some((b, stamp))),
        RowProgress::Finished(RowOutcome::Accepted)
    );
    assert_eq!(o.view.selected, Some(b));
    assert_eq!(o.queued_row_activation(), Some(b));
}

#[test]
fn parity_r5_page_scope_exhaustion_is_visible_and_does_not_restart_work() {
    let sandbox = Sandbox::new("r5-page-scope-exhaustion");
    let mut o = owner(&sandbox);
    o.view.page_request_generation = u64::MAX;
    o.command(Command::Viewport {
        offsets: [0, 128],
        query_generation: o.view.query_generation,
    });
    assert_eq!(o.view.state, ApplicationState::Error);
    assert!(o.view.error.as_ref().unwrap().contains("exhausted"));
    o.retries();
    assert!(o.viewport_inflight.is_none());
    assert_eq!(o.library.metrics().completed_requests, 0);
}

#[test]
fn parity_r6_terminal_retires_all_pending_owners_and_fresh_commands() {
    let sandbox = Sandbox::new("r6-owner-intents");
    let mut owner = owner(&sandbox);
    owner.viewport = Some([128, 256]);
    owner.viewport_inflight = Some(owner.page_request(128));
    owner.count_retry = true;
    owner.page_retry = true;
    owner.resolve(TrackId::new(1).unwrap());
    owner.navigation = Some(PendingNavigation {
        epoch: owner.epoch,
        request: 2,
        direction: Navigation::Next,
    });
    owner.nav_retry = true;
    let request = owner.viewport_inflight.unwrap();
    let app = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let ticket = app.begin_row(true).unwrap();
    let mut intent = RowIntent::new(128, request.stamp, ticket);
    intent.submitted = true;
    let terminal: Arc<str> = "Library unavailable. Close and restart Kouphonic.".into();
    owner.result(LibraryResult::Terminated(terminal.clone()));
    assert_eq!(owner.view.state, ApplicationState::Error);
    assert!(
        owner.source.is_none() && owner.navigation.is_none() && owner.viewport_inflight.is_none()
    );
    assert!(!owner.source_retry && !owner.nav_retry && !owner.page_retry && !owner.count_retry);
    assert!(
        owner.viewport.is_none()
            && owner.view.page.is_none()
            && owner.view.viewport_pages.is_empty()
    );
    let failure = owner.view.page_failures[0].as_ref().unwrap();
    assert_eq!(failure.stamp, request.stamp);
    assert_eq!(failure.offset, request.offset);
    assert_eq!(failure.request_generation, request.generation);
    assert_eq!(
        intent.advance(&app, &owner.view, 128, None),
        RowProgress::Finished(RowOutcome::Rejected)
    );
    let before = owner.library.metrics().completed_requests;
    for _ in 0..1000 {
        owner.command(Command::RetryPages {
            query_generation: owner.view.query_generation,
            request_generation: owner.view.page_request_generation,
        });
        owner.command(Command::Viewport {
            offsets: [768, 896],
            query_generation: owner.view.query_generation,
        });
        owner.command(Command::Play);
        owner.command(Command::Next);
        owner.retries();
        owner.result(LibraryResult::Terminated(
            "duplicate must not replace status".into(),
        ));
    }
    assert_eq!(before, owner.library.metrics().completed_requests);
    assert!(Arc::ptr_eq(
        owner.view.library_failure.as_ref().unwrap(),
        &terminal
    ));
    assert!(owner.source.is_none() && owner.navigation.is_none());
    owner.command(Command::Row {
        ticket,
        track: TrackId::new(1).unwrap(),
        stamp: request.stamp,
    });
    assert_eq!(owner.view.row_ack.unwrap().outcome, RowOutcome::Rejected);
    owner.command(Command::Gain(0.17));
    assert_eq!(owner.view.gain, 0.17);
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert_eq!(owner.view.state, ApplicationState::Closed);
    assert!(owner.view.shutdown_error.is_none()); // boundary-only injected status
}

#[test]
fn parity_r6_actual_worker_failure_close_saves_and_requires_acknowledgment() {
    for fault in [1, 2, 3] {
        let sandbox = Sandbox::new("r6-worker-app-close");
        let mut owner = owner(&sandbox);
        // Establish the real initial settings/SQL mirror acknowledgment before
        // injecting the unrelated fatal query fault. An unresolved first mirror
        // correctly refuses final replacement and cannot promise a gain save.
        let admission=Instant::now();
        loop {
            owner.fields_tick();
            if owner.view.fields.semantic_ready() && matches!(owner.view.fields.document_sync,FieldDocumentSync::Synced{..}) {break;}
            assert!(admission.elapsed()<Duration::from_secs(5),"{:?}",owner.view.fields);
            thread::sleep(Duration::from_millis(1));
        }
        owner.library.inject_fault(fault);
        if fault == 1 {
            owner.library.try_page(&owner.token, 128).unwrap();
            owner.viewport_inflight = Some(owner.page_request(128));
        }
        let shared = owner.shared.clone();
        let thread = thread::spawn(move || owner.run());
        let app = Application {
            shared,
            owner: std::sync::Mutex::new((Some(thread), false)),
        };
        let start = Instant::now();
        let failed = loop {
            if let Some(view) = app.snapshot().filter(|view| view.library_failure.is_some()) {
                break view;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(failed.state, ApplicationState::Error);
        submit(&app, Command::Play);
        submit(&app, Command::Gain(0.17));
        let start = Instant::now();
        while app.snapshot().unwrap().gain != 0.17 {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        app.request_close();
        let start = Instant::now();
        while !app.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        let closed = app.snapshot().unwrap();
        assert_eq!(closed.state, ApplicationState::Closed);
        assert!(
            closed
                .shutdown_error
                .as_ref()
                .unwrap()
                .contains("Library owner")
        );
        assert!(app.join_finished_owner().is_err());
        assert!(app.join().is_err(),"the later final join must retain the earlier shutdown failure");
        assert_eq!(
            settings::load_settings(&sandbox.paths)
                .unwrap()
                .volume_percent,
            17,
            "Completed original shutdown diagnostics: {:?}",closed.shutdown_error
        );
    }
}

#[test]
fn parity_r6_close_races_fatal_error_without_losing_join_failure() {
    let sandbox = Sandbox::new("r6-close-failure");
    let mut owner = owner(&sandbox);
    owner.library.inject_fault(4);
    // The fault executes under the worker gate even with shutdown requested.
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert_eq!(owner.view.state, ApplicationState::Closed);
    assert!(
        owner
            .view
            .shutdown_error
            .as_ref()
            .unwrap()
            .contains("Library owner")
    );
    assert!(sandbox.paths.settings_path().exists());
}

#[test]
fn parity_table_r1_viewport_retirement_keeps_one_owner_and_does_not_poison_revisited_offset() {
    let s = Sandbox::new("table-r1-owner-retire");
    let mut o = owner(&s);
    let query_generation = o.view.query_generation;
    o.command(Command::Viewport {
        offsets: [128, 256],
        query_generation,
    });
    let original = o.page_request(128);
    o.viewport_inflight = Some(original);
    let epoch = o.epoch;
    let action = o.action;
    for offsets in [[0, 128], [640, 768], [128, 256]] {
        o.command(Command::Viewport {
            offsets,
            query_generation,
        });
        assert_eq!(o.viewport_inflight, Some(original));
        assert_eq!(o.token.generation(), query_generation);
        assert_eq!(o.epoch, epoch);
        assert_eq!(o.action, action);
    }
    assert_ne!(original.generation, o.view.page_request_generation);
    o.result(LibraryResult::PageRetired {
        stamp: original.stamp,
        offset: original.offset,
        scope: original.scope,
    });
    assert!(o.viewport_inflight.is_none());
    assert!(o.view.error.is_none());
    assert!(o.view.page_failures.iter().all(Option::is_none));
    assert!(o.view.viewport_pages.is_empty());
    // Duplicate retirement cannot consume a fresh different-offset owner.
    let fresh = o.page_request(128);
    o.viewport_inflight = Some(fresh);
    o.result(LibraryResult::PageRetired {
        stamp: original.stamp,
        offset: original.offset,
        scope: original.scope,
    });
    assert_eq!(o.viewport_inflight, Some(fresh));
}

#[test]
fn parity_table_r2_actual_application_immediate_close_joins_and_releases_ownership() {
    for _ in 0..16 {
        let sandbox = Sandbox::new("r2-application-start-close");
        let app = Application::start_at(sandbox.paths.clone()).unwrap();
        let started = Instant::now();
        app.request_close();
        while !app.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(1));
            std::thread::yield_now();
        }
        app.join().unwrap();
        let owner = InstallationGuard::acquire(&sandbox.paths).unwrap();
        drop(owner);
        let db = Database::open(sandbox.paths.clone()).unwrap();
        db.close().unwrap();
    }
}

#[test]
fn duration_absolute_seek_uses_source_rate_and_only_known_totals_clamp() {
    assert_eq!(seek_source_frame(2.0, 48000, None), Some(96000));
    assert_eq!(seek_source_frame(2.0, 44100, None), Some(88200));
    assert_eq!(seek_source_frame(2.0, 48000, Some(100)), Some(100));
    assert_eq!(seek_source_frame(2.0, 48000, Some(0)), Some(0));
    for value in [f64::NAN, f64::INFINITY, -1.0, u64::MAX as f64] {
        assert_eq!(seek_source_frame(value, 48000, None), None);
    }
    assert_eq!(seek_source_frame(2.0, 0, None), None);
}

#[test]
fn workspace_settings_presentation_final_slot_and_startup_sidebar_survive_close() {
    let sandbox = Sandbox::new("presentation-slot");
    let mut saved = Settings::default();
    saved.presentation.sidebar_expanded = true;
    saved.presentation.fonts.large = 37;
    saved.presentation.workspace.ratios[0] = 0.7;
    settings::save_settings(&sandbox.paths, &saved).unwrap();
    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    let ready = wait_view(&app, |v| v.presentation_ready);
    assert_eq!(ready.presentation, saved.presentation);
    wait_view(&app, |v| v.state == ApplicationState::Ready);
    let mut updated = saved.presentation;
    updated.sidebar_expanded = false;
    updated.fonts.current_lyric = 61;
    app.set_presentation_preferences(updated);
    let mut invalid = updated;
    invalid.fonts.large = 0;
    app.set_presentation_preferences(invalid);
    app.request_close();
    wait_view(&app, |v| v.state == ApplicationState::Closed);
    app.join().unwrap();
    assert_eq!(
        settings::load_settings(&sandbox.paths)
            .unwrap()
            .presentation,
        updated
    );
}

#[test]
fn interaction_frontend_boundary_transport_and_row_admission_revoke_before_return() {
    use crate::playback::typed_transport::boundary::{Session, State};
    for row in [false, true] {
        let shared = shared();
        let session = Arc::new(Session::new().unwrap());
        let original = session.gate.snapshot();
        session.gate.authorize(original.authorization()).unwrap();
        let eligible = session.gate.snapshot();
        let original_registration = shared
            .register_active_boundary(1, 0, &session, eligible)
            .unwrap();
        let app = Application {
            shared: shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        };
        if row {
            let ticket = app.begin_row(true).unwrap();
            app.try_row(
                ticket,
                TrackId::new(1).unwrap(),
                PageStamp {
                    query_generation: 0,
                    db_generation: 0,
                },
            )
            .unwrap();
        } else {
            app.try_command(Command::Pause).unwrap();
        }
        assert_eq!(session.gate.snapshot().state(), State::Ineligible);
        assert!(session.gate.snapshot().authorization() > eligible.authorization());
        assert!(session.gate.try_commit(eligible.authorization()).is_err());
        assert_eq!(
            shared.register_active_boundary(1, 0, &session, eligible),
            Err(CommandAdmission::Superseded)
        );
        let current = session.gate.snapshot();
        let action = shared.latest_action.load(Ordering::Acquire);
        let renewed = shared
            .register_active_boundary(1, action, &session, current)
            .unwrap();
        assert!(!shared.retire_active_boundary(original_registration, 1, 0, &session));
        assert!(shared.retire_active_boundary(renewed, 1, action, &session));
    }
}
#[test]
fn interaction_frontend_boundary_source_confirmation_preserves_original_epoch_and_gate() {
    use crate::playback::typed_transport::boundary::{Session, State};
    for phase in [State::Eligible, State::Committed, State::PolicyDraining] {
        let shared = shared();
        let session = Arc::new(Session::new().unwrap());
        let initial = session.gate.snapshot();
        session.gate.authorize(initial.authorization()).unwrap();
        let eligible = session.gate.snapshot();
        let registration = shared
            .register_active_boundary(1, 0, &session, eligible)
            .unwrap();
        match phase {
            State::Committed => {
                session.gate.try_commit(eligible.authorization()).unwrap();
            }
            State::PolicyDraining => {
                session.gate.try_policy_drain(eligible).unwrap();
            }
            _ => (),
        }
        let before = session.gate.snapshot();
        let app = Application {
            shared: shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        };
        let confirmation = Command::ConfirmSourceRemoval { token: 17 };
        assert!(!confirmation.fences_playback());
        assert!(!confirmation.affects_live_eq());
        app.try_command(confirmation).unwrap();
        assert_eq!(shared.latest_action.load(Ordering::Acquire), 0);
        assert_eq!(shared.next_command.load(Ordering::Acquire), 0);
        assert_eq!(session.gate.snapshot(), before);
        assert!(matches!(
            shared.commands.lock().unwrap().front(),
            Some((0, Command::ConfirmSourceRemoval { token: 17 }))
        ));
        // A true explicit control still revokes before admission returns, even
        // after the nontransport source confirmation was accepted first.
        app.try_command(Command::Pause).unwrap();
        assert_eq!(shared.latest_action.load(Ordering::Acquire), 1);
        assert!(session.gate.try_commit(eligible.authorization()).is_err());
        assert!(session.gate.try_close_terminal(before).is_err());
        assert_eq!(
            session.gate.snapshot().state(),
            match phase {
                State::Committed => State::CommittedCanceled,
                State::PolicyDraining => State::DrainingCanceled,
                _ => State::Ineligible,
            }
        );
        assert!(shared.retire_active_boundary(registration, 1, 0, &session));
    }
}

#[test]
fn interaction_frontend_boundary_stale_source_confirmation_dispatch_is_a_noop() {
    use crate::playback::typed_transport::boundary::Session;
    let sandbox = Sandbox::new("boundary-stale-source-confirmation");
    let mut owner = owner(&sandbox);
    let session = Arc::new(Session::new().unwrap());
    let initial = session.gate.snapshot();
    session.gate.authorize(initial.authorization()).unwrap();
    let before = session.gate.snapshot();
    let action = owner.shared.latest_action.load(Ordering::Acquire);
    let registration = owner
        .shared
        .register_active_boundary(1, action, &session, before)
        .unwrap();
    let app = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    let epoch = owner.epoch;
    let owner_action = owner.action;
    assert!(owner.view.sources.confirmation.is_none());
    app.try_command(Command::ConfirmSourceRemoval { token: 999 })
        .unwrap();
    let (command_action, command) = owner.shared.commands.lock().unwrap().pop_front().unwrap();
    assert_eq!(command_action, 0);
    owner.process_command(command_action, command);
    assert_eq!(owner.shared.latest_action.load(Ordering::Acquire), action);
    assert_eq!(owner.action, owner_action);
    assert_eq!(owner.epoch, epoch);
    assert_eq!(session.gate.snapshot(), before);
    assert!(owner.maintenance.is_none());
    assert!(!owner.view.sources.removing);
    assert!(
        owner
            .shared
            .retire_active_boundary(registration, 1, action, &session)
    );
    app.request_close();
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
}
#[test]
fn interaction_frontend_boundary_draining_version_and_registration_close_are_exact() {
    use crate::playback::typed_transport::boundary::{Session, State};
    let shared = shared();
    let session = Arc::new(Session::new().unwrap());
    let initial = session.gate.snapshot();
    session.gate.authorize(initial.authorization()).unwrap();
    let eligible = session.gate.snapshot();
    let old = shared
        .register_active_boundary(1, 0, &session, eligible)
        .unwrap();
    let draining = session.gate.try_policy_drain(eligible).unwrap();
    let app = Application {
        shared: shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    app.try_command(Command::Stop).unwrap();
    let canceled = session.gate.snapshot();
    assert_eq!(canceled.state(), State::DrainingCanceled);
    assert!(canceled.policy_draining());
    assert!(session.gate.try_close_terminal(draining).is_err());
    let fresh = Arc::new(Session::new().unwrap());
    let action = shared.latest_action.load(Ordering::Acquire);
    shared
        .register_active_boundary(2, action, &fresh, fresh.gate.snapshot())
        .unwrap();
    assert!(!shared.retire_active_boundary(old, 1, 0, &session));
    app.request_close();
    assert_eq!(fresh.gate.snapshot().state(), State::Canceled);
    assert_eq!(
        shared.register_active_boundary(2, action, &fresh, fresh.gate.snapshot()),
        Err(CommandAdmission::Closed)
    );
}
#[test]
fn interaction_frontend_boundary_unrelated_query_preferences_and_foreign_retirement() {
    use crate::playback::typed_transport::boundary::Session;
    let shared = shared();
    let session = Arc::new(Session::new().unwrap());
    let initial = session.gate.snapshot();
    session.gate.authorize(initial.authorization()).unwrap();
    let eligible = session.gate.snapshot();
    let registration = shared
        .register_active_boundary(1, 0, &session, eligible)
        .unwrap();
    let app = Application {
        shared: shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    app.try_command(Command::Query(
        Query::new("generated query", Direction::Ascending).unwrap(),
    ))
    .unwrap();
    let mut preferences = settings::PlaybackPreferences::default();
    preferences.launch_autoplay = true;
    app.try_queue_command(QueueCommand::Preferences {
        expected_revision: preferences.revision,
        draft: preferences,
    })
    .unwrap();
    assert_eq!(session.gate.snapshot(), eligible);
    let other = crate::application::tests::shared();
    let foreign = Arc::new(Session::new().unwrap());
    let foreign_registration = other
        .register_active_boundary(1, 0, &foreign, foreign.gate.snapshot())
        .unwrap();
    assert!(!shared.retire_active_boundary(foreign_registration, 1, 0, &session));
    assert!(shared.retire_active_boundary(registration, 1, 0, &session));
}

#[test]
fn interaction_frontend_boundary_registration_races_original_control_without_reviving_old_serial() {
    use crate::playback::typed_transport::boundary::Session;
    for _ in 0..16 {
        let shared = shared();
        let session = Arc::new(Session::new().unwrap());
        let expected = session.gate.snapshot();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let worker_shared = shared.clone();
        let worker_session = session.clone();
        let worker_barrier = barrier.clone();
        let worker = std::thread::spawn(move || {
            worker_barrier.wait();
            let result = worker_shared.register_active_boundary(1, 0, &worker_session, expected);
            if result.is_ok() {
                let _ = worker_session.gate.authorize(expected.authorization());
            }
            result
        });
        let app = Application {
            shared: shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        };
        barrier.wait();
        let start = std::time::Instant::now();
        loop {
            match app.try_command(Command::Pause) {
                Ok(()) => break,
                Err(CommandAdmission::Busy) => {
                    assert!(start.elapsed() < Duration::from_secs(2));
                    std::thread::yield_now();
                }
                other => panic!("Unexpected original control admission: {other:?}"),
            }
        }
        let registration = worker.join().unwrap();
        assert!(registration.is_ok() || registration == Err(CommandAdmission::Superseded));
        assert!(session.gate.try_commit(expected.authorization()).is_err());
    }
}
