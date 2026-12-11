//! GPL-3.0-only. Refresh the platform motion policy during finite popup transitions.
use super::{MainWindow, PopupPolicy};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

fn allowed(view: &MainWindow) -> bool {
    !view.get_closing()
        && view.get_motion_speed_index() != 3
        && view.window().is_visible()
        && kouphonic::window::animations_enabled()
        && !kouphonic::window::is_minimized(view.window())
}
fn publish(view: &MainWindow) -> bool {
    let permitted = allowed(view);
    let policy = view.global::<PopupPolicy>();
    policy.set_allowed(permitted);
    policy.set_speed(view.get_motion_speed_index());
    permitted && policy.get_active_count() > 0
}

struct MotionOwner {
    timer: RefCell<slint::Timer>,
    retired: Cell<bool>,
}
impl MotionOwner {
    fn release_timer(&self) {
        // stop() leaves the registered callback and its captures allocated.
        // The pinned timer supports removal from inside its own callback.
        self.timer.replace(slint::Timer::default());
    }
}
pub struct PopupMotion {
    owner: Rc<MotionOwner>,
    view: slint::Weak<MainWindow>,
}
impl PopupMotion {
    pub fn attach(view: &MainWindow) -> Self {
        let owner = Rc::new(MotionOwner {
            timer: RefCell::new(slint::Timer::default()),
            retired: Cell::new(false),
        });
        let policy = view.global::<PopupPolicy>();
        let weak = view.as_weak();
        policy.on_requested(move || {
            if let Some(view) = weak.upgrade() {
                view.invoke_eq_motion_requested();
            }
        });
        let weak = view.as_weak();
        policy.on_activity_changed(move || {
            if let Some(view) = weak.upgrade() {
                view.invoke_eq_motion_requested();
            }
        });
        let weak = view.as_weak();
        let request_owner = Rc::downgrade(&owner);
        view.on_eq_motion_requested(move || {
            let Some(owner) = request_owner.upgrade().filter(|owner| !owner.retired.get()) else {
                return;
            };
            let Some(view) = weak.upgrade() else {
                owner.release_timer();
                return;
            };
            if !publish(&view) {
                owner.release_timer();
                return;
            }
            if owner.retired.get() || owner.timer.borrow().running() {
                return;
            }
            let weak = view.as_weak();
            let tick_owner = Rc::downgrade(&owner);
            owner.timer.borrow().start(
                slint::TimerMode::Repeated,
                Duration::from_millis(16),
                move || {
                    let Some(owner) = tick_owner.upgrade().filter(|owner| !owner.retired.get())
                    else {
                        return;
                    };
                    let Some(view) = weak.upgrade() else {
                        owner.release_timer();
                        return;
                    };
                    let active = publish(&view);
                    view.set_eq_motion_ticks(view.get_eq_motion_ticks().saturating_add(1));
                    if !active {
                        owner.release_timer();
                    }
                },
            );
        });
        Self {
            owner,
            view: view.as_weak(),
        }
    }
}
impl Drop for PopupMotion {
    fn drop(&mut self) {
        self.owner.retired.set(true);
        self.owner.release_timer();
        if let Some(view) = self.view.upgrade() {
            view.global::<PopupPolicy>().set_allowed(false);
        }
    }
}

#[cfg(test)]
#[path = "../../dev/tests/popup_motion_owners.rs"]
mod owner_tests;

