//! Real Application + generated EQ component ownership, without a native window.
use super::*;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

struct CloseOnFailure(std::rc::Weak<Application>);
impl Drop for CloseOnFailure {
    fn drop(&mut self) {
        if let Some(app) = self.0.upgrade() {
            app.request_close();
            let started = Instant::now();
            while !app.is_finished() && started.elapsed() < Duration::from_secs(15) {
                thread::yield_now();
            }
        }
    }
}
fn snapshot(app: &Application) -> ApplicationSnapshot {
    let mut result = None;
    wait(|| {
        result = app.snapshot();
        result.is_some()
    });
    result.unwrap()
}

fn close_after_edits(close_popup: bool) {
    let sandbox = Sandbox::new("eq-ui-shutdown");
    let application = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let _close_on_failure = CloseOnFailure(Rc::downgrade(&application));
    wait(|| {
        application
            .snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready)
    });
    let window = RefCell::new(None);
    crate::ui::with_eq_projection_integration(application.clone(), false, |view, present, finish, _| {
        view.show().unwrap(); // Actual visible-component retention; no desktop HWND.
        *window.borrow_mut() = Some(view.as_weak());
        present(&snapshot(&application));
        view.invoke_eq_open();
        let token = view.invoke_eq_begin("".into(), 0);
        assert!(!token.is_empty());
        view.invoke_eq_edit(token.clone(), "1.25".into());
        view.invoke_eq_finish(token, false);
        wait(|| {
            let snapshot = snapshot(&application);
            present(&snapshot);
            snapshot
                .eq
                .saved
                .active_profile()
                .unwrap()
                .preamp_applied_db
                .get()
                == 1.25
                && !view.get_eq_pending()
        });
        finish();
        let wheel = view.invoke_eq_begin("".into(), 1);
        assert!(!wheel.is_empty());
        view.invoke_eq_wheel(wheel, 1);
        if close_popup {
            view.invoke_eq_close();
        }
        let poll = slint::Timer::default();
        let owner = application.clone();
        let weak = view.as_weak();
        poll.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                let _ = owner.snapshot();
                let _ = weak.upgrade();
            },
        );
        application.request_close();
        wait(|| application.is_finished());
        assert!(snapshot(&application).shutdown_error.is_none());
        crate::ui_lifetime::retire(view.clone_strong(), poll).unwrap();
    });
    eprintln!(
        "UI owner count after shared visible-window/poll retirement: {}",
        Rc::strong_count(&application)
    );
    assert!(
        window.borrow().as_ref().unwrap().upgrade().is_none(),
        "component/callbacks must actually retire"
    );
    let application = Rc::try_unwrap(application).unwrap_or_else(|app| {
        panic!(
            "Application UI owners remained after close: {}",
            Rc::strong_count(&app)
        )
    });
    application.join().unwrap();
}

#[test]
fn eq_popup_close_after_edits_releases_callbacks_timers_and_application_owner() {
    close_after_edits(true);
}

#[test]
fn eq_application_close_with_popup_open_releases_callbacks_timers_and_application_owner() {
    close_after_edits(false);
}
