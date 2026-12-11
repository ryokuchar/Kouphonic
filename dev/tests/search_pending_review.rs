// GPL-3.0-only. Deferred search with real Application/SQL scope owners.
use super::*;

fn ready(c: &Coordinator, view: &MainWindow, count: usize) -> bool {
    c.fields.rows.row_count() == count
        && (count == 0 || c.fields.rows.handle(0).is_some())
        && c.table.selection_ready()
        && c.table.summary_current.get()
        && !view.get_table_header_authority().is_empty()
        && c.free(Client::Display)
        && c.fields.display.borrow().width_quiescent()
}

fn fixture(action: impl FnOnce(&MainWindow, &Rc<Application>, &Rc<Coordinator>)) {
    let sb = Sandbox::new("pending-search-review");
    let music = crate::import::tests::music(&sb);
    crate::import::tests::tagged_wav(&music.join("one.wav"), "Alpha 日本語");
    crate::import::tests::tagged_wav(&music.join("two.wav"), "Beta");
    let app = Application::start_at(sb.paths.clone()).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    app.try_command(Command::Import(music)).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.import.finished() && s.count == 2)
    });
    app.request_close();
    until(|| app.is_finished());
    app.join().unwrap();

    let app = Rc::new(Application::start_at(sb.paths.clone()).unwrap());
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    view.set_section(0);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    crate::ui::notification_root::register(&view, &app);
    until(|| {
        pump(&view, &app, &c);
        ready(&c, &view, 2)
    });
    action(&view, &app, &c);
    close(view, app, c);
}

#[test]
fn collection_search_fields_wait_for_idle_and_popup_close() {
    fixture(|view, app, c| {
        view.show().unwrap();
        let context = view.get_field_search_context();
        let press = |text: slint::SharedString| {
            view.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
            view.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
            slint::platform::update_timers_and_animations();
        };
        view.invoke_focus_track_search();
        let type_text = |text: &str| {
            for ch in text.chars() {
                press(ch.to_string().into());
            }
        };
        type_text("Be");
        let first_due = c.fields.search_due.get().unwrap();
        std::thread::sleep(Duration::from_millis(10));
        let last_input_started = Instant::now();
        type_text("ta");
        let last_due = c.fields.search_due.get().unwrap();
        assert!(last_due > first_due);
        assert!(last_due >= last_input_started + Duration::from_secs(1));
        assert_eq!(view.get_search_draft(), "Beta");
        pump(view, app, c);
        assert_eq!(c.fields.query.borrow().search(), "");
        until(|| {
            pump(view, app, c);
            ready(c, view, 1) && c.fields.query.borrow().search() == "beta"
        });

        let scope = c.table.live.get();
        view.invoke_focus_track_search();
        press(slint::platform::Key::Tab.into());
        press(slint::platform::Key::Return.into());
        assert!(view.get_search_settings_open());
        assert_eq!(view.get_search_field_rows().iter().filter(|row| row.checked).count(), 1);
        view.invoke_search_field_toggled("1".into(), false);
        assert!(view.get_search_field_rows().row_data(0).unwrap().checked);
        view.invoke_search_field_toggled("2".into(), true);
        view.invoke_search_field_toggled("1".into(), false);
        pump(view, app, c);
        assert_eq!(c.table.live.get(), scope);
        assert_eq!(search_fields(view), SearchFields::default());

        press(slint::platform::Key::Escape.into());
        assert!(!view.get_search_settings_open());
        until(|| {
            pump(view, app, c);
            ready(c, view, 0) && c.table.live.get() != scope
        });
        assert_eq!(c.fields.query.borrow().search(), "beta");
        assert_eq!(search_fields(view).ids().collect::<Vec<_>>(), [FieldId::ARTIST]);
        view.invoke_search_settings_requested(context);
        assert!(view.get_search_settings_open());
        assert!(view.get_search_field_rows().row_data(1).unwrap().checked);
        press(slint::platform::Key::Escape.into());
        view.hide().unwrap();
    });
}

#[test]
fn collection_search_settings_jump_keeps_unsubmitted_songs_draft() {
    use slint::platform::{Key, WindowEvent};
    fixture(|view, app, c| {
        view.show().unwrap();
        view.set_settings_category(2);
        let press = |text: slint::SharedString| {
            view.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            view.window().dispatch_event(WindowEvent::KeyReleased { text });
            slint::platform::update_timers_and_animations();
        };
        view.invoke_focus_track_search();
        for ch in "Beta".chars() {
            press(ch.to_string().into());
        }
        assert!(c.fields.query.borrow().search().is_empty());
        view.invoke_search_settings_requested(view.get_field_search_context());
        slint::platform::update_timers_and_animations();
        assert!(view.get_search_settings_open());
        view.invoke_search_field_toggled("2".into(), true);
        view.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Shift.into() });
        press(Key::Tab.into());
        press(Key::Tab.into());
        view.window().dispatch_event(WindowEvent::KeyReleased { text: Key::Shift.into() });
        press(Key::Return.into());
        assert_eq!(view.get_section(), 2);
        assert_eq!(view.get_settings_category(), 0);
        assert!(c.fields.query.borrow().search().is_empty());
        assert!(c.fields.search_due.get().is_none());

        view.invoke_navigate(0);
        until(|| {
            pump(view, app, c);
            ready(c, view, 1) && c.fields.query.borrow().search() == "beta"
        });
        assert_eq!(view.get_search_draft(), "Beta");
        assert_eq!(search_fields(view).ids().collect::<Vec<_>>(), [FieldId::TITLE, FieldId::ARTIST]);
        view.hide().unwrap();
    });
}

