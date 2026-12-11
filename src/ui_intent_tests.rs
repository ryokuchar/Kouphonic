use super::tests::isolated_component;
use super::*;
use kouphonic::storage::AppPaths;
use kouphonic::worker::LibraryError;
use rusqlite::Connection;
use std::fs;
use std::path::PathBuf;

#[test]
fn transport_registered_capture_preserves_stale_stop_inverse_and_eight_alternations() {
    transport_capture_schedule(false);
}

fn gain_intent_view(gain: f64) -> (MainWindow, Rc<RefCell<GainIntent>>) {
    let view = isolated_component();
    view.set_ready(true);
    let intent = Rc::new(RefCell::new(GainIntent::default()));
    present_gain_snapshot(&view, &gain_intent_snapshot(gain, 0), &intent);
    (view, intent)
}
fn gain_intent_snapshot(gain: f64, processed: u64) -> ApplicationSnapshot {
    ApplicationSnapshot {
        state: ApplicationState::Ready,
        gain,
        gain_processed: processed,
        ..Default::default()
    }
}
fn notice_id(view: &MainWindow, text: &str) -> Option<SharedString> {
    let rows = view.get_notification_rows();
    (0..rows.row_count())
        .filter_map(|index| rows.row_data(index))
        .filter(|row| row.text.as_str() == text)
        .max_by_key(|row| row.id.parse::<u64>().unwrap())
        .map(|row| row.id)
}
fn notice_visible(view: &MainWindow, id: &str) -> bool {
    let rows = view.get_notification_rows();
    (0..rows.row_count())
        .filter_map(|index| rows.row_data(index))
        .any(|row| row.id.as_str() == id)
}
fn gain_intent_sink(view: &MainWindow, intent: &Rc<RefCell<GainIntent>>) -> Rc<RefCell<Vec<f64>>> {
    let captured = Rc::new(RefCell::new(Vec::new()));
    let record = captured.clone();
    let next = Cell::new(0u64);
    register_gain_callback(
        view,
        intent.clone(),
        Rc::new(RefCell::new(DisplayState::default())),
        move |gain| {
            record.borrow_mut().push(gain);
            next.set(next.get() + 1);
            Ok(next.get())
        },
    );
    captured
}
fn gain_intent_click_mute(view: &MainWindow) {
    let height = view.window().size().height as f32 / view.window().scale_factor();
    assert!(view.get_dock_mute_visible());
    // EQ and Repeat precede Mute in the volume lane.
    let position =
        slint::LogicalPosition::new(16.0 + view.get_dock_volume_x() + 96.0 + 20.0, height - 42.0);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position,
            button: slint::platform::PointerEventButton::Left,
        });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position,
            button: slint::platform::PointerEventButton::Left,
        });
}
fn gain_intent_slider_position(view: &MainWindow) -> slint::LogicalPosition {
    let height = view.window().size().height as f32 / view.window().scale_factor();
    let width = view.get_dock_volume_slider_width();
    assert!(width > 0.0);
    slint::LogicalPosition::new(16.0 + view.get_dock_volume_x() + 142.0 + width / 3.0, height - 42.0)
}

#[test]
fn gain_intent_actual_mute_button_twice_before_publication_restores_prior_gain() {
    let (view, intent) = gain_intent_view(0.2);
    let captured = gain_intent_sink(&view, &intent);
    view.window()
        .set_size(slint::LogicalSize::new(1000.0, 700.0));
    view.show().unwrap();
    let _ = view.window().take_snapshot().unwrap();
    gain_intent_click_mute(&view);
    gain_intent_click_mute(&view);
    assert_eq!(&*captured.borrow(), &[0.0, 0.2]);
    assert_eq!(view.get_gain_percent(), 20.0);
    assert_eq!(intent.borrow().pending, Some(2));
    view.hide().unwrap();
}

#[test]
fn gain_intent_muted_slider_preserves_level_and_rejects_pointer_edits_until_unmute() {
    let (view, intent) = gain_intent_view(0.75);
    let captured = gain_intent_sink(&view, &intent);
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    view.show().unwrap();
    let _ = view.window().take_snapshot().unwrap();
    assert_eq!(view.get_dock_volume_value(), 75.);
    assert!(view.get_dock_volume_enabled());
    gain_intent_click_mute(&view);
    assert!(view.get_application_muted());
    assert_eq!(view.get_gain_percent(), 0., "Application audio is muted");
    assert_eq!(
        view.get_dock_volume_value(),
        75.,
        "Thumb stays at its prior level"
    );
    assert!(!view.get_dock_volume_enabled());
    // A real pointer click and wheel over the disabled slider cannot submit gain.
    let position = gain_intent_slider_position(&view);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position,
            button: slint::platform::PointerEventButton::Left,
        });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position,
            button: slint::platform::PointerEventButton::Left,
        });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position,
            delta_x: 0.,
            delta_y: 120.,
        });
    present_gain_snapshot(&view, &gain_intent_snapshot(0.75, 0), &intent);
    assert_eq!(view.get_dock_volume_value(), 75.);
    assert!(!view.get_dock_volume_enabled());
    present_gain_snapshot(&view, &gain_intent_snapshot(0., 1), &intent);
    assert_eq!(view.get_dock_volume_value(), 75.);
    gain_intent_click_mute(&view);
    assert_eq!(&*captured.borrow(), &[0., 0.75]);
    assert!(view.get_dock_volume_enabled());
    assert_eq!(view.get_dock_volume_value(), 75.);
    view.hide().unwrap();
}

#[test]
fn gain_intent_eight_toggles_use_latest_admitted_value_and_old_snapshot_cannot_recapture() {
    let (view, intent) = gain_intent_view(0.2);
    let captured = gain_intent_sink(&view, &intent);
    for index in 0..8 {
        view.invoke_toggle_mute();
        let expected = if index % 2 == 0 { 0.0 } else { 20.0 };
        assert_eq!(view.get_gain_percent(), expected);
        present_gain_snapshot(&view, &gain_intent_snapshot(0.2, 0), &intent);
        assert_eq!(view.get_gain_percent(), expected);
        assert_eq!(intent.borrow().pending, Some(index + 1));
    }
    assert_eq!(
        &*captured.borrow(),
        &[0.0, 0.2, 0.0, 0.2, 0.0, 0.2, 0.0, 0.2]
    );
    present_gain_snapshot(&view, &gain_intent_snapshot(0.2, 8), &intent);
    assert!(intent.borrow().pending.is_none());
    assert_eq!(view.get_before_mute(), 20.0);
}

#[test]
fn gain_intent_rapid_sliders_ignore_same_value_old_ack_and_out_of_order_publications() {
    let (view, intent) = gain_intent_view(0.2);
    let captured = gain_intent_sink(&view, &intent);
    for percent in [80.0, 25.0, 80.0] {
        view.set_gain_percent(percent); // Standard Slider mutates before changed().
        view.invoke_gain(percent);
    }
    assert_eq!(&*captured.borrow(), &[0.8, 0.25, 0.8]);
    for (gain, processed) in [(0.8, 1), (0.25, 2), (0.2, 0)] {
        present_gain_snapshot(&view, &gain_intent_snapshot(gain, processed), &intent);
        assert_eq!(view.get_gain_percent(), 80.0);
        assert_eq!(view.get_before_mute(), 80.0);
        assert_eq!(intent.borrow().pending, Some(3));
    }
    present_gain_snapshot(&view, &gain_intent_snapshot(0.8, 3), &intent);
    assert!(intent.borrow().pending.is_none());
    present_gain_snapshot(&view, &gain_intent_snapshot(0.5, 4), &intent); // Later legacy gain is authoritative too.
    present_gain_snapshot(&view, &gain_intent_snapshot(0.8, 3), &intent);
    assert_eq!(view.get_gain_percent(), 50.0);
    assert_eq!(view.get_before_mute(), 50.0);
}

