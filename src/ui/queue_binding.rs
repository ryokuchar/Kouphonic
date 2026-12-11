//! Queue projection and exact acknowledged presentation. No collection poller.
use super::queue_pointer_watch::QueuePointerWatch;
use super::{MainWindow, QueueChoice, QueueRepeat};
use kouphonic::{
    application::{
        Application, ApplicationSnapshot, QueueCommand, QueueOutcome, QueuePresentation,
        QueueTicket,
    },
    collections::{CollectionId, CollectionName, CollectionStamp},
    settings::RepeatMode,
};
use slint::{ComponentHandle, ModelRc};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
pub enum Destination {
    Existing(CollectionStamp),
    Create(CollectionName),
}
#[derive(Clone, Copy)]
enum PendingKind {
    Create,
    Rename,
    Other,
}
pub struct Binding {
    current: RefCell<Option<QueuePresentation>>,
    revision: RefCell<String>,
    generation: RefCell<u64>,
    pending: RefCell<Option<(QueueTicket, PendingKind)>>,
    last_error: RefCell<Option<std::sync::Arc<str>>>,
    notice: RefCell<Option<Notice>>,
    name_validation: RefCell<Option<NameValidation>>,
    validation_recovery: RefCell<Option<(QueueTicket, NameValidation)>>,
    catalog_error: RefCell<Option<&'static str>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum NameTarget {
    Create,
    Rename(CollectionStamp),
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct NameValidation {
    target: NameTarget,
    receipt: super::notification_root::CallbackReceipt,
}
struct Notice {
    text: slint::SharedString,
    waiting_for: Option<QueueTicket>,
}
impl Binding {
    fn reject_name(&self, view: &MainWindow, target: NameTarget, text: String) {
        let previous = self.name_validation.borrow_mut().take();
        if let Some(previous) = previous.filter(|v| v.target == target) {
            super::notification_root::resolve_receipt(view, previous.receipt);
        }
        self.notice(view, text.as_str(), None);
        let receipt = super::notification_root::report_tracked(view, super::notifications::Owner::Queue, text);
        *self.name_validation.borrow_mut() = Some(NameValidation { target, receipt });
    }
    fn project_notice(&self, view: &MainWindow) {
        let text = if let Some(error) = self.last_error.borrow().as_ref() {
            error.as_ref().into()
        } else if let Some(error) = *self.catalog_error.borrow() {
            error.into()
        } else {
            self.notice.borrow().as_ref().map(|n| n.text.clone()).unwrap_or_default()
        };
        view.set_queue_notice(text);
    }
    fn notice(&self, view: &MainWindow, text: impl Into<slint::SharedString>, waiting_for: Option<QueueTicket>) {
        *self.notice.borrow_mut() = Some(Notice { text: text.into(), waiting_for });
        self.project_notice(view);
    }
    pub fn play_member(
        &self,
        view: &MainWindow,
        app: &Application,
        stamp: CollectionStamp,
        member: kouphonic::collections::CollectionMember,
    ) -> bool {
        if view.get_closing() || self.pending.borrow().is_some() {
            let pending = self.pending.borrow().map(|(ticket, _)| ticket);
            self.notice(view, "Another Queue operation is pending.", pending);
            return false;
        }
        self.admit(
            view,
            app,
            QueueCommand::PlayMember { stamp, member },
            PendingKind::Other,
        );
        self.pending.borrow().is_some()
    }
    pub fn preference_recovery_notice(&self) -> Option<&'static str> {
        let current = self.current.borrow();
        let q = current.as_ref()?;
        q.preference_readback_request?;
        Some(if q.preference_pending || self.pending.borrow().is_some() {
            "Playback preferences readback is pending. Confirmed saved values remain in use."
        } else {
            "Playback preferences could not be confirmed. Saved values remain in use. Retry reads back the original write."
        })
    }
    fn readback_request(&self, app: &Application) -> Option<u64> {
        if self.pending.borrow().is_some() {
            return None;
        }
        let request = self
            .current
            .borrow()
            .as_ref()?
            .preference_readback_request?;
        let live = app.snapshot()?;
        (live.state == kouphonic::application::ApplicationState::Ready
            && live.library_failure.is_none()
            && !live.queues.preference_pending
            && live.queues.preference_request == request
            && live.queues.preference_readback_request == Some(request))
        .then_some(request)
    }
    pub fn can_retry_preferences(&self, app: &Application) -> bool {
        self.readback_request(app).is_some()
    }
    pub fn retry_preferences(&self, view: &MainWindow, app: &Application) {
        if !view.get_closing()
            && let Some(request_id) = self.readback_request(app)
        {
            self.admit(
                view,
                app,
                QueueCommand::ReadbackPreferences { request_id },
                PendingKind::Other,
            );
        }
    }
    fn admit(
        &self,
        view: &MainWindow,
        app: &Application,
        command: QueueCommand,
        kind: PendingKind,
    ) {
        let name_target = match &command {
            QueueCommand::Create(_) => Some(NameTarget::Create),
            QueueCommand::Rename { stamp, .. } => Some(NameTarget::Rename(*stamp)),
            _ => None,
        };
        let pending = *self.pending.borrow();
        if let Some((ticket, _)) = pending {
            self.notice(view, "Another queue operation is pending.", Some(ticket));
            // The editor marks itself pending before this synchronous callback.
            // Refuse this new operation without consuming the older ticket.
            match kind {
                PendingKind::Create => view.invoke_queue_create_result(false),
                PendingKind::Rename => view.invoke_queue_rename_result(false),
                PendingKind::Other => (),
            }
            return;
        }
        match app.try_queue_command(command) {
            Ok(ticket) => {
                *self.pending.borrow_mut() = Some((ticket, kind));
                // Admission retires the inline attempt only. Its global row
                // remains until this exact correction completes successfully.
                *self.validation_recovery.borrow_mut() = self.name_validation.borrow()
                    .filter(|v| Some(v.target) == name_target).map(|v| (ticket, v));
                self.notice.borrow_mut().take();
                self.project_notice(view);
            }
            Err(error) => {
                let message = format!("Queue request was not admitted: {error:?}");
                self.notice(view, message.as_str(), None);
                super::notification_root::report(
                    view,
                    super::notifications::Owner::Queue,
                    message,
                );
                match kind {
                    PendingKind::Create => view.invoke_queue_create_result(false),
                    PendingKind::Rename => view.invoke_queue_rename_result(false),
                    _ => (),
                }
            }
        }
    }
    fn target(&self, token: &str, revision: &str) -> Option<CollectionStamp> {
        if self.revision.borrow().as_str() != revision {
            return None;
        }
        self.current
            .borrow()
            .as_ref()?
            .rows
            .iter()
            .find(|row| token == key(row.stamp))
            .map(|row| row.stamp)
    }
    pub fn destination_stamp(&self, token: &str, revision: &str) -> Option<CollectionStamp> {
        self.target(token, revision)
            .filter(|stamp| self.contains_destination(*stamp))
    }
    pub(super) fn contains_destination(&self, stamp: CollectionStamp) -> bool {
        self.current
            .borrow()
            .as_ref()
            .is_some_and(|q| q.rows.iter().any(|r| r.stamp == stamp && !r.temporary))
    }
    pub fn accept_ack(&self, view: &MainWindow, ack: kouphonic::application::QueueAcknowledgment) {
        let pending = *self.pending.borrow();
        if let Some((ticket, kind)) = pending.filter(|(ticket, _)| *ticket == ack.ticket) {
            let _ = ticket;
            self.pending.borrow_mut().take();
            let accepted = ack.outcome == QueueOutcome::Completed;
            let recovery = *self.validation_recovery.borrow();
            if let Some((_, validation)) = recovery.filter(|(pending, _)| *pending == ticket) {
                self.validation_recovery.borrow_mut().take();
                if accepted {
                    super::notification_root::resolve_receipt(view, validation.receipt);
                    if *self.name_validation.borrow() == Some(validation) {
                        self.name_validation.borrow_mut().take();
                    }
                }
            }
            let waiting = self.notice.borrow().as_ref().is_some_and(|n| n.waiting_for == Some(ticket));
            if waiting {
                self.notice.borrow_mut().take();
            }
            match kind {
                PendingKind::Create => view.invoke_queue_create_result(accepted),
                PendingKind::Rename => view.invoke_queue_rename_result(accepted),
                PendingKind::Other => (),
            }
            if !accepted {
                // A later local validation refusal keeps its own display slot.
                if self.notice.borrow().is_none() {
                    self.notice(view, "The queue operation did not complete.", None);
                }
                if ack.outcome == QueueOutcome::Failed {
                    super::notification_root::report(
                        view,
                        super::notifications::Owner::Queue,
                        "The queue operation failed; its current state will be refreshed.",
                    );
                }
            }
            self.project_notice(view);
        }
    }
    pub fn present(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        let q = &snapshot.queues;
        let error_changed = match (&*self.last_error.borrow(), &q.persistence_error) {
            (Some(old), Some(new)) => !std::sync::Arc::ptr_eq(old, new),
            (None, None) => false,
            _ => true,
        };
        if error_changed {
            *self.last_error.borrow_mut() = q.persistence_error.clone();
            if let Some(error) = &q.persistence_error {
                super::notification_root::report(view, super::notifications::Owner::Queue, error.as_ref());
            }
        }
        // This exact fallback is harmless after the coordinator drains the stream.
        if let Some(ack) = q.acknowledgment {
            self.accept_ack(view, ack);
        }
        let different = self.current.borrow().as_ref().is_none_or(|old| {
            old.selected != q.selected
                || old.rows.len() != q.rows.len()
                || old.rows.iter().zip(q.rows.iter()).any(|(a, b)| {
                    a.stamp != b.stamp || a.name != b.name || a.temporary != b.temporary
                })
        });
        if different {
            if q.rows.len() > super::queue_presentation::MAX_CHOICES {
                *self.catalog_error.borrow_mut() = Some("Queue catalog exceeds presentation limits.");
                self.project_notice(view);
                return;
            }
            let mut serial = self.generation.borrow_mut();
            let next = serial
                .checked_add(1)
                .expect("queue presentation identity exhausted");
            let revision = format!("queue:{next}");
            // Only bounded opaque tokens are owned before borrowed admission.
            let tokens: Vec<_> = q.rows.iter().map(|r| key(r.stamp)).collect();
            let borrowed: Vec<_> = q
                .rows
                .iter()
                .zip(&tokens)
                .map(|(r, token)| super::queue_presentation::Choice {
                    token,
                    name: &r.name,
                    temporary: r.temporary,
                })
                .collect();
            if super::queue_presentation::admit_catalog(&borrowed, &revision).is_err() {
                *self.catalog_error.borrow_mut() = Some("Queue catalog exceeds presentation limits.");
                self.project_notice(view);
                return;
            }
            let choices: Vec<_> = borrowed
                .iter()
                .map(|r| QueueChoice {
                    token: r.token.into(),
                    name: r.name.into(),
                    temporary: r.temporary,
                })
                .collect();
            *serial = next;
            *self.revision.borrow_mut() = revision.clone();
            view.set_queue_revision(revision.into());
            view.set_queue_choices(ModelRc::new(slint::VecModel::from(choices)));
            view.set_queue_user_count(q.rows.iter().filter(|r| !r.temporary).count() as i32);
        }
        if let Some(selected) = q
            .rows
            .iter()
            .find(|r| matches!(r.stamp.id,CollectionId::Queue(id) if Some(id)==q.selected))
        {
            view.set_queue_selected_name(selected.name.as_ref().into());
            view.set_queue_selected_temporary(selected.temporary);
        } else {
            view.set_queue_selected_name("Queue".into());
            view.set_queue_selected_temporary(false);
        }
        view.set_autoplay(q.preferences.launch_autoplay);
        view.set_repeat_mode(match q.preferences.repeat_mode {
            RepeatMode::Off => QueueRepeat::Off,
            RepeatMode::Queue => QueueRepeat::Queue,
            RepeatMode::One => QueueRepeat::One,
        });
        view.set_playback_preferences_pending(
            q.preference_pending || q.preference_readback_request.is_some(),
        );
        view.set_queue_available(
            snapshot.state == kouphonic::application::ApplicationState::Ready
                && !view.get_closing(),
        );
        self.catalog_error.borrow_mut().take();
        self.project_notice(view);
        *self.current.borrow_mut() = Some(q.clone());
    }
}
fn checked_name(raw: &str) -> Result<CollectionName, kouphonic::collections::CollectionError> {
    let name = super::playlist_presentation::normalized_name(raw)
        .ok_or(kouphonic::collections::CollectionError::InvalidName)?;
    CollectionName::new(name)
}
fn key(stamp: CollectionStamp) -> String {
    match stamp.id {
        CollectionId::Queue(id) => format!("q:{}", id.get()),
        CollectionId::Playlist(id) => format!("p:{}", id.get()),
    }
}

