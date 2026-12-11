// GPL-3.0-only. Real owner transitions with generated music and simulated output.
use super::*;

fn admit(app: &Application, owner: &mut Owner, command: Command) {
    app.try_command(command).unwrap();
    let (action, command) = owner.shared.take_command().unwrap();
    owner.process_command(action, command);
}

#[track_caller]
fn wait_owner(owner: &mut Owner, ready: impl Fn(&Owner) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready(owner) {
        if let Some(reply) = owner.library.poll_source_result() {
            owner.source_result(reply);
        }
        while let Some(result) = owner.library.try_result() {
            owner.result(result);
        }
        let prepared = owner.preparation.results.lock().unwrap().take();
        if let Some(prepared) = prepared {
            owner.prepared(prepared);
        }
        owner.poll_retirement();
        owner.retries();
        owner.eq_tick();
        owner.queue_tick();
        if let Some(snapshot) = owner.refresh_playback_snapshot() {
            owner.view.playback = Some(snapshot);
        }
        assert!(
            Instant::now() < deadline,
            "owner timed out: {:?}",
            owner.view
        );
        thread::yield_now();
    }
}

fn started_owner(sandbox: &Sandbox) -> (Application, Owner, Arc<Simulation>, [TrackId; 2]) {
    let input = two_sources(sandbox, 100_000);
    let simulation = Arc::new(Simulation::default());
    let output = simulation.clone();
    let mut owner = super::super::tests::owner(sandbox);
    owner.playback_factory = Some(Box::new(move |engine, request| {
        create_playback(output.clone(), engine, request)
    }));
    configure_owner(&mut owner, ExclusiveFormat::Pcm16);
    owner
        .initialize_eq_coordinator(neutral_transport_document())
        .unwrap();
    owner.library.try_import(&input).unwrap();
    wait_owner(&mut owner, |o| o.library.import_progress().finished());
    owner.view.database_generation = owner.library.database_generation();
    owner.query = Query::new("", Direction::Ascending).unwrap();
    owner.refresh_page();
    wait_owner(&mut owner, |o| {
        o.view.page.as_ref().is_some_and(|p| p.rows().len() == 2)
    });
    let ids = std::array::from_fn(|i| owner.view.page.as_ref().unwrap().rows()[i].id());
    let stamp = owner.view.page.as_ref().unwrap().stamp();
    let app = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    admit(&app, &mut owner, Command::Activate {
        track: ids[0],
        stamp,
    });
    wait_owner(&mut owner, |o| {
        o.playback
            .as_ref()
            .is_some_and(|p| p.snapshot().state == DeviceState::Playing)
            && o.view.queues.restored
            && !o.view.queues.busy
    });
    (app, owner, simulation, ids)
}

fn close_owner(owner: &mut Owner) {
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert_eq!(owner.view.state, ApplicationState::Closed);
}

#[test]
fn control_flow_active_reactivation_supersedes_pending_row_without_restarting() {
    for row in [false, true] {
        let sandbox = Sandbox::new("control-flow-reactivate");
        let (app, mut owner, simulation, ids) = started_owner(&sandbox);
        let stamp = owner.view.page.as_ref().unwrap().stamp();
        let before = owner.playback.as_ref().unwrap().snapshot();
        assert_eq!(before.played_position_frames, 0);
        let operation = owner.view.queues.completed;
        admit(&app, &mut owner, Command::Activate {
            track: ids[1],
            stamp,
        });
        // A later activation fences B before the queue owner admits its work.
        if row {
            let ticket = app.begin_row(true).unwrap();
            app.try_row(ticket, ids[0], stamp).unwrap();
            let (action, command) = owner.shared.take_command().unwrap();
            owner.process_command(action, command);
            assert_eq!(owner.view.row_ack.unwrap().outcome, RowOutcome::Accepted);
        } else {
            admit(&app, &mut owner, Command::Activate {
                track: ids[0],
                stamp,
            });
        }
        owner.queue_tick();
        wait_owner(&mut owner, |o| !o.view.queues.busy);
        let after = owner.playback.as_ref().unwrap().snapshot();
        assert_eq!(after.generation, before.generation);
        assert_eq!(after.source_session, before.source_session);
        assert_eq!(owner.view.queues.completed, operation);
        assert_eq!(owner.view.playing, Some(ids[0]));
        close_owner(&mut owner);
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        assert!(owner.view.shutdown_error.is_none());
    }
}

#[test]
fn control_flow_navigation_known_failed_join_admits_no_new_request() {
    let sandbox = Sandbox::new("control-flow-failed-join");
    let (app, mut owner, simulation, _) = started_owner(&sandbox);
    simulation.fail_close.store(true, Ordering::Release);
    owner.close_output();
    poll_retired(&mut owner);
    assert!(owner.playback_join_failures.first.is_some());
    let request = owner.request;
    for command in [Command::Next, Command::Previous] {
        admit(&app, &mut owner, command);
        owner.queue_tick();
    }
    let clean = owner.request == request
        && owner.navigation.is_none()
        && owner.source.is_none()
        && owner.pending_start.is_none()
        && !owner.nav_retry
        && !owner.source_retry
        && !owner.transport_stoppable();
    close_owner(&mut owner);
    assert!(
        clean,
        "navigation admitted work after a failed original join"
    );
    assert!(
        owner
            .view
            .shutdown_error
            .as_deref()
            .unwrap()
            .contains("Teardown")
    );
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
}

