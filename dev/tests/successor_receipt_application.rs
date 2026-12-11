// GPL-3.0-only. Actual Application/provider/serial/renderer, fake output only.
struct ReceiptWake {
    inner: Arc<dyn session::Signal>,
    caller: thread::ThreadId,
    armed: Arc<AtomicBool>,
    failures: Arc<std::sync::atomic::AtomicU64>,
}
impl transport::Wake for ReceiptWake {
    fn wake(&self) -> transport::Result<()> {
        if thread::current().id() == self.caller
            && session::serial::CONTINUATION_NOTIFICATION.get()
            && self.armed.swap(false, Ordering::AcqRel)
        {
            self.failures.fetch_add(1, Ordering::Relaxed);
            return Err(transport::Error::Device(-151));
        }
        self.inner.wake()
    }
}
impl session::Signal for ReceiptWake {
    fn wait(&self, ms: u32) -> transport::Result<bool> {
        self.inner.wait(ms)
    }
}
struct ReceiptFixture {
    owner: Owner,
    simulation: Arc<Simulation>,
    b: Option<LibrarySource>,
    armed: Arc<AtomicBool>,
    failures: Arc<std::sync::atomic::AtomicU64>,
}
fn receipt_pair(sandbox: &Sandbox) -> ReceiptFixture {
    receipt_pair_with_intent(sandbox, false)
}
fn receipt_gapless_pair(sandbox: &Sandbox) -> ReceiptFixture {
    receipt_pair_with_intent(sandbox, true)
}
fn receipt_pair_with_intent(sandbox: &Sandbox, explicit_neutral: bool) -> ReceiptFixture {
    if explicit_neutral {
        neutral_transport_settings(sandbox);
    }
    let a = sandbox.paths.root().join("a.wav");
    let b = sandbox.paths.root().join("b.wav");
    wave(&a, "Receipt A", 48000, 2, 8193);
    wave(&b, "Receipt B", 48000, 2, 8195);
    let mut owner = super::tests::owner(sandbox);
    owner.use_legacy_raw_source_fixture();
    let setup = if explicit_neutral {
        let saved = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
        owner.initialize_eq_coordinator(saved.eq).unwrap();
        Some(owner.eq_explicit_startup_setup().unwrap().expect("Complete neutral startup intent"))
    } else {
        None
    };
    owner.query = Query::new("", Direction::Ascending).unwrap();
    owner.token = owner.library.select_query(owner.query.clone()).unwrap();
    let sa = register_test_source(&mut owner, &a, TrackId::new(1).unwrap());
    let sb = register_test_source(&mut owner, &b, TrackId::new(2).unwrap());
    let (format, pin, _) = prepare(&sa, &AtomicBool::new(false)).unwrap();
    let simulation = Arc::new(Simulation::default());
    simulation.buffer_frames.store(2048, Ordering::Release);
    let armed = Arc::new(AtomicBool::new(false));
    let failures = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (output, fail, failed) = (
        simulation.clone(),
        armed.clone(),
        failures.clone(),
    );
    let caller = thread::current().id();
    let mut playback = DevicePlayback::with_output_factory(
        owner.audio_engine.handle(),
        EndpointPolicy::Default,
        Box::new(move |_, generation| {
            let (_, mut signals) = crate::platform::output_events::Factory::new(None, generation)?;
            signals.decoder = Arc::new(ReceiptWake {
                inner: signals.decoder,
                caller,
                armed: fail.clone(),
                failures: failed.clone(),
            });
            Ok((
                crate::platform::output_events::Factory::wrap(FakeFactory {
                    simulation: output.clone(),
                    generation,
                }),
                signals,
            ))
        }),
    )
    .unwrap();
    playback.enable_continuous();
    playback.capture_settings(settings::audio::AudioSettings::default()).unwrap();
    playback.set_gain(0.0).unwrap();
    if let Some(setup) = setup {
        playback.enable_eq_lifecycle().unwrap();
        setup.capture(&playback).unwrap();
    }
    let generation = playback
        .play_source(&sa, format, owner.library.database_generation(), 1)
        .unwrap();
    owner.eq_startup_admitted(setup, generation);
    if explicit_neutral {
        assert!(!owner.eq_successor_requires_drain());
        assert!(owner.view.eq.coefficients.applied().is_none(), "Neutral capture does not manufacture DSP Applied");
        println!("EXPLICIT_NEUTRAL_INTENT requires_drain=false generation={generation}; no fabricated DSP Applied");
    }
    owner.view.selected = Some(sa.anchor.id());
    owner.view.playing = Some(sa.anchor.id());
    owner.view.playing_title = sa.title.clone();
    owner.view.playing_artist = sa.artist.clone();
    owner.frozen = Some((owner.query.clone(), sa.anchor.clone()));
    let capture = owner.view.audio.session.begin_explicit().unwrap();
    owner
        .view
        .audio
        .session
        .acknowledge_applied(capture)
        .unwrap();
    owner.selected_source = Some((sa, format, pin));
    owner.view.playback = Some(playback.snapshot());
    owner.playback = Some(playback);
    owner.playback_intent = PlaybackIntent::Playing;
    owner.bind_playback_operation(generation);
    ReceiptFixture {
        owner,
        simulation,
        b: Some(sb),
        armed,
        failures,
    }
}
fn receipt_started(f: &mut ReceiptFixture) {
    let start = Instant::now();
    loop {
        let snapshot = f.owner.refresh_playback_snapshot().unwrap();
        f.owner.eq_tick();
        assert!(snapshot.failure.is_none(), "{snapshot:?}");
        if f.simulation
            .records
            .lock()
            .unwrap()
            .first()
            .is_some_and(|r| r.started)
        {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "The original output did not start: {snapshot:?}, setup={:?}, failure={:?}",
            f.owner.playback.as_ref().unwrap().startup_diagnostic(),
            f.owner.playback.as_ref().unwrap().failure_detail(),
        );
        thread::sleep(Duration::from_millis(1));
    }
}
fn receipt_drive(simulation: &Simulation, target: u64) {
    let start = Instant::now();
    loop {
        let consumed = simulation.records.lock().unwrap()[0].consumed;
        if consumed == target {
            return;
        }
        assert!(consumed < target);
        simulation
            .credit
            .store((target - consumed).min(128) as u32, Ordering::Release);
        thread::sleep(Duration::from_millis(3));
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "Actual device progress stalled"
        );
    }
}
fn receipt_prepared(f: &mut ReceiptFixture) -> u64 {
    let source = f.b.take().unwrap();
    let (format, pin, labels) = prepare(&source, &AtomicBool::new(false)).unwrap();
    f.owner.successor = Some(PendingSuccessor {
        action: f.owner.action,
        epoch: f.owner.epoch,
        request: 1,
        track: Some(source.anchor.id()),
        retry: false,
    });
    f.armed.store(true, Ordering::Release);
    f.owner.prepared(Prepared {
        epoch: f.owner.epoch,
        revision: f.owner.library.database_generation(),
        result: Ok((source, format, pin, labels)),
    });
    assert_eq!(f.failures.load(Ordering::Acquire), 1);
    f.owner
        .successor_projection
        .as_ref()
        .expect("Accepted B must keep its lease")
        .session
}
fn receipt_retired(owner: &mut Owner) -> DeviceSnapshot {
    let start = Instant::now();
    loop {
        let snapshot = owner.refresh_playback_snapshot().unwrap();
        if snapshot.worker_completed && snapshot.output_stop_acknowledged {
            return snapshot;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "Original task did not retire: {snapshot:?}"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn receipt_fixture_uncaptured_processing_intent_requires_drain_on_original_output() {
    let sandbox = Sandbox::new("receipt-uncaptured-processing-control");
    let mut f = receipt_pair(&sandbox);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        receipt_started(&mut f);
        assert!(f.owner.eq_successor_requires_drain());
        let a = f.owner.playback.as_ref().unwrap().snapshot().source_session;
        let b = receipt_prepared(&mut f);
        assert_ne!(a, b);
        assert_eq!(f.owner.successor_projection.as_ref().unwrap().session, b);
        receipt_drive(&f.simulation, 8193);
        let deadline = Instant::now() + Duration::from_secs(10);
        let final_snapshot = loop {
            let snapshot = f.owner.refresh_playback_snapshot().unwrap();
            if snapshot.worker_completed && snapshot.output_stop_acknowledged { break snapshot; }
            f.simulation.credit.store(2048, Ordering::Release);
            assert!(Instant::now() < deadline, "Required drain did not retire its original output: {snapshot:?}");
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(final_snapshot.source_session, a);
        assert_eq!(final_snapshot.played_position_frames, 8193);
        assert_eq!(final_snapshot.state, DeviceState::Ended);
        assert!(final_snapshot.failure.is_none());
        assert_eq!(f.owner.view.playing, Some(TrackId::new(1).unwrap()));
        assert_eq!(f.simulation.records.lock().unwrap().len(), 1);
        assert_eq!(f.failures.load(Ordering::Acquire), 1);
        println!("UNCAPTURED_INTENT requires_drain=true accepted_b={b} final_a={a} frames={} outputs=1", final_snapshot.played_position_frames);
    }));
    boundary_close(f.owner);
    if let Err(error) = result { std::panic::resume_unwind(error); }
}
#[test]
fn receipt_next_failed_wake_keeps_application_lease_and_final_consumed_b() {
    let sandbox = Sandbox::new("receipt-consumed-b");
    let mut f = receipt_gapless_pair(&sandbox);
    receipt_started(&mut f);
    let original = f.owner.view.playback.as_ref().unwrap().source_session;
    let b = receipt_prepared(&mut f);
    let receipt = f
        .owner
        .playback
        .as_ref()
        .unwrap()
        .successor_receipt()
        .unwrap();
    assert_eq!(receipt.source_session, Some(b));
    assert_eq!(
        receipt.notification_error,
        Some(transport::Error::Device(-151))
    );
    assert_eq!(f.owner.view.playing, Some(TrackId::new(1).unwrap()));
    assert!(f.owner.view.error.as_ref().unwrap().contains("-151"));
    assert!(matches!(
        f.owner.playback.as_ref().unwrap().queue_successor(
            Some(&f.owner.successor_projection.as_ref().unwrap().source),
            1,
            1
        ),
        Err(DeviceControlError::Exhausted)
    ));
    assert_eq!(
        f.owner.playback.as_ref().unwrap().successor_receipt(),
        Some(receipt)
    );
    boundary_before_cross(&mut f.owner, &f.simulation, 8193);
    receipt_drive(&f.simulation, 8193 + 64);
    // No frontend polls while crossing A/B. Observe consumed B before retirement.
    let start = Instant::now();
    loop {
        let snapshot = f.owner.refresh_playback_snapshot().unwrap();
        if snapshot.source_session == b && snapshot.played_position_frames == 64 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(f.owner.view.playing, Some(TrackId::new(2).unwrap()));
    f.owner
        .playback
        .as_ref()
        .unwrap()
        .queue_successor(None, 0, 0)
        .unwrap();
    // A later success must not reattribute the retained old notification error.
    f.owner.view.error = None;
    f.owner.observe_successor_notification();
    assert!(f.owner.view.error.is_none());
    assert_eq!(
        f.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_receipt()
            .unwrap()
            .notification_error,
        None
    );
    assert_eq!(
        f.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_notification_failure(),
        Some(receipt)
    );
    f.owner.command(Command::Pause);
    let final_snapshot = receipt_retired(&mut f.owner);
    assert_ne!(b, original);
    assert_eq!(final_snapshot.source_session, b);
    assert_eq!(final_snapshot.played_position_frames, 64);
    assert!(final_snapshot.failure.is_none());
    boundary_assert_b(&mut f.owner, b);
    assert_eq!(
        f.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_notification_failure(),
        Some(receipt)
    );
    assert_eq!(f.simulation.records.lock().unwrap().len(), 1);
    println!(
        "receipt consumed: accepted={b} final={} frame={} wake={:?} outputs=1",
        final_snapshot.source_session,
        final_snapshot.played_position_frames,
        receipt.notification_error
    );
    assert_eq!(f.failures.load(Ordering::Acquire), 1);
    boundary_close(f.owner);
}
#[test]
fn receipt_failed_wake_final_halt_can_cross_into_b_without_early_projection_release() {
    let sandbox = Sandbox::new("receipt-final-cross-b");
    let mut f = receipt_gapless_pair(&sandbox);
    receipt_started(&mut f);
    let b = receipt_prepared(&mut f);
    boundary_before_cross(&mut f.owner, &f.simulation, 8193);
    let hold = f.simulation.halt_gate.arm();
    f.owner.command(Command::Pause);
    assert_eq!(f.owner.view.playing, Some(TrackId::new(1).unwrap()));
    assert_eq!(f.owner.successor_projection.as_ref().unwrap().session, b);
    boundary_cross_during_halt(&f.simulation, 8193);
    drop(hold);
    let final_snapshot = receipt_retired(&mut f.owner);
    assert_eq!(final_snapshot.source_session, b);
    boundary_assert_b(&mut f.owner, b);
    assert_eq!(f.simulation.records.lock().unwrap().len(), 1);
    println!(
        "receipt final halt: accepted={b} final={} frame={} released={} completed={}",
        final_snapshot.source_session,
        final_snapshot.played_position_frames,
        final_snapshot.output_stop_acknowledged,
        final_snapshot.worker_completed
    );
    boundary_close(f.owner);
}
#[test]
fn receipt_failed_wake_does_not_replace_output_error_or_consumed_b() {
    let sandbox = Sandbox::new("receipt-error-b");
    let mut f = receipt_gapless_pair(&sandbox);
    receipt_started(&mut f);
    let b = receipt_prepared(&mut f);
    let notification = f
        .owner
        .playback
        .as_ref()
        .unwrap()
        .successor_notification_failure();
    boundary_before_cross(&mut f.owner, &f.simulation, 8193);
    receipt_drive(&f.simulation, 8193 + 64);
    f.simulation.fail_write.store(true, Ordering::Release);
    f.simulation.credit.store(128, Ordering::Release);
    let final_snapshot = receipt_retired(&mut f.owner);
    assert_eq!(final_snapshot.source_session, b);
    assert_eq!(
        final_snapshot.failure,
        Some(DeviceFailure::Native(NativeError::Windows(-91)))
    );
    assert_eq!(
        f.owner
            .playback
            .as_ref()
            .unwrap()
            .successor_notification_failure(),
        notification
    );
    println!(
        "receipt output error: accepted={b} final={} frame={} output={:?} notification={notification:?}",
        final_snapshot.source_session,
        final_snapshot.played_position_frames,
        final_snapshot.failure
    );
    assert!(
        f.owner
            .playback
            .as_ref()
            .unwrap()
            .failure_detail()
            .unwrap()
            .contains("-91")
    );
    assert_eq!(f.owner.view.playing, Some(TrackId::new(2).unwrap()));
    assert_eq!(f.simulation.records.lock().unwrap().len(), 1);
    boundary_close(f.owner);
}
#[test]
fn receipt_canceled_before_consumption_retains_b_until_actual_retirement() {
    let sandbox = Sandbox::new("receipt-canceled-b");
    let mut f = receipt_pair(&sandbox);
    receipt_started(&mut f);
    let original = f.owner.view.playback.as_ref().unwrap().source_session;
    receipt_prepared(&mut f);
    receipt_drive(&f.simulation, 64);
    let hold = f.simulation.halt_gate.arm();
    f.owner.command(Command::Pause);
    let start = Instant::now();
    while !f.simulation.halt_gate.reached.load(Ordering::Acquire) {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    f.owner.retire();
    assert!(f.owner.successor_projection.is_some());
    let held = f.owner.refresh_playback_snapshot().unwrap();
    assert!(!held.worker_completed && !held.output_stop_acknowledged);
    assert!(f.owner.successor_projection.is_some());
    assert_eq!(held.source_session, original);
    drop(hold);
    let final_snapshot = receipt_retired(&mut f.owner);
    assert_eq!(final_snapshot.source_session, original);
    assert_eq!(final_snapshot.played_position_frames, 64);
    assert!(f.owner.successor_projection.is_none());
    assert_eq!(f.simulation.records.lock().unwrap().len(), 1);
    boundary_close(f.owner);
}
#[test]
fn receipt_finish_failed_wake_is_accepted_once_and_original_error_is_retained() {
    let sandbox = Sandbox::new("receipt-finish");
    let mut f = receipt_pair(&sandbox);
    receipt_started(&mut f);
    f.owner.fail("Original control error");
    f.armed.store(true, Ordering::Release);
    assert_eq!(
        f.owner
            .playback
            .as_ref()
            .unwrap()
            .queue_successor(None, 0, 0)
            .unwrap(),
        None
    );
    f.owner.observe_successor_notification();
    let receipt = f
        .owner
        .playback
        .as_ref()
        .unwrap()
        .successor_receipt()
        .unwrap();
    assert_eq!(receipt.source_session, None);
    assert_eq!(receipt.ticket, None);
    assert_eq!(
        receipt.notification_error,
        Some(transport::Error::Device(-151))
    );
    assert_eq!(
        f.owner.view.error.as_deref(),
        Some("Original control error")
    );
    assert!(matches!(
        f.owner
            .playback
            .as_ref()
            .unwrap()
            .queue_successor(None, 0, 0),
        Err(DeviceControlError::Exhausted)
    ));
    receipt_drive(&f.simulation, 8193);
    // Supply terminal padding consumption without another delivery.
    let start = Instant::now();
    loop {
        let snapshot = f.owner.refresh_playback_snapshot().unwrap();
        if snapshot.worker_completed {
            break;
        }
        f.simulation.credit.store(2048, Ordering::Release);
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(1));
    }
    let final_snapshot = receipt_retired(&mut f.owner);
    assert_eq!(final_snapshot.state, DeviceState::Ended);
    assert_eq!(final_snapshot.played_position_frames, 8193);
    assert_eq!(
        f.owner.playback.as_ref().unwrap().successor_receipt(),
        Some(receipt)
    );
    assert_eq!(f.failures.load(Ordering::Acquire), 1);
    assert_eq!(f.simulation.records.lock().unwrap().len(), 1);
    boundary_close(f.owner);
}
