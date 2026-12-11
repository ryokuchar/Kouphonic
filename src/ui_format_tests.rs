//! GPL-3.0-only. Fixed-choice requests and authoritative projection are distinct.
//! Actual Windows ValuePattern/SelectionItem dispatch is checked by the native receipt.
use super::tests::isolated_component;
use super::*;

slint::slint! {
    import { FormatSelector } from "format_selector.slint";
    export component FormatTestWindow inherits Window {
        in property <bool> enabled;
        in property <int> current-index;
        out property <string> committed-value: selector.committed-value;
        callback requested(int);
        public function request-index(index: int) { selector.request-index(index); }
        public function focus-selector() { selector.focus-control(); }
        selector := FormatSelector { enabled: root.enabled; current-index: root.current-index;
            requested(index) => { root.requested(index); }
        }
    }
}

#[test]
fn format_a11y_item_requests_commit_one_valid_choice_without_projection_echo() {
    let _backend = isolated_component();
    let view = FormatTestWindow::new().unwrap();
    view.set_enabled(true);
    let requests = Rc::new(RefCell::new(Vec::new()));
    let observed = requests.clone();
    view.on_requested(move |index| observed.borrow_mut().push(index));
    for (index, name) in ["Float32", "PCM16", "PCM24 (packed)", "PCM24 in32", "PCM32"]
        .iter()
        .enumerate()
    {
        requests.borrow_mut().clear();
        view.invoke_request_index(index as i32);
        assert_eq!(*requests.borrow(), vec![index as i32]);
        assert_eq!(
            exclusive_format_choice(index as i32),
            Some(EXCLUSIVE_CHOICES[index])
        );
        // This is the owner's acknowledgment projection, not another user action.
        view.set_current_index(index as i32);
        slint::platform::update_timers_and_animations();
        assert_eq!(view.get_committed_value(), *name);
        assert_eq!(*requests.borrow(), vec![index as i32]);
        requests.borrow_mut().clear();
        view.invoke_request_index(index as i32);
        assert_eq!(*requests.borrow(), vec![index as i32]);
    }
    requests.borrow_mut().clear();
    view.invoke_request_index(-1);
    view.invoke_request_index(5);
    assert!(requests.borrow().is_empty());
    assert_eq!(view.get_committed_value(), "PCM32");
    view.set_enabled(false);
    view.invoke_request_index(1);
    assert!(requests.borrow().is_empty());
}

#[test]
fn format_a11y_real_keyboard_arrows_use_the_same_request_path_and_preserve_snapshot_value() {
    let _backend = isolated_component();
    let view = FormatTestWindow::new().unwrap();
    view.set_enabled(true);
    let requests = Rc::new(RefCell::new(Vec::new()));
    let observed = requests.clone();
    view.on_requested(move |index| observed.borrow_mut().push(index));
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    view.invoke_focus_selector();
    key(&view, slint::platform::Key::DownArrow);
    key(&view, slint::platform::Key::DownArrow);
    assert_eq!(*requests.borrow(), vec![1, 2]);
    // Pending input cannot fabricate the application's committed format.
    assert_eq!(view.get_committed_value(), "Float32");
    view.set_current_index(2);
    slint::platform::update_timers_and_animations();
    assert_eq!(view.get_committed_value(), "PCM24 (packed)");
    key(&view, slint::platform::Key::UpArrow);
    assert_eq!(*requests.borrow(), vec![1, 2, 1]);
    view.hide().unwrap();
}

fn key(view: &FormatTestWindow, key: slint::platform::Key) {
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: key.into() });
}

