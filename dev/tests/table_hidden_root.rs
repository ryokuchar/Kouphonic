// GPL-3.0-only. Generated database, original SQL scope, software window only.
use super::*;

fn fixture(action: impl FnOnce(&MainWindow, &Rc<Application>, &Rc<Coordinator>)) {
    let sb = Sandbox::new("hidden-table-projection");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 300).unwrap();
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sb.paths.clone()).unwrap());
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    view.set_motion_speed_index(3);
    view.show().unwrap();
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    until(|| {
        pump(&view, &app, &c);
        c.fields.rows.handle(0).is_some()
            && c.table.selection_ready()
            && c.table.summary_current.get()
            && c.fields.display.borrow().width_quiescent()
    });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| action(&view, &app, &c)));
    view.hide().unwrap();
    close(view, app, c);
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

fn value_fixture(action: impl FnOnce(&MainWindow, &Rc<Application>, &Rc<Coordinator>)) {
    use crate::library_fields::{FieldId, NativeFamily, NativeSelector};
    let sb = Sandbox::new("hidden-value-focus");
    let mut settings = crate::settings::Settings::default();
    settings
        .metadata
        .registry
        .fields
        .iter_mut()
        .find(|f| f.id == FieldId::ARTIST)
        .unwrap()
        .selectors[NativeFamily::RiffInfo.index()] =
        vec![NativeSelector::Text { key: "INAM".into() }];
    settings.metadata =
        crate::settings::MetadataSettings::from_registry(settings.metadata.registry.clone())
            .unwrap();
    crate::settings::save_settings(&sb.paths, &settings).unwrap();
    let music = crate::import::tests::music(&sb);
    crate::import::tests::tagged_wav(&music.join("focus.wav"), "First; 二");
    let app = Rc::new(Application::start_at(sb.paths.clone()).unwrap());
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    app.try_command(Command::Import(music)).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.import.finished() && s.count == 1)
    });
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    view.set_motion_speed_index(3);
    view.show().unwrap();
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    until(|| {
        pump(&view, &app, &c);
        c.fields.rows.handle(0).is_some()
            && c.fields.rows.row_count() == 1
            && c.table.selection_ready()
            && c.table.summary_current.get()
            && c.fields.display.borrow().width_quiescent()
    });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| action(&view, &app, &c)));
    view.hide().unwrap();
    close(view, app, c);
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn table_hidden_root_releases_same_scope_restores_checks_selection_and_scroll() {
    fixture(|view, app, c| {
        c.table.select_all(view, true).unwrap();
        until(|| {
            pump(view, app, c);
            c.checked.get() == 300 && c.table.selection_ready()
        });
        view.invoke_collection_focus();
        view.invoke_jump_song(140);
        until(|| {
            pump(view, app, c);
            snapshot(app).selected == c.fields.rows.handle(140).map(|r| r.track)
                && c.fields.rows.handle(140).is_some()
                && c.fields.display.borrow().width_quiescent()
                && c.table
                    .visible
                    .borrow()
                    .iter()
                    .all(|r| r.checked == Some(true))
        });
        view.window().take_snapshot().unwrap();
        let scope = c.table.live.get();
        let selected = snapshot(app).selected;
        let index = view.get_selected_index();
        let scroll = view.get_song_scroll_y();
        let stamp = c.fields.rows.handle(140).unwrap();
        let total = c.fields.rows.row_count();
        assert_eq!(index, 140);
        assert!(scroll < 0.);
        let before = c.fields.budget.used_bytes();
        assert!(before >= kouphonic::page::UI_FIELD_PAGE_BYTES);
        view.hide().unwrap();
        until(|| {
            pump(view, app, c);
            c.fields.pages.borrow().iter().all(Option::is_none)
        });
        // Row-model invalidation retires its page, while Slint's delegates
        // can retain projected submodels until their next layout/render.
        slint::platform::update_timers_and_animations();
        view.window().take_snapshot().unwrap();
        let hidden = c.fields.budget.used_bytes();
        println!(
            "TABLE_HIDDEN_ROOT before_admission={before} hidden_admission={hidden} count={total} selected={selected:?} index={index} scroll={scroll}"
        );
        assert_eq!(c.fields.rows.row_count(), total);
        assert_eq!(c.table.live.get(), scope);
        assert_eq!(c.checked.get(), 300);
        assert_eq!(view.get_selected_index(), index);
        assert_eq!(view.get_song_scroll_y(), scroll);
        assert!(c.fields.rows.handle(140).is_none());
        assert!(hidden < before);
        for _ in 0..20 {
            pump(view, app, c);
        }
        assert!(c.fields.pages.borrow().iter().all(Option::is_none));
        view.show().unwrap();
        until(|| {
            pump(view, app, c);
            c.fields.rows.handle(140).is_some()
                && c.fields.display.borrow().width_quiescent()
                && c.table
                    .visible
                    .borrow()
                    .iter()
                    .all(|r| r.checked == Some(true))
        });
        assert_eq!(c.fields.rows.handle(140), Some(stamp));
        assert_eq!(c.table.live.get(), scope);
        assert_eq!(snapshot(app).selected, selected);
        assert_eq!(view.get_selected_index(), index);
        assert_eq!(view.get_song_scroll_y(), scroll);
        assert_eq!(c.checked.get(), 300);
        assert!(
            c.table
                .visible
                .borrow()
                .iter()
                .all(|r| r.checked == Some(true))
        );
        view.hide().unwrap();
        pump(view, app, c);
        view.show().unwrap();
        until(|| {
            pump(view, app, c);
            c.fields.rows.handle(140).is_some()
        });
        assert_eq!(c.fields.rows.handle(140), Some(stamp));
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::DownArrow.into(),
            });
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::DownArrow.into(),
            });
        until(|| {
            pump(view, app, c);
            snapshot(app).selected == c.fields.rows.handle(141).map(|r| r.track)
        });
        assert_eq!(
            view.get_selected_index(),
            141,
            "Keyboard focus must continue from the restored row"
        );
    });
}

