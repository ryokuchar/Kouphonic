// GPL-3.0-only. Generated-row adapter. Root integrator registers this beside
// notifications and exports NotificationRow from notification_center.slint.
use super::{
    NotificationRow,
    notifications::{Action, NotificationCenter, Owner, Projection, Severity},
};
use slint::{Model, ModelNotify, SharedString};
use std::sync::{Arc, Weak};

pub struct NotificationRows {
    rows: Vec<NotificationRow>,
    _projection: Projection,
    tracker: ModelNotify,
}
pub(super) const GENERATION_METADATA_BYTES: usize = 512;
impl NotificationRows {
    /// Account before allocating. The pinned Slint SharedString is an exact
    /// UTF-8+NUL SharedVector with a three-usize header, aligned to usize.
    /// Scalar formatting scratch and model/vector/lease records are included.
    fn reservation(center: &NotificationCenter) -> usize {
        fn string_bytes(len: usize) -> usize {
            let align = std::mem::size_of::<usize>();
            (3 * align + len + 1).div_ceil(align) * align
        }
        fn digits(n: u64) -> usize {
            if n == 0 { 1 } else { n.ilog10() as usize + 1 }
        }
        let mut bytes = GENERATION_METADATA_BYTES
            + center.entries().len() * std::mem::size_of::<NotificationRow>();
        for entry in center.entries() {
            let token_len = match entry.action {
                Action::None => 0,
                Action::Apply(n) => 6 + digits(n),
                Action::ApplyAudio(target) => 15 + digits(target.revision)
                    + digits(target.generation) + digits(target.source_session)
                    + digits(target.transport_action),
                Action::ApplyEq(target) => 12 + digits(target.revision.get())
                    + digits(target.generation) + digits(target.source_session)
                    + digits(target.transport_action),
                Action::Retry { retained, saved } => 7 + digits(retained) + digits(saved),
                Action::Cancel(n) => 7 + digits(n),
                Action::CancelThumbnailFill(n) => 18 + digits(n),
                Action::Waiting(n) => 8 + digits(n),
                Action::AcknowledgeExit(n) => 4 + digits(n),
            };
            bytes += [
                digits(entry.id),
                digits(entry.generation),
                entry.text.len(),
                action_label(entry.action).len(),
                token_len,
            ]
            .into_iter()
            .map(string_bytes)
            .sum::<usize>();
        }
        bytes
    }
    /// On refusal retain the displayed model and coalesce the sink. A model
    /// borrows canonical entries only during this synchronous construction;
    /// afterwards it retains generated strings and its original charge only.
    pub fn capture(center: &NotificationCenter) -> Option<Self> {
        let projection = center.projection(Self::reservation(center))?;
        let mut rows = Vec::with_capacity(center.entries().len());
        for entry in center.entries() {
            rows.push(NotificationRow {
                id: entry.id.to_string().into(),
                generation: entry.generation.to_string().into(),
                text: entry.text.as_ref().into(),
                error: entry.severity == Severity::Error,
                settings: entry.owner.setting_result(),
                fixed_height: entry.owner == Owner::EqualizerApply && entry.severity == Severity::Error,
                action: action_label(entry.action).into(),
                action_token: action_token(entry.action).into(),
            });
        }
        Some(Self {
            rows,
            _projection: projection,
            tracker: ModelNotify::default(),
        })
    }
    /// A SharedString clone shares the already charged projection string.
    pub fn error_message(&self) -> SharedString {
        self.rows
            .iter()
            .filter(|r| r.error)
            .max_by_key(|r| r.id.parse::<u64>().unwrap_or(0))
            .map(|r| r.text.clone())
            .unwrap_or_default()
    }
    pub(super) fn row_by_id(&self, id: &str) -> Option<&NotificationRow> {
        self.rows.iter().find(|row| row.id == id)
    }
}
impl Model for NotificationRows {
    type Data = NotificationRow;
    fn row_count(&self) -> usize {
        self.rows.len()
    }
    fn row_data(&self, row: usize) -> Option<NotificationRow> {
        self.rows.get(row).cloned()
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.tracker
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
pub fn action_label(action: Action) -> &'static str {
    match action {
        Action::None => "",
        Action::Apply(_) => "Apply pending settings",
        Action::ApplyAudio(_) | Action::ApplyEq(_) => "Apply now",
        Action::Retry { .. } => "Retry remaining",
        Action::Cancel(_) | Action::CancelThumbnailFill(_) => "Cancel",
        Action::Waiting(_) => "Waiting for retirement",
        Action::AcknowledgeExit(_) => "Acknowledge and exit",
    }
}
pub fn action_token(action: Action) -> String {
    match action {
        Action::None => String::new(),
        Action::Apply(n) => format!("apply:{n}"),
        Action::ApplyAudio(target) => format!("apply-audio:{}:{}:{}:{}",
            target.revision, target.generation, target.source_session, target.transport_action),
        Action::ApplyEq(target) => format!("apply-eq:{}:{}:{}:{}",
            target.revision.get(), target.generation, target.source_session, target.transport_action),
        Action::Retry { retained, saved } => format!("retry:{retained}:{saved}"),
        Action::Cancel(n) => format!("cancel:{n}"),
        Action::CancelThumbnailFill(n) => format!("cancel-thumbnails:{n}"),
        Action::Waiting(n) => format!("waiting:{n}"),
        Action::AcknowledgeExit(n) => format!("ack:{n}"),
    }
}
pub fn captured_action(center: &NotificationCenter, id: &str, token: &str) -> Option<Action> {
    let id = id.parse::<u64>().ok()?;
    let entry = center.entries().iter().find(|e| e.id == id)?;
    (action_token(entry.action) == token
        && !matches!(entry.action, Action::None | Action::Waiting(_)))
    .then_some(entry.action)
}

/// One tracker per producer with Arc occurrence semantics (transport's existing
/// authority), never text equality or a poll-generated identity. Weak retains no
/// historical message payload and prevents allocation-address reuse ambiguity.
#[derive(Default)]
pub struct ArcOccurrence {
    last: Option<Weak<str>>,
    event: u64,
    generation: u64,
}
impl ArcOccurrence {
    pub fn observe(
        &mut self,
        center: &mut NotificationCenter,
        owner: Owner,
        generation: u64,
        value: Option<&Arc<str>>,
    ) {
        if generation < self.generation {
            return;
        }
        let same = match (&self.last, value) {
            (None, None) => true,
            (Some(a), Some(b)) => a.ptr_eq(&Arc::downgrade(b)),
            _ => false,
        };
        if same && generation == self.generation {
            return;
        }
        if let Some(previous) = self.last.take() {
            drop(previous);
            center.resolve_owner(owner, self.event, self.generation);
        }
        self.generation = generation;
        if let Some(value) = value {
            let Some(next) = self.event.checked_add(1) else {
                return;
            };
            self.event = next;
            self.last = Some(Arc::downgrade(value));
            center.publish(
                owner,
                next,
                generation,
                Severity::Error,
                value,
                Action::None,
            );
        }
    }
}
pub use kouphonic::application::library_maintenance::{
    LibraryReadIntent, LibraryReadPhase, LibraryReadView, PendingToken, RetainedWorkToken,
    SavedRegistryToken,
};
/// Borrow the actual owner view; no local operation state or optimistic ACK.
pub struct MaintenanceControls<'a>(pub &'a LibraryReadView);
impl MaintenanceControls<'_> {
    fn running(&self) -> Option<Option<LibraryReadIntent>> {
        if self.0.phase == LibraryReadPhase::WaitingForRetirement {
            Some(None)
        } else {
            self.0.active_id.map(|n| Some(LibraryReadIntent::Cancel(n)))
        }
    }
    pub fn pending(&self) -> bool {
        self.0.pending_fields.is_some_and(|n| n > 0) || self.0.pending_roots > 0
    }
    pub fn apply(&self) -> Option<LibraryReadIntent> {
        self.running().unwrap_or_else(|| {
            self.pending()
                .then_some(LibraryReadIntent::ApplyPending(self.0.pending_token))
        })
    }
    #[cfg(test)]
    pub fn force(&self) -> Option<LibraryReadIntent> {
        self.running()
            .unwrap_or_else(|| Some(LibraryReadIntent::ForceAll(self.0.saved_token)))
    }
    pub fn retry(&self) -> Option<LibraryReadIntent> {
        self.running().unwrap_or_else(|| {
            self.0
                .retained_work_token
                .map(|retained| LibraryReadIntent::RetryRemaining(retained, self.0.saved_token))
        })
    }
}
pub fn read_intent(action: Action) -> Option<LibraryReadIntent> {
    match action {
        Action::Apply(n) => Some(LibraryReadIntent::ApplyPending(PendingToken(n))),
        Action::Retry { retained, saved } => Some(LibraryReadIntent::RetryRemaining(
            RetainedWorkToken(retained),
            SavedRegistryToken(saved),
        )),
        Action::Cancel(n) => Some(LibraryReadIntent::Cancel(n)),
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn library_retry_presentation_retained_roots_do_not_invent_pending_apply() {
        let mut view = LibraryReadView {
            remaining_roots: 100_000,
            retained_work_token: Some(RetainedWorkToken(7)),
            saved_token: SavedRegistryToken(8),
            ..Default::default()
        };
        assert!(!MaintenanceControls(&view).pending());
        assert_eq!(MaintenanceControls(&view).apply(), None);
        assert_eq!(MaintenanceControls(&view).retry(), Some(LibraryReadIntent::RetryRemaining(
            RetainedWorkToken(7), SavedRegistryToken(8),
        )));
        view.pending_roots = 3;
        assert!(MaintenanceControls(&view).pending());
        assert!(MaintenanceControls(&view).apply().is_some());
    }
    #[test]
    fn notification_repair_full_unicode_generations_refuse_third_then_release() {
        fn replace(center: &mut NotificationCenter, generation: u64, ch: &str) {
            let ids: Vec<_> = center.entries().iter().map(|e| e.id).collect();
            for id in ids {
                center.clear_display(id);
            }
            let text = ch.repeat(1365) + "!";
            assert_eq!(text.len(), super::super::notifications::MAX_TEXT);
            for (i, owner) in [
                Owner::Shutdown,
                Owner::Maintenance,
                Owner::PendingApply,
                Owner::RetainedRetry,
            ]
            .into_iter()
            .chain(std::iter::repeat_n(Owner::Source, 12))
            .enumerate()
            {
                assert!(matches!(
                    center.publish(
                        owner,
                        i as u64 + 1,
                        generation,
                        Severity::Error,
                        &text,
                        Action::None
                    ),
                    super::super::notifications::Admission::Published(_)
                ));
            }
            assert_eq!(center.entries().len(), 16);
        }
        let mut center = NotificationCenter::default();
        replace(&mut center, 1, "音");
        let first = slint::ModelRc::new(NotificationRows::capture(&center).unwrap());
        let held_first = first.clone();
        assert_eq!(
            Arc::strong_count(&center.entries()[0].text),
            1,
            "generated projection retains no canonical Arc"
        );
        let menu = center.capture_menu(center.entries()[0].id, 1).unwrap();
        let copy = center.begin_copy(&menu).unwrap();
        replace(&mut center, 2, "楽");
        assert!(
            NotificationRows::capture(&center).is_none(),
            "full successor waits for original clipboard reservation"
        );
        assert!(copy.text.starts_with("音"));
        assert!(center.charged_bytes() <= super::super::notifications::RETAINED_BYTES);
        drop(menu);
        assert!(NotificationRows::capture(&center).is_none());
        assert!(center.complete_copy(copy, Ok(())));
        let second = slint::ModelRc::new(NotificationRows::capture(&center).unwrap());
        let held_second = second.clone();
        assert_eq!(Arc::strong_count(&center.entries()[0].text), 1);
        replace(&mut center, 3, "歌");
        assert!(NotificationRows::capture(&center).is_none());
        assert!(second.row_data(0).unwrap().text.starts_with("楽"));
        assert!(held_first.row_data(0).unwrap().text.starts_with("音"));
        assert!(center.charged_bytes() <= super::super::notifications::RETAINED_BYTES);
        drop(first);
        assert!(
            NotificationRows::capture(&center).is_none(),
            "clone owns first slot until actual release"
        );
        drop(held_first);
        let third = NotificationRows::capture(&center).unwrap();
        assert!(third.row_data(0).unwrap().text.starts_with("歌"));
        assert!(held_second.row_data(0).unwrap().text.starts_with("楽"));
        println!(
            "full Unicode: 16x4096 bytes per generation; two models + current center charged={} limit={}",
            center.charged_bytes(),
            super::super::notifications::RETAINED_BYTES
        );
        assert!(center.charged_bytes() <= super::super::notifications::RETAINED_BYTES);
        drop((second, held_second, third));
        assert!(NotificationRows::capture(&center).is_some());
    }
    #[test]
    fn notification_repair_worst_scalar_and_message_bound_fits_two_generations() {
        let mut center = NotificationCenter::default();
        for (i, owner) in [
            Owner::Shutdown,
            Owner::Maintenance,
            Owner::PendingApply,
            Owner::RetainedRetry,
        ]
        .into_iter()
        .chain(std::iter::repeat_n(Owner::Source, 12))
        .enumerate()
        {
            center.publish(
                owner,
                i as u64 + 1,
                u64::MAX,
                Severity::Error,
                &"x".repeat(4096),
                Action::Retry {
                    retained: u64::MAX,
                    saved: u64::MAX,
                },
            );
        }
        // Force the 20-digit ID upper bound in the calculation without billions
        // of publications. All other scalar/message lengths above are actual.
        let worst = NotificationRows::reservation(&center) + 16 * 24;
        let first = center.projection(worst).unwrap();
        let second = center.projection(worst).unwrap();
        println!(
            "worst scalar/message charge per generation={worst}; aggregate={}",
            center.charged_bytes()
        );
        assert!(center.charged_bytes() <= super::super::notifications::RETAINED_BYTES);
        assert!(center.projection(worst).is_none());
        drop((first, second));
    }
    #[test]
    fn equal_text_arc_events_deduplicate_polling_and_survive_display_dismissal() {
        let mut c = NotificationCenter::default();
        let mut tracker = ArcOccurrence::default();
        let a: Arc<str> = "same".into();
        tracker.observe(&mut c, Owner::Transport, 1, Some(&a));
        let first = c.entries()[0].id;
        c.clear_display(first);
        tracker.observe(&mut c, Owner::Transport, 1, Some(&a));
        assert!(c.entries().is_empty());
        let b: Arc<str> = "same".into();
        tracker.observe(&mut c, Owner::Transport, 1, Some(&b));
        assert_ne!(c.entries()[0].id, first);
        tracker.observe(&mut c, Owner::Transport, 0, None);
        assert_eq!(c.entries().len(), 1);
        tracker.observe(&mut c, Owner::Transport, 1, None);
        assert!(c.entries().is_empty());
    }
    #[test]
    fn apply_force_retry_share_original_active_cancel_and_retirement() {
        let mut view = LibraryReadView {
            saved_token: SavedRegistryToken(5),
            pending_token: PendingToken(3),
            retained_work_token: Some(RetainedWorkToken(2)),
            pending_fields: Some(1),
            ..Default::default()
        };
        let p = MaintenanceControls(&view);
        assert_eq!(
            p.apply(),
            Some(LibraryReadIntent::ApplyPending(PendingToken(3)))
        );
        assert_eq!(
            p.force(),
            Some(LibraryReadIntent::ForceAll(SavedRegistryToken(5)))
        );
        assert_eq!(
            p.retry(),
            Some(LibraryReadIntent::RetryRemaining(
                RetainedWorkToken(2),
                SavedRegistryToken(5)
            ))
        );
        view.active_id = Some(7);
        let p = MaintenanceControls(&view);
        for click in [p.apply(), p.force(), p.retry()] {
            assert_eq!(click, Some(LibraryReadIntent::Cancel(7)));
        }
        view.phase = LibraryReadPhase::WaitingForRetirement;
        let p = MaintenanceControls(&view);
        for click in [p.apply(), p.force(), p.retry()] {
            assert_eq!(click, None);
        }
    }
    #[test]
    fn generated_model_and_compatibility_share_charged_projection_and_stale_action_rejects() {
        let mut c = NotificationCenter::default();
        c.publish(
            Owner::PendingApply,
            1,
            1,
            Severity::Info,
            "Apply",
            Action::Apply(3),
        );
        c.publish(
            Owner::Source,
            1,
            1,
            Severity::Error,
            "Source error",
            Action::None,
        );
        let rows = NotificationRows::capture(&c).unwrap();
        assert_eq!(rows.row_count(), 2);
        assert_eq!(rows.error_message(), "Source error");
        let second = NotificationRows::capture(&c).unwrap();
        assert!(NotificationRows::capture(&c).is_none());
        let id = c.entries()[0].id.to_string();
        assert_eq!(captured_action(&c, &id, "apply:3"), Some(Action::Apply(3)));
        c.clear_display(c.entries()[0].id);
        assert_eq!(captured_action(&c, &id, "apply:3"), None);
        drop(rows);
        assert!(NotificationRows::capture(&c).is_some());
        drop(second);
    }
}