#[test]
fn gain_intent_rejected_slider_and_mute_restore_prior_admitted_target_without_losing_pending() {
    let (view, intent) = gain_intent_view(0.2);
    let failure = Rc::new(Cell::new(None));
    let result = failure.clone();
    let next = Cell::new(0u64);
    register_gain_callback(
        &view,
        intent.clone(),
        Rc::new(RefCell::new(DisplayState::default())),
        move |_| {
            if let Some(error) = result.get() {
                return Err(error);
            }
            next.set(next.get() + 1);
            Ok(next.get())
        },
    );
    view.set_gain_percent(75.0);
    view.invoke_gain(75.0);
    for error in [
        CommandAdmission::Busy,
        CommandAdmission::Full,
        CommandAdmission::Closed,
        CommandAdmission::Invalid,
        CommandAdmission::Superseded,
    ] {
        failure.set(Some(error));
        view.set_gain_percent(25.0);
        view.invoke_gain(25.0);
        assert_eq!(view.get_gain_percent(), 75.0);
        assert_eq!(view.get_before_mute(), 75.0);
        assert_eq!(intent.borrow().pending, Some(1));
        view.invoke_toggle_mute();
        assert_eq!(view.get_gain_percent(), 75.0);
        assert_eq!(view.get_before_mute(), 75.0);
        assert!(view.get_error_message().contains("not accepted"));
        present_gain_snapshot(&view, &gain_intent_snapshot(0.2, 0), &intent);
        assert_eq!(view.get_gain_percent(), 75.0);
    }
    present_gain_snapshot(&view, &gain_intent_snapshot(0.75, 1), &intent);
    assert!(intent.borrow().pending.is_none());
    let latest = notice_id(&view, &view.get_error_message()).unwrap();
    failure.set(None);
    view.invoke_gain(50.0);
    assert!(!notice_visible(&view, &latest));
    assert!(intent.borrow().feedback.is_none());
    let other = "Another callback's feedback";
    notification_root::report(&view, notifications::Owner::Feedback, other);
    let other_id = notice_id(&view, other).unwrap();
    view.invoke_gain(25.0);
    assert_eq!(notice_id(&view, other), Some(other_id.clone()));
    failure.set(Some(CommandAdmission::Full));
    view.invoke_gain(0.0);
    assert_eq!(notice_id(&view, other), Some(other_id));
    assert!(intent.borrow().feedback.as_ref().unwrap().contains("Full"));
}

#[test]
fn gain_intent_saved_zero_and_positive_unmute_memory_survive_eligible_publications() {
    let (view, intent) = gain_intent_view(0.0);
    let captured = gain_intent_sink(&view, &intent);
    assert_eq!(view.get_gain_percent(), 0.0);
    assert_eq!(
        view.get_before_mute(),
        0.0,
        "Saved zero is an editable level"
    );
    assert!(!view.get_application_muted());
    view.invoke_toggle_mute();
    assert!(view.get_application_muted());
    assert_eq!(view.get_dock_volume_value(), 0.0);
    view.invoke_toggle_mute();
    assert!(!view.get_application_muted());
    assert_eq!(view.get_gain_percent(), 0.0);
    view.set_gain_percent(50.0);
    view.invoke_gain(50.0);
    view.invoke_toggle_mute();
    present_gain_snapshot(&view, &gain_intent_snapshot(0.5, 3), &intent);
    assert_eq!(view.get_gain_percent(), 0.0);
    assert_eq!(view.get_before_mute(), 50.0);
    present_gain_snapshot(&view, &gain_intent_snapshot(0.0, 4), &intent);
    view.invoke_toggle_mute();
    assert_eq!(&*captured.borrow(), &[0.0, 0.0, 0.5, 0.0, 0.5]);
}

#[test]
fn gain_intent_actual_slider_rejection_and_publication_rehydrate_thumb_before_mute() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (view, intent) = gain_intent_view(0.75);
    let reject = Rc::new(Cell::new(true));
    let rejected = reject.clone();
    let captured = Rc::new(RefCell::new(Vec::new()));
    let record = captured.clone();
    let next = Cell::new(0);
    register_gain_callback(
        &view,
        intent.clone(),
        Rc::new(RefCell::new(DisplayState::default())),
        move |gain| {
            record.borrow_mut().push(gain);
            if rejected.get() {
                return Err(CommandAdmission::Busy);
            }
            next.set(next.get() + 1);
            Ok(next.get())
        },
    );
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    view.show().unwrap();
    let _ = view.window().take_snapshot().unwrap();
    let position = gain_intent_slider_position(&view);
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    assert!(
        !captured.borrow().is_empty(),
        "Actual enabled Slider input reached admission"
    );
    assert!((captured.borrow()[0] - 0.75).abs() > 0.01);
    assert_eq!(view.get_gain_percent(), 75.);
    assert_eq!(view.get_volume_level(), 75.);
    assert_eq!(
        view.get_dock_volume_value(),
        75.,
        "Rejected widget write is restored"
    );
    reject.set(false);
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    let accepted = intent.borrow().displayed;
    assert_ne!(accepted, 75.);
    assert_eq!(view.get_dock_volume_value(), accepted);
    present_gain_snapshot(&view, &gain_intent_snapshot(0.75, 0), &intent);
    assert_eq!(
        view.get_dock_volume_value(),
        accepted,
        "Old ACK cannot restore stale level"
    );
    present_gain_snapshot(
        &view,
        &gain_intent_snapshot(f64::from(accepted) / 100., 1),
        &intent,
    );
    present_gain_snapshot(&view, &gain_intent_snapshot(0.43, 2), &intent);
    assert_eq!(
        view.get_dock_volume_value(),
        43.,
        "Later authoritative owner level rehydrates"
    );
    view.invoke_toggle_mute();
    assert!(view.get_application_muted());
    assert_eq!(view.get_dock_volume_value(), 43.);
    assert!(!view.get_dock_volume_enabled());
    reject.set(true);
    view.invoke_toggle_mute();
    assert!(
        view.get_application_muted(),
        "Rejected unmute retains accepted intent"
    );
    assert_eq!(view.get_dock_volume_value(), 43.);
    reject.set(false);
    view.invoke_toggle_mute();
    assert!(!view.get_application_muted());
    assert_eq!(view.get_dock_volume_value(), 43.);
    assert!(view.get_dock_volume_enabled());
    view.hide().unwrap();
}

