//! GPL-3.0-only. Pure finite follow ownership; host supplies one monotonic clock
//! and the exact consumed target. No worker, UI timer or playback intent here.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RevealTicket<T> {
    pub target: T,
    pub serial: u64,
    pub viewport_epoch: u64,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Demand,
    Page,
    Geometry,
}
struct Pending<T> {
    ticket: RevealTicket<T>,
    stage: Stage,
}

pub struct QueueFollow<T> {
    target: Option<T>,
    visible: bool,
    closed: bool,
    viewport_epoch: u64,
    serial: u64,
    last_now: u64,
    deadline: Option<u64>,
    pending: Option<Pending<T>>,
}
impl<T> Default for QueueFollow<T> {
    fn default() -> Self {
        Self {
            target: None,
            visible: false,
            closed: false,
            viewport_epoch: 0,
            serial: 0,
            last_now: 0,
            deadline: None,
            pending: None,
        }
    }
}
impl<T: Copy + Eq> QueueFollow<T> {
    fn time(&mut self, now: u64) -> bool {
        if self.closed || now < self.last_now {
            return false;
        }
        self.last_now = now;
        true
    }
    fn request(&mut self) {
        self.pending = None;
        if !self.visible || self.deadline.is_some() {
            return;
        }
        let Some(target) = self.target else {
            return;
        };
        let Some(serial) = self.serial.checked_add(1) else {
            self.retire();
            return;
        };
        self.serial = serial;
        self.pending = Some(Pending {
            ticket: RevealTicket {
                target,
                serial,
                viewport_epoch: self.viewport_epoch,
            },
            stage: Stage::Demand,
        });
    }
    pub fn observe(&mut self, target: Option<T>, visible: bool, viewport_epoch: u64, now: u64) {
        if !self.time(now) {
            return;
        }
        if !visible {
            self.visible = false;
            self.target = None;
            self.pending = None;
            // Coverage does not erase the user's existing inactivity interval.
            // No timer is exposed while hidden; re-exposure checks this deadline.
            self.viewport_epoch = viewport_epoch;
            return;
        }
        let changed =
            !self.visible || self.target != target || self.viewport_epoch != viewport_epoch;
        self.visible = true;
        self.target = target;
        self.viewport_epoch = viewport_epoch;
        if changed {
            self.request();
        }
    }
    /// Actual wheel/key/scrollbar activity, including clamped input. The host
    /// cancels QueueDisplay's follow demand separately, restoring viewport demand.
    pub fn manual_activity(&mut self, now: u64, seconds: u8) -> bool {
        if !self.visible || !(1..=30).contains(&seconds) {
            return false;
        }
        let Some(deadline) = now.checked_add(u64::from(seconds) * 1000) else {
            return false;
        };
        if !self.time(now) {
            return false;
        }
        self.deadline = Some(deadline);
        self.pending = None;
        true
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.visible.then_some(self.deadline).flatten()
    }
    /// A single-shot timer calls this at expiry even with stationary playback.
    /// Each request is yielded only once; page/budget progress is event-driven.
    pub fn take_demand(&mut self, now: u64) -> Option<RevealTicket<T>> {
        if !self.time(now) || !self.visible {
            return None;
        }
        if let Some(deadline) = self.deadline {
            if now < deadline {
                return None;
            }
            self.deadline = None;
            self.request();
        }
        let pending = self.pending.as_mut()?;
        if pending.stage != Stage::Demand {
            return None;
        }
        pending.stage = Stage::Page;
        Some(pending.ticket)
    }
    /// Call only after the exact charged target page is ready. No geometry is
    /// requested for an old target, visit or viewport, or after manual activity.
    pub fn page_ready(&mut self, ticket: RevealTicket<T>) -> Option<RevealTicket<T>> {
        if self.closed || !self.visible {
            return None;
        }
        let pending = self.pending.as_mut()?;
        if pending.ticket != ticket || pending.stage != Stage::Page {
            return None;
        }
        pending.stage = Stage::Geometry;
        Some(ticket)
    }
    /// row_top is an actual content coordinate; result is negative content-y.
    /// Oversized rows reveal their leading edge. Focus remains with the host.
    pub fn finish_geometry(
        &mut self,
        ticket: RevealTicket<T>,
        row_top: f64,
        row_height: f64,
        viewport_height: f64,
        content_height: f64,
    ) -> Option<f64> {
        if self.closed
            || !self.visible
            || self
                .pending
                .as_ref()
                .is_none_or(|p| p.ticket != ticket || p.stage != Stage::Geometry)
        {
            return None;
        }
        if ![row_top, row_height, viewport_height, content_height]
            .iter()
            .all(|v| v.is_finite())
            || row_top < 0.0
            || row_height <= 0.0
            || viewport_height <= 0.0
            || content_height < row_top
            || !(row_top + row_height).is_finite()
        {
            return None;
        }
        let center = if row_height >= viewport_height {
            row_top
        } else {
            row_top + row_height / 2.0 - viewport_height / 2.0
        };
        let result = -center.clamp(0.0, (content_height - viewport_height).max(0.0));
        self.pending = None;
        Some(result)
    }
    pub fn retire(&mut self) {
        self.closed = true;
        self.visible = false;
        self.target = None;
        self.pending = None;
        self.deadline = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_repair_hidden_viewport_preserves_shared_idle_deadline_and_rejects_stale_work() {
        let mut f = QueueFollow::default();
        f.observe(Some(1), true, 1, 0);
        let old = f.take_demand(0).unwrap();
        assert!(f.manual_activity(10, 5));
        f.observe(Some(2), false, 2, 100);
        assert!(f.next_deadline().is_none());
        assert!(f.page_ready(old).is_none());
        assert!(f.take_demand(1000).is_none());
        f.observe(Some(3), true, 3, 2000);
        assert_eq!(f.next_deadline(), Some(5010));
        assert!(f.take_demand(5009).is_none());
        let latest = f.take_demand(5010).unwrap();
        assert_eq!(latest.target, 3);
        assert!(f.take_demand(5011).is_none());
        assert_eq!(f.page_ready(latest), Some(latest));
        assert_eq!(f.finish_geometry(latest, 300., 20., 100., 1000.), Some(-260.));
        assert!(f.next_deadline().is_none());
    }
    #[test]
    fn stationary_expiry_uses_latest_target_and_manual_edges_extend_it() {
        let mut f = QueueFollow::default();
        f.observe(Some(1), true, 7, 0);
        let old = f.take_demand(0).unwrap();
        assert!(f.manual_activity(10, 5));
        f.observe(Some(2), true, 7, 100);
        assert_eq!(f.next_deadline(), Some(5010));
        assert!(f.manual_activity(4000, 5)); // edge input still counts
        f.observe(Some(3), true, 7, 4100);
        assert!(f.take_demand(8999).is_none());
        let ticket = f.take_demand(9000).unwrap();
        assert_eq!(ticket.target, 3);
        assert!(f.page_ready(old).is_none());
        assert!(f.take_demand(9001).is_none());
        assert_eq!(f.page_ready(ticket), Some(ticket));
        assert_eq!(
            f.finish_geometry(ticket, 500.0, 20.0, 100.0, 1000.0),
            Some(-460.0)
        );
        assert!(f.next_deadline().is_none());
        f.observe(Some(3), true, 7, 9100);
        assert!(f.take_demand(9100).is_none(), "No self-generated idle work");
    }
    #[test]
    fn stale_geometry_resize_manual_hide_and_close_never_scroll() {
        let mut f = QueueFollow::default();
        f.observe(Some(1), true, 1, 0);
        let old = f.take_demand(0).unwrap();
        f.page_ready(old).unwrap();
        f.observe(Some(1), true, 2, 1);
        assert!(f.finish_geometry(old, 20.0, 20.0, 100.0, 1000.0).is_none());
        let resized = f.take_demand(1).unwrap();
        f.page_ready(resized).unwrap();
        assert!(f.manual_activity(2, 1));
        assert!(
            f.finish_geometry(resized, 20.0, 20.0, 100.0, 1000.0)
                .is_none()
        );
        f.observe(None, false, 2, 3);
        assert!(f.next_deadline().is_none());
        f.observe(Some(9), true, 3, 4);
        assert!(f.take_demand(4).is_none(), "Showing early preserves the user's idle interval");
        let shown = f.take_demand(1002).unwrap();
        assert_eq!(shown.target, 9);
        f.retire();
        assert!(f.page_ready(shown).is_none());
        f.observe(Some(10), true, 4, 1003);
        assert!(f.take_demand(1003).is_none());
    }
    #[test]
    fn geometry_clamps_and_oversized_rows_use_leading_edge() {
        for (top, h, v, c, expected) in [
            (0.0, 20.0, 100.0, 1000.0, 0.0),
            (980.0, 20.0, 100.0, 1000.0, -900.0),
            (250.0, 200.0, 100.0, 1000.0, -250.0),
        ] {
            let mut f = QueueFollow::default();
            f.observe(Some(1), true, 1, 0);
            let t = f.take_demand(0).unwrap();
            f.page_ready(t).unwrap();
            assert!(f.finish_geometry(t, f64::NAN, h, v, c).is_none());
            assert_eq!(f.finish_geometry(t, top, h, v, c), Some(expected));
            assert!(f.finish_geometry(t, top, h, v, c).is_none());
        }
    }
    #[test]
    fn invalid_clock_setting_and_overflow_do_not_renew_deadline() {
        let mut f = QueueFollow::default();
        f.observe(Some(1), true, 1, 100);
        assert!(f.manual_activity(100, 1));
        assert!(!f.manual_activity(99, 1));
        assert!(!f.manual_activity(101, 0));
        assert!(!f.manual_activity(u64::MAX, 30));
        assert_eq!(f.next_deadline(), Some(1100));
        assert!(f.take_demand(1099).is_none());
        assert!(f.take_demand(1100).is_some());
    }
}