slint::slint! {
    import { OutputModeSelector } from "output_mode_selector.slint";
    export component ModeTestWindow inherits Window {
        width: 280px; height: 48px;
        in property <bool> controls-enabled: true;
        in property <bool> exclusive;
        out property <bool> shared-checked: selector.shared-checked;
        out property <bool> exclusive-checked: selector.exclusive-checked;
        out property <bool> shared-accessible-checked: selector.shared-accessible-checked;
        out property <bool> exclusive-accessible-checked: selector.exclusive-accessible-checked;
        out property <bool> shared-accessible-checkable: selector.shared-accessible-checkable;
        out property <bool> exclusive-accessible-checkable: selector.exclusive-accessible-checkable;
        out property <float> shared-x: selector.shared-center-x;
        out property <float> exclusive-x: selector.exclusive-center-x;
        out property <float> button-y: selector.button-center-y;
        callback requested(bool);
        public function focus-shared() { selector.focus-shared(); }
        public function focus-exclusive() { selector.focus-exclusive(); }
        public function invoke-shared-default() { selector.invoke-shared-default(); }
        public function invoke-exclusive-default() { selector.invoke-exclusive-default(); }
        selector := OutputModeSelector {
            width: parent.width; height: parent.height;
            enabled: root.controls-enabled; exclusive: root.exclusive;
            requested(exclusive) => { root.requested(exclusive); }
        }
    }
}
fn mode_checked(view: &ModeTestWindow, exclusive: bool) {
    assert_eq!(view.get_shared_checked(), !exclusive);
    assert_eq!(view.get_exclusive_checked(), exclusive);
    assert_eq!(view.get_shared_accessible_checked(), !exclusive);
    assert_eq!(view.get_exclusive_accessible_checked(), exclusive);
    assert!(view.get_shared_accessible_checkable());
    assert!(view.get_exclusive_accessible_checkable());
}
fn mode_click(view: &ModeTestWindow, exclusive: bool) {
    let _ = view.window().take_snapshot().unwrap();
    let position = slint::LogicalPosition::new(
        if exclusive {
            view.get_exclusive_x()
        } else {
            view.get_shared_x()
        },
        view.get_button_y(),
    );
    for event in [
        slint::platform::WindowEvent::PointerPressed {
            position,
            button: slint::platform::PointerEventButton::Left,
        },
        slint::platform::WindowEvent::PointerReleased {
            position,
            button: slint::platform::PointerEventButton::Left,
        },
    ] {
        view.window().dispatch_event(event);
    }
}
fn mode_key(view: &ModeTestWindow, key: slint::platform::Key) {
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: key.into() });
}
#[test]
fn mode_owner_checked_real_pointer_noop_pending_rejection_and_projection_stay_exclusive() {
    let _backend = isolated_component();
    let view = ModeTestWindow::new().unwrap();
    let requests = Rc::new(RefCell::new(Vec::new()));
    let observed = requests.clone();
    // Withholding projection models both a pending and a rejected request.
    view.on_requested(move |exclusive| observed.borrow_mut().push(exclusive));
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(280.0, 48.0));
    mode_checked(&view, false);
    mode_click(&view, false);
    mode_checked(&view, false); // Same-mode request must not uncheck Shared.
    mode_click(&view, true);
    mode_click(&view, true);
    mode_checked(&view, false); // No optimistic toggle while the owner is unchanged.
    assert_eq!(&*requests.borrow(), &[false, true, true]);
    view.set_exclusive(true);
    mode_checked(&view, true);
    mode_click(&view, false);
    mode_checked(&view, true);
    view.set_exclusive(false);
    mode_checked(&view, false); // Both child bindings must still be intact.
    assert_eq!(&*requests.borrow(), &[false, true, true, false]);
    view.set_controls_enabled(false);
    mode_click(&view, true);
    mode_checked(&view, false);
    assert_eq!(requests.borrow().len(), 4);
    view.hide().unwrap();
}
#[test]
fn mode_owner_checked_real_space_return_preserve_absolute_requests_and_accessible_state() {
    let _backend = isolated_component();
    let view = ModeTestWindow::new().unwrap();
    let requests = Rc::new(RefCell::new(Vec::new()));
    let observed = requests.clone();
    view.on_requested(move |exclusive| observed.borrow_mut().push(exclusive));
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(280.0, 48.0));
    view.invoke_focus_shared();
    mode_key(&view, slint::platform::Key::Space);
    mode_checked(&view, false);
    view.invoke_focus_exclusive();
    mode_key(&view, slint::platform::Key::Return);
    mode_checked(&view, false);
    view.set_exclusive(true);
    mode_checked(&view, true);
    view.invoke_focus_shared();
    mode_key(&view, slint::platform::Key::Return);
    mode_checked(&view, true);
    view.set_exclusive(false);
    mode_checked(&view, false);
    assert_eq!(&*requests.borrow(), &[false, true, false]);
    // Dispatch the real standard Button accessibility callback in Slint.
    // This is distinct from Windows UIA provider/Narrator verification.
    view.invoke_invoke_exclusive_default();
    mode_checked(&view, false);
    view.set_exclusive(true);
    view.invoke_invoke_shared_default();
    mode_checked(&view, true);
    assert_eq!(&*requests.borrow(), &[false, true, false, true, false]);
    view.set_controls_enabled(false);
    mode_key(&view, slint::platform::Key::Space);
    view.invoke_invoke_exclusive_default();
    view.invoke_invoke_shared_default();
    assert_eq!(requests.borrow().len(), 5);
    view.hide().unwrap();
}