#[test]
fn collection_search_pending_review_changed_filter_accepts() {
    fixture(|view, app, c| {
        let before = c.fields.query.borrow().clone();
        let scope = c.table.live.get().unwrap();
        let alpha = c.fields.rows.handle(0).unwrap();
        let beta = c.fields.rows.handle(1).unwrap();
        assert_ne!(alpha.track, beta.track);
        assert_eq!(before.search(), "");

        app.with_collection_snapshot_held(|| {
            view.invoke_field_search("bETA".into(), view.get_field_search_context());
            let pending = c.fields.pending_search.borrow();
            let pending = pending.as_ref().unwrap();
            assert_eq!(pending.scope, scope);
            assert_eq!(pending.before, before);
            assert_eq!(pending.query.search(), "beta");
            assert_ne!(pending.query, before);
            assert_eq!(*c.fields.query.borrow(), before);
            assert_eq!(c.fields.search_text.borrow().as_str(), "");
            assert_eq!(c.table.live.get(), Some(scope));
            assert_eq!(c.fields.rows.handle(0), Some(alpha));
            assert!(view.get_error_message().is_empty());
        });

        // Exercise the same pending-service entry used by present(), stopping
        // before asynchronous replacement so immediate retirement is observable.
        c.observe_fields(view, &snapshot(app));
        assert!(c.fields.pending_search.borrow().is_none());
        assert_eq!(c.fields.search_text.borrow().as_str(), "bETA");
        assert_eq!(c.fields.query.borrow().search(), "beta");
        assert_eq!(c.fields.query.borrow().direction(), before.direction());
        assert_eq!(c.fields.query.borrow().group(), before.group());
        assert!(c.table.live.get().is_none());
        assert!(c.scope_spec.borrow().is_none());
        assert!(c.fields.rows.handle(0).is_none());
        assert!(view.get_error_message().is_empty());

        until(|| {
            pump(view, app, c);
            ready(c, view, 1) && c.table.live.get().is_some_and(|s| s != scope)
        });
        assert_eq!(c.fields.rows.handle(0).unwrap().track, beta.track);
        assert_eq!(view.get_field_search_text(), "bETA");
        assert_eq!(c.checked.get(), 0);
        eprintln!(
            "SEARCH_REVIEW changed filter: old={scope:?} new={:?} retained_track={:?}",
            c.table.live.get(),
            beta.track
        );
    });
}

#[test]
fn collection_search_pending_review_replaced_scope_rejects() {
    fixture(|view, app, c| {
        let before = c.fields.query.borrow().clone();
        let scope = c.table.live.get().unwrap();
        let document = c.field_document();
        let context = view.get_field_search_context();
        app.with_collection_snapshot_held(|| {
            view.invoke_field_search("Beta".into(), context.clone());
            assert!(c.fields.pending_search.borrow().is_some());
            assert_eq!(*c.fields.query.borrow(), before);
            assert_eq!(c.table.live.get(), Some(scope));
            assert!(view.get_error_message().is_empty());
        });

        // Hold the exact original pending value, without cloning or forging it,
        // while the normal owners replace the scope under the unchanged query.
        // Reinsert it only after the replacement is ready, so saved-scope
        // mismatch is tested independently of a temporarily unavailable table.
        let pending = c.fields.pending_search.borrow_mut().take().unwrap();
        assert_eq!(pending.scope, scope);
        c.scope_spec.borrow_mut().take();
        c.table.leave(view);
        c.retire_field_rows(view);
        until(|| {
            pump(view, app, c);
            ready(c, view, 2) && c.table.live.get().is_some_and(|s| s != scope)
        });
        let replacement = c.table.live.get().unwrap();
        let row = c.fields.rows.handle(0).unwrap();
        let header = view.get_table_header_authority();
        let current = snapshot(app);
        assert!(c.search_control_current(view));
        assert!(c.search_snapshot_current(&current));
        assert_eq!(c.field_document(), document);
        assert_eq!(view.get_field_search_context(), context);
        assert_eq!(*c.fields.query.borrow(), before);
        assert_ne!(replacement, pending.scope);
        *c.fields.pending_search.borrow_mut() = Some(pending);

        c.observe_fields(view, &current);
        assert!(c.fields.pending_search.borrow().is_none());
        assert_eq!(*c.fields.query.borrow(), before);
        assert_eq!(c.fields.search_text.borrow().as_str(), "");
        assert_eq!(c.table.live.get(), Some(replacement));
        assert_eq!(c.fields.rows.handle(0), Some(row));
        assert_eq!(view.get_table_header_authority(), header);
        assert!(view.get_error_message().contains("search visit changed"));
        let notifications = view.get_notification_rows();
        assert_eq!(notifications.row_count(), 1);
        let id = notifications.row_data(0).unwrap().id;
        drop(notifications);
        view.invoke_notification_dismiss(id);
        assert!(view.get_error_message().is_empty());
        for _ in 0..3 {
            pump(view, app, c);
        }
        assert_eq!(*c.fields.query.borrow(), before);
        assert_eq!(c.table.live.get(), Some(replacement));
        assert!(c.fields.pending_search.borrow().is_none());
        eprintln!(
            "SEARCH_REVIEW stale scope: old={scope:?} replacement={replacement:?} document={document:?}"
        );
    });
}