#[test]
fn gain_intent_library_failure_keeps_gain_available_and_control_error_ack_keeps_feedback() {
    let (view, intent) = gain_intent_view(0.2);
    let captured = gain_intent_sink(&view, &intent);
    view.set_ready(false);
    view.set_library_failed(true);
    view.set_notification_error("Generated library failure".into());
    view.invoke_gain(75.0);
    let mut failed = gain_intent_snapshot(0.2, 0);
    failed.state = ApplicationState::Error;
    failed.library_failure = Some("Generated library failure".into());
    present_gain_snapshot(&view, &failed, &intent);
    assert_eq!(view.get_gain_percent(), 75.0);
    assert_eq!(intent.borrow().pending, Some(1));
    assert_eq!(view.get_error_message(), "Generated library failure");
    failed.gain = 0.75;
    failed.gain_processed = 1;
    present_gain_snapshot(&view, &failed, &intent);
    assert!(intent.borrow().pending.is_none());
    assert_eq!(view.get_gain_percent(), 75.0);
    assert_eq!(view.get_error_message(), "Generated library failure");
    assert_eq!(&*captured.borrow(), &[0.75]);

    // A normal control error is separate: fatal library copy keeps priority.
    drop(view);
    drop(intent);
    let view = MainWindow::new().unwrap(); // This test thread already owns its backend.
    view.set_ready(true);
    let intent = Rc::new(RefCell::new(GainIntent::default()));
    present_gain_snapshot(&view, &gain_intent_snapshot(0.2, 0), &intent);
    gain_intent_sink(&view, &intent);
    view.invoke_gain(75.0);
    let mut processed = gain_intent_snapshot(0.75, 1);
    processed.error = Some("Generated volume control error".into());
    view.set_notification_error(processed.error.as_deref().unwrap().into());
    present_gain_snapshot(&view, &processed, &intent);
    assert!(intent.borrow().pending.is_none());
    assert_eq!(view.get_gain_percent(), 75.0);
    assert_eq!(view.get_error_message(), "Generated volume control error");
}

#[test]
fn gain_intent_cached_owner_error_survives_acceptance_and_same_arc_before_after_ack() {
    let (view, intent) = gain_intent_view(0.2);
    let state = Rc::new(RefCell::new(DisplayState::default()));
    let owner_error: Arc<str> = "Generated device error remains unresolved".into();
    let mut snapshot = gain_intent_snapshot(0.2, 0);
    snapshot.error = Some(owner_error.clone());
    present_error_snapshot(&view, &snapshot, &state, &intent);
    assert!(Arc::ptr_eq(
        state.borrow().last_error.as_ref().unwrap(),
        &owner_error
    ));
    register_gain_callback(&view, intent.clone(), state.clone(), |_| Ok(1));
    view.invoke_gain(75.0);
    assert_eq!(view.get_error_message(), owner_error.as_ref());
    assert_eq!(intent.borrow().pending, Some(1));
    // Exactly the production timer's two presenters and unchanged Arc cache.
    present_gain_snapshot(&view, &snapshot, &intent);
    present_error_snapshot(&view, &snapshot, &state, &intent);
    assert_eq!(view.get_error_message(), owner_error.as_ref());
    snapshot.gain = 0.75;
    snapshot.gain_processed = 1;
    present_gain_snapshot(&view, &snapshot, &intent);
    present_error_snapshot(&view, &snapshot, &state, &intent);
    assert!(intent.borrow().pending.is_none());
    assert_eq!(view.get_error_message(), owner_error.as_ref());
    assert!(Arc::ptr_eq(
        state.borrow().last_error.as_ref().unwrap(),
        &owner_error
    ));
    assert!(intent.borrow().feedback.is_none());
}

#[test]
fn gain_intent_cached_fatal_library_error_survives_busy_full_rejection_and_same_arc() {
    let (view, intent) = gain_intent_view(0.2);
    let state = Rc::new(RefCell::new(DisplayState::default()));
    let fatal: Arc<str> = "Generated fatal library error must keep priority".into();
    let mut snapshot = gain_intent_snapshot(0.2, 0);
    snapshot.state = ApplicationState::Error;
    snapshot.library_failure = Some(fatal.clone());
    snapshot.error = Some(fatal.clone());
    present_library_controls(&view, &snapshot);
    present_error_snapshot(&view, &snapshot, &state, &intent);
    let fatal_id = notice_id(&view, fatal.as_ref()).unwrap();
    let rejection = Rc::new(Cell::new(CommandAdmission::Busy));
    let result = rejection.clone();
    register_gain_callback(&view, intent.clone(), state.clone(), move |_| {
        Err(result.get())
    });
    for error in [CommandAdmission::Busy, CommandAdmission::Full] {
        rejection.set(error);
        view.set_gain_percent(75.0);
        view.invoke_gain(75.0);
        assert_eq!(view.get_gain_percent(), 20.0);
        assert_eq!(notice_id(&view, fatal.as_ref()), Some(fatal_id.clone()));
        present_gain_snapshot(&view, &snapshot, &intent);
        present_error_snapshot(&view, &snapshot, &state, &intent);
        assert_eq!(notice_id(&view, fatal.as_ref()), Some(fatal_id.clone()));
        assert!(Arc::ptr_eq(
            state.borrow().last_error.as_ref().unwrap(),
            &fatal
        ));
        assert!(intent.borrow().pending.is_none());
        assert!(intent.borrow().feedback.as_ref().unwrap().contains(&format!("{error:?}")));
    }
}

