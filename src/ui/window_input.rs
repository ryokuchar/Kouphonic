//! UI-thread input retirement before hiding; retains the original window/owners.
use super::MainWindow;
use slint::ComponentHandle;

pub(super) fn retire(view: &MainWindow) {
    view.invoke_retire_window_input();
    // Backend teardown, not a release/commit: clear Slint's retained pointer
    // capture and deliver Cancel to the original TouchArea before native hide.
    view.window().dispatch_event(slint::platform::WindowEvent::PointerExited);
}
