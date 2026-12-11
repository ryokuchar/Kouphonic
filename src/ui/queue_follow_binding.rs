// GPL-3.0-only. One finite inactivity deadline, original QueueDisplay page owner.
use super::super::queue_display::{
    FollowTarget,
    queue_follow::{QueueFollow, RevealTicket},
};
use super::*;
use std::{
    rc::Weak,
    time::{Duration, Instant},
};
pub(super) struct Follow {
    clock: Instant,
    state: RefCell<QueueFollow<FollowTarget>>,
    ticket: Cell<Option<RevealTicket<FollowTarget>>>,
    geometry: Cell<Option<(u32, u32, u32, u32, usize, bool)>>,
    epoch: Cell<u64>,
    timer: slint::Timer,
    deadline: Cell<Option<u64>>,
    owner: RefCell<Weak<Coordinator>>,
    reveal: RefCell<Option<Reveal>>,
    target: Cell<Option<FollowTarget>>,
    exposed: Cell<bool>,
    #[cfg(test)]
    reveals:Cell<u64>,
}
struct Reveal {
    key: String,
    ticket: RevealTicket<FollowTarget>,
}
impl Default for Follow {
    fn default() -> Self {
        Self {
            clock: Instant::now(),
            state: RefCell::new(QueueFollow::default()),
            ticket: Cell::new(None),
            geometry: Cell::new(None),
            epoch: Cell::new(0),
            timer: slint::Timer::default(),
            deadline: Cell::new(None),
            owner: RefCell::new(Weak::new()),
            reveal: RefCell::new(None),
            target: Cell::new(None),
            exposed: Cell::new(true),
            #[cfg(test)]
            reveals:Cell::new(0),
        }
    }
}
impl Follow {
    fn now(&self) -> u64 {
        self.clock.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
    }
}
impl Coordinator {
    /// Shell supplies the effective content/cover policy at the original root.
    /// This affects follow only and grants no member/seek/action authority.
    pub(super) fn queue_follow_visibility(&self, exposed: bool) {
        if self.queue_follow.exposed.replace(exposed) != exposed {
            self.service_queue_follow();
            self.schedule();
            self.dispatch();
        }
    }
    /// Post-layout offset reporting is separate from manual input. Programmatic
    /// reveal frames update page demand without extending the inactivity clock.
    pub(super) fn queue_viewport_changed(&self) {
        let Some(view) = self.view.upgrade() else { return };
        if self.closing.get() || !self.queue_follow.exposed.get()
            || !view.get_queue_content_visible() {
            return;
        }
        let changed = self.queue_display.viewport(crate::ui::viewport_offsets(
            view.get_queue_scroll_y(), view.get_queue_row_height(),
        ));
        self.service_queue_follow();
        if changed || self.queue_follow.ticket.get().is_some() {
            self.schedule();
            self.dispatch();
        }
    }
    #[cfg(test)]
    pub(super) fn queue_follow_key_for_test(&self) -> String {
        self.queue_follow.reveal.borrow().as_ref().map(|r| r.key.clone()).unwrap_or_default()
    }
    #[cfg(test)]
    pub(super) fn queue_follow_probe(&self)->(Option<u64>,u64,bool){
        (self.queue_follow.deadline.get(),self.queue_follow.reveals.get(),self.queue_follow.timer.running())
    }
    pub(super) fn queue_follow_callbacks(owner: &Rc<Self>, view: &MainWindow) {
        *owner.queue_follow.owner.borrow_mut() = Rc::downgrade(owner);
        let weak = Rc::downgrade(owner);
        view.on_queue_manual_activity(move || {
            if let Some(o) = weak.upgrade() {
                o.queue_manual_activity();
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_queue_follow_finished(move |key| {
            if let Some(o) = weak.upgrade() {
                let reveal = {
                    let mut active = o.queue_follow.reveal.borrow_mut();
                    if active.as_ref().is_some_and(|r| r.key == key.as_str()) {
                        active.take()
                    } else { None }
                };
                if let Some(reveal) = reveal.filter(|r| o.queue_follow.exposed.get()
                    && o.queue_display.current_target() == Some(r.ticket.target)) {
                    if let Some(view) = o.view.upgrade() {
                        o.queue_display.viewport(crate::ui::viewport_offsets(
                            view.get_queue_scroll_y(),
                            view.get_queue_row_height(),
                        ));
                    }
                    o.queue_display.finish_follow(reveal.ticket.target);
                }
            }
        });
    }
    fn queue_manual_activity(&self) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let now = self.queue_follow.now();
        if self
            .queue_follow
            .state
            .borrow_mut()
            .manual_activity(now, view.get_lyric_follow_seconds().clamp(1, 30) as u8)
        {
            self.queue_follow.ticket.set(None);
            self.queue_follow.reveal.borrow_mut().take();
            self.queue_display.cancel_follow();
            self.arm_queue_follow();
        }
    }
    fn arm_queue_follow(&self) {
        let next = self.queue_follow.state.borrow().next_deadline();
        if self.queue_follow.deadline.get() == next {
            return;
        }
        self.queue_follow.timer.stop();
        self.queue_follow.deadline.set(next);
        if let Some(deadline) = next {
            let now = self.queue_follow.now();
            let owner = self.queue_follow.owner.borrow().clone();
            self.queue_follow.timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(deadline.saturating_sub(now).max(1)),
                move || {
                    if let Some(owner) = owner.upgrade() {
                        owner.queue_follow.deadline.set(None);
                        owner.service_queue_follow();
                        owner.schedule();
                        owner.dispatch();
                    }
                },
            );
        }
    }
    pub(super) fn service_queue_follow(&self) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let now = self.queue_follow.now();
        let width = view.get_queue_viewport_width();
        let height = view.get_queue_viewport_height();
        let unit = view.get_queue_row_height();
        let content = view.get_queue_content_height();
        let visible = !self.closing.get()
            && self.queue_display.projection_visible()
            && self.queue_follow.exposed.get()
            && view.get_queue_content_visible()
            && width > 0.
            && height > 0.
            && unit > 0.;
        let geometry = (
            width.to_bits(),
            height.to_bits(),
            unit.to_bits(),
            content.to_bits(),
            self.queue_display.row_count(),
            visible,
        );
        let target = self.queue_display.current_target();
        let target_changed = self.queue_follow.target.replace(target) != target;
        if self.queue_follow.geometry.replace(Some(geometry)) != Some(geometry) || target_changed {
            let Some(epoch) = self.queue_follow.epoch.get().checked_add(1) else {
                self.retire_queue_follow();
                return;
            };
            self.queue_follow.epoch.set(epoch);
            self.queue_follow.ticket.set(None);
            self.queue_follow.reveal.borrow_mut().take();
            view.invoke_cancel_queue_follow();
        }
        self.queue_follow.state.borrow_mut().observe(
            target,
            visible,
            self.queue_follow.epoch.get(),
            now,
        );
        if !visible {
            self.queue_follow.ticket.set(None);
            self.queue_follow.reveal.borrow_mut().take();
            self.queue_display.cancel_follow();
            view.invoke_cancel_queue_follow();
            self.arm_queue_follow();
            return;
        }
        let demand = self.queue_follow.state.borrow_mut().take_demand(now);
        if let Some(ticket) = demand
            && self.queue_display.demand_follow(ticket.target)
        {
            self.queue_follow.ticket.set(Some(ticket));
        }
        if let Some(ticket) = self.queue_follow.ticket.get()
            && self.queue_display.follow_ready(ticket.target)
        {
            let geometry = self.queue_follow.state.borrow_mut().page_ready(ticket);
            if let Some(ticket) = geometry {
                // This actual QueuePanel uses one measured shared row height.
                // Validate rank/count and finite coordinate range before the
                // multiplication; never derive geometry from a token/index.
                if ticket.target.rank < self.queue_display.row_count() as u64
                    && ticket.target.rank <= i32::MAX as u64
                    && [unit, height, content].iter().all(|v| v.is_finite())
                {
                    let top = ticket.target.rank as f64 * f64::from(unit);
                    let offset = self.queue_follow.state.borrow_mut().finish_geometry(
                        ticket,
                        top,
                        f64::from(unit),
                        f64::from(height),
                        f64::from(content),
                    );
                    if let Some(offset) = offset
                        && offset.is_finite()
                        && offset >= f64::from(f32::MIN)
                        && offset <= f64::from(f32::MAX)
                    {
                        let key = format!("queue-reveal:{}:{}", ticket.serial, ticket.viewport_epoch);
                        *self.queue_follow.reveal.borrow_mut() = Some(Reveal {
                            key: key.clone(),
                            ticket,
                        });
                        self.queue_follow.ticket.set(None);
                        #[cfg(test)]
                        self.queue_follow
                            .reveals
                            .set(self.queue_follow.reveals.get() + 1);
                        view.invoke_reveal_queue_follow(key.into(), offset as f32);
                    }
                }
            }
        }
        self.arm_queue_follow();
    }
    pub(super) fn retire_queue_follow(&self) {
        self.queue_follow.timer.stop();
        self.queue_follow.deadline.set(None);
        self.queue_follow.ticket.set(None);
        self.queue_follow.reveal.borrow_mut().take();
        self.queue_follow.target.set(None);
        self.queue_follow.state.borrow_mut().retire();
        self.queue_display.cancel_follow();
        if let Some(view) = self.view.upgrade() {
            view.invoke_cancel_queue_follow();
        }
    }
}
