// GPL-3.0-only. Actual root/router/Slint regressions, generated data, no native/audio.
use super::*;

fn overview_settled(owner: &Coordinator, view: &MainWindow) -> bool {
    view.get_playlist_rows().row_count() > 0
        && view.get_playlist_selection_ready()
        && !owner.selection.borrow().busy()
        && owner.pending.borrow().is_empty()
}

#[test]
fn improvement_overview_checkbox_keeps_scroll_focus_and_real_page_resets() {
    let sb = crate::test_support::Sandbox::new("improvement-overview-scroll");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    for n in 0..130 {
        db.create_playlist(CollectionName::new(&format!("Generated {n:03}")).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        view.invoke_navigate(1);
        until(owner, view, model, window, || overview_settled(owner, view));
        assert_eq!(view.get_playlist_rows().row_count(), 128);
        let target = view.get_playlist_rows().row_data(70).unwrap();
        let original_navigation = view.get_playlist_navigation();
        view.invoke_restore_playlist_focus(70, target.token.clone());
        until(owner, view, model, window, || {
            view.get_playlist_scroll_y() < -100.0
        });
        let before = view.get_playlist_scroll_y();
        let revision = view.get_playlist_revision();
        view.invoke_playlist_checked(target.token.clone(), true, revision.clone());
        until(owner, view, model, window, || {
            overview_settled(owner, view) && view.get_playlist_checked_count() == 1
        });
        assert_eq!(view.get_playlist_navigation(), original_navigation);
        assert_eq!(
            view.get_playlist_revision(),
            revision,
            "An in-place checkbox acknowledgment retains the catalog page"
        );
        assert_eq!(
            view.get_playlist_scroll_y(),
            before,
            "Checkbox acknowledgement must retain viewport"
        );
        assert!(view.get_playlist_rows().row_data(70).unwrap().checked);
        // The focused lower-row name survives the same-page model publication.
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Return.into(),
        });
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: slint::platform::Key::Return.into(),
        });
        until(owner, view, model, window, || view.get_section() == 4);
        assert_eq!(view.get_detail_token(), target.token);
        view.invoke_playlist_back();
        until(owner, view, model, window, || overview_settled(owner, view));
        assert_eq!(
            view.get_playlist_checked_count(),
            1,
            "Back keeps the SQL selection"
        );
        view.invoke_restore_playlist_focus(70, target.token);
        until(owner, view, model, window, || {
            view.get_playlist_scroll_y() < -100.0
        });
        let first_navigation = view.get_playlist_navigation();
        view.invoke_playlist_page(
            view.get_playlist_next(),
            view.get_playlist_revision(),
            false,
        );
        until(owner, view, model, window, || {
            view.get_playlist_rows().row_count() == 2 && overview_settled(owner, view)
        });
        assert_ne!(view.get_playlist_navigation(), first_navigation);
        assert_eq!(view.get_playlist_scroll_y(), 0.0);
        view.invoke_playlist_page(
            view.get_playlist_previous(),
            view.get_playlist_revision(),
            false,
        );
        until(owner, view, model, window, || {
            view.get_playlist_rows().row_count() == 128 && overview_settled(owner, view)
        });
        assert_eq!(view.get_playlist_scroll_y(), 0.0);
        assert_eq!(view.get_playlist_checked_count(), 1);
        assert!(view.get_playlist_rows().row_data(70).unwrap().checked);
        println!(
            "UI01 root: offset={before} retained across real Click; focused Enter opens original row; Back retains checks; Next/Previous reset offset"
        );
    });
}

