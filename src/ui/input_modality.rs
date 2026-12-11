//! GPL-3.0-only. Per-original-window visual focus provenance; never consumes input.
use super::{FocusPolicy, MainWindow};
use slint::ComponentHandle;
use slint::winit_030::{
    EventResult, WinitWindowAccessor,
    winit::event::{ElementState, WindowEvent},
};
use std::{
    cell::Cell,
    rc::{Rc, Weak},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Input {
    Pointer,
    KeyPress,
    Other,
}

pub(super) fn reduce(visible: bool, input: Input) -> bool {
    match input {
        Input::Pointer => false,
        Input::KeyPress => true,
        Input::Other => visible,
    }
}
fn key_input(state: ElementState, synthetic: bool) -> Input {
    if state == ElementState::Pressed && !synthetic {
        Input::KeyPress
    } else {
        Input::Other
    }
}

fn classify(event: &WindowEvent) -> Input {
    match event {
        // Winit synthesizes key state on activation; that is not user provenance.
        WindowEvent::KeyboardInput {
            event,
            is_synthetic,
            ..
        } => key_input(event.state, *is_synthetic),
        // Enter/leave can follow window changes without actual pointer motion.
        WindowEvent::CursorMoved { .. }
        | WindowEvent::MouseInput { .. }
        | WindowEvent::MouseWheel { .. }
        | WindowEvent::Touch(_)
        | WindowEvent::PinchGesture { .. }
        | WindowEvent::PanGesture { .. }
        | WindowEvent::DoubleTapGesture { .. }
        | WindowEvent::RotationGesture { .. } => Input::Pointer,
        _ => Input::Other,
    }
}

#[derive(Clone)]
pub(super) struct Observer {
    view: slint::Weak<MainWindow>,
    active: Weak<Cell<bool>>,
}
impl Observer {
    // This is the one reducer/write path also exercised by software tests.
    // Focus/AX/activation are Other; no per-control event invents provenance.
    pub(super) fn observe(&self, input: Input) -> EventResult {
        if self.active.upgrade().is_some_and(|active| active.get())
            && let Some(view) = self.view.upgrade()
        {
            let policy = view.global::<FocusPolicy>();
            let visible = policy.get_keyboard_focus_visible();
            let next = reduce(visible, input);
            if next != visible {
                policy.set_keyboard_focus_visible(next);
            }
        }
        EventResult::Propagate
    }
    fn native_event(&self, event: &WindowEvent) -> EventResult {
        #[cfg(target_os = "windows")]
        if self.active.upgrade().is_some_and(|active| active.get())
            && let Some(view) = self.view.upgrade()
        {
            super::window_redraw::native_event(view.window(), event);
            if matches!(event, WindowEvent::ThemeChanged(_)) {
                use kouphonic::settings::ColorTheme;
                let theme = ColorTheme::from_index(view.get_color_theme_index());
                if theme != ColorTheme::System {
                    kouphonic::window::apply_title_bar_theme(view.window(), theme);
                }
            }
        }
        self.observe(classify(event))
    }
}

pub(super) struct Attachment {
    active: Rc<Cell<bool>>,
}
impl Attachment {
    pub(super) fn retire(&self) {
        self.active.set(false);
    }
}
impl Drop for Attachment {
    fn drop(&mut self) {
        self.retire();
    }
}

pub(super) fn attach(view: &MainWindow) -> Attachment {
    let attachment = Attachment {
        active: Rc::new(Cell::new(true)),
    };
    let observer = observer(view, &attachment);
    // Existing Winit adapter owns this callback; only weak root/active handles
    // enter it. Every event continues through Slint's normal delivery unchanged.
    view.window()
        .on_winit_window_event(move |_, event| observer.native_event(event));
    attachment
}
fn observer(view: &MainWindow, owner: &Attachment) -> Observer {
    Observer {
        view: view.as_weak(),
        active: Rc::downgrade(&owner.active),
    }
}

#[cfg(test)]
#[path = "../../dev/tests/input_modality_root.rs"]
mod tests;