#[test]
fn gain_intent_close_and_terminal_owner_failure_retire_pending_without_late_controls() {
    let (view, intent) = gain_intent_view(0.2);
    let captured = gain_intent_sink(&view, &intent);
    view.invoke_gain(75.0);
    view.set_closing(true);
    present_gain_snapshot(&view, &gain_intent_snapshot(0.2, 0), &intent);
    assert!(intent.borrow().pending.is_none());
    view.invoke_toggle_mute();
    view.invoke_gain(25.0);
    assert_eq!(&*captured.borrow(), &[0.75]);
    assert_eq!(view.get_gain_percent(), 75.0);

    drop(view);
    drop(intent);
    let view = MainWindow::new().unwrap(); // Reuse the initialized headless backend.
    view.set_ready(true);
    let intent = Rc::new(RefCell::new(GainIntent::default()));
    present_gain_snapshot(&view, &gain_intent_snapshot(0.2, 0), &intent);
    gain_intent_sink(&view, &intent);
    view.invoke_gain(75.0);
    let mut terminal = gain_intent_snapshot(0.2, 0);
    terminal.state = ApplicationState::Error;
    present_gain_snapshot(&view, &terminal, &intent);
    assert!(intent.borrow().pending.is_none());
}
#[test]
fn transport_registered_capture_preserves_inverse_play_and_eight_alternations() {
    transport_capture_schedule(true);
}
fn transport_capture_schedule(initial: bool) {
    let fixture = Fixture::new();
    let app = fixture.app();
    let mut old = wait(&app, |s| s.state == ApplicationState::Ready);
    old.transport_stoppable = initial;
    let view = isolated_component();
    let intent = Rc::new(RefCell::new(TransportIntent::default()));
    present_transport_snapshot(&view, &old, &intent);
    let captured = Rc::new(RefCell::new(Vec::new()));
    let record = captured.clone();
    let source = old.clone();
    let admission = app.clone();
    register_play_pause_callback(
        &view,
        intent.clone(),
        Rc::new(RefCell::new(DisplayState::default())),
        move || Some(source.clone()),
        move |stop, epoch, predecessor| {
            // Real production admission/tickets. Transient contention is
            // retried in this schedule fixture, not in the UI callback.
            let started = std::time::Instant::now();
            loop {
                match admission.try_play_pause(stop, epoch, predecessor) {
                    Ok(ticket) => {
                        record.borrow_mut().push((stop, ticket, predecessor));
                        return Ok(ticket);
                    }
                    Err(kouphonic::application::CommandAdmission::Busy) => {
                        assert!(started.elapsed() < Duration::from_secs(5));
                        std::thread::yield_now();
                    }
                    Err(error) => return Err(error),
                }
            }
        },
    );
    let mut older_ack = None;
    for index in 0..8 {
        view.invoke_play_pause();
        assert_eq!(view.get_transport_stoppable(), initial == (index % 2 == 1));
        let mut unrelated = old.clone();
        unrelated.transport_epoch = 999; // Never an acknowledgment.
        unrelated.state = ApplicationState::Error;
        unrelated.library_failure = Some("Old terminal error".into());
        for snapshot in [&old, &unrelated] {
            present_transport_snapshot(&view, snapshot, &intent);
            assert_eq!(view.get_transport_stoppable(), initial == (index % 2 == 1));
            assert!(intent.borrow().pending.is_some());
        }
        if let Some(snapshot) = &older_ack {
            present_transport_snapshot(&view, snapshot, &intent);
            assert_eq!(view.get_transport_stoppable(), initial == (index % 2 == 1));
            assert!(intent.borrow().pending.is_some());
        }
        let latest = captured.borrow().last().unwrap().1;
        older_ack = Some(wait(&app, |s| s.transport_settled(latest)));
    }
    let recorded = captured.borrow();
    assert_eq!(recorded.len(), 8);
    for (index, (stop, _, predecessor)) in recorded.iter().enumerate() {
        assert_eq!(*stop, initial != (index % 2 == 1));
        assert_eq!(*predecessor, index.checked_sub(1).map(|i| recorded[i].1));
    }
    let last = recorded[7].1;
    drop(recorded);
    let settled = wait(&app, |s| s.transport_settled(last));
    present_transport_snapshot(&view, &settled, &intent);
    assert!(intent.borrow().pending.is_none());
    assert_eq!(view.get_transport_stoppable(), settled.transport_stoppable);
    present_transport_snapshot(&view, &old, &intent);
    assert_eq!(view.get_transport_stoppable(), settled.transport_stoppable);
    finish(view, app);
}
#[test]
fn transport_callback_failed_admissions_preserve_feedback_and_existing_pending_intent() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let old = wait(&app, |s| s.state == ApplicationState::Ready);
    let ticket = loop {
        match app.try_play_pause(false, old.transport_epoch, None) {
            Ok(ticket) => break ticket,
            Err(CommandAdmission::Busy) => std::thread::yield_now(),
            other => panic!("unexpected admission {other:?}"),
        }
    };
    let view = isolated_component();
    let intent = Rc::new(RefCell::new(TransportIntent::default()));
    let failure = Rc::new(Cell::new(Some(CommandAdmission::Busy)));
    let admission = failure.clone();
    register_play_pause_callback(
        &view,
        intent.clone(),
        Rc::new(RefCell::new(DisplayState::default())),
        move || Some(old.clone()),
        move |_, _, _| admission.get().map_or(Ok(ticket), Err),
    );
    for error in [
        CommandAdmission::Busy,
        CommandAdmission::Full,
        CommandAdmission::Closed,
        CommandAdmission::Invalid,
        CommandAdmission::Superseded,
    ] {
        failure.set(Some(error));
        view.invoke_play_pause();
        assert!(!view.get_transport_stoppable());
        assert!(intent.borrow().pending.is_none());
    }
    failure.set(None);
    view.invoke_play_pause();
    assert!(view.get_transport_stoppable());
    assert_eq!(intent.borrow().pending, Some((ticket, true)));
    for error in [
        CommandAdmission::Busy,
        CommandAdmission::Full,
        CommandAdmission::Closed,
        CommandAdmission::Invalid,
        CommandAdmission::Superseded,
    ] {
        failure.set(Some(error));
        view.invoke_play_pause();
        assert!(view.get_transport_stoppable());
        assert_eq!(intent.borrow().pending, Some((ticket, true)));
    }
    let settled = wait(&app, |s| s.transport_settled(ticket));
    present_transport_snapshot(&view, &settled, &intent);
    assert!(intent.borrow().pending.is_none());
    finish(view, app);
}
#[test]
fn transport_registered_rejection_disconnection_and_terminal_cleanup_keep_one_slot() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let old = wait(&app, |s| s.state == ApplicationState::Ready);
    let view = isolated_component();
    let intent =
        register_transport_callbacks(&view, &app, &Rc::new(RefCell::new(DisplayState::default())));
    // Closed is actual disconnected-owner admission, no fabricated ticket.
    app.request_close();
    view.invoke_play_pause();
    assert!(intent.borrow().pending.is_none());
    assert!(!view.get_transport_stoppable());
    assert!(view.get_error_message().contains("Closed"));
    // A genuine ticket cannot be erased by a lower-watermark terminal poll.
    let fixture2 = Fixture::new();
    let app2 = fixture2.app();
    let current = wait(&app2, |s| s.state == ApplicationState::Ready);
    let ticket = loop {
        match app2.try_play_pause(false, current.transport_epoch, None) {
            Ok(ticket) => break ticket,
            Err(kouphonic::application::CommandAdmission::Busy) => std::thread::yield_now(),
            other => panic!("unexpected admission: {other:?}"),
        }
    };
    intent.borrow_mut().pending = Some((ticket, true));
    view.set_transport_stoppable(true);
    let mut terminal = old;
    terminal.state = ApplicationState::Closing;
    present_transport_snapshot(&view, &terminal, &intent);
    assert!(intent.borrow().pending.is_some());
    assert!(view.get_transport_stoppable());
    app2.request_close();
    let terminal = wait(&app2, |s| s.transport_settled(ticket));
    present_transport_snapshot(&view, &terminal, &intent);
    assert!(intent.borrow().pending.is_none());
    assert!(!view.get_transport_stoppable());
    // Local Close immediately clears even if the owner has not yet published.
    intent.borrow_mut().pending = Some((ticket, true));
    view.set_closing(true);
    present_transport_snapshot(&view, &current, &intent);
    assert!(intent.borrow().pending.is_none());
    assert!(!view.get_transport_stoppable());
    finish(view, app2);
    let start = std::time::Instant::now();
    while !app.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    Rc::try_unwrap(app).ok().unwrap().join().unwrap();
}
#[path = "database/sort_keys.rs"]
mod fixture_codec;
struct Fixture(PathBuf, RefCell<Option<std::rc::Weak<Application>>>);
impl Fixture {
    fn new() -> Self {
        let root = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!(
                "ui-intent-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Kouphonic.exe"), b"test fixture").unwrap();
        Self(root, RefCell::new(None))
    }
    fn wave(&self, name: &str) -> PathBuf {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&68u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&44100u32.to_le_bytes());
        bytes.extend_from_slice(&88200u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&32u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 32]);
        let path = self.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }
    fn app(&self) -> Rc<Application> {
        let app = Rc::new(
            Application::start_at(
                AppPaths::from_executable(&self.0.join("Kouphonic.exe")).unwrap(),
            )
            .unwrap(),
        );
        self.1.replace(Some(Rc::downgrade(&app)));
        app
    }
    fn seed_rows(&self, count: usize) {
        let paths = AppPaths::from_executable(&self.0.join("Kouphonic.exe")).unwrap();
        // Create the valid schema through the real application, then seed only
        // after its SQLite/installation owners have joined.
        let app = self.app();
        wait(&app, |s| {
            s.state == ApplicationState::Ready && s.page.is_some()
        });
        app.request_close();
        let started = std::time::Instant::now();
        while !app.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
        Rc::try_unwrap(app).ok().unwrap().join().unwrap();
        let mut db = rusqlite::Connection::open(paths.database_path()).unwrap();
        // Register the exact current pure index codec for synthetic indexed writes.
        // Independent ordering expectations live in library codec/query tests.
        fixture_codec::register(&db).unwrap();

        let tx = db.transaction().unwrap();
        for i in 0..count {
            let text = format!("QA{i:06} generated");
            let path = format!("D:/Synthetic/{text}.wav")
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            tx.execute("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key) VALUES(?1,?2,?3,'Generated','Generated',?3,?3)",rusqlite::params![i.to_le_bytes().as_slice(),path,text]).unwrap();
        }
        tx.execute("UPDATE library_state SET revision=revision+1", [])
            .unwrap();
        tx.commit().unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(app) = self.1.borrow().as_ref().and_then(std::rc::Weak::upgrade) {
            app.request_close();
            let started = std::time::Instant::now();
            while !app.is_finished() {
                if started.elapsed() >= Duration::from_secs(10) {
                    return; // Preserve a still-owned failed fixture; never force it closed.
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        if std::thread::panicking() {
            return;
        } // Retain failed fixture evidence; no double panic.
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn wait(
    app: &Application,
    condition: impl Fn(&ApplicationSnapshot) -> bool,
) -> ApplicationSnapshot {
    let start = std::time::Instant::now();
    loop {
        if let Some(s) = app.snapshot() {
            if condition(&s) {
                return s;
            }
            assert_ne!(s.state, ApplicationState::Error, "{s:?}");
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn command(app: &Application, make: impl Fn() -> Command) {
    let start = std::time::Instant::now();
    while app.try_command(make()).is_err() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
}
fn setup(f: &Fixture) -> (Rc<Application>, ApplicationSnapshot) {
    let app = f.app();
    wait(&app, |s| s.state == ApplicationState::Ready);
    command(&app, || Command::Import(f.wave("a.wav")));
    wait(&app, |s| {
        s.count == 1 && s.import.finished() && s.page.is_some()
    });
    command(&app, || Command::Import(f.wave("b.wav")));
    let s = wait(&app, |s| {
        s.count == 2 && s.import.finished() && s.page.is_some()
    });
    (app, s)
}
fn finish(view: MainWindow, app: Rc<Application>) {
    app.request_close();
    view.hide().unwrap();
    drop(view);
    let start = std::time::Instant::now();
    while !app.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    Rc::try_unwrap(app).ok().unwrap().join().unwrap();
}

#[test]
fn parity_table_registered_sort_retires_old_rows_and_waits_for_new_generation() {
    fn accepted_sort(view: &MainWindow, index: i32) {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            view.invoke_sort(index);
            if view.get_sort_pending() {
                return;
            }
            // Command admission deliberately uses try_lock; reject visibly and
            // retry only an observed Busy outcome, never a silently lost click.
            assert!(
                view.get_error_message().contains("Busy"),
                "{}",
                view.get_error_message()
            );
            assert!(
                std::time::Instant::now() < deadline,
                "Sort admission remained Busy"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let fixture = Fixture::new();
    fixture.seed_rows(273);
    let app = fixture.app();
    let snapshot = wait(&app, |s| {
        s.state == ApplicationState::Ready && s.count == 273 && s.page.is_some()
    });
    let view = isolated_component();
    view.set_ready(true);
    let model = Rc::new(ContinuousModel::new());
    model
        .update(
            273,
            snapshot.page.as_ref().unwrap().stamp(),
            &[snapshot.page.as_ref().unwrap().clone()],
            [0, 128],
        )
        .unwrap();
    let intent = Rc::new(Cell::new(None));
    let selected = Rc::new(Cell::new(None));
    let state = Rc::new(RefCell::new(DisplayState::default()));
    register_row_callbacks(
        &view,
        &app,
        &model,
        &intent,
        &selected,
        &Rc::new(RefCell::new(DisplayState::default())),
    );
    register_sort_callback(&view, &app, &model, &intent, &selected, &state);
    view.set_selected_index(2);
    view.invoke_choose_row(2);
    assert!(intent.get().is_some());
    accepted_sort(&view, 1);
    assert!(view.get_sort_pending(), "{}", view.get_error_message());
    assert_eq!(view.get_sort_column(), 1);
    assert!(!view.get_sort_descending());
    assert!(intent.get().is_none());
    assert!(model.pages.borrow().is_empty());
    assert!(model.identity(2).is_none());
    assert!(!finish_sort_transition(
        &view,
        &mut state.borrow_mut(),
        &snapshot
    ));
    let mut unrelated_refresh = snapshot.clone();
    unrelated_refresh.query_generation += 1;
    assert!(!finish_sort_transition(
        &view,
        &mut state.borrow_mut(),
        &unrelated_refresh
    ));
    assert!(view.get_sort_pending());
    view.invoke_activate_row(2);
    assert!(intent.get().is_none());
    view.invoke_sort(2); // Disabled during the one bounded pending transition.
    assert_eq!(view.get_sort_column(), 1);
    let fresh = wait(&app, |s| {
        s.query_generation > snapshot.query_generation && s.page.is_some()
    });
    assert!(finish_sort_transition(
        &view,
        &mut state.borrow_mut(),
        &fresh
    ));
    assert!(!view.get_sort_pending());
    model
        .update(
            273,
            fresh.page.as_ref().unwrap().stamp(),
            &[fresh.page.as_ref().unwrap().clone()],
            [0, 128],
        )
        .unwrap();
    accepted_sort(&view, 1);
    assert!(view.get_sort_descending());
    let final_snapshot = wait(&app, |s| {
        s.query_generation > fresh.query_generation && s.page.is_some()
    });
    assert_eq!(
        final_snapshot.page.as_ref().unwrap().rows()[0].id().get(),
        1 // The fixture's blank Artists retain insertion order in DESC too.
    );
    assert!(final_snapshot.playing.is_none());
    finish(view, app);
}
#[test]
fn parity_correction_registered_enter_then_stop_retires_missing_row_before_page_admission() {
    let fixture = Fixture::new();
    let (app, snapshot) = setup(&fixture);
    let view = isolated_component();
    view.set_ready(true);
    view.set_selected_index(0);
    let model = Rc::new(ContinuousModel::new());
    let stamp = snapshot.page.as_ref().unwrap().stamp();
    model.update(2, stamp, &[], [0, 128]).unwrap();
    let intent = Rc::new(Cell::new(None));
    let selected = Rc::new(Cell::new(None));
    register_row_callbacks(
        &view,
        &app,
        &model,
        &intent,
        &selected,
        &Rc::new(RefCell::new(DisplayState::default())),
    );
    register_transport_callbacks(&view, &app, &Rc::new(RefCell::new(DisplayState::default())));
    view.invoke_activate_row(0);
    assert!(intent.get().is_some());
    // Stop remains an internal lifecycle command, with no exposed UI callback.
    command(&app, || Command::Stop);
    command(&app, || Command::Gain(0.25));
    let stopped = wait(&app, |s| s.gain == 0.25);
    model
        .update(2, stamp, &[snapshot.page.unwrap()], [0, 128])
        .unwrap();
    advance_row_intent(&app, &view, &model, &intent, &selected, &stopped);
    assert!(intent.get().is_none());
    assert!(selected.get().is_none());
    assert!(stopped.selected.is_none());
    assert!(stopped.playing.is_none());
    finish(view, app);
}
#[test]
fn parity_correction_registered_rejected_selection_clears_play_gate_after_eviction() {
    let fixture = Fixture::new();
    let (app, initial) = setup(&fixture);
    let page = initial.page.unwrap();
    let stamp = page.stamp();
    let a = page.rows()[0].id();
    command(&app, || Command::SelectStamped { track: a, stamp });
    wait(&app, |s| s.selected == Some(a));
    let view = isolated_component();
    view.set_ready(true);
    view.set_selected_index(1);
    let model = Rc::new(ContinuousModel::new());
    model.update(2, stamp, &[page], [0, 128]).unwrap();
    let intent = Rc::new(Cell::new(None));
    let selected = Rc::new(Cell::new(None));
    register_row_callbacks(
        &view,
        &app,
        &model,
        &intent,
        &selected,
        &Rc::new(RefCell::new(DisplayState::default())),
    );
    command(&app, || Command::Viewport {
        offsets: [128, 256],
        query_generation: stamp.query_generation,
    });
    wait(&app, |s| {
        s.viewport_pages.len() == 2 && s.viewport_pages.iter().all(|p| p.offset() >= 128)
    });
    view.invoke_choose_row(1);
    assert!(intent.get().is_some());
    wait(&app, |s| {
        s.row_ack
            .is_some_and(|a| a.outcome == kouphonic::application::RowOutcome::Rejected)
    });
    command(&app, || Command::Viewport {
        offsets: [0, 128],
        query_generation: stamp.query_generation,
    });
    let restored = wait(&app, |s| s.viewport_pages.iter().any(|p| p.offset() == 0));
    model
        .update(2, stamp, &restored.viewport_pages, [0, 128])
        .unwrap();
    advance_row_intent(&app, &view, &model, &intent, &selected, &restored);
    update_play_availability(&view, &restored, intent.get().is_some());
    assert!(intent.get().is_none());
    assert!(view.get_can_play());
    assert_eq!(restored.selected, Some(a));
    assert!(restored.playing.is_none());
    finish(view, app);
}

#[test]
fn parity_r5_displaced_unsent_row_retires_and_return_requires_fresh_selection() {
    let f = Fixture::new();
    f.seed_rows(1000);
    let app = f.app();
    let initial = wait(&app, |s| s.count == 1000 && s.page.is_some());
    let page = initial.page.unwrap();
    let stamp = page.stamp();
    let a = page.rows()[0].id();
    command(&app, || Command::SelectStamped { track: a, stamp });
    wait(&app, |s| s.selected == Some(a));
    let view = isolated_component();
    view.set_ready(true);
    view.set_selected_index(128);
    let model = Rc::new(ContinuousModel::new());
    model.update(1000, stamp, &[page], [0, 128]).unwrap();
    let intent = Rc::new(Cell::new(None));
    let selected = Rc::new(Cell::new(None));
    register_row_callbacks(
        &view,
        &app,
        &model,
        &intent,
        &selected,
        &Rc::new(RefCell::new(DisplayState::default())),
    );
    view.invoke_choose_row(128);
    assert!(intent.get().is_some());
    command(&app, || Command::Viewport {
        offsets: [128, 256],
        query_generation: stamp.query_generation,
    });
    command(&app, || Command::Viewport {
        offsets: [768, 896],
        query_generation: stamp.query_generation,
    });
    let moved = wait(&app, |s| {
        s.viewport_pages.len() == 2 && s.viewport_pages.iter().all(|p| p.offset() >= 768)
    });
    model
        .update(1000, stamp, &moved.viewport_pages, [768, 896])
        .unwrap();
    for _ in 0..1000 {
        advance_row_intent(&app, &view, &model, &intent, &selected, &moved);
    }
    update_play_availability(&view, &moved, intent.get().is_some());
    assert!(intent.get().is_none());
    assert!(view.get_can_play());
    assert_eq!(moved.selected, Some(a));
    assert!(moved.row_ack.is_none());
    assert!(moved.playing.is_none());
    command(&app, || Command::Viewport {
        offsets: [0, 128],
        query_generation: stamp.query_generation,
    });
    let returned = wait(&app, |s| {
        s.viewport_pages.len() == 2 && s.viewport_pages.iter().any(|p| p.offset() == 0)
    });
    model
        .update(1000, stamp, &returned.viewport_pages, [0, 128])
        .unwrap();
    advance_row_intent(&app, &view, &model, &intent, &selected, &returned);
    assert!(intent.get().is_none());
    assert!(returned.row_ack.is_none());
    view.invoke_choose_row(128);
    let accepted = wait(&app, |s| {
        s.row_ack
            .is_some_and(|a| a.outcome == kouphonic::application::RowOutcome::Accepted)
    });
    advance_row_intent(&app, &view, &model, &intent, &selected, &accepted);
    update_play_availability(&view, &accepted, intent.get().is_some());
    assert!(intent.get().is_none());
    assert!(view.get_can_play());
    assert_ne!(accepted.selected, Some(a));
    assert!(accepted.playing.is_none());
    finish(view, app);
}

#[test]
fn parity_r5_pointer_and_ctrl_displacement_retire_only_unsent_intent() {
    use super::tests::key;
    let f = Fixture::new();
    f.seed_rows(1000);
    let app = f.app();
    let initial = wait(&app, |s| s.count == 1000 && s.page.is_some());
    let page = initial.page.unwrap();
    let stamp = page.stamp();
    let a = page.rows()[0].id();
    command(&app, || Command::SelectStamped { track: a, stamp });
    wait(&app, |s| s.selected == Some(a));
    let view = isolated_component();
    view.set_ready(true);
    let model = Rc::new(ContinuousModel::new());
    model.update(1000, stamp, &[page], [0, 128]).unwrap();
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
    view.set_song_data(ModelRc::from(model.clone()));
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    view.show().unwrap();
    let intent = Rc::new(Cell::new(None));
    let selected = Rc::new(Cell::new(None));
    register_row_callbacks(
        &view,
        &app,
        &model,
        &intent,
        &selected,
        &Rc::new(RefCell::new(DisplayState::default())),
    );
    view.set_selected_index(128);
    view.invoke_choose_row(128);
    assert!(intent.get().is_some());
    view.invoke_scroll_songs(768.0 * view.get_song_row_height());
    let _ = view.get_song_scroll_y();
    assert!(intent.get().is_none());
    assert_eq!(view.get_selected_index(), 128);
    view.invoke_scroll_songs(0.0);
    let _ = view.get_song_scroll_y();
    assert!(intent.get().is_none());
    view.invoke_focus_songs();
    view.invoke_choose_row(128);
    assert!(intent.get().is_some());
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Control.into(),
        });
    key(&view, slint::platform::Key::End);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Control.into(),
        });
    let _ = view.get_song_scroll_y();
    assert!(intent.get().is_none());
    assert_eq!(view.get_selected_index(), 128);
    view.invoke_scroll_songs(0.0);
    let _ = view.get_song_scroll_y();
    view.set_selected_index(0);
    view.invoke_choose_row(0);
    assert!(intent.get().is_some());
    view.invoke_scroll_songs(768.0 * view.get_song_row_height());
    let _ = view.get_song_scroll_y();
    assert!(intent.get().is_some()); // submitted; owner ack still required
    let accepted = wait(&app, |s| {
        s.row_ack
            .is_some_and(|a| a.outcome == kouphonic::application::RowOutcome::Accepted)
    });
    model.update(1000, stamp, &[], [768, 896]).unwrap();
    advance_row_intent(&app, &view, &model, &intent, &selected, &accepted);
    assert!(intent.get().is_none());
    assert_eq!(accepted.selected, Some(a));
    assert!(accepted.playing.is_none());
    finish(view, app);
}

#[test]
fn parity_r5_matching_error_retires_ui_and_explicit_retry_has_no_autoselection() {
    let f = Fixture::new();
    f.seed_rows(1000);
    let app = f.app();
    let initial = wait(&app, |s| s.count == 1000 && s.page.is_some());
    let page = initial.page.clone().unwrap();
    let stamp = page.stamp();
    let a = page.rows()[0].id();
    command(&app, || Command::SelectStamped { track: a, stamp });
    let selected_snapshot = wait(&app, |s| s.selected == Some(a));
    let view = isolated_component();
    view.set_ready(true);
    view.set_selected_index(128);
    let model = Rc::new(ContinuousModel::new());
    model.update(1000, stamp, &[page], [0, 128]).unwrap();
    let intent = Rc::new(Cell::new(None));
    let selected = Rc::new(Cell::new(None));
    register_row_callbacks(
        &view,
        &app,
        &model,
        &intent,
        &selected,
        &Rc::new(RefCell::new(DisplayState::default())),
    );
    register_transport_callbacks(&view, &app, &Rc::new(RefCell::new(DisplayState::default())));
    view.invoke_choose_row(128);
    let mut failed = selected_snapshot.clone();
    failed.page_failures[1] = Some(kouphonic::application::PageLoadFailure {
        stamp,
        offset: 128,
        request_generation: failed.page_request_generation,
        error: "Generated terminal page failure".into(),
    });
    advance_row_intent(&app, &view, &model, &intent, &selected, &failed);
    update_play_availability(&view, &failed, intent.get().is_some());
    assert!(intent.get().is_none());
    assert!(view.get_can_play());
    // A new unsent attempt is also retired by the explicit retry callback.
    // Queue admission must not hide an error before the owner publishes reset.
    view.invoke_choose_row(128);
    assert!(intent.get().is_some());
    view.set_notification_error("Generated terminal page failure".into());
    view.invoke_retry_library();
    assert!(intent.get().is_none());
    assert_eq!(view.get_error_message(), "Generated terminal page failure");
    let retried = wait(&app, |s| {
        s.page_request_generation > initial.page_request_generation
    });
    command(&app, || Command::Viewport {
        offsets: [0, 128],
        query_generation: stamp.query_generation,
    });
    let loaded = wait(&app, |s| {
        s.viewport_pages.len() == 2 && s.viewport_pages.iter().any(|p| p.offset() == 128)
    });
    model
        .update(1000, stamp, &loaded.viewport_pages, [0, 128])
        .unwrap();
    advance_row_intent(&app, &view, &model, &intent, &selected, &loaded);
    assert!(intent.get().is_none());
    assert!(retried.row_ack.is_none());
    assert_eq!(loaded.selected, Some(a));
    assert!(loaded.playing.is_none());
    view.invoke_choose_row(128);
    let accepted = wait(&app, |s| {
        s.row_ack
            .is_some_and(|a| a.outcome == kouphonic::application::RowOutcome::Accepted)
    });
    advance_row_intent(&app, &view, &model, &intent, &selected, &accepted);
    assert!(intent.get().is_none());
    assert_ne!(accepted.selected, Some(a));
    finish(view, app);
}

#[test]
fn parity_r6_failed_snapshot_releases_projections_and_unsent_intent() {
    let fixture = Fixture::new();
    fixture.seed_rows(300);
    let app = fixture.app();
    let snapshot = wait(&app, |s| s.page.is_some() && s.count == 300);
    let view = isolated_component();
    let model = Rc::new(ContinuousModel::new());
    let stamp = snapshot.page.as_ref().unwrap().stamp();
    model
        .update(
            snapshot.count,
            stamp,
            &[snapshot.page.clone().unwrap()],
            [0, 128],
        )
        .unwrap();
    assert!(!model.pages.borrow().is_empty());
    let ticket = app.begin_row(true).unwrap();
    let intent = Cell::new(Some(RowIntent::new(128, stamp, ticket)));
    let selected = Cell::new(None);
    view.set_selected_index(128);
    let mut failed = snapshot.clone();
    failed.state = ApplicationState::Error;
    failed.library_failure = Some("Library unavailable. Close and restart Kouphonic.".into());
    failed.error = failed.library_failure.clone();
    failed.count = 0;
    failed.page = None;
    failed.viewport_pages.clear();
    model.update(0, stamp, &[], [0, 128]).unwrap();
    advance_row_intent(&app, &view, &model, &intent, &selected, &failed);
    update_play_availability(&view, &failed, intent.get().is_some());
    assert!(intent.get().is_none());
    assert!(model.pages.borrow().is_empty());
    assert_eq!(model.row_count(), 0);
    assert!(!view.get_can_play());
    present_library_status(&view, &failed);
    assert!(view.get_library_failed());
    assert!(!view.get_ready() && !view.get_page_failed());
    assert!(view.get_status().contains("close and restart"));
    failed.playback = Some(DeviceSnapshot {
        generation: 9,
        source_session: 1,
        duration_frames: None,
        source_sample_rate: 44100,
        device_generation: 3,
        state: DeviceState::Stopped,
        position_frames: 0,
        played_position_frames: 0,
        requested_position_frames: None,
        preparation: None,
        seek_available: true,
        clock_available: false,
        output_stop_acknowledged: true,
        worker_completed: true,
        failure: None,
        teardown_failure: None,
        output: None,
        silent_frames: 0,
        starvation_frames: 0,
        padding_frames: 0,
        submitted_content_frames: 0,
    });
    let fatal_status = view.get_status();
    view.set_notification_error("".into()); // Dismiss keeps the actionable footer.
    for state in [
        DeviceState::Playing,
        DeviceState::StoppingIO,
        DeviceState::Stopped,
        DeviceState::Ended,
    ] {
        failed.playback.as_mut().unwrap().state = state;
        present_output_status(&view, &failed);
        assert_eq!(view.get_status(), fatal_status);
    }
    view.set_closing(true);
    assert!(!present_close_outcome(&view, false, None));
    assert!(!present_close_outcome(
        &view,
        true,
        Some("Library owner failed")
    ));
    assert!(view.get_shutdown_failed());
    finish(view, app);
}

#[test]
fn action_feedback_real_noop_owner_preserves_unchanged_error_arc_before_and_after_poll() {
    let fixture = Fixture::new();
    let app = fixture.app();
    let initial = wait(&app, |s| s.state == ApplicationState::Ready);
    command(&app, || Command::Play); // No selection: real owner error, no device.
    let failed = wait(&app, |s| {
        s.error.is_some() && s.transport_processed > initial.transport_processed
    });
    assert!(failed.playing.is_none());
    assert!(failed.playback.is_none());
    let owner_error = failed.error.as_ref().unwrap().clone();
    let view = isolated_component();
    let state = RefCell::new(DisplayState::default());
    let gain = RefCell::new(GainIntent::default());
    present_library_controls(&view, &failed);
    present_error_snapshot(&view, &failed, &state, &gain);
    let started = std::time::Instant::now();
    let ticket = loop {
        let result = app.try_gain(failed.gain);
        let accepted = present_action_admission(&view, &state, result.map(|_| ()));
        assert_eq!(view.get_error_message(), owner_error.as_ref());
        match result {
            Ok(ticket) => {
                assert!(accepted);
                break ticket;
            }
            Err(CommandAdmission::Busy) => {
                assert!(!accepted);
                assert!(started.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
            other => panic!("unexpected no-op admission: {other:?}"),
        }
    };
    let processed = wait(&app, |s| s.gain_processed >= ticket);
    assert_eq!(processed.requested_mode, OutputMode::Shared);
    assert!(Arc::ptr_eq(processed.error.as_ref().unwrap(), &owner_error));
    present_error_snapshot(&view, &processed, &state, &gain);
    assert_eq!(view.get_error_message(), owner_error.as_ref());
    assert!(Arc::ptr_eq(
        state.borrow().last_error.as_ref().unwrap(),
        &owner_error
    ));
    finish(view, app);
}
#[test]
fn action_feedback_preserves_owner_and_fatal_notices_across_transport_rejection() {
    let view = isolated_component();
    let state = Rc::new(RefCell::new(DisplayState::default()));
    let gain = RefCell::new(GainIntent::default());
    let owner_error: Arc<str> = "Generated unresolved owner failure".into();
    let mut snapshot = gain_intent_snapshot(0.2, 0);
    snapshot.error = Some(owner_error.clone());
    present_error_snapshot(&view, &snapshot, &state, &gain);
    let owner_id = notice_id(&view, owner_error.as_ref()).unwrap();
    let rejection = Rc::new(Cell::new(CommandAdmission::Busy));
    let result = rejection.clone();
    register_play_pause_callback(
        &view,
        Rc::new(RefCell::new(TransportIntent::default())),
        state.clone(),
        || None,
        move |_, _, _| Err(result.get()),
    );
    for fatal in [false, true] {
        snapshot.library_failure = fatal.then(|| owner_error.clone());
        snapshot.state = if fatal {
            ApplicationState::Error
        } else {
            ApplicationState::Ready
        };
        present_library_controls(&view, &snapshot);
        for error in [CommandAdmission::Busy, CommandAdmission::Full] {
            assert!(!present_action_admission(&view, &state, Err(error)));
            assert_eq!(notice_id(&view, owner_error.as_ref()), Some(owner_id.clone()));
            rejection.set(error);
            view.set_transport_stoppable(true); // Stop path needs no source snapshot.
            view.invoke_play_pause();
            present_error_snapshot(&view, &snapshot, &state, &gain);
            assert_eq!(notice_id(&view, owner_error.as_ref()), Some(owner_id.clone()));
            assert!(state.borrow().action_feedback.as_ref().unwrap().contains(&format!("{error:?}")));
            assert!(Arc::ptr_eq(
                state.borrow().last_error.as_ref().unwrap(),
                &owner_error
            ));
        }
    }
}
#[test]
fn action_feedback_clears_only_its_own_message_and_new_owner_projection_retires_marker() {
    let view = isolated_component();
    let state = RefCell::new(DisplayState::default());
    let gain = RefCell::new(GainIntent::default());
    assert!(!present_action_admission(
        &view,
        &state,
        Err(CommandAdmission::Busy)
    ));
    let action_text = view.get_error_message();
    assert!(action_text.contains("Busy"));
    let action_id = notice_id(&view, &action_text).unwrap();
    assert!(present_action_admission(&view, &state, Ok(())));
    assert!(!notice_visible(&view, &action_id));
    finish_gain_feedback(&view, &gain, &state, Some(CommandAdmission::Full));
    let volume_text = view.get_error_message();
    assert!(volume_text.contains("volume"));
    let volume_id = notice_id(&view, &volume_text).unwrap();
    assert!(!present_action_admission(
        &view,
        &state,
        Err(CommandAdmission::Busy)
    ));
    let action_id = notice_id(&view, &action_text).unwrap();
    assert!(notice_visible(&view, &volume_id));
    finish_gain_feedback(&view, &gain, &state, None);
    assert!(!notice_visible(&view, &volume_id));
    assert!(notice_visible(&view, &action_id));
    // A new owner publishing equal text still has its own notification identity.
    let mut snapshot = gain_intent_snapshot(0.2, 0);
    snapshot.error = Some(Arc::from(action_text.as_str()));
    present_error_snapshot(&view, &snapshot, &state, &gain);
    let owner_id = notice_id(&view, &action_text).unwrap();
    assert_ne!(owner_id, action_id);
    assert!(state.borrow().action_feedback.is_none());
    assert!(present_action_admission(&view, &state, Ok(())));
    assert!(!notice_visible(&view, &action_id));
    assert!(notice_visible(&view, &owner_id));
}
#[test]
fn action_feedback_registered_dismiss_keeps_same_owner_hidden_until_distinct_owner_projection() {
    let view = isolated_component();
    let fixture = Fixture::new();
    let app = fixture.app();
    notification_root::register(&view, &app);
    let state = RefCell::new(DisplayState::default());
    let gain = RefCell::new(GainIntent::default());
    let mut snapshot = gain_intent_snapshot(0.2, 0);
    snapshot.error = Some("Generated owner error for explicit Dismiss".into());
    present_error_snapshot(&view, &snapshot, &state, &gain);
    let dismissed = notice_id(&view, snapshot.error.as_deref().unwrap()).unwrap();
    view.invoke_notification_dismiss(dismissed.clone());
    assert!(!notice_visible(&view, &dismissed));
    present_error_snapshot(&view, &snapshot, &state, &gain);
    assert!(present_action_admission(&view, &state, Ok(())));
    assert!(!present_action_admission(
        &view,
        &state,
        Err(CommandAdmission::Full)
    ));
    assert!(notice_id(&view, snapshot.error.as_deref().unwrap()).is_none());
    snapshot.error = Some("A distinct owner failure remains visible".into());
    present_error_snapshot(&view, &snapshot, &state, &gain);
    assert!(notice_id(&view, snapshot.error.as_deref().unwrap()).is_some());
    finish(view, app);
}

#[path = "../dev/tests/control_flow_feedback.rs"]
mod control_flow_feedback;
