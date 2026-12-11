//! Generated controls and retained accessibility handles; no SQL or audio workers.
use super::{FocusPolicy, MainWindow, run};
use slint::{ComponentHandle, ModelRc};
use slint::private_unstable_api::re_exports::{
    AccessibilityAction as Action, AccessibleStringProperty as Property, ItemRc, WindowInner,
};
use std::{cell::RefCell, rc::Rc};
#[allow(dead_code)]
#[path = "../../src/ui/table_actions.rs"]
mod table_actions;

fn render(view: &MainWindow) {
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn accessible(view: &MainWindow, label: &str) -> ItemRc {
    find_item(view, label, true)
}
fn find_item(view: &MainWindow, label: &str, visible: bool) -> ItemRc {
    let mut pending = vec![ItemRc::new_root(WindowInner::from_pub(view.window()).component())];
    let mut found = Vec::new();
    while let Some(item) = pending.pop() {
        if (!visible || item.is_visible()) && item.is_accessible()
            && !item.supported_accessibility_actions().is_empty()
            && item.accessible_string_property(Property::Label).as_deref() == Some(label)
        {
            found.push(item.clone());
        }
        let mut child = item.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            pending.push(next);
        }
    }
    assert_eq!(found.len(), 1, "one visible actionable control: {label}");
    found.pop().unwrap()
}
fn focus(view: &MainWindow) -> ItemRc {
    WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap()
}
fn key(view: &MainWindow, key: slint::platform::Key) {
    let text: slint::SharedString = key.into();
    view.window().dispatch_event(slint::platform::WindowEvent::KeyPressed {text:text.clone()});
    view.window().dispatch_event(slint::platform::WindowEvent::KeyReleased {text});
    render(view);
}
fn setup() -> MainWindow {
    let view = MainWindow::new().unwrap();
    view.set_ready(true);
    view.set_motion_speed_index(3);
    view.set_can_play(true);
    view.set_transport_stoppable(true);
    view.set_queue_available(true);
    view.set_can_seek(true);
    view.set_section(2);
    view.set_settings_category(2);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1280., 700.));
    render(&view);
    view
}
fn show_details(view: &MainWindow) {
    view.set_metadata_details_capture_available(true);
    view.set_metadata_details_next(true);
    view.set_metadata_details_body(ModelRc::new(slint::VecModel::from(vec![
        slint::SharedString::from("Generated Unicode 雪 provenance\n".repeat(100))
    ])));
    view.invoke_show_information_popup();
    render(view);
}

#[test]
fn details_blocks_cached_background_actions_and_keeps_page_controls_working() {
    run(|| {
        let view = setup();
        let calls = Rc::new(RefCell::new(Vec::new()));
        let sink = calls.clone();
        view.on_play_pause(move || sink.borrow_mut().push("play".into()));
        let sink = calls.clone();
        view.on_eq_open(move || sink.borrow_mut().push("eq".into()));
        let sink = calls.clone();
        view.on_metadata_page(move |next| sink.borrow_mut().push(format!("page:{next}")));
        let controls = ["Show songs", "Show playlists", "Show settings", "Pause", "Equalizer and ReplayGain"]
            .map(|label| accessible(&view, label));
        let volume = accessible(&view, "Application volume percent");
        let before_volume = view.get_volume_level();
        show_details(&view);
        let modal_focus = focus(&view);
        for control in &controls {
            assert_eq!(control.accessible_string_property(Property::Enabled).as_deref(), Some("false"));
            control.accessible_action(&Action::Default);
            assert_eq!(view.get_section(), 2, "cached navigation must remain fenced");
        }
        volume.accessible_action(&Action::SetValue("80".into()));
        render(&view);
        assert!(calls.borrow().is_empty(), "cached background callbacks: {:?}", calls.borrow());
        assert_eq!(view.get_volume_level(), before_volume);
        assert_eq!(focus(&view), modal_focus);
        key(&view, slint::platform::Key::Tab);
        accessible(&view, "First page / Retry").accessible_action(&Action::Default);
        key(&view, slint::platform::Key::Tab);
        accessible(&view, "More values").accessible_action(&Action::Default);
        assert_eq!(&*calls.borrow(), &["page:false", "page:true"]);
        calls.borrow_mut().clear();
        key(&view, slint::platform::Key::Escape);
        assert!(!view.get_information_popup());
        controls[4].accessible_action(&Action::Default);
        assert_eq!(&*calls.borrow(), &["eq"]);
        view.hide().unwrap();
    });
}

#[test]
fn late_collection_focus_return_preserves_newer_details_and_license_focus() {
    run(|| {
        let view = setup();
        show_details(&view);
        let modal_focus = focus(&view);
        view.invoke_restore_interaction_control(0, -1, 0);
        view.invoke_collection_focus();
        render(&view);
        assert_eq!(focus(&view), modal_focus, "a completed capture must not steal Details focus");
        key(&view, slint::platform::Key::Escape);
        view.set_license_title("Synthetic license".into());
        view.set_license_text("Generated read-only license text".into());
        view.set_license_open(true);
        render(&view);
        let modal_focus = focus(&view);
        view.invoke_restore_interaction_control(0, -1, 0);
        view.invoke_collection_focus();
        render(&view);
        assert_eq!(focus(&view), modal_focus, "a completed capture must not steal license focus");
        view.set_license_open(false);
        view.hide().unwrap();
    });
}

