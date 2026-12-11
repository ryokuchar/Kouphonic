// GPL-3.0-only. One opaque Down receipt, retaining the exact original Queue pair.
use super::*;
use kouphonic::collections::CollectionMember;
use slint::private_unstable_api::re_exports::PropertyTracker;
use std::pin::Pin;
pub(super) struct Input {
    serial: u64,
    active: Option<Press>,
    // Latch operational-context invalidation even when a modal opens and
    // closes before another frame. Equal current values cannot revive Down.
    watch: Pin<Box<PropertyTracker>>,
}
impl Default for Input {
    fn default() -> Self {
        Self { serial: 0, active: None, watch: Box::pin(PropertyTracker::default()) }
    }
}
struct Press {
    key: String,
    token: String,
    stamp: CollectionStamp,
    member: CollectionMember,
}
impl Coordinator {
    fn queue_member_actionable(&self, view:&MainWindow)->bool {
        !self.closing.get() && view.get_queue_member_interactive()
    }
    pub(super) fn queue_member_callbacks(owner: &Rc<Self>, view: &MainWindow) {
        let weak = Rc::downgrade(owner);
        view.on_queue_member_begin(move |token| {
            let Some(o) = weak.upgrade() else {
                return "".into();
            };
            let Some(view)=o.view.upgrade() else {return "".into();};
            if !o.queue_member_actionable(&view) {
                return "".into();
            }
            let Some((stamp, member)) = o.queue_display.capture_member(&token) else {
                return "".into();
            };
            let mut input = o.queue_member_input.borrow_mut();
            input.active = None;
            if !input.watch.as_ref().evaluate_as_dependency_root(|| o.queue_member_actionable(&view)) {
                return "".into();
            }
            let Some(serial) = input.serial.checked_add(1) else {
                o.error("Queue pointer identity exhausted.");
                return "".into();
            };
            input.serial = serial;
            let key = format!("queue-press:{serial}");
            input.active = Some(Press {
                key: key.clone(),
                token: token.to_string(),
                stamp,
                member,
            });
            key.into()
        });
        let weak = Rc::downgrade(owner);
        view.on_queue_member_cancel(move |key| {
            if let Some(o) = weak.upgrade() {
                let mut input = o.queue_member_input.borrow_mut();
                if input.active.as_ref().is_some_and(|p| p.key == key.as_str()) {
                    input.active = None;
                }
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_queue_member_consume(move |key, token| {
            let Some(o) = weak.upgrade() else {
                return false;
            };
            let Some(view) = o.view.upgrade() else {
                return false;
            };
            let (press, uninterrupted) = {
                let mut input = o.queue_member_input.borrow_mut();
                (input.active.take(), !input.watch.as_ref().is_dirty())
            };
            let Some(press) = press.filter(|p| p.key == key.as_str() && p.token == token.as_str())
            else {
                return false;
            };
            if !uninterrupted || !o.queue_member_actionable(&view)
                || o.queue_display.capture_member(&token) != Some((press.stamp, press.member))
            {
                return false;
            }
            o.queue
                .play_member(&view, &o.app, press.stamp, press.member)
        });
        let weak = Rc::downgrade(owner);
        view.on_queue_member_activated(move |token| {
            let Some(o) = weak.upgrade() else { return };
            let Some(view) = o.view.upgrade() else { return };
            if !o.queue_member_actionable(&view) {
                return;
            }
            let Some((stamp, member)) = o.queue_display.capture_member(&token) else {
                o.error("The Queue row changed. Use its current control.");
                return;
            };
            o.queue.play_member(&view, &o.app, stamp, member);
        });
    }
}