#[test]
fn table_hidden_root_drains_pending_page_and_refills_after_restore() {
    fixture(|view, app, c| {
        // Ask for the last page, then hide with its original request admitted.
        view.invoke_scroll_songs(100000.);
        until(|| {
            pump(view, app, c);
            c.pending
                .borrow()
                .iter()
                .any(|p| matches!(p.route, Route::FieldDisplay(_)))
        });
        let scope = c.table.live.get();
        view.hide().unwrap();
        until(|| {
            pump(view, app, c);
            c.fields.pages.borrow().iter().all(Option::is_none)
                && c.fields.display.borrow().width_quiescent()
        });
        assert_eq!(c.table.live.get(), scope);
        assert!(c.fields.display.borrow().error.is_none());
        view.show().unwrap();
        until(|| {
            pump(view, app, c);
            c.fields.rows.handle(299).is_some()
        });
        assert_eq!(c.table.live.get(), scope);
        assert_eq!(c.fields.rows.row_count(), 300);
        assert_eq!(c.fields.rows.handle(299).unwrap().logical_index, 299);
    });
}

#[test]
fn table_hidden_root_changed_query_cannot_restore_old_projection_authority() {
    fixture(|view, app, c| {
        let original = c.fields.rows.handle(0).unwrap();
        let scope = c.table.live.get();
        view.hide().unwrap();
        until(|| {
            pump(view, app, c);
            c.fields.pages.borrow().iter().all(Option::is_none)
        });
        view.invoke_field_search(
            "No generated title matches this".into(),
            view.get_field_search_context(),
        );
        assert!(c.fields.rows.handle(0).is_none());
        view.show().unwrap();
        until(|| {
            pump(view, app, c);
            c.table.live.get().is_some()
                && c.table.live.get() != scope
                && c.fields.display.borrow().count == Some(0)
        });
        assert_eq!(c.fields.rows.row_count(), 0);
        assert!(c.fields.rows.handle(original.logical_index).is_none());
        assert!(c.fields.display.borrow().error.is_none());
    });
}

#[test]
fn table_hidden_value_focus_keeps_original_delegate_and_value_activation() {
    value_focus_case(false);
}

#[test]
fn table_hidden_value_focus_forced_eviction_destroys_original_delegate() {
    value_focus_case(true);
}

