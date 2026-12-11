//! GPL-3.0-only. Actual failed-startup Application and original frontend owners.
use super::*;

#[test]
fn startup_storage_refusal_unacquired_receipt_read_retires_without_startup_admission() {
    let mut deletion = Deletion::new();
    deletion.terminal_wakeup(TerminalWake::SqlUnavailable);
    assert!(deletion.close_ready());
    assert!(!deletion.startup_ready());
    assert!(deletion.next().is_none());
    assert!(deletion.error().is_some_and(|s| s.contains("preserved")));
}

#[test]
fn startup_storage_refusal_pending_receipt_keeps_original_until_exact_nonadmission() {
    let mut deletion = Deletion::new();
    let (original, _) = deletion.next().expect("original initial receipt request");
    deletion.terminal_wakeup(TerminalWake::SqlUnavailable);
    assert!(!deletion.close_ready(), "an accepted or unknown original reply stays owned");
    assert!(deletion.not_admitted(original + 1).is_err());
    assert!(!deletion.close_ready());
    deletion.not_admitted(original).unwrap();
    assert!(deletion.close_ready());
    assert!(!deletion.startup_ready());
    assert!(deletion.next().is_none());
}

#[test]
fn startup_storage_refusal_retires_only_actual_frontend_owners_before_close() {
    let sb = crate::test_support::Sandbox::new("startup-storage-refusal-close");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    db.close().unwrap();
    let journal = sb.paths.data_dir().join("library.db-journal");
    let invalid = b"preserved invalid generated journal";
    std::fs::write(&journal, invalid).unwrap();
    let db_before = std::fs::read(sb.paths.database_path()).unwrap();

    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let view = MainWindow::new().unwrap();
    view.window().set_size(slint::LogicalSize::new(1150.0, 800.0));
    view.set_shown_scene(view.get_target_scene());
    view.set_motion_speed_index(3);
    view.show().unwrap();
    let app = Rc::new(Application::start_at(sb.paths.clone()).unwrap());
    let model = Rc::new(ContinuousModel::new());
    let owner = Coordinator::attach(&view, app.clone(), model.clone());
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let start = Instant::now();
        while !app.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(10));
            turn(&owner, &view, &model, &window);
        }
        let snapshot = latest_snapshot(&app);
        assert_eq!(snapshot.state, ApplicationState::Error);
        assert!(snapshot.error.as_deref().is_some_and(|s| s.contains("recovery admission was refused")));
        // A pre-Owner initialization refusal publishes the operational error,
        // not the later runtime library_failure field. Exercise that real path.
        assert!(snapshot.playback.is_none());
        owner.present(&view, &snapshot);
        owner.begin_close(&view);
        for _ in 0..16 {
            owner.present(&view, &snapshot);
            render(&window);
        }
        let facts = format!(
            "pending={}, control={}, unsubmitted_control={}, catalog={}, interaction={}, receipt={}, table={}, groups={}, selection={}, deletion={}, action={}, keyboard={}, keyboard_retirement={}, staging={}, artwork={}",
            owner.pending.borrow().len(), owner.control.borrow().is_some(),
            owner.control.borrow().as_ref().is_some_and(|c| c.control.is_some()),
            owner.catalog_completion.borrow().is_some(), owner.interaction_close_ready(),
            owner.interaction_receipt_pending(), owner.table.actions.borrow().quiescent(),
            owner.groups.borrow().close_ready(), owner.selection.borrow().close_ready(),
            owner.deletion.borrow().close_ready(), owner.action.borrow().is_some(),
            owner.keyboard.borrow().target().is_some(), owner.keyboard_retirement.borrow().is_some(),
            owner.staging.borrow().is_some(), owner.art_closed.get(),
        );
        eprintln!("actual failed-startup close owners: {facts}");
        assert!(owner.close_failure_ready(), "{facts}");
        assert_eq!(std::fs::read(&journal).unwrap(), invalid);
        assert_eq!(std::fs::read(sb.paths.database_path()).unwrap(), db_before);
    }));
    // Real original Application has already finished; no fabricated SQL ack or
    // detached worker is used to unwind a failing regression assertion.
    owner.begin_close(&view);
    owner.poll_artwork_join();
    view.hide().unwrap();
    drop(view);
    assert!(owner.finish_renderer_retirement());
    drop(owner);
    drop(model);
    Rc::try_unwrap(app).ok().expect("original Application owner").join().unwrap();
    if let Err(error) = outcome {
        std::panic::resume_unwind(error);
    }
}