// Hold the exact original completed read without retiring its root pending owner.
// The caller may change view incarnation before delivering that same completion.
fn held_read(
    owner: &Coordinator,
    view: &MainWindow,
    client: Client,
    route: Route,
    request: w::Request,
) -> CollectionCompletion {
    assert!(owner.enqueue(client, route, request));
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        owner.dispatch();
        while let Some(completion) = owner.app.take_collection_completion() {
            if completion.client == client {
                assert!(completion.admission.is_none());
                assert!(
                    completion.result.is_ok(),
                    "Original read must complete before injecting delivery failure"
                );
                return completion;
            }
            owner.completion(view, completion);
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

fn catalog_failure(owner: &Coordinator, view: &MainWindow, error: &str) {
    owner.catalog.borrow_mut().reset(None);
    let (local, request) = owner.catalog.borrow_mut().next().unwrap();
    let mut completion = held_read(
        owner,
        view,
        Client::Catalog,
        Route::Catalog(local, false),
        request,
    );
    completion.result = Err(error.into());
    owner.completion(view, completion);
}

#[test]
fn improvement_same_text_new_operation_visible_and_dismissed_poll_stays_quiet() {
    let sb = crate::test_support::Sandbox::new("improvement-error-episodes");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty()
        });
        let message = "Generated current catalog read failed";
        catalog_failure(owner, view, message);
        assert_eq!(view.get_error_message(), message);
        let first = owner.last_error.borrow().as_ref().unwrap().serial;
        view.set_notification_error("".into()); // exact normal Dismiss mutation
        for _ in 0..12 {
            turn(owner, view, model, window);
        }
        assert!(
            view.get_error_message().is_empty(),
            "Same polled occurrence must remain dismissed"
        );
        assert_eq!(owner.last_error.borrow().as_ref().unwrap().serial, first);
        catalog_failure(owner, view, message);
        assert_eq!(
            view.get_error_message(),
            message,
            "A distinct matching completion is a new failure occurrence"
        );
        assert!(owner.last_error.borrow().as_ref().unwrap().serial > first);
        view.set_notification_error("".into());
        for _ in 0..12 {
            turn(owner, view, model, window);
        }
        assert!(view.get_error_message().is_empty());
        let unicode = "Generated ".to_owned() + &"音".repeat(3000);
        catalog_failure(owner, view, &unicode);
        let displayed = view.get_error_message();
        assert!(crate::ui::notifications::bounded_text_matches(&displayed, &unicode));
        assert!((4094..=4096).contains(&displayed.len()));
        let long_occurrence = owner.last_error.borrow().as_ref().unwrap().serial;
        view.set_notification_error("".into());
        for _ in 0..12 {
            turn(owner, view, model, window);
        }
        assert!(
            view.get_error_message().is_empty(),
            "Owner's bounded text must be the same dismissed occurrence"
        );
        assert_eq!(
            owner.last_error.borrow().as_ref().unwrap().serial,
            long_occurrence
        );
        println!(
            "UI02 root: two original completed reads with identical failure text each visible; 12+12 stationary polls stay dismissed"
        );
    });
}

#[test]
fn improvement_obsolete_catalog_failure_cannot_overwrite_newer_current_feedback() {
    let sb = crate::test_support::Sandbox::new("improvement-stale-catalog-error");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty()
        });
        owner.catalog.borrow_mut().reset(None);
        let (local, request) = owner.catalog.borrow_mut().next().unwrap();
        assert!(
            owner
                .catalog
                .borrow_mut()
                .failed(local + 100, "Wrong local")
                .is_err()
        );
        assert!(
            owner.catalog.borrow_mut().next().is_none(),
            "Wrong local must not consume the original pending reply"
        );
        let mut completion = held_read(
            owner,
            view,
            Client::Catalog,
            Route::Catalog(local, false),
            request,
        );
        owner.catalog.borrow_mut().reset(None);
        owner.error("Newer current operation failed");
        completion.result = Err("Generated obsolete catalog failure".into());
        owner.completion(view, completion);
        assert!(owner.catalog.borrow().error().is_none());
        assert_eq!(view.get_error_message(), "Newer current operation failed");
        assert!(owner.free(Client::Catalog));
        catalog_failure(owner, view, "Generated genuine current catalog failure");
        assert_eq!(
            view.get_error_message(),
            "Generated genuine current catalog failure"
        );
        println!(
            "R1 catalog root: held obsolete completed-read failure quiet; original pending consumed; genuine current failure visible"
        );
    });
}