fn wheel(view: &MainWindow, x: f32, y: f32, delta: f32) {
    let position = slint::LogicalPosition::new(x, y);
    view.window().dispatch_event(slint::platform::WindowEvent::PointerMoved {position});
    view.window().dispatch_event(slint::platform::WindowEvent::PointerScrolled {position, delta_x:0., delta_y:delta});
    render(view);
}
#[test]
fn details_consumes_chrome_backdrop_and_scroll_boundary_wheels() {
    run(|| {
        let view = setup();
        view.set_song_font_size(40.);
        render(&view);
        view.invoke_scroll_section(140.);
        render(&view);
        let background = view.get_settings_scroll_y();
        assert!(background < -50., "background must be inside its scroll range");
        show_details(&view);
        let close = accessible(&view, "Close details");
        let rect = close.geometry();
        let origin = close.map_to_window(rect.origin);
        for (x,y) in [(100., origin.y), (1180., origin.y), (origin.x + 2., origin.y - 3.)] {
            for delta in [-500.,500.] {
                wheel(&view,x,y,delta);
                assert_eq!(view.get_settings_scroll_y(), background, "wheel leaked at {x},{y}");
            }
        }
        let first = find_item(&view, "First page / Retry", false);
        let original_y = first.map_to_window(first.geometry().origin).y;
        // The Close action sits in a fixed footer. Send body scroll input above it.
        let body_y = origin.y - rect.size.height - 60.;
        for delta in [-100000.,-100000.,100000.,100000.] {
            wheel(&view,origin.x + 20.,body_y,delta);
            assert_eq!(view.get_settings_scroll_y(), background, "Details boundary leaked");
            if delta < 0. {
                assert!(first.map_to_window(first.geometry().origin).y < original_y - 100., "Details must retain independent scrolling");
            }
        }
        view.hide().unwrap();
    });
}

#[test]
fn tray_hide_retires_cold_keyboard_once_and_restore_preserves_modal_focus() {
    run(|| {
        let view = setup();
        view.set_section(0);
        view.set_rows(ModelRc::new(slint::VecModel::from(vec![
            slint::StandardListViewItem::from("Generated cold row")
        ])));
        view.set_table_scope("generated-scope".into());
        view.set_table_display("generated-display".into());
        view.set_shown_scene(view.get_target_scene());
        render(&view);
        // Non-Clone original admission: the UI retirement callback must move
        // it exactly once rather than minting authority when a cold row arrives.
        struct OriginalAdmission(u64);
        use table_actions::{KeyboardAction, KeyboardContext, KeyboardContinuation, KeyboardProgress, KeyboardTarget};
        let pending = Rc::new(RefCell::new(KeyboardContinuation::<OriginalAdmission>::default()));
        let retired = Rc::new(RefCell::new(Vec::new()));
        let owner = pending.clone();
        view.on_table_keyboard_request(move |index, action, scope, _| {
            assert_eq!((index, action, scope.as_str()), (0, 3, "generated-scope"));
            assert!(owner.borrow().target().is_none());
            assert!(owner.borrow_mut().begin(KeyboardTarget {
                context: KeyboardContext {scope:scope.to_string(), navigation:"same-visit".into()},
                index, action:KeyboardAction::Activate,
            }, OriginalAdmission(17)).is_ok());
            true
        });
        let owner = pending.clone();
        let completed = retired.clone();
        view.on_table_keyboard_suspended(move || {
            if let Some(original) = owner.borrow_mut().retire() { completed.borrow_mut().push(original.0); }
        });
        let visits = Rc::new(std::cell::Cell::new(0));
        let changed = visits.clone();
        view.on_table_keyboard_cancelled(move || changed.set(changed.get()+1));
        view.invoke_request_table_keyboard(0, 3);
        assert!(pending.borrow().target().is_some(), "cold action waits with its original admission");
        let visit = visits.get();
        let ends = Rc::new(RefCell::new(Vec::new()));
        let sink = ends.clone();
        let weak = view.as_weak();
        view.on_end_seek(move || sink.borrow_mut().push(weak.upgrade().unwrap().get_seek_editing()));
        view.set_seek_editing(true);
        view.set_divider_dragging(true);
        super::window_input::retire(&view);
        assert!(pending.borrow().target().is_none(), "hide must retire before any late page reply");
        assert_eq!(visits.get(), visit, "hide does not leave the modal's captured visit");
        assert_eq!(&*retired.borrow(), &[17]);
        assert!(!view.get_divider_dragging());
        assert!(!view.get_seek_editing());
        assert_eq!(&*ends.borrow(), &[false]);
        view.hide().unwrap();
        view.set_table_display("late-cold-page".into());
        view.show().unwrap();
        render(&view);
        assert!(matches!(pending.borrow_mut().advance(
            &KeyboardContext {scope:"generated-scope".into(),navigation:"same-visit".into()},
            Some((0,kouphonic::query::TrackId::new(1).unwrap())),
        ), KeyboardProgress::Pending), "late page arrival cannot revive retired authority");
        assert_eq!(&*retired.borrow(), &[17], "restore cannot revive or retire the original twice");
        show_details(&view);
        let modal_focus = focus(&view);
        view.global::<FocusPolicy>().set_keyboard_focus_visible(false);
        super::window_input::retire(&view);
        view.hide().unwrap();
        view.invoke_restore_keyboard_focus();
        view.show().unwrap();
        render(&view);
        assert!(view.global::<FocusPolicy>().get_keyboard_focus_visible());
        assert!(view.get_information_popup());
        assert_eq!(focus(&view), modal_focus, "tray restore keeps the current modal control");
        key(&view, slint::platform::Key::Escape);
        assert!(!view.get_information_popup());
        view.hide().unwrap();
    });
}
