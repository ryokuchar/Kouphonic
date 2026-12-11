//! Compile the actual Presence source under the explicit lifecycle target.
//! This avoids unrelated, concurrently edited private decoder/import test inputs.
//! Notification stubs record publication only; they do not qualify center policy.
use super::{MainWindow, window_input};
mod notifications {
    pub enum Owner { WindowLifecycle }
}
mod notification_root {
    use super::{MainWindow, notifications::Owner};
    pub fn report(view: &MainWindow, _: Owner, _: impl AsRef<str>) {
        view.set_notification_rows(slint::ModelRc::new(slint::VecModel::from(vec![Default::default()])));
    }
    #[allow(dead_code, reason = "The imported Windows lifecycle retains this shutdown error path")]
    pub fn shutdown(view: &MainWindow, text: &str, _: bool) {
        report(view, Owner::WindowLifecycle, text);
    }
}
#[path = "../../src/ui/close_reveal.rs"]
mod close_reveal;
#[allow(dead_code, reason = "The projection fixture does not create the tray or the Windows session owner")]
#[path = "../../src/ui/window_presence.rs"]
mod window_presence;