fn value_focus_case(force_eviction: bool) {
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner,
    };
    fn value(item: ItemRc, label: &str) -> Option<ItemRc> {
        if item.is_visible()
            && item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some(label)
        {
            return Some(item);
        }
        let mut child = item.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            if let Some(found) = value(next, label) {
                return Some(found);
            }
        }
        None
    }
    value_fixture(|view, app, c| {
        // Reveal Artist using the actual configured column geometry.
        let column = view.get_field_columns().row_data(1).unwrap();
        assert!(column.linked);
        view.set_shown_scene(view.get_target_scene());
        view.window().take_snapshot().unwrap();
        let leading = view.invoke_table_control_left(0);
        view.invoke_reveal_column(leading + column.left, leading + column.left + column.width);
        view.window().take_snapshot().unwrap();
        pump(view, app, c);
        let activations = Rc::new(RefCell::new(Vec::new()));
        let sink = activations.clone();
        view.on_metadata_value(move |intent| sink.borrow_mut().push(intent));
        {
            let row_label = c.fields.rows.row_data(0).unwrap().accessible_name;
            let row = value(
                ItemRc::new_root(WindowInner::from_pub(view.window()).component()),
                row_label.as_str(),
            )
            .expect("Actual first table row must be visible");
            let item = value(row, "二").expect("Actual second linked Artist value must be visible");
            item.accessible_action(&AccessibilityAction::Default);
        }
        let intent = activations.borrow().last().unwrap().clone();
        assert_eq!(intent.field, "2");
        assert_eq!(intent.ordinal, 1);
        let row = c.fields.rows.handle(intent.row as u64).unwrap();
        // Keep only a weak witness: retaining ItemRc would mask destruction.
        let original = WindowInner::from_pub(view.window())
            .focus_item
            .borrow()
            .clone();
        assert!(original.upgrade().is_some());
        let before = c.fields.budget.used_bytes();
        WindowInner::from_pub(view.window()).set_active(false);
        view.hide().unwrap();
        if force_eviction {
            // Negative control: execute the original three owner-release steps
            // directly, bypassing only the new admission guard. No strong item
            // reference or fabricated focus token may keep the target alive.
            assert!(c.fields.display.borrow_mut().suspend_projection());
            c.fields.rows.suspend_payload();
            c.fields.pages.replace([None, None]);
        }
        for _ in 0..5 {
            pump(view, app, c);
        }
        // Force the same lazy binding/delegate retirement that exposed the bug.
        view.window().take_snapshot().unwrap();
        if force_eviction {
            assert!(
                original.upgrade().is_none(),
                "The original eviction transaction destroys this exact focused delegate"
            );
            return;
        }
        view.show().unwrap();
        WindowInner::from_pub(view.window()).set_active(true);
        until(|| {
            pump(view, app, c);
            c.fields.rows.handle(intent.row as u64).is_some()
        });
        view.window().take_snapshot().unwrap();
        assert_eq!(c.fields.rows.handle(intent.row as u64), Some(row));
        assert!(
            original.upgrade().is_some(),
            "Hide must not destroy the focused value delegate"
        );
        assert_eq!(
            WindowInner::from_pub(view.window())
                .focus_item
                .borrow()
                .upgrade(),
            original.upgrade(),
            "The exact row/field/value control must remain the logical focus owner"
        );
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::Return.into(),
            });
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::Return.into(),
            });
        assert_eq!(activations.borrow().len(), 2);
        let activated = activations.borrow()[1].clone();
        assert_eq!(activated.row, intent.row);
        assert_eq!(activated.field, intent.field);
        assert_eq!(activated.ordinal, intent.ordinal);
        assert_eq!(activated.scope, intent.scope);
        assert_eq!(
            activated.display,
            view.get_table_display(),
            "Keyboard activation must use the current publication credential"
        );
        assert_eq!(c.fields.budget.used_bytes(), before);

        // A real focus move releases the repeated owner; the normal hidden
        // eviction and same-scope refill must remain available afterward.
        view.invoke_collection_focus();
        view.hide().unwrap();
        until(|| {
            pump(view, app, c);
            c.fields.pages.borrow().iter().all(Option::is_none)
        });
        view.show().unwrap();
        until(|| {
            pump(view, app, c);
            c.fields.rows.handle(intent.row as u64).is_some()
        });
        assert_eq!(c.fields.rows.handle(intent.row as u64), Some(row));
    });
}