pub fn register(
    view: &MainWindow,
    app: Rc<Application>,
    destination: Rc<dyn Fn(Destination)>,
) -> Rc<Binding> {
    let binding = Rc::new(Binding {
        current: RefCell::new(None),
        revision: RefCell::new(String::new()),
        generation: RefCell::new(0),
        pending: RefCell::new(None),
        last_error: RefCell::new(None),
        notice: RefCell::new(None),
        name_validation: RefCell::new(None),
        validation_recovery: RefCell::new(None),
        catalog_error: RefCell::new(None),
    });
    let watch = Rc::new(QueuePointerWatch::new());
    let weak = view.as_weak();
    let arm = watch.clone();
    view.on_queue_watch_arm(move || {
        let Some(v) = weak.upgrade() else {
            return false;
        };
        arm.arm(
            || v.get_queue_choices(),
            || {
                let _ = (
                    v.get_queue_revision(),
                    v.get_queue_destination(),
                    v.get_queue_available(),
                    v.get_queue_popup_shown(),
                    v.get_queue_rename_pending(),
                    v.get_queue_create_pending(),
                    v.get_queue_create_draft(),
                    v.get_queue_can_create(),
                    v.get_queue_source_capture(),
                    v.get_section(),
                    v.get_closing(),
                );
            },
        )
    });
    view.on_queue_watch_valid(move || watch.valid());
    {
        let state = binding.clone();
        let app = app.clone();
        let weak = view.as_weak();
        let destination = destination.clone();
        view.on_queue_chosen(move |token, revision| {
            let Some(v) = weak.upgrade() else { return };
            let Some(stamp) = state.target(&token, &revision) else {
                return;
            };
            if v.get_queue_destination() {
                destination(Destination::Existing(stamp));
            } else if let CollectionId::Queue(id) = stamp.id {
                state.admit(&v, &app, QueueCommand::Select(id), PendingKind::Other);
            }
        });
    }
    {
        let state = binding.clone();
        let app = app.clone();
        let weak = view.as_weak();
        view.on_queue_deleted(move |token, revision| {
            let Some(v) = weak.upgrade() else { return };
            if let Some(stamp) = state.target(&token, &revision) {
                state.admit(&v, &app, QueueCommand::Delete(stamp), PendingKind::Other);
            }
        });
    }
    {
        let state = binding.clone();
        let app = app.clone();
        let weak = view.as_weak();
        view.on_queue_renamed(move |token, name, revision| {
            let Some(v) = weak.upgrade() else { return };
            let Some(stamp) = state.target(&token, &revision) else {
                v.invoke_queue_rename_result(false);
                return;
            };
            match checked_name(name.as_str()) {
                Ok(name) => state.admit(
                    &v,
                    &app,
                    QueueCommand::Rename { stamp, name },
                    PendingKind::Rename,
                ),
                Err(e) => {
                    state.reject_name(&v, NameTarget::Rename(stamp), e.to_string());
                    v.invoke_queue_rename_result(false);
                }
            }
        });
    }
    {
        let state = binding.clone();
        let app = app.clone();
        let weak = view.as_weak();
        let destination = destination.clone();
        view.on_queue_created(move |name, revision| {
            let Some(v) = weak.upgrade() else { return };
            if *state.revision.borrow() != revision.as_str() {
                v.invoke_queue_create_result(false);
                return;
            }
            match checked_name(name.as_str()) {
                Ok(name) => {
                    if v.get_queue_destination() {
                        destination(Destination::Create(name));
                    } else {
                        state.admit(&v, &app, QueueCommand::Create(name), PendingKind::Create);
                    }
                }
                Err(e) => {
                    state.reject_name(&v, NameTarget::Create, e.to_string());
                    v.invoke_queue_create_result(false);
                }
            }
        });
    }
    for repeat in [true, false] {
        let state = binding.clone();
        let app = app.clone();
        let weak = view.as_weak();
        let update = move |repeat_mode: Option<QueueRepeat>, autoplay: Option<bool>| {
            let Some(v) = weak.upgrade() else { return };
            let Some(q) = state.current.borrow().clone() else {
                return;
            };
            if q.preference_pending || q.preference_readback_request.is_some() {
                return;
            }
            let mut draft = q.preferences;
            if let Some(mode) = repeat_mode {
                draft.repeat_mode = match mode {
                    QueueRepeat::Queue => RepeatMode::Queue,
                    QueueRepeat::One => RepeatMode::One,
                    _ => RepeatMode::Off,
                };
            }
            if let Some(value) = autoplay {
                draft.launch_autoplay = value;
            }
            state.admit(
                &v,
                &app,
                QueueCommand::Preferences {
                    expected_revision: q.preferences.revision,
                    draft,
                },
                PendingKind::Other,
            );
        };
        if repeat {
            view.on_repeat_requested(move |mode| update(Some(mode), None));
        } else {
            view.on_autoplay_requested(move |value| update(None, Some(value)));
        }
    }
    binding
}
