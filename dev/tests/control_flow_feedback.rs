// GPL-3.0-only. Registered callbacks with a stable owner error and headless UI.
use super::*;
use std::path::PathBuf;

#[test]
fn control_flow_row_and_retry_rejection_preserve_cached_owner_and_dismiss() {
    let fixture = Fixture::new();
    let app = fixture.app();
    wait(&app, |s| s.state == ApplicationState::Ready);
    command(&app, || Command::Play);
    let failed = wait(&app, |s| s.error.is_some());
    app.request_close();
    let started = std::time::Instant::now();
    while !app.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::yield_now();
    }
    let view = isolated_component();
    view.set_ready(true);
    notification_root::register(&view, &app);
    let state = Rc::new(RefCell::new(DisplayState::default()));
    let gain = RefCell::new(GainIntent::default());
    let model = Rc::new(ContinuousModel::new());
    model.count.set(1);
    let intent = Rc::new(Cell::new(None));
    let selected = Rc::new(Cell::new(None));
    register_row_callbacks(&view, &app, &model, &intent, &selected, &state);
    present_error_snapshot(&view, &failed, &state, &gain);
    let owner_id = notice_id(&view, failed.error.as_deref().unwrap()).unwrap();
    for dismissed in [false, true] {
        if dismissed {
            view.invoke_notification_dismiss(owner_id.clone());
        }
        for activate in [false, true] {
            if activate {
                view.invoke_activate_row(0);
            } else {
                view.invoke_choose_row(0);
            }
            assert!(intent.get().is_none());
            assert_eq!(notice_visible(&view, &owner_id), !dismissed);
            present_error_snapshot(&view, &failed, &state, &gain);
            assert_eq!(notice_visible(&view, &owner_id), !dismissed);
        }
        view.invoke_retry_library();
        assert_eq!(notice_visible(&view, &owner_id), !dismissed);
        present_error_snapshot(&view, &failed, &state, &gain);
        assert_eq!(notice_visible(&view, &owner_id), !dismissed);
    }
    finish(view, app);
}

#[test]
fn control_flow_picker_and_retry_failures_preserve_owner_fatal_and_dismissed_identity() {
    let view = isolated_component();
    let fixture = Fixture::new();
    let app = fixture.app();
    notification_root::register(&view, &app);
    let state = RefCell::new(DisplayState::default());
    let gain = RefCell::new(GainIntent::default());
    let mut snapshot = gain_intent_snapshot(0.2, 0);
    let error: Arc<str> = Arc::from("Generated unresolved owner error");
    snapshot.error = Some(error.clone());
    present_error_snapshot(&view, &snapshot, &state, &gain);
    let owner_id = notice_id(&view, &error).unwrap();
    for dismissed in [false, true] {
        if dismissed {
            view.invoke_notification_dismiss(owner_id.clone());
        }
        finish_picker_result(&view, &state, Err("injected picker failure".into()), |_| {
            panic!("failed picker cannot import")
        });
        assert_eq!(notice_visible(&view, &owner_id), !dismissed);
        retry_library_pages(&view, &state, false, None, |_| {
            panic!("missing snapshot cannot admit retry")
        });
        assert_eq!(notice_visible(&view, &owner_id), !dismissed);
        retry_library_pages(&view, &state, false, Some(snapshot.clone()), |command| {
            assert!(matches!(command, Command::RetryPages { .. }));
            Err(CommandAdmission::Busy)
        });
        assert_eq!(notice_visible(&view, &owner_id), !dismissed);
        present_error_snapshot(&view, &snapshot, &state, &gain);
        assert_eq!(notice_visible(&view, &owner_id), !dismissed);
        assert!(Arc::ptr_eq(
            state.borrow().last_error.as_ref().unwrap(),
            &error
        ));
    }
    snapshot.error = Some(Arc::from(error.as_ref()));
    present_error_snapshot(&view, &snapshot, &state, &gain);
    assert_ne!(notice_id(&view, &error).unwrap(), owner_id);
    let fatal: Arc<str> = "Generated fatal error".into();
    snapshot.state = ApplicationState::Error;
    snapshot.library_failure = Some(fatal.clone());
    snapshot.error = Some(fatal.clone());
    present_library_controls(&view, &snapshot);
    present_error_snapshot(&view, &snapshot, &state, &gain);
    let fatal_id = notice_id(&view, &fatal).unwrap();
    finish_picker_result(
        &view,
        &state,
        Err("picker failed".into()),
        |_| unreachable!(),
    );
    retry_library_pages(&view, &state, false, None, |_| unreachable!());
    assert!(notice_visible(&view, &fatal_id));
    finish(view, app);
}

#[test]
fn control_flow_picker_and_retry_local_feedback_success_and_other_ownership() {
    let view = isolated_component();
    let state = RefCell::new(DisplayState::default());
    let snapshot = gain_intent_snapshot(0.2, 0);
    finish_picker_result(
        &view,
        &state,
        Err("injected picker error".into()),
        |_| unreachable!(),
    );
    assert!(view.get_error_message().contains("injected picker error"));
    let picker_text = view.get_error_message();
    let picker_id = notice_id(&view, &picker_text).unwrap();
    finish_picker_result(&view, &state, Ok(None), |_| unreachable!());
    assert!(notice_visible(&view, &picker_id));
    finish_picker_result(
        &view,
        &state,
        Ok(Some(PathBuf::from("D:/Generated/曲.wav"))),
        |path| {
            assert_eq!(path, PathBuf::from("D:/Generated/曲.wav"));
            Ok(())
        },
    );
    assert!(!notice_visible(&view, &picker_id));
    assert!(view.get_import_label().contains("Import request accepted"));
    retry_library_pages(&view, &state, false, None, |_| unreachable!());
    assert!(view.get_error_message().contains("retry was not accepted"));
    retry_library_pages(&view, &state, false, Some(snapshot.clone()), |_| {
        Err(CommandAdmission::Busy)
    });
    assert!(view.get_error_message().contains("Busy"));
    let retry_id = notice_id(&view, &view.get_error_message()).unwrap();
    retry_library_pages(&view, &state, false, Some(snapshot.clone()), |_| Ok(()));
    assert!(!notice_visible(&view, &retry_id));
    let other = "Another callback owns this warning";
    notification_root::report(&view, notifications::Owner::Gain, other);
    let other_id = notice_id(&view, other).unwrap();
    finish_picker_result(
        &view,
        &state,
        Err("picker failed".into()),
        |_| unreachable!(),
    );
    retry_library_pages(&view, &state, false, None, |_| unreachable!());
    retry_library_pages(&view, &state, false, Some(snapshot), |_| Ok(()));
    assert!(notice_visible(&view, &other_id));
}