#[test]
fn improvement_obsolete_dense_failure_cannot_overwrite_newer_current_feedback() {
    let sb = crate::test_support::Sandbox::new("improvement-stale-dense-error");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty()
        });
        let scope = owner.table.live.get().unwrap();
        owner.dense.borrow_mut().bind(scope, MemberOrder::Sorted);
        let (local, request) = owner.dense.borrow_mut().next().unwrap();
        assert!(
            owner
                .dense
                .borrow_mut()
                .failed(local + 100, "Wrong local")
                .is_err()
        );
        assert!(owner.dense.borrow_mut().next().is_none());
        let mut completion = held_read(owner, view, Client::Display, Route::Dense(local), request);
        owner.dense.borrow_mut().clear();
        owner.error("Newer current operation failed");
        completion.result = Err("Generated obsolete dense failure".into());
        owner.completion(view, completion);
        assert!(owner.dense.borrow().error().is_none());
        assert_eq!(view.get_error_message(), "Newer current operation failed");
        assert!(owner.free(Client::Display));
        owner.dense.borrow_mut().bind(scope, MemberOrder::Sorted);
        let (local, request) = owner.dense.borrow_mut().next().unwrap();
        let mut completion = held_read(owner, view, Client::Display, Route::Dense(local), request);
        completion.result = Err("Generated genuine current dense failure".into());
        owner.completion(view, completion);
        assert_eq!(
            view.get_error_message(),
            "Generated genuine current dense failure"
        );
        println!(
            "R1 dense root: held obsolete completed-read failure quiet; original pending consumed; genuine current failure visible"
        );
    });
}

#[test]
fn improvement_destination_dismissal_and_detail_navigation_retire_error_projection() {
    let sb = crate::test_support::Sandbox::new("improvement-destination-detail-error");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 1).unwrap();
    let playlist = db
        .create_playlist(CollectionName::new("Generated detail").unwrap())
        .unwrap();
    db.append_member(playlist, TrackId::new(1).unwrap())
        .unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty()
        });
        owner.destinations.borrow_mut().reset(None);
        let (local, request) = owner.destinations.borrow_mut().next().unwrap();
        let mut completion = held_read(
            owner,
            view,
            Client::Catalog,
            Route::Catalog(local, true),
            request,
        );
        owner.destinations.borrow_mut().clear(); // the dialog's actual retirement operation
        owner.error("Newer destination feedback");
        completion.result = Err("Obsolete destination failure".into());
        owner.completion(view, completion);
        assert_eq!(view.get_error_message(), "Newer destination feedback");
        assert!(owner.destinations.borrow().error().is_none());
        owner.destinations.borrow_mut().reset(None);
        let (local, request) = owner.destinations.borrow_mut().next().unwrap();
        let mut completion = held_read(
            owner,
            view,
            Client::Catalog,
            Route::Catalog(local, true),
            request,
        );
        completion.result = Err("Current destination failure".into());
        owner.completion(view, completion);
        assert_eq!(view.get_error_message(), "Current destination failure");
        owner.destinations.borrow_mut().clear();

        open_first_detail(owner, view, model, window, 1);
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty()
        });
        let id = owner.detail.borrow().as_ref().unwrap().stamp.id;
        let epoch = owner.detail_epoch.get();
        let mut completion = held_read(
            owner,
            view,
            Client::Catalog,
            Route::DetailSummary(id, epoch),
            w::Request::Summary(id),
        );
        view.invoke_navigate(3);
        turn(owner, view, model, window);
        owner.error("Newer navigation feedback");
        completion.result = Err("Obsolete detail caption failure".into());
        owner.completion(view, completion);
        assert_eq!(view.get_error_message(), "Newer navigation feedback");

        open_first_detail(owner, view, model, window, 1);
        until(owner, view, model, window, || {
            owner.pending.borrow().is_empty()
        });
        let id = owner.detail.borrow().as_ref().unwrap().stamp.id;
        let epoch = owner.detail_epoch.get();
        let mut completion = held_read(
            owner,
            view,
            Client::Catalog,
            Route::DetailSummary(id, epoch),
            w::Request::Summary(id),
        );
        completion.result = Err("Current detail caption failure".into());
        owner.completion(view, completion);
        assert_eq!(view.get_error_message(), "Current detail caption failure");
        assert!(!view.get_detail_available());
        println!(
            "R1 destination/detail root: retired destination and departed detail failures quiet; both genuine current failures visible"
        );
    });
}
