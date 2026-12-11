// GPL-3.0-only. Actual Application owner and provider; simulated output only.
struct FailureOwnerRun {
    app: Application,
    runner: Option<JoinHandle<ApplicationSnapshot>>,
}
impl FailureOwnerRun {
    fn new(mut owner: Owner) -> Self {
        let app = Application {
            shared: owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        };
        let runner = thread::spawn(move || {
            owner.run();
            owner.view.clone()
        });
        Self {
            app,
            runner: Some(runner),
        }
    }
    fn finish(mut self) -> ApplicationSnapshot {
        self.app.request_close();
        self.runner.take().unwrap().join().unwrap()
    }
}
impl Drop for FailureOwnerRun {
    fn drop(&mut self) {
        self.app.request_close();
        if let Some(runner) = self.runner.take() {
            let _ = runner.join();
        }
    }
}
#[test]
fn failure_fix_detailed_error_is_stable_across_actual_owner_ticks() {
    let sandbox = Sandbox::new("failure-detail-ticks");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    simulation
        .review_device_changed
        .store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(5);
    let failed = loop {
        let s = owner.refresh_playback_snapshot().unwrap();
        if s.worker_completed && s.failure.is_some() {
            break s;
        }
        assert!(Instant::now() < deadline);
        thread::yield_now();
    };
    owner.observe_failure(&failed);
    owner.publish();
    // The initial successor was explicitly admitted by boundary_pair. There is
    // no outstanding successor SQL reply to create a separate legitimate event.
    let run = FailureOwnerRun::new(owner);
    let app = &run.app;
    // Distinct processed gain receipts fence actual normal Owner loops.
    let first = same_gain_fence(&app).error.unwrap();
    assert!(first.contains("DeviceChanged"));
    let second = same_gain_fence(&app).error.unwrap();
    let third = same_gain_fence(&app).error.unwrap();
    let stable = Arc::ptr_eq(&first, &second) && Arc::ptr_eq(&second, &third);
    println!("Stationary detail identity stable={stable}; detail={first}");
    let closed = run.finish();
    assert!(closed.shutdown_error.is_none());
    assert!(
        stable,
        "Stationary detailed failure was republished as a new identity"
    );
}

#[test]
fn failure_fix_owner_seek_cannot_reopen_after_completed_loss() {
    let sandbox = Sandbox::new("failure-seek-retirement");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    let initial = boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    let hold = simulation.halt_gate.arm();
    simulation
        .review_device_changed
        .store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !simulation.halt_gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    let old = initial.generation;
    owner.command(Command::Seek {
        seconds: 0.01,
        track: owner.view.playing.unwrap(),
        generation: old,
        source_session: initial.source_session,
    });
    assert!(owner.pending_seek.as_ref().unwrap().resume);
    drop(hold);
    loop {
        let s = owner.refresh_playback_snapshot().unwrap();
        if s.worker_completed && s.output_stop_acknowledged {
            break;
        }
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    owner.retry_seek();
    let s = owner.refresh_playback_snapshot().unwrap();
    let pending = owner.pending_seek.is_some();
    let sessions = simulation.records.lock().unwrap().len();
    let state = s.state;
    let failure = s.failure;
    assert_eq!(owner.playback_intent, PlaybackIntent::Paused);
    boundary_close(owner);
    assert!(!pending);
    assert_eq!(state, DeviceState::DeviceLost);
    assert_eq!(
        failure,
        Some(DeviceFailure::Native(NativeError::DeviceLost))
    );
    assert_eq!(
        sessions, 1,
        "A derived seek/resume must not reopen output after loss"
    );
}

#[test]
fn failure_fix_detail_observation_keeps_sticky_library_cause() {
    let sandbox = Sandbox::new("failure-sticky-library");
    let (mut owner, simulation, _, _) = boundary_pair(&sandbox, false);
    boundary_wait(&mut owner, |s| s.state == DeviceState::Playing);
    simulation.fail_close.store(true, Ordering::Release);
    simulation
        .review_device_changed
        .store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(5);
    let failed = loop {
        let s = owner.refresh_playback_snapshot().unwrap();
        if s.worker_completed && s.teardown_failure.is_some() {
            break s;
        }
        assert!(Instant::now() < deadline);
        thread::yield_now();
    };
    owner.observe_failure(&failed);
    let detail = owner.view.error.clone().unwrap();
    owner.observe_failure(&failed);
    assert!(Arc::ptr_eq(&detail, owner.view.error.as_ref().unwrap()));
    owner.library_terminated(Arc::from("First fatal library cause"));
    let library = owner.view.library_failure.clone().unwrap();
    // A genuinely new observation must also obey the sticky first cause.
    owner.failure_seen = None;
    owner.observe_failure(&failed);
    assert!(Arc::ptr_eq(&library, owner.view.error.as_ref().unwrap()));
    owner.publish();
    let run = FailureOwnerRun::new(owner);
    let app = &run.app;
    let deadline = Instant::now() + Duration::from_secs(5);
    let sequence = app.try_gain(0.0).unwrap();
    let observed = loop {
        if let Some(v) = app.snapshot() {
            if v.gain_processed >= sequence {
                break v;
            }
        }
        assert!(Instant::now() < deadline);
        thread::yield_now();
    };
    let sticky = Arc::ptr_eq(&library, observed.error.as_ref().unwrap());
    let closed = run.finish();
    assert!(closed.shutdown_error.is_some());
    assert!(
        sticky,
        "A normal Owner tick replaced the first library cause"
    );
}
