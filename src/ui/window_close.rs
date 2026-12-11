//! One title-bar close router; explicit Exit never enters this preference path.
use super::MainWindow;
use slint::ComponentHandle;
pub(super) fn register(
    view: &MainWindow,
    acknowledge: impl Fn(&MainWindow) -> bool + 'static,
    hide: impl Fn(&MainWindow) + 'static,
    exit: impl Fn(&MainWindow) + 'static,
) {
    let weak = view.as_weak();
    view.window().on_close_requested(move || {
        if let Some(view) = weak.upgrade() {
            if acknowledge(&view) {
                let _ = slint::quit_event_loop();
            } else if !view.get_closing() && view.get_close_to_tray() {
                hide(&view);
            } else {
                exit(&view);
            }
        }
        slint::CloseRequestResponse::KeepWindowShown
    });
}