#[test]
fn control_flow_failed_join_retires_navigation_admitted_during_close() {
    let sandbox = Sandbox::new("control-flow-pending-join");
    let (app, mut owner, simulation, _) = started_owner(&sandbox);
    let gate = Arc::<crate::playback::device::DeviceTestGate>::default();
    let hold = gate.arm();
    let closing = gate.clone();
    *simulation.close_hook.lock().unwrap() = Some(Box::new(move || closing.pass()));
    simulation.fail_close.store(true, Ordering::Release);
    owner.close_output();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    admit(&app, &mut owner, Command::Next);
    owner.queue_tick();
    let pending = owner.view.queues.busy;
    let scope = owner.library.count_test_control().navigation_scope();
    drop(hold);
    poll_retired(&mut owner);
    wait_owner(&mut owner, |o| !o.view.queues.busy);
    let clean = owner.navigation.is_none()
        && owner.source.is_none()
        && owner.pending_start.is_none()
        && !owner.nav_retry
        && !owner.source_retry
        && !owner.transport_stoppable();
    let retired = owner.library.count_test_control().navigation_scope() > scope;
    close_owner(&mut owner);
    assert!(
        pending,
        "the still-unresolved close may retain bounded intent"
    );
    assert!(
        clean && retired,
        "failed join did not retire all pending transport work"
    );
    assert!(
        owner
            .view
            .shutdown_error
            .as_deref()
            .unwrap()
            .contains("Teardown")
    );
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
}

#[test]
fn control_flow_navigation_failed_live_stop_does_not_dispatch() {
    for panic in [false, true] {
        let sandbox = Sandbox::new("control-flow-live-stop");
        let (app, mut owner, simulation, _) = started_owner(&sandbox);
        if panic {
            *simulation.close_hook.lock().unwrap() =
                Some(Box::new(|| panic!("injected navigation close panic")));
            owner.playback.as_mut().unwrap().stop().unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while owner.playback.as_ref().unwrap().snapshot().failure
                != Some(DeviceFailure::WorkerPanicked)
            {
                assert!(Instant::now() < deadline);
                thread::yield_now();
            }
        } else {
            owner.playback.as_mut().unwrap().request_close();
        }
        let selected = owner.view.queues.selected;
        admit(&app, &mut owner, Command::Next);
        wait_owner(&mut owner, |o| o.view.error.is_some() && !o.view.queues.busy);
        let clean = owner.view.queues.selected == selected
            && owner.navigation.is_none()
            && owner.source.is_none()
            && !owner.nav_retry;
        let error = owner.view.error.clone();
        close_owner(&mut owner);
        assert!(clean, "failed Stop still dispatched navigation");
        let error = error.as_deref().unwrap();
        assert!(
            if panic { panic_diagnostic(error) } else { error.contains("Closed") },
            "{error}"
        );
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        assert_eq!(owner.view.shutdown_error.is_some(), panic);
    }
}

#[test]
fn control_flow_failed_live_teardown_never_prepares_replacement() {
    let sandbox = Sandbox::new("control-flow-prepared-failure");
    let (app, mut owner, simulation, ids) = started_owner(&sandbox);
    let stamp = owner.view.page.as_ref().unwrap().stamp();
    let generation = owner.playback.as_ref().unwrap().snapshot().generation;
    let operation = owner.view.queues.completed;
    simulation.fail_close.store(true, Ordering::Release);
    admit(&app, &mut owner, Command::Activate {
        track: ids[1],
        stamp,
    });
    wait_owner(&mut owner, |o| {
        !o.view.queues.busy
            && o.view.queues.persistence_error.is_some()
            && o.view.queues.last_retirement.is_some_and(|retired| {
                retired.stamp.operation > operation
                    && retired.retired_generation == generation
                    && !retired.reusable
            })
    });
    let retired = owner.view.queues.last_retirement.unwrap();
    assert_eq!(retired.retired_generation, generation);
    assert!(!retired.reusable);
    assert!(owner.source.is_none() && owner.pending_start.is_none());
    assert!(owner.preparation.cancel.is_none());
    assert!(owner.preparation.results.lock().unwrap().is_none());
    assert_eq!(owner.view.playing, Some(ids[0]));
    assert!(!owner.transport_stoppable());
    close_owner(&mut owner);
    assert!(owner.view.shutdown_error.as_deref().unwrap().contains("Teardown"));
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
}

#[test]
fn control_flow_navigation_boundary_has_only_the_initial_stop() {
    for direction in [Navigation::Next, Navigation::Previous] {
        let sandbox = Sandbox::new("control-flow-boundary");
        let (app, mut owner, simulation, _) = started_owner(&sandbox);
        let operation = owner.view.queues.completed;
        let generation = owner.playback.as_ref().unwrap().snapshot().generation;
        let command = match direction {
            Navigation::Next => Command::Next,
            Navigation::Previous => Command::Previous,
        };
        admit(&app, &mut owner, command);
        wait_owner(&mut owner, |owner| {
            !owner.view.queues.busy && owner.view.queues.completed > operation
        });
        let receipt = owner.view.queues.last_retirement.unwrap();
        assert_eq!(receipt.retired_generation, generation);
        assert!(receipt.reusable && receipt.output_stop_acknowledged && receipt.output_owner_joined);
        let after = owner.playback.as_ref().unwrap().snapshot();
        assert_eq!(
            after.generation,
            receipt.stamp.generation,
            "boundary completion issued a second Stop"
        );
        assert!(owner.view.queues.target.is_none());
        assert!(owner.source.is_none() && owner.preparation.results.lock().unwrap().is_none());
        close_owner(&mut owner);
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        assert!(owner.view.shutdown_error.is_none());
    }
}
