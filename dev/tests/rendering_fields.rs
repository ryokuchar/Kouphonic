// GPL-3.0-only. Projection work and invalidation; software root, no native window.
use super::*;
use kouphonic::{
    application::ApplicationState, library_fields::FieldRegistry, test_support::Sandbox,
};
use std::time::{Duration, Instant};

fn fixture(action: fn(&MainWindow, &Owner, &mut ApplicationSnapshot)) {
    std::thread::Builder::new()
        .name("rendering-fields".into())
        .stack_size(env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").parse().unwrap())
        .spawn(move || {
            let sandbox = Sandbox::new("rendering-fields");
            let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
            let started = Instant::now();
            let mut snapshot = loop {
                if let Some(s) = app.snapshot()
                    && s.state == ApplicationState::Ready
                    && s.fields.ready()
                {
                    break s;
                }
                assert!(started.elapsed() < Duration::from_secs(20));
                std::thread::yield_now();
            };
            let mut saved = snapshot.metadata.saved.as_ref().clone();
            while saved.registry.fields.len() < kouphonic::library_fields::MAX_FIELDS {
                saved
                    .registry
                    .add_custom(format!("Custom {} 音楽", saved.registry.fields.len()))
                    .unwrap();
            }
            snapshot.fields.registry = Some(Arc::new(saved.registry.clone()));
            snapshot.metadata.saved = Arc::new(saved);
            let view = super::super::tests::isolated_component();
            view.set_ready(true);
            view.set_section(2);
            view.set_settings_category(0);
            let owner = register(&view, &app);
            WORK.with(|w| w.set(ProjectionWork::default()));
            present(&view, &snapshot, &owner);
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                action(&view, &owner, &mut snapshot)
            }));
            view.set_closing(true);
            drop(owner);
            drop(view);
            app.request_close();
            while !app.is_finished() {
                assert!(started.elapsed() < Duration::from_secs(30));
                std::thread::yield_now();
            }
            Rc::try_unwrap(app).ok().unwrap().join().unwrap();
            if let Err(error) = outcome {
                std::panic::resume_unwind(error);
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
fn work() -> ProjectionWork {
    WORK.with(Cell::get)
}

#[test]
fn delimiter_edits_and_deletion_apply_through_the_library_notification() {
    std::thread::Builder::new()
        .stack_size(env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").parse().unwrap())
        .spawn(delimiter_notification_in_window)
        .unwrap()
        .join()
        .unwrap();
}

fn delimiter_notification_in_window() {
    use crate::ui::notification_root as notifications;
    use kouphonic::{application::{Command, library_maintenance::LibraryReadPhase}, settings};
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner,
    };
    use std::ops::ControlFlow;

    let sandbox = Sandbox::new("delimiter-notification");
    let music = crate::import::tests::music(&sandbox);
    let track = music.join("tagged.wav");
    crate::import::tests::tagged_wav(&track, "Synthetic track");
    let original_audio = std::fs::read(&track).unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let wait = |condition: &dyn Fn(&ApplicationSnapshot) -> bool| {
        let start = Instant::now();
        loop {
            if let Some(snapshot) = app.snapshot() && condition(&snapshot) {
                break snapshot;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{:?}", app.snapshot().map(|s| s.library_read));
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    wait(&|s| s.state == ApplicationState::Ready && s.fields.actions_current());
    app.try_command(Command::Import(music)).unwrap();
    let initial = wait(&|s| s.import.finished() && s.import.retired && s.count == 1);

    let view = super::super::tests::isolated_component();
    view.set_ready(true);
    view.set_section(2);
    view.set_settings_category(0);
    view.set_motion_speed_index(3);
    view.window().set_size(slint::LogicalSize::new(1100., 800.));
    view.show().unwrap();
    let owner = register(&view, &app);
    notifications::register(&view, &app);
    present(&view, &initial, &owner);
    let render = || {
        slint::platform::update_timers_and_animations();
        view.window().take_snapshot().unwrap();
        slint::platform::update_timers_and_animations();
    };
    let control = |name: &str| {
        let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
        root.visit_descendants(|item| {
            if item.is_visible() && !item.supported_accessibility_actions().is_empty()
                && item.accessible_string_property(AccessibleStringProperty::Enabled).as_deref() == Some("true")
                && item.accessible_string_property(AccessibleStringProperty::Label).as_deref() == Some(name)
            {
                ControlFlow::Break(item.clone())
            } else {
                ControlFlow::Continue(())
            }
        }).unwrap_or_else(|| panic!("Missing enabled control {name}"))
    };
    render();
    view.invoke_focus_delimiter_add();
    render();
    control("Add delimiter").accessible_action(&AccessibilityAction::Default);
    render();
    assert_eq!(view.get_field_delimiters().row_count(), 4);

    for (value, expected) in [
        (Some(" 雪 "), vec![" 雪 ", ",", "ft."]),
        (None, vec![",", "ft."]),
    ] {
        let before = app.snapshot().unwrap().metadata.save_request;
        view.invoke_focus_delimiter_row(0);
        render();
        let mut removed_input = None;
        if let Some(value) = value {
            control("Delimiter 1").accessible_action(&AccessibilityAction::SetValue(value.into()));
            control("Delete delimiter 1").accessible_action(&AccessibilityAction::Default);
            render();
            assert!(view.get_table_modal_blocked());
            assert_eq!(app.snapshot().unwrap().metadata.save_request, before);
            control("Cancel").accessible_action(&AccessibilityAction::Default);
        } else {
            removed_input = Some(control("Delimiter 1"));
            control("Delete delimiter 1").accessible_action(&AccessibilityAction::Default);
            render();
            control("Delete delimiter").accessible_action(&AccessibilityAction::Default);
            assert_eq!(view.get_field_delimiters().row_count(), 4);
        }
        let pending = wait(&|s| {
            render();
            present(&view, s, &owner);
            notifications::present(&view, s);
            s.metadata.save_request > before && s.metadata.save_durable && s.fields.actions_current()
                && s.library_read.pending_fields.is_some_and(|count| count > 0)
                && view.get_notification_rows().iter().any(|row| {
                    row.text.starts_with("Pending library settings:")
                        && row.action_token == format!("apply:{}", s.library_read.pending_token.0)
                })
        });
        assert!(pending.library_read.active_id.is_none());
        assert_eq!(pending.metadata.saved.registry.delimiters.as_ref().unwrap(), &expected);
        let rows = view.get_field_delimiters();
        assert_eq!(rows.row_count(), expected.len() + 1);
        assert!(rows.row_data(expected.len()).unwrap().text.is_empty());
        if let Some(removed_input) = removed_input {
            render();
            let revision = view.get_field_delimiter_revision();
            removed_input.accessible_action(&AccessibilityAction::SetValue("Stale".into()));
            assert_eq!(view.get_field_delimiter_revision(), revision);
            assert_eq!(rows.row_data(0).unwrap().text, expected[0]);
        }
        let notice = view.get_notification_rows().iter()
            .find(|row| row.text.starts_with("Pending library settings:"))
            .expect("pending settings notification");
        assert_eq!(notice.action, "Apply pending settings");
        view.invoke_notification_action(notice.id, notice.action_token);
        wait(&|s| {
            notifications::present(&view, s);
            slint::platform::update_timers_and_animations();
            view.window().take_snapshot().unwrap();
            s.library_read.retired
                && s.library_read.phase == LibraryReadPhase::Complete
                && s.library_read.pending_fields == Some(0)
                && s.library_read.pending_roots == 0
                && !view.get_notification_rows().iter().any(|row| row.text.starts_with("Pending library settings:"))
        });
        assert_eq!(std::fs::read(&track).unwrap(), original_audio);
    }

    view.invoke_focus_delimiter_row(0);
    render();
    control("Delimiter 1").accessible_action(&AccessibilityAction::SetValue(" / ".into()));
    crate::ui::lifecycle::present_close_request(&view, "Closing");
    assert!(view.get_field_busy());
    view.hide().unwrap();
    drop(owner);
    drop(view);
    app.request_close();
    Rc::try_unwrap(app).ok().unwrap().join().unwrap();
    let saved = settings::load_settings(&sandbox.paths).unwrap();
    assert_eq!(saved.metadata.registry.delimiters.unwrap(), [" / ", "ft."]);
}
fn idle(view: &MainWindow, owner: &Owner, snapshot: &ApplicationSnapshot) {
    let before = work();
    for _ in 0..1000 {
        present(view, snapshot, owner);
    }
    assert_eq!(
        work(),
        before,
        "unchanged turns formatted/read/validated projected data"
    );
}
#[test]
fn rendering_fields_unchanged_visible_hidden_and_unicode_popup_do_no_projection_work() {
    fixture(|v, o, s| {
        let field_count = kouphonic::library_fields::MAX_FIELDS;
        assert_eq!(v.get_field_settings_rows().row_count(), field_count);
        assert_eq!(work().builds, 1);
        assert_eq!(work().formats, field_count);
        idle(v, o, s);
        v.set_section(0);
        idle(v, o, s);
        v.set_section(2);
        v.invoke_field_open("2".into(), v.get_field_revision());
        v.invoke_field_name_edited("演奏者 😀".into());
        assert_eq!(v.get_field_name(), "演奏者 😀");
        idle(v, o, s);
        v.set_settings_category(3);
        idle(v, o, s);
        v.set_settings_category(0);
        v.invoke_field_name_edited("".into());
        assert!(!v.get_field_error().is_empty());
        idle(v, o, s);
        v.invoke_field_name_edited("演奏者 😀".into());
        let before = work();
        v.set_field_name("Local rejected widget value".into());
        v.invoke_field_name_edited(
            "x".repeat(kouphonic::library_fields::MAX_DRAFT_BYTES + 1)
                .into(),
        );
        assert_eq!(v.get_field_name(), "演奏者 😀");
        assert_eq!(work().builds, before.builds + 1);
        assert_eq!(work().validations, before.validations + 1);
        idle(v, o, s);
        let before = work();
        v.invoke_field_visibility("2".into(), true, false, "stale-revision".into());
        assert!(v.get_field_message().contains("changed"));
        assert_eq!(work().builds, before.builds + 1);
        idle(v, o, s);
        v.invoke_field_cancel();
        assert!(!v.get_field_popup());
        idle(v, o, s);
        println!(
            "RENDERING_FIELDS idle_presentations=8000 rows={field_count} work={:?}",
            work()
        );
    });
}
// Simulated owner observations exercise projection edges. Existing actual writer
// uncertainty regressions separately cover disk replacement/readback authority.
#[test]
fn rendering_fields_progress_uncertainty_ack_mirror_delete_reset_invalidate_once() {
    fixture(|v, o, s| {
        for action in [
            ListAction::Width(FieldId::ARTIST, 180),
            ListAction::Delete(FieldId::ARTIST),
            ListAction::ResetFields,
        ] {
            let id = s.metadata.save_request + 1;
            let acknowledged = s.fields.document_sync;
            let request = {
                let mut b = o.borrow_mut();
                let e = b.editor.as_mut().unwrap();
                e.list(action, id).unwrap()
            };
            reproject(v, &o.borrow());
            assert!(v.get_field_busy());
            v.set_section(0);
            s.metadata.save_request = id;
            s.metadata.save_pending = true;
            s.metadata.save_message = "Original save progress".into();
            let before = work();
            present(v, s, o);
            assert_eq!(work().builds, before.builds + 1);
            idle(v, o, s);
            s.metadata.save_uncertain = true;
            let before = work();
            present(v, s, o);
            assert!(v.get_field_readback());
            assert!(v.get_notification_rows().row_data(0).unwrap().error);
            assert_eq!(work().builds, before.builds + 1);
            idle(v, o, s);
            s.metadata.save_readback_pending = true;
            present(v, s, o);
            assert!(!v.get_field_readback());
            idle(v, o, s);
            s.metadata.save_pending = false;
            s.metadata.save_uncertain = false;
            s.metadata.save_readback_pending = false;
            s.metadata.save_durable = true;
            let mut saved = s.metadata.saved.as_ref().clone();
            saved.registry = request.draft.clone();
            s.metadata.saved = Arc::new(saved);
            s.fields.phase = FieldApplyPhase::Applying;
            present(v, s, o);
            assert!(v.get_field_busy(), "durability alone does not reopen field controls");
            let pending = v.get_notification_rows().row_data(0).unwrap();
            assert_eq!(pending.text, "Library settings saved. Applying library fields…");
            assert!(!pending.error);
            assert_eq!(o.borrow().editor.as_ref().unwrap().saved(), &request.draft);
            idle(v, o, s);
            s.fields.registry = Some(Arc::new(request.draft));
            s.fields.phase = FieldApplyPhase::Ready;
            s.fields.document_sync = FieldDocumentSync::Pending { serial: id };
            present(v, s, o);
            assert!(v.get_field_busy());
            assert_eq!(v.get_notification_rows().row_data(0).unwrap().id, pending.id);
            s.fields.document_sync = acknowledged;
            present(v, s, o);
            assert!(!v.get_field_busy(), "the mirror acknowledgment reopens field controls");
            let applied = v.get_notification_rows().row_data(0).unwrap();
            assert_eq!(applied.text, "Library field settings applied.");
            assert_ne!(applied.id, pending.id);
            assert_eq!(v.get_field_message(), "Saved");
            idle(v, o, s);
            v.set_section(2);
            idle(v, o, s);
        }
        assert_eq!(
            o.borrow().editor.as_ref().unwrap().saved().fields,
            FieldRegistry::default().fields
        );
        s.fields.phase = FieldApplyPhase::Unavailable;
        s.fields.message = "First mirror failure".into();
        present(v, s, o);
        assert!(v.get_field_message().contains("First mirror failure"));
        idle(v, o, s);
        s.fields.message = "Different mirror failure".into();
        present(v, s, o);
        assert!(v.get_field_message().contains("Different mirror failure"));
        idle(v, o, s);
        s.fields.phase = FieldApplyPhase::Ready;
        present(v, s, o);
        assert_eq!(v.get_field_message(), "Saved");
        v.invoke_field_open("2".into(), v.get_field_revision());
        v.invoke_field_name_edited("Retained 😀".into());
        let id = s.metadata.save_request + 1;
        o.borrow_mut().editor.as_mut().unwrap().commit(id).unwrap();
        reproject(v, &o.borrow());
        s.metadata.save_request = id;
        s.metadata.save_pending = true;
        s.metadata.save_message = "Popup pending".into();
        let validations = work().validations;
        present(v, s, o);
        idle(v, o, s);
        s.metadata.save_message = "Popup pending; original owner retained".into();
        present(v, s, o);
        idle(v, o, s);
        assert_eq!(
            work().validations,
            validations,
            "owner progress revalidated an unchanged popup candidate"
        );
        s.metadata.save_request = id;
        s.metadata.save_pending = false;
        s.metadata.save_durable = false;
        s.metadata.save_message = "Definite failure".into();
        present(v, s, o);
        assert!(!v.get_field_busy());
        assert!(v.get_field_popup());
        assert_eq!(v.get_field_name(), "Retained 😀");
        idle(v, o, s);
        // A no-op candidate has equal registry/event revisions, yet terminal ACK
        // must still close its popup and clear busy without another user edit.
        v.invoke_field_cancel();
        v.invoke_field_open("2".into(), v.get_field_revision());
        let id = id + 1;
        let request = o.borrow_mut().editor.as_mut().unwrap().commit(id).unwrap();
        let revision = v.get_field_revision();
        reproject(v, &o.borrow());
        s.metadata.save_request = id;
        s.metadata.save_durable = true;
        let mut saved = s.metadata.saved.as_ref().clone();
        saved.registry = request.draft;
        s.metadata.saved = Arc::new(saved);
        present(v, s, o);
        assert!(!v.get_field_busy());
        assert!(!v.get_field_popup());
        assert_eq!(v.get_field_revision(), revision);
        idle(v, o, s);
        println!("RENDERING_FIELDS owner_edges work={:?}", work());
    });
}
