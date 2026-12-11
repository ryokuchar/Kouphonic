//! One window-owned sink and charged model. No global message or operation owner.
use super::{
    MainWindow, NotificationRow,
    notification_binding::{self, ArcOccurrence, NotificationRows},
    notifications::{self, Action, Admission, NotificationCenter, Owner, Severity},
};
use kouphonic::metadata::artwork::background;
use kouphonic::{application::SourceRemovalProgress, import::{ImportIssue, ImportProgress, ImportStatus}};
use slint::{ComponentHandle, Model, ModelNotify, ModelRc};
use std::{
    cell::RefCell,
    num::NonZeroU64,
    rc::Rc,
    sync::{Arc, Weak},
};
#[derive(Default)]
struct Hub {
    shutdown_generation: u64,
    shutdown_text: Option<Arc<str>>,
    center: NotificationCenter,
    serial: u64,
    dirty: bool,
    show_latest: bool,
    transport: ArcOccurrence,
    maintenance_error: ArcOccurrence,
    maintenance: Option<(
        Option<u64>,
        notification_binding::LibraryReadPhase,
        u64,
        u64,
        Option<u64>,
        u64,
        u64,
        u64,
        u64,
        Option<notification_binding::RetainedWorkToken>,
    )>,
    last_read_error: Option<std::sync::Weak<str>>,
    maintenance_entries: [Option<(u64, u64)>; 3],
    maintenance_actions: [Option<Action>; 3],
    thumbnail_fill: Option<background::Progress>,
    displayed_thumbnail_operation: Option<u64>,
    thumbnail_control: Weak<background::Control>,
    callbacks: CallbackEvents,
    last_terminal: u64,
    source_import: Option<ImportNotice>,
    source_removal: Option<SourceRemovalProgress>,
}

struct CallbackEvents([Option<NonZeroU64>; notifications::OWNER_COUNT]);
impl Default for CallbackEvents {
    fn default() -> Self {
        Self([None; notifications::OWNER_COUNT])
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ImportNotice {
    request: u64,
    status: ImportStatus,
    reason: kouphonic::metadata::technical::ProbeStopReason,
    discovered: u64,
    committed: u64,
    errors: u64,
    last_issue: ImportIssue,
    retiring: bool,
}

impl Hub {
    fn observe_source_changes(
        &mut self,
        import: ImportProgress,
        removal: Option<SourceRemovalProgress>,
    ) {
        if import.request_id != 0 && !import.metadata_refresh {
            let notice = ImportNotice {
                request: import.request_id,
                status: import.status,
                reason: import.probe_stop_reason,
                discovered: import.discovered,
                committed: import.committed,
                errors: import.errors,
                last_issue: import.last_issue,
                retiring: import.finished() && !import.retired,
            };
            if self.source_import != Some(notice) {
                self.source_import = Some(notice);
                let phase = if notice.retiring {
                    "Finishing library import…"
                } else if let Some(phase) = super::presentation::import_probe_text(import, false) {
                    phase
                } else {
                    match import.status {
                        ImportStatus::Idle | ImportStatus::Queued => "Starting library import…",
                        ImportStatus::Scanning => "Adding to the library…",
                        ImportStatus::Reconciling => "Updating library membership…",
                        ImportStatus::Completed => "Library import complete.",
                        ImportStatus::Incomplete => "Library import incomplete.",
                        ImportStatus::Failed => "Library import failed.",
                        ImportStatus::Deferred => "Library import deferred.",
                        ImportStatus::Cancelled | ImportStatus::ReconciliationCancelled => "Library import cancelled.",
                        ImportStatus::WaitingForPlayback | ImportStatus::RetiringProbe => "Waiting for the decoder…",
                    }
                };
                let issue = match import.last_issue {
                    ImportIssue::TechnicalRuntimeUnavailable => " Decoder unavailable.",
                    ImportIssue::TechnicalUnsupported => " Unsupported audio format.",
                    ImportIssue::TechnicalBackend => " Decoder error.",
                    ImportIssue::TechnicalBusy => " Decoder busy.",
                    ImportIssue::SourceIo => " Source could not be read.",
                    ImportIssue::SourceChanged => " Source changed while reading.",
                    ImportIssue::Metadata => " Metadata could not be read.",
                    ImportIssue::Database => " Library database error.",
                    ImportIssue::DataLimit => " Import data limit reached.",
                    ImportIssue::None | ImportIssue::SelectedTextUnavailable => "",
                };
                self.center.update_progress(
                    Owner::SourceImport,
                    notice.request,
                    0,
                    &format!("{phase} {} found · {} committed · {} errors{issue}",
                        notice.discovered, notice.committed, notice.errors),
                    Action::None,
                );
            }
        }
        if self.source_removal != removal {
            self.source_removal = removal;
            match removal {
                Some(SourceRemovalProgress::Removing(request)) => {
                    self.center.update_progress(Owner::SourceRemoval, request, 0,
                        "Removing source from the library…", Action::None);
                }
                Some(SourceRemovalProgress::Completed { request, deleted_tracks }) => {
                    self.center.update_progress(Owner::SourceRemoval, request, 0,
                        &format!("Source removal complete. Tracks removed from the library: {deleted_tracks}."),
                        Action::None);
                }
                Some(SourceRemovalProgress::Failed(request)) => {
                    // The application error carries the original failure.
                    self.center.resolve_owner(Owner::SourceRemoval, request, 0);
                }
                None => (),
            }
        }
    }
}
struct Rows {
    hub: Rc<RefCell<Hub>>,
    rows: Option<NotificationRows>,
    tracker: ModelNotify,
}
impl Model for Rows {
    type Data = NotificationRow;
    fn row_count(&self) -> usize {
        self.rows.as_ref().map_or(0, Model::row_count)
    }
    fn row_data(&self, row: usize) -> Option<NotificationRow> {
        self.rows.as_ref()?.row_data(row)
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.tracker
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
fn hub(view: &MainWindow) -> Rc<RefCell<Hub>> {
    let model = view.get_notification_rows();
    if let Some(rows) = model.as_any().downcast_ref::<Rows>() {
        return rows.hub.clone();
    }
    let hub = Rc::new(RefCell::new(Hub::default()));
    view.set_notification_rows(ModelRc::new(Rows {
        hub: hub.clone(),
        rows: None,
        tracker: ModelNotify::default(),
    }));
    hub
}
fn signature(h: &Hub) -> u64 {
    // Do not retain old canonical Arc text across center replacement merely to
    // compare publication inputs. Revision advances only for actual changes.
    h.center.revision()
}
pub fn project(view: &MainWindow) {
    let hub = hub(view);
    if !hub.borrow().dirty {
        return;
    }
    let mut h = hub.borrow_mut();
    // Admit the complete successor while the previous generation is charged.
    // Refusal leaves rows/error/suppressed intact and dirty for a later poll.
    if let Some(rows) = NotificationRows::capture(&h.center) {
        let focused = view.get_focused_notification_id();
        let successor = rows.row_by_id(&focused);
        let notification_retired = successor.is_none() && focused.parse::<u64>().is_ok();
        let preserve_reading = successor.is_some_and(|successor| {
            let displayed = view.get_notification_rows();
            displayed.as_any().downcast_ref::<Rows>()
                .and_then(|rows| rows.rows.as_ref())
                .and_then(|rows| rows.row_by_id(&focused))
                .is_some_and(|row| row.generation == successor.generation && row.text == successor.text)
        });
        view.invoke_prepare_notification_publication(h.show_latest, preserve_reading);
        view.set_notification_error(rows.error_message());
        view.set_notification_suppressed(h.center.suppressed().min(i32::MAX as u64) as i32);
        let thumbnail = h.center.entries().first().filter(|entry| entry.owner == Owner::ThumbnailFill);
        let (id, operation) = thumbnail.map_or_else(
            || (slint::SharedString::default(), None),
            |entry| {
                let id = rows.row_data(0).expect("thumbnail progress is the first row").id;
                (id, Some(entry.event))
            },
        );
        h.displayed_thumbnail_operation = operation;
        view.set_thumbnail_notification_id(id);
        project_thumbnail_count(view, &h);
        view.set_notification_rows(ModelRc::new(Rows {
            hub: hub.clone(),
            rows: Some(rows),
            tracker: ModelNotify::default(),
        }));
        h.dirty = false;
        h.show_latest = false;
        drop(h);
        if notification_retired {
            view.invoke_restore_popup_focus_after_notification();
        }
    }
}
/// Callback occurrence: call once at actual rejection/completion, never per poll.
pub fn report(view: &MainWindow, owner: Owner, text: impl AsRef<str>) {
    let _ = report_tracked(view, owner, text);
}
/// Replace the previous result in this settings lane. Call at an observed
/// operation transition, never for every presentation tick.
pub(super) fn setting_result(
    view: &MainWindow, owner: Owner, severity: Severity, text: &str,
) -> Option<CallbackReceipt> {
    setting_result_with_action(view, owner, severity, text, Action::None)
}
pub(super) fn setting_result_with_action(
    view: &MainWindow, owner: Owner, severity: Severity, text: &str, action: Action,
) -> Option<CallbackReceipt> {
    debug_assert!(owner.setting_result());
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    let serial = h.serial.checked_add(1).and_then(NonZeroU64::new)?;
    h.serial = serial.get();
    if let Some(previous) = h.callbacks.0[owner as usize].replace(serial) {
        h.center.resolve_owner(owner, previous.get(), 0);
    }
    if let Admission::Published(id) = h.center.publish(owner, serial.get(), 0, severity, text, action) {
        h.center.promote_settings_result(id);
        h.show_latest = true;
    }
    h.dirty = true;
    drop(h);
    project(view);
    Some(CallbackReceipt { owner, event: serial })
}
pub(super) fn update_setting_result(
    view: &MainWindow, receipt: CallbackReceipt, text: &str, action: Action,
) {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    let before = signature(&h);
    h.center.update_existing(receipt.owner, receipt.event.get(), 0, text, action);
    h.dirty |= before != signature(&h);
    drop(h);
    project(view);
}
pub(super) fn update_setting_result_state(
    view: &MainWindow, receipt: CallbackReceipt, severity: Severity, text: &str, action: Action,
) -> bool {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    let before = signature(&h);
    let updated = h.center.update_existing_with_severity(
        receipt.owner, receipt.event.get(), 0, text, action, Some(severity),
    ).is_some();
    h.dirty |= before != signature(&h);
    drop(h);
    project(view);
    updated
}
/// Exact callback occurrence; resolving it cannot consume a later owner event.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CallbackReceipt {
    owner: Owner,
    event: NonZeroU64,
}
pub fn report_tracked(view: &MainWindow, owner: Owner, text: impl AsRef<str>) -> CallbackReceipt {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    h.serial = h.serial.saturating_add(1);
    let serial = NonZeroU64::new(h.serial).expect("notification serial starts at one");
    h.center.publish(
        owner,
        serial.get(),
        0,
        Severity::Error,
        text.as_ref(),
        Action::None,
    );
    h.callbacks.0[owner as usize] = Some(serial);
    h.dirty = true;
    drop(h);
    project(view);
    CallbackReceipt {
        owner,
        event: serial,
    }
}
pub fn resolve_receipt(view: &MainWindow, receipt: CallbackReceipt) {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    let before = signature(&h);
    h.center.resolve_owner(receipt.owner, receipt.event.get(), 0);
    if h.callbacks.0[receipt.owner as usize] == Some(receipt.event) {
        h.callbacks.0[receipt.owner as usize] = None;
    }
    h.dirty |= before != signature(&h);
    drop(h);
    project(view);
}
pub fn resolve_callback(view: &MainWindow, owner: Owner) {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    if let Some(event) = h.callbacks.0[owner as usize].take() {
        let changed = h.center.resolve_owner(owner, event.get(), 0);
        h.dirty |= changed;
    }
    drop(h);
    project(view);
}
pub fn occurrence(view: &MainWindow, owner: Owner, event: u64, generation: u64, text: &str) {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    let before = signature(&h);
    h.center.publish(
        owner,
        event,
        generation,
        Severity::Error,
        text,
        Action::None,
    );
    h.dirty |= before != signature(&h);
    drop(h);
    project(view);
}
pub fn transport(view: &MainWindow, _generation: u64, value: Option<&Arc<str>>) {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    let before = signature(&h);
    let Hub {
        center, transport, ..
    } = &mut *h;
    transport.observe(center, Owner::Transport, 0, value);
    h.dirty |= before != signature(&h);
    drop(h);
    project(view);
}
pub fn thumbnail_fill(view: &MainWindow, control: Option<&Arc<background::Control>>) {
    let progress = control.and_then(|control| control.progress());
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    if h.thumbnail_fill != progress {
        h.thumbnail_control = control
            .filter(|_| progress.is_some())
            .map_or_else(Weak::new, Arc::downgrade);
        update_thumbnail_fill(&mut h, progress);
        project_thumbnail_count(view, &h);
    }
    drop(h);
    project(view);
}
fn project_thumbnail_count(view: &MainWindow, h: &Hub) {
    let count = h
        .thumbnail_fill
        .filter(|progress| Some(progress.operation) == h.displayed_thumbnail_operation)
        .map_or_else(slint::SharedString::default, |progress| {
            let noun = if progress.checked == 1 { "track" } else { "tracks" };
            format!(" · {} {noun} checked", progress.checked).into()
        });
    view.set_thumbnail_notification_count(count);
}
fn update_thumbnail_fill(h: &mut Hub, progress: Option<background::Progress>) {
    let before = signature(h);
    if let Some(old) = h.thumbnail_fill
        && Some(old.operation) != progress.map(|p| p.operation)
    {
        h.center.resolve_owner(Owner::ThumbnailFill, old.operation, 0);
    }
    if let Some(progress) = progress {
        let (message, action) = if progress.stopping {
            ("Stopping thumbnail cache creation", Action::Waiting(progress.operation))
        } else {
            ("Creating thumbnail cache", Action::CancelThumbnailFill(progress.operation))
        };
        h.center.update_progress(Owner::ThumbnailFill, progress.operation, 0, message, action);
    }
    h.thumbnail_fill = progress;
    h.dirty |= before != signature(h);
}
/// An original typed completion occurrence is informational only. Its own owner
/// cannot replace unrelated transport errors; repeated polls/dismissal dedupe
/// through the canonical center's generation/event identity.
pub fn playback_interruption(
    view: &MainWindow,
    notice: Option<kouphonic::application::PlaybackInterruptionNotice>,
) {
    let Some(notice) = notice else {
        return;
    };
    interruption_occurrence(view, notice.generation(), notice.message());
}
fn interruption_occurrence(view: &MainWindow, generation: u64, message: &'static str) {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    let before = signature(&h);
    h.center.publish(
        Owner::PlaybackInterruption,
        generation,
        generation,
        Severity::Info,
        message,
        Action::None,
    );
    h.dirty |= before != signature(&h);
    drop(h);
    project(view);
}
pub fn shutdown(view: &MainWindow, text: &str, ack: bool) {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    let action = if ack {
        Action::AcknowledgeExit(1)
    } else {
        Action::None
    };
    let before = signature(&h);
    if !h
        .shutdown_text
        .as_deref()
        .is_some_and(|stored| notifications::bounded_text_matches(stored, text))
    {
        let Some(generation) = h.shutdown_generation.checked_add(1) else {
            return;
        };
        h.shutdown_generation = generation;
        h.center.publish(
            Owner::Shutdown,
            1,
            generation,
            Severity::Error,
            text,
            action,
        );
        h.shutdown_text = h
            .center
            .entries()
            .iter()
            .find(|e| e.owner == Owner::Shutdown)
            .map(|e| e.text.clone());
    } else {
        let generation = h.shutdown_generation;
        h.center
            .update_progress(Owner::Shutdown, 1, generation, text, action);
    }
    h.dirty |= before != signature(&h);
    drop(h);
    project(view);
}
pub fn present(view: &MainWindow, snapshot: &kouphonic::application::ApplicationSnapshot) {
    let r = &snapshot.library_read;
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    let before = signature(&h);
    h.observe_source_changes(snapshot.import, snapshot.sources.removal_progress);
    h.dirty |= before != signature(&h);
    let key = (
        r.active_id,
        r.phase,
        r.saved_token.0,
        r.pending_token.0,
        r.pending_fields,
        r.pending_roots,
        r.remaining_roots,
        r.remaining_objects,
        r.committed_progress,
        r.retained_work_token,
    );
    // The cache must compare the same occurrence that publication observes.
    // Terminal history can change independently of the active view/counters.
    let error = r.error.as_ref().filter(|error| {
        !r.terminal_failure
            .as_ref()
            .is_some_and(|(_, terminal)| Arc::ptr_eq(error, terminal))
    });
    let error_same = match (&h.last_read_error, error) {
        (None, None) => true,
        (Some(a), Some(b)) => a.ptr_eq(&Arc::downgrade(b)),
        _ => false,
    };
    if !error_same {
        // Retire the superseded active occurrence before history admission.
        // Promotion must reuse its ordinary slot without evicting another error.
        // Any new active occurrence is still published after history below.
        let Hub { center, maintenance_error, .. } = &mut *h;
        maintenance_error.observe(center, Owner::MaintenanceError, 0, None);
    }
    if let Some((request, text)) = &r.terminal_failure
        && *request > h.last_terminal
    {
        h.last_terminal = *request;
        h.center.publish(
            Owner::MaintenanceHistory,
            *request,
            0,
            Severity::Error,
            text,
            Action::None,
        );
        h.dirty = true;
    }
    if h.maintenance == Some(key) && error_same {
        drop(h);
        project(view);
        return;
    }
    h.last_read_error = error.map(Arc::downgrade);
    view.set_maintenance_active(
        r.active_id
            .map(|n| n.to_string())
            .unwrap_or_default()
            .into(),
    );
    view.set_maintenance_saved(r.saved_token.0.to_string().into());
    view.set_maintenance_retiring(
        r.phase == notification_binding::LibraryReadPhase::WaitingForRetirement,
    );
    let Hub {
        center,
        maintenance_error,
        ..
    } = &mut *h;
    maintenance_error.observe(center, Owner::MaintenanceError, 0, error);
    if h.maintenance.as_ref() != Some(&key) {
        h.maintenance = Some(key);
        let controls = notification_binding::MaintenanceControls(r);
        let actions = [
            controls
                .apply()
                .filter(|_| controls.pending() || r.active_id.is_some()),
            controls.retry().filter(|_| r.retained_work_token.is_some()),
            r.active_id
                .map(notification_binding::LibraryReadIntent::Cancel),
        ];
        for (i, intent) in actions.into_iter().enumerate() {
            let owner = [
                Owner::PendingApply,
                Owner::RetainedRetry,
                Owner::Maintenance,
            ][i];
            let intent = intent.filter(|_| r.active_id.is_none() || i == 2);
            let Some(intent) = intent else {
                h.maintenance_actions[i] = None;
                if let Some((event, generation)) = h.maintenance_entries[i].take() {
                    h.center.resolve_owner(owner, event, generation);
                }
                continue;
            };
            // The active operation has one progress entry; pending and residual entries
            // remain independent when idle.
            let action = if r.phase == notification_binding::LibraryReadPhase::WaitingForRetirement
            {
                Action::Waiting(r.active_id.unwrap_or(0))
            } else {
                match intent {
                    notification_binding::LibraryReadIntent::ApplyPending(t) => Action::Apply(t.0),
                    notification_binding::LibraryReadIntent::RetryRemaining(t, s) => {
                        Action::Retry {
                            retained: t.0,
                            saved: s.0,
                        }
                    }
                    notification_binding::LibraryReadIntent::Cancel(n) => Action::Cancel(n),
                    _ => Action::None,
                }
            };
            let text = match i {
                0 => format!(
                    "Pending library settings: {} fields; {} registrations.",
                    r.pending_fields
                        .map(|n| n.to_string())
                        .unwrap_or_else(|| "unknown".into()),
                    r.pending_roots
                ),
                1 => format!(
                    "Library work remains: {} registrations; {} objects. Retry remaining uses current saved settings.",
                    r.remaining_roots, r.remaining_objects
                ),
                _ => format!(
                    "Library read {:?}: {} committed; {} registrations and {} objects remaining.",
                    r.phase, r.committed_progress, r.remaining_roots, r.remaining_objects
                ),
            };
            let event = if i == 2 {
                r.active_id.unwrap()
            } else if h.maintenance_actions[i] == Some(action) && h.maintenance_entries[i].is_some()
            {
                h.maintenance_entries[i].unwrap().0
            } else {
                h.serial += 1;
                h.serial
            };
            let generation = 0;
            h.maintenance_actions[i] = Some(action);
            if h.maintenance_entries[i] != Some((event, generation)) {
                if let Some((old, old_generation)) = h.maintenance_entries[i].take() {
                    h.center.resolve_owner(owner, old, old_generation);
                }
                h.center
                    .publish(owner, event, generation, Severity::Info, &text, action);
                h.maintenance_entries[i] = Some((event, generation));
            } else {
                h.center
                    .update_progress(owner, event, generation, &text, action);
            }
        }
    }
    h.dirty |= before != signature(&h);
    drop(h);
    project(view);
}
/// Explicitly reopening Library restores dismissed obligations with a new
/// display occurrence; their actual pending/cohort tokens remain owner-owned.
fn redisplay_pending(view: &MainWindow) {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    for (i, owner) in [Owner::PendingApply, Owner::RetainedRetry]
        .into_iter()
        .enumerate()
    {
        if !h.center.entries().iter().any(|e| e.owner == owner) {
            h.maintenance_entries[i] = None;
            h.maintenance_actions[i] = None;
        }
    }
    h.maintenance = None;
}
fn copy_start_refused(view: &MainWindow) {
    // Admission can now wait for retiring generations as well as another Copy.
    // Keep the real refusal in the center even if display publication is busy.
    report(
        view,
        Owner::Feedback,
        "Copy could not start. Focus the message and try Ctrl+C again.",
    );
}
fn register_copy(view: &MainWindow) {
    register_copy_with_writer(view, |v, request| {
        notifications::copy_to_clipboard(request, kouphonic::window::clipboard_owner(v.window()))
    });
}
fn register_copy_with_writer(
    view: &MainWindow,
    write: impl Fn(&MainWindow, &notifications::ClipboardRequest) -> Result<(), String> + 'static,
) {
    let weak = view.as_weak();
    view.on_notification_copy(move |token| {
        if let Some(v) = weak.upgrade()
            && v.get_notification_interactive()
        {
            let thumbnail_id = v.get_thumbnail_notification_id();
            let progress_suffix = match token.split_once(':') {
                Some((id, _)) if id == thumbnail_id.as_str() => v.get_thumbnail_notification_count(),
                _ => slint::SharedString::default(),
            };
            let hub = hub(&v);
            let mut h = hub.borrow_mut();
            let request = match h.center.begin_focused_copy(&token, &progress_suffix) {
                Ok(Some(request)) => request,
                Ok(None) => return,
                Err(_) => {
                    drop(h);
                    copy_start_refused(&v);
                    return;
                }
            };
            v.set_notification_copy_busy(true);
            drop(h);
            let result = write(&v, &request);
            let mut h = hub.borrow_mut();
            let before = signature(&h);
            h.center.complete_copy(request, result);
            h.dirty |= before != signature(&h);
            drop(h);
            v.set_notification_copy_busy(false);
            project(&v);
        }
    });
}
fn dismiss(view: &MainWindow, id: u64) {
    let hub = hub(view);
    let mut h = hub.borrow_mut();
    let changed = h.center.clear_display(id);
    h.dirty |= changed;
    drop(h);
    project(view);
}
pub fn register(view: &MainWindow, app: &Rc<kouphonic::application::Application>) {
    let _ = hub(view);
    let weak = view.as_weak();
    view.on_notification_pending(move || {
        if let Some(view) = weak.upgrade() {
            redisplay_pending(&view);
        }
    });
    let weak = view.as_weak();
    view.on_notification_dismiss(move |id| {
        if let (Some(v), Ok(id)) = (weak.upgrade(), id.parse())
            && v.get_notification_interactive()
        {
            dismiss(&v, id);
        }
    });
    register_copy(view);
    let weak = view.as_weak();
    let a = app.clone();
    view.on_notification_action(move |id, token| {
        if let Some(v) = weak.upgrade()
            && v.get_notification_interactive()
        {
            let h = hub(&v);
            let action = notification_binding::captured_action(&h.borrow().center, &id, &token);
            if let Some(action) = action {
                if matches!(action, Action::AcknowledgeExit(_)) {
                    v.invoke_acknowledge_exit();
                } else if matches!(action, Action::ApplyAudio(_) | Action::ApplyEq(_)) {
                    use kouphonic::application::CommandAdmission;
                    if !v.get_ready() || v.get_closing() {
                        return;
                    }
                    let (result, label) = match action {
                        Action::ApplyAudio(target) => (a.try_apply_audio(target), "Audio settings"),
                        Action::ApplyEq(target) => (a.try_apply_eq(target), "EQ settings"),
                        _ => unreachable!(),
                    };
                    match result {
                        Ok(()) | Err(CommandAdmission::Superseded | CommandAdmission::Closed) => (),
                        Err(error) => report(&v, Owner::Feedback,
                            format!("{label} could not be applied. Try again when playback is ready ({error:?}).")),
                    }
                } else if let Action::CancelThumbnailFill(operation) = action {
                    if !v.get_ready() || v.get_closing() {
                        return;
                    }
                    let control = h.borrow().thumbnail_control.upgrade();
                    if let Some(control) = control {
                        control.cancel_fill(operation);
                        thumbnail_fill(&v, Some(&control));
                    }
                } else if let Some(intent) = notification_binding::read_intent(action) {
                    if let Err(e) = a.try_library_read(intent) {
                        report(
                            &v,
                            Owner::Feedback,
                            format!("Library action rejected: {e:?}"),
                        );
                    }
                }
            }
        }
    });
    let weak = view.as_weak();
    let a = app.clone();
    view.on_maintenance_force(move |token| {
        if let (Some(v), Ok(n)) = (weak.upgrade(), token.parse())
            && let Err(e) = a.try_library_read(notification_binding::LibraryReadIntent::ForceAll(
                notification_binding::SavedRegistryToken(n),
            ))
        {
            report(
                &v,
                Owner::Feedback,
                format!("Library refresh rejected: {e:?}"),
            );
        }
    });
    let weak = view.as_weak();
    let a = app.clone();
    view.on_maintenance_cancel(move |token| {
        if let (Some(v), Ok(n)) = (weak.upgrade(), token.parse())
            && let Err(e) = a.try_library_read(notification_binding::LibraryReadIntent::Cancel(n))
        {
            report(
                &v,
                Owner::Feedback,
                format!("Library cancellation rejected: {e:?}"),
            );
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_progress_is_in_the_top_area_alongside_manual_metadata_apply() {
        let view = super::super::tests::isolated_component();
        let mut snapshot = kouphonic::application::ApplicationSnapshot::default();
        snapshot.library_read.pending_fields = Some(1);
        snapshot.library_read.pending_token = notification_binding::PendingToken(7);
        snapshot.import.request_id = 1;
        snapshot.import.status = ImportStatus::Scanning;
        present(&view, &snapshot);
        let import = view.get_notification_rows().row_data(0).unwrap();
        assert!(import.text.starts_with("Adding to the library"));
        let pending = view.get_notification_rows().row_data(1).unwrap();
        assert_eq!(pending.action_token, "apply:7");

        snapshot.import.status = ImportStatus::Completed;
        snapshot.import.committed = 3;
        snapshot.import.retired = true;
        present(&view, &snapshot);
        let complete = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(complete.id, import.id);
        assert!(complete.text.contains("3 committed"));

        snapshot.sources.removal_progress = Some(SourceRemovalProgress::Removing(2));
        present(&view, &snapshot);
        let removal = view.get_notification_rows().row_data(0).unwrap();
        assert!(removal.text.starts_with("Removing source"));
        snapshot.sources.removal_progress = Some(SourceRemovalProgress::Completed {
            request: 2,
            deleted_tracks: 3,
        });
        present(&view, &snapshot);
        let complete = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(complete.id, removal.id);
        assert!(complete.text.ends_with("3."));
        assert_eq!(view.get_notification_rows().row_data(2).unwrap().action_token, "apply:7");
    }
    #[test]
    fn thumbnail_notice_keeps_its_row_and_disables_the_captured_cancel_while_stopping() {
        let view = super::super::tests::isolated_component();
        let owner = hub(&view);
        let progress = background::Progress { operation: 3, checked: 2, stopping: false };
        update_thumbnail_fill(&mut owner.borrow_mut(), Some(progress));
        project(&view);
        assert_eq!(view.get_thumbnail_notification_count(), " · 2 tracks checked");
        let first = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(first.text, "Creating thumbnail cache");
        assert_eq!(first.action, "Cancel");
        assert_eq!(
            notification_binding::captured_action(&owner.borrow().center, &first.id, &first.action_token),
            Some(Action::CancelThumbnailFill(3)),
        );

        let model = view.get_notification_rows();
        {
            let mut h = owner.borrow_mut();
            update_thumbnail_fill(&mut h, Some(background::Progress { checked: 4, ..progress }));
            project_thumbnail_count(&view, &h);
        }
        project(&view);
        assert_eq!(view.get_notification_rows(), model);
        assert_eq!(view.get_thumbnail_notification_count(), " · 4 tracks checked");
        drop(model);

        let copied = Rc::new(RefCell::new(String::new()));
        let sink = copied.clone();
        register_copy_with_writer(&view, move |_, request| {
            request.text.as_ref().clone_into(&mut sink.borrow_mut());
            Ok(())
        });
        view.invoke_notification_copy(format!("{}:{}", first.id, first.generation).into());
        assert_eq!(&*copied.borrow(), "Creating thumbnail cache · 4 tracks checked");

        update_thumbnail_fill(&mut owner.borrow_mut(), Some(background::Progress { checked: 4, stopping: true, ..progress }));
        project(&view);
        let waiting = view.get_notification_rows().row_data(0).unwrap();
        assert_eq!(waiting.id, first.id);
        assert_eq!(waiting.text, "Stopping thumbnail cache creation");
        assert_eq!(waiting.action, "Waiting for retirement");
        assert_eq!(
            notification_binding::captured_action(&owner.borrow().center, &first.id, &first.action_token),
            None,
        );

        update_thumbnail_fill(&mut owner.borrow_mut(), None);
        project(&view);
        assert_eq!(view.get_notification_rows().row_count(), 0);
    }
    #[test]
    fn library_retry_presentation_failure_flood_keeps_reasons_and_separate_actions_bounded() {
        use notification_binding::*;
        let view = super::super::tests::isolated_component();
        let mut snapshot = kouphonic::application::ApplicationSnapshot::default();
        snapshot.library_read = LibraryReadView {
            saved_token: SavedRegistryToken(17),
            pending_token: PendingToken(19),
            retained_work_token: Some(RetainedWorkToken(11)),
            pending_roots: 7,
            remaining_roots: 2,
            remaining_objects: 100_000,
            ..Default::default()
        };
        for request in 1..=1000 {
            snapshot.library_read.terminal_failure = Some((request,
                format!("Library read {request} incomplete: SourceIo; Metadata; 音楽").into()));
            present(&view, &snapshot);
        }
        let owner = hub(&view);
        {
            let h = owner.borrow();
            assert_eq!(h.center.entries().len(), 14);
            assert_eq!(h.center.suppressed(), 988);
            assert!(h.center.charged_bytes() <= notifications::RETAINED_BYTES);
            assert_eq!(h.center.error_message(),
                "Library read 1000 incomplete: SourceIo; Metadata; 音楽");
            let apply = h.center.entries().iter().find(|e| e.owner == Owner::PendingApply).unwrap();
            let retry = h.center.entries().iter().find(|e| e.owner == Owner::RetainedRetry).unwrap();
            assert_eq!(apply.text.as_ref(), "Pending library settings: unknown fields; 7 registrations.");
            assert_eq!(apply.action, Action::Apply(19));
            assert!(retry.text.starts_with("Library work remains: 2 registrations; 100000 objects."));
            assert_eq!(retry.action, Action::Retry { retained: 11, saved: 17 });
        }
        snapshot.library_read.pending_roots = 9;
        present(&view, &snapshot);
        let h = owner.borrow();
        assert!(h.center.entries().iter().find(|e| e.owner == Owner::PendingApply).unwrap()
            .text.contains("9 registrations"), "Pending-root-only changes invalidate projection");
        assert_eq!(h.center.suppressed(), 988, "Polling is not another failure occurrence");
    }
    #[test]
    fn notification_dispatch_full_capacity_promotion_preserves_unrelated_errors() {
        let view = super::super::tests::isolated_component();
        let mut snapshot = kouphonic::application::ApplicationSnapshot::default();
        let error: Arc<str> = "Promoted maintenance error 音楽".into();
        // Admit an unrelated error first so overflow would evict it, rather
        // than accidentally removing the alias that promotion must retire.
        report(&view, Owner::Queue, "Oldest unrelated error");
        snapshot.library_read.error = Some(error.clone());
        present(&view, &snapshot);
        for n in 1..=10 {
            report(&view, Owner::Queue, format!("Unrelated error {n}"));
        }
        let owner = hub(&view);
        let unrelated: Vec<_> = {
            let h = owner.borrow();
            assert_eq!(h.center.entries().len(), 12);
            assert_eq!(h.center.suppressed(), 0);
            h.center
                .entries()
                .iter()
                .filter(|e| e.owner == Owner::Queue)
                .map(|e| (e.id, e.event, e.generation, e.text.clone()))
                .collect()
        };
        assert_eq!(unrelated.len(), 11);

        snapshot.library_read.terminal_failure = Some((31, error.clone()));
        present(&view, &snapshot);
        {
            let h = owner.borrow();
            assert_eq!(
                h.center.suppressed(),
                0,
                "promotion replaces its alias without overflow"
            );
            assert_eq!(h.center.entries().len(), 12);
            assert!(!h.center.entries().iter().any(|e| e.owner == Owner::MaintenanceError));
            let history: Vec<_> = h.center
                .entries()
                .iter()
                .filter(|e| e.owner == Owner::MaintenanceHistory)
                .collect();
            assert_eq!(history.len(), 1);
            assert_eq!((history[0].event, history[0].generation), (31, 0));
            assert_eq!(history[0].text.as_ref(), error.as_ref());
            let remaining: Vec<_> = h.center
                .entries()
                .iter()
                .filter(|e| e.owner == Owner::Queue)
                .map(|e| (e.id, e.event, e.generation, e.text.clone()))
                .collect();
            assert_eq!(
                remaining,
                unrelated,
                "all original identities/text/order survive promotion"
            );
        }
        let revision = owner.borrow().center.revision();
        for _ in 0..1000 {
            present(&view, &snapshot);
        }
        assert_eq!(owner.borrow().center.revision(), revision);
        assert_eq!(owner.borrow().center.suppressed(), 0);
    }

    #[test]
    fn notification_dispatch_terminal_provenance_reconciles_unchanged_error() {
        let view = super::super::tests::isolated_component();
        let mut snapshot = kouphonic::application::ApplicationSnapshot::default();
        let error: Arc<str> = "Original maintenance error 音楽".into();
        snapshot.library_read.error = Some(error.clone());
        present(&view, &snapshot);
        let owner = hub(&view);
        assert_eq!(owner.borrow().center.entries().len(), 1);
        assert_eq!(
            owner.borrow().center.entries()[0].owner,
            Owner::MaintenanceError
        );

        // Terminal provenance alone changes: counters and raw error stay equal.
        snapshot.library_read.terminal_failure = Some((7, error.clone()));
        present(&view, &snapshot);
        {
            let h = owner.borrow();
            assert_eq!(
                h.center.entries().len(),
                1,
                "terminal history replaces its active alias"
            );
            assert_eq!(h.center.entries()[0].owner, Owner::MaintenanceHistory);
            assert_eq!(h.center.entries()[0].text.as_ref(), error.as_ref());
        }
        let revision = owner.borrow().center.revision();
        view.hide().unwrap();
        for _ in 0..1000 {
            present(&view, &snapshot);
        }
        assert_eq!(owner.borrow().center.revision(), revision);

        // A different terminal allocation with equal text cannot suppress this
        // original active occurrence; raw text equality grants no provenance.
        snapshot.library_read.terminal_failure = Some((8, Arc::from(error.as_ref())));
        present(&view, &snapshot);
        let h = owner.borrow();
        assert_eq!(
            h.center.entries().iter().filter(|e| e.owner == Owner::MaintenanceHistory).count(),
            2
        );
        assert_eq!(
            h.center.entries().iter().filter(|e| e.owner == Owner::MaintenanceError).count(),
            1
        );
        assert_eq!(h.center.error_message(), error.as_ref());
    }

    #[test]
    fn notification_dispatch_terminal_removal_restores_active_error_without_reviving_history() {
        let view = super::super::tests::isolated_component();
        let mut snapshot = kouphonic::application::ApplicationSnapshot::default();
        let error: Arc<str> = "Retained error".into();
        snapshot.library_read.error = Some(error.clone());
        snapshot.library_read.terminal_failure = Some((9, error));
        present(&view, &snapshot);
        let owner = hub(&view);
        let history = owner.borrow().center.entries()[0].id;
        dismiss(&view, history);
        snapshot.library_read.terminal_failure = None;
        present(&view, &snapshot);
        {
            let h = owner.borrow();
            assert_eq!(
                h.center.entries().len(),
                1,
                "the still-current active error becomes eligible"
            );
            assert_eq!(h.center.entries()[0].owner, Owner::MaintenanceError);
        }
        let revision = owner.borrow().center.revision();
        let active = owner.borrow().center.entries()[0].id;
        dismiss(&view, active);
        for _ in 0..1000 {
            present(&view, &snapshot);
        }
        assert_eq!(owner.borrow().center.revision(), revision + 1);
        assert!(owner.borrow().center.entries().is_empty());
    }

    #[test]
    fn notification_orchestration_stale_dismiss_and_resolution_keep_projection() {
        let view = super::super::tests::isolated_component();
        let receipt = report_tracked(&view, Owner::Feedback, "Dismissed callback");
        let row = view.get_notification_rows().row_data(0).unwrap();
        let id = row.id.parse().unwrap();
        dismiss(&view, id);
        let empty = view.get_notification_rows();
        assert_eq!(empty.row_count(), 0);
        dismiss(&view, id);
        dismiss(&view, u64::MAX);
        resolve_callback(&view, Owner::Feedback);
        resolve_receipt(&view, receipt);
        assert!(std::ptr::eq(
            empty.as_any(),
            view.get_notification_rows().as_any()
        ));
        assert_eq!(
            hub(&view).borrow().callbacks.0[Owner::Feedback as usize],
            None
        );
        report(&view, Owner::Queue, "New real error");
        assert_eq!(view.get_notification_error(), "New real error");
    }
    #[test]
    fn notification_orchestration_successful_copy_retains_pending_publication() {
        let view = super::super::tests::isolated_component();
        register_copy_with_writer(&view, |_, _| Ok(()));
        report(&view, Owner::Source, "First");
        let first = view.get_notification_rows();
        report(&view, Owner::Queue, "Second");
        let second = view.get_notification_rows();
        report(&view, Owner::Audio, "Third");
        assert!(hub(&view).borrow().dirty);
        let row = second.row_data(0).unwrap();
        view.invoke_notification_copy(format!("{}:{}", row.id, row.generation).into());
        assert!(hub(&view).borrow().dirty);
        assert_eq!(view.get_notification_rows().row_count(), 2);
        drop(first);
        project(&view);
        assert_eq!(view.get_notification_rows().row_count(), 3);
        assert_eq!(view.get_notification_error(), "Third");
        assert!(!hub(&view).borrow().dirty);
    }
    #[test]
    fn notification_orchestration_long_shutdown_poll_preserves_identity_and_action() {
        let view = super::super::tests::isolated_component();
        let text = "Close failure 音楽 😀 ".repeat(400);
        shutdown(&view, &text, false);
        let first = view.get_notification_rows();
        let row = first.row_data(0).unwrap();
        let owner = hub(&view);
        let revision = owner.borrow().center.revision();
        for _ in 0..20 {
            shutdown(&view, &text, false);
        }
        assert_eq!(owner.borrow().center.revision(), revision);
        assert_eq!(view.get_notification_rows().row_data(0).unwrap().id, row.id);
        shutdown(&view, &text, true);
        let h = owner.borrow();
        let entry = &h.center.entries()[0];
        assert_eq!(entry.id.to_string(), row.id.as_str());
        assert_eq!(entry.action, Action::AcknowledgeExit(1));
        assert_eq!(entry.severity, Severity::Error);
        assert!(entry.text.ends_with('…'));
        assert!(entry.text.len() <= notifications::MAX_TEXT);
    }
    #[test]
    fn notification_orchestration_successful_copy_keeps_model_slot_for_next_error() {
        let view = super::super::tests::isolated_component();
        let copied = Rc::new(RefCell::new(Vec::new()));
        let sink = copied.clone();
        register_copy_with_writer(&view, move |_, request| {
            sink.borrow_mut().push(request.text.to_string());
            Ok(())
        });
        report(&view, Owner::Source, "Exact error 音楽\r\n  text");
        let first = view.get_notification_rows();
        let row = first.row_data(0).unwrap();
        view.invoke_notification_copy(format!("{}:{}", row.id, row.generation).into());
        assert_eq!(&*copied.borrow(), &["Exact error 音楽\r\n  text"]);
        assert!(std::ptr::eq(
            first.as_any(),
            view.get_notification_rows().as_any()
        ));
        assert!(!view.get_notification_copy_busy());
        report(&view, Owner::Queue, "Next real error");
        assert_eq!(view.get_notification_rows().row_count(), 2);
        assert_eq!(view.get_notification_error(), "Next real error");
        assert_eq!(first.row_data(0).unwrap().text, row.text);
    }
    #[test]
    fn completed_tuple_notice_is_info_dismisses_once_and_cannot_hide_transport_error() {
        let v = super::super::tests::isolated_component();
        interruption_occurrence(
            &v,
            35,
            "Playback briefly interrupted to change the output format for the next track.",
        );
        assert!(v.get_error_message().is_empty());
        let owner = hub(&v);
        let first = {
            let h = owner.borrow();
            let notice = h
                .center
                .entries()
                .iter()
                .find(|e| e.owner == Owner::PlaybackInterruption)
                .unwrap();
            assert_eq!(notice.severity, Severity::Info);
            assert_eq!(notice.action, Action::None);
            notice.id
        };
        owner.borrow_mut().center.clear_display(first);
        interruption_occurrence(
            &v,
            35,
            "Playback briefly interrupted to change the output format for the next track.",
        );
        assert!(
            !owner
                .borrow()
                .center
                .entries()
                .iter()
                .any(|e| e.owner == Owner::PlaybackInterruption)
        );
        let error: Arc<str> = "Output teardown failed; close and restart.".into();
        transport(&v, 99, Some(&error));
        interruption_occurrence(
            &v,
            36,
            "Playback briefly interrupted to change the output format for the next track.",
        );
        // Inspect canonical state independently of bounded delayed model publication.
        let h = owner.borrow();
        assert_eq!(h.center.error_message(), error.as_ref());
        assert!(
            h.center
                .entries()
                .iter()
                .any(|e| e.owner == Owner::Transport && e.severity == Severity::Error)
        );
        assert!(
            h.center
                .entries()
                .iter()
                .any(|e| e.owner == Owner::PlaybackInterruption
                    && e.severity == Severity::Info
                    && e.generation == 36)
        );
    }
    #[test]
    fn notification_repair_fixed_metadata_envelopes_cover_actual_owner_types() {
        // Rc/RefCell header, budget counters and original center lease are
        // bounded along with the actual Hub record, not charged as zero bytes.
        let center = std::mem::size_of::<Hub>() + 192;
        let model = std::mem::size_of::<Rows>() + std::mem::size_of::<NotificationRows>() + 256;
        println!("fixed owner bytes={center}, generation metadata bytes={model}");
        assert!(center <= notifications::CENTER_METADATA_BYTES);
        assert!(model <= notification_binding::GENERATION_METADATA_BYTES);
    }
    #[test]
    fn notification_repair_refusal_retains_visible_error_and_retries_after_original_release() {
        let v = super::super::tests::isolated_component();
        report(&v, Owner::Source, "First error 音楽\r\n  exact text");
        let first = v.get_notification_rows();
        let clone = first.clone();
        let first_row = first.row_data(0).unwrap();
        report(&v, Owner::Queue, "Second real error");
        let second = v.get_notification_rows();
        assert_eq!(second.row_count(), 2);
        report(&v, Owner::Audio, "Third real error");
        assert_eq!(v.get_notification_rows().row_count(), 2);
        assert_eq!(v.get_notification_error(), "Second real error");
        assert_eq!(
            hub(&v).borrow().center.entries().len(),
            3,
            "no error lost on display refusal"
        );
        drop(first);
        project(&v);
        assert_eq!(v.get_notification_rows().row_count(), 2);
        drop(clone);
        project(&v);
        assert_eq!(v.get_notification_rows().row_count(), 3);
        assert_eq!(v.get_notification_error(), "Third real error");
        // Center admission, rather than an old visible model, governs actions.
        let h = hub(&v);
        h.borrow_mut()
            .center
            .clear_display(first_row.id.parse().unwrap());
        assert!(
            h.borrow()
                .center
                .capture_menu(first_row.id.parse().unwrap(), 0)
                .is_none()
        );
        assert!(
            notification_binding::captured_action(&h.borrow().center, &first_row.id, "apply:1")
                .is_none()
        );
        assert_eq!(
            second.row_count(),
            2,
            "immutable prior generation remains readable"
        );
        copy_start_refused(&v);
        assert!(
            h.borrow()
                .center
                .entries()
                .iter()
                .any(|e| e.owner == Owner::Feedback),
            "copy admission refusal remains visible evidence, not silently discarded"
        );
    }
    #[test]
    fn integration_review_shutdown_replacement_rejects_stale_copy_identity() {
        let view = super::super::tests::isolated_component();
        shutdown(&view, "Preserved close failure", false);
        let held = view.get_notification_rows();
        let old = held.row_data(0).unwrap();
        shutdown(&view, "Final shutdown failure", true);
        let h = hub(&view);
        let mut h = h.borrow_mut();
        assert!(
            h.center
                .capture_menu(old.id.parse().unwrap(), old.generation.parse().unwrap())
                .is_none()
        );
        let replacement = h
            .center
            .entries()
            .iter()
            .find(|e| e.owner == Owner::Shutdown)
            .unwrap();
        assert_ne!(replacement.id.to_string(), old.id.as_str());
        assert_eq!(replacement.action, Action::AcknowledgeExit(1));
        let id = replacement.id;
        let menu = h.center.capture_menu(id, replacement.generation).unwrap();
        let copy = h.center.begin_copy(&menu).unwrap();
        assert_eq!(copy.text.as_ref(), "Final shutdown failure");
        assert!(h.center.complete_copy(copy, Ok(())));
        drop(menu);
        drop(h);
        assert_eq!(held.row_data(0).unwrap().text, "Preserved close failure");
        drop(held);
        project(&view);
        assert_eq!(
            view.get_notification_rows().row_data(0).unwrap().id,
            id.to_string()
        );
        shutdown(&view, "Final shutdown failure", true);
        assert_eq!(
            view.get_notification_rows().row_data(0).unwrap().id,
            id.to_string()
        );
    }
    #[test]
    fn settings_library_integration_notifications_retain_projection_and_captured_clipboard_identity()
     {
        let v = super::super::tests::isolated_component();
        let transport_error: Arc<str> = "Same error".into();
        transport(&v, 1, Some(&transport_error));
        let held = v.get_notification_rows();
        let first = held.row_data(0).unwrap();
        report(&v, Owner::Queue, "Queue error");
        assert_eq!(
            v.get_notification_rows().row_count(),
            2,
            "one admitted successor replaces the visible list without an empty frame"
        );
        drop(held);
        project(&v);
        assert_eq!(v.get_notification_rows().row_count(), 2);
        let hub = hub(&v);
        let mut h = hub.borrow_mut();
        let menu = h.center.capture_menu(first.id.parse().unwrap(), 0).unwrap();
        h.center.clear_display(first.id.parse().unwrap());
        h.center.publish(
            Owner::Feedback,
            80,
            0,
            Severity::Error,
            "Newer error",
            Action::None,
        );
        let copy = h.center.begin_copy(&menu).unwrap();
        assert_eq!(copy.text.as_ref(), "Same error");
        assert!(h.center.complete_copy(copy, Ok(())));
        drop(menu);
        h.dirty = true;
        drop(h);
        project(&v);
        transport(&v, 999, Some(&transport_error));
        assert_eq!(
            hub.borrow()
                .center
                .entries()
                .iter()
                .filter(|e| e.owner == Owner::Transport)
                .count(),
            0,
            "unchanged Arc stays dismissed across unrelated database updates"
        );
        let replacement: Arc<str> = "Same error".into();
        transport(&v, 999, Some(&replacement));
        assert_eq!(
            hub.borrow()
                .center
                .entries()
                .iter()
                .filter(|e| e.owner == Owner::Transport)
                .count(),
            1
        );
    }
    #[test]
    fn settings_library_integration_top_actions_and_bottom_force_use_saved_owner_tokens() {
        use notification_binding::*;
        let v = super::super::tests::isolated_component();
        let mut s = kouphonic::application::ApplicationSnapshot::default();
        s.library_read = LibraryReadView {
            saved_token: SavedRegistryToken(17),
            pending_token: PendingToken(19),
            retained_work_token: Some(RetainedWorkToken(11)),
            pending_fields: Some(2),
            remaining_roots: 1,
            ..Default::default()
        };
        present(&v, &s);
        assert_eq!(v.get_maintenance_saved(), "17");
        let h = hub(&v);
        let h = h.borrow();
        let apply = h
            .center
            .entries()
            .iter()
            .find(|e| e.owner == Owner::PendingApply)
            .unwrap();
        let retry = h
            .center
            .entries()
            .iter()
            .find(|e| e.owner == Owner::RetainedRetry)
            .unwrap();
        assert_eq!(
            read_intent(apply.action),
            Some(LibraryReadIntent::ApplyPending(PendingToken(19)))
        );
        assert_eq!(
            read_intent(retry.action),
            Some(LibraryReadIntent::RetryRemaining(
                RetainedWorkToken(11),
                SavedRegistryToken(17)
            ))
        );
        let dismissed = apply.id;
        drop(h);
        {
            let h = hub(&v);
            let mut h = h.borrow_mut();
            h.center.clear_display(dismissed);
            h.dirty = true;
        }
        present(&v, &s);
        assert!(
            !hub(&v)
                .borrow()
                .center
                .entries()
                .iter()
                .any(|e| e.owner == Owner::PendingApply)
        );
        redisplay_pending(&v);
        present(&v, &s);
        {
            let h = hub(&v);
            let h = h.borrow();
            let apply = h
                .center
                .entries()
                .iter()
                .find(|e| e.owner == Owner::PendingApply)
                .unwrap();
            assert_ne!(apply.id, dismissed);
            assert_eq!(apply.action, Action::Apply(19));
        }
        s.library_read.active_id = Some(7);
        s.library_read.phase = LibraryReadPhase::Reading;
        present(&v, &s);
        let h = hub(&v);
        let h = h.borrow();
        let progress = h
            .center
            .entries()
            .iter()
            .find(|e| e.owner == Owner::Maintenance)
            .unwrap();
        let id = progress.id;
        assert_eq!(progress.action, Action::Cancel(7));
        drop(h);
        s.library_read.committed_progress = 5;
        present(&v, &s);
        assert_eq!(
            hub(&v)
                .borrow()
                .center
                .entries()
                .iter()
                .find(|e| e.owner == Owner::Maintenance)
                .unwrap()
                .id,
            id
        );
        s.library_read.phase = LibraryReadPhase::WaitingForRetirement;
        present(&v, &s);
        assert!(v.get_maintenance_retiring());
        assert_eq!(
            hub(&v)
                .borrow()
                .center
                .entries()
                .iter()
                .find(|e| e.owner == Owner::Maintenance)
                .unwrap()
                .action,
            Action::Waiting(7)
        );
    }
    #[test]
    fn focus_copy_registered_callback_reports_real_missing_clipboard_owner_without_ack() {
        let v = super::super::tests::isolated_component();
        register_copy(&v);
        shutdown(&v, "Exact shutdown error 音楽\r\n  x  y", true);
        let row = v.get_notification_rows().row_data(0).unwrap();
        let acknowledged = Rc::new(std::cell::Cell::new(0));
        let count = acknowledged.clone();
        v.on_acknowledge_exit(move || count.set(count.get() + 1));
        v.invoke_notification_copy(format!("{}:{}", row.id, row.generation).into());
        assert!(!v.get_notification_copy_busy());
        assert_eq!(acknowledged.get(), 0);
        let h = hub(&v);
        let h = h.borrow();
        assert_eq!(
            h.center
                .entries()
                .iter()
                .find(|e| e.owner == Owner::Shutdown)
                .unwrap()
                .action,
            Action::AcknowledgeExit(1)
        );
        assert!(
            h.center
                .entries()
                .iter()
                .any(|e| e.owner == Owner::Clipboard
                    && e.text.as_ref() == "Clipboard owner window is unavailable")
        );
        let len = h.center.entries().len();
        drop(h);
        v.invoke_notification_copy("999:999".into());
        assert_eq!(hub(&v).borrow().center.entries().len(), len);
    }

    #[test]
    fn retired_notification_returns_keyboard_focus_to_open_popup() {
        use slint::platform::Key;
        let view = super::super::tests::isolated_component();
        view.set_ready(true);
        view.set_motion_speed_index(3);
        view.window().set_size(slint::LogicalSize::new(624., 441.));
        view.show().unwrap();
        view.set_eq_visible(true);
        view.set_eq_dialog(3);
        let settle = || {
            for _ in 0..3 {
                slint::platform::update_timers_and_animations();
                view.window().take_snapshot().unwrap();
            }
        };
        settle();
        for explicit_dismiss in [false, true] {
            assert!(setting_result(&view, Owner::Audio, Severity::Info, "Test notice").is_some());
            settle();
            assert!(view.get_eq_dialog_name_focused());
            super::super::tests::key(&view, Key::F6);
            settle();
            let id = view.get_focused_notification_id().parse::<u64>().unwrap();

            if explicit_dismiss {
                dismiss(&view, id);
            } else {
                resolve_callback(&view, Owner::Audio);
            }
            settle();
            assert_eq!(view.get_notification_rows().row_count(), 0);
            assert_eq!(view.get_eq_dialog(), 3);
            assert!(view.get_eq_dialog_name_focused());
        }
        view.hide().unwrap();
    }

    #[test]
    fn notification_revoked_playback_action_returns_focus_through_the_same_row() {
        use kouphonic::application::AudioApplyTarget;
        use slint::platform::Key;
        let view = super::super::tests::isolated_component();
        let key = |event| super::super::tests::key(&view, event);
        let settle = || {
            for _ in 0..3 {
                slint::platform::update_timers_and_animations();
                view.window().take_snapshot().unwrap();
            }
        };
        view.set_ready(true);
        view.set_section(2);
        view.invoke_choose_settings_category(1);
        view.window().set_size(slint::LogicalSize::new(624., 700.));
        view.show().unwrap();
        settle();
        let receipt = setting_result_with_action(
            &view,
            Owner::Audio,
            Severity::Info,
            "Saved playback preferences.",
            Action::ApplyAudio(AudioApplyTarget {
                revision: 2, generation: 3, source_session: 4, transport_action: 5,
            }),
        ).unwrap();
        view.invoke_focus_settings_field(1);
        settle();
        key(Key::F6);
        key(Key::Tab); // Apply now.
        let id = view.get_focused_notification_id().parse::<u64>().unwrap();
        update_setting_result(&view, receipt, "Applying playback preferences…", Action::None);
        settle();
        assert_eq!(view.get_focused_notification_id(), id.to_string());
        let dismissed = Rc::new(std::cell::Cell::new(false));
        let sink = dismissed.clone();
        view.on_notification_dismiss(move |_| sink.set(true));
        key(Key::Tab); // From the replacement message to Dismiss.
        key(Key::Return);
        assert!(dismissed.get());
        dismiss(&view, id);
        settle();
        assert_eq!(view.get_settings_focused_field(), 1);
        view.hide().unwrap();
    }

    #[test]
    fn notification_keyboard_reading_survives_an_unrelated_publication() {
        use slint::platform::Key;
        use slint::private_unstable_api::re_exports::{ComplexText, ItemRc, WindowInner};
        use std::ops::ControlFlow;

        let view = super::super::tests::isolated_component();
        let key = |event| super::super::tests::key(&view, event);
        let settle = || {
            for _ in 0..3 {
                slint::platform::update_timers_and_animations();
                view.window().take_snapshot().unwrap();
            }
        };
        let message_x = |message: &str| {
            let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
            let found = root.visit_descendants(|item| {
                if item.is_visible()
                    && item.downcast::<ComplexText>()
                        .is_some_and(|text| text.as_pin_ref().text() == message)
                {
                    return ControlFlow::Break(item.geometry().origin.x);
                }
                ControlFlow::Continue(())
            });
            found.expect("visible notice text")
        };
        view.set_ready(true);
        view.set_eq_visible(true);
        view.window().set_size(slint::LogicalSize::new(624., 700.));
        view.show().unwrap();
        let message = "EQ saved. Live update exceeds the resource limit. ".repeat(6);
        let receipt = setting_result(&view, Owner::EqualizerApply, Severity::Info, &message).unwrap();
        settle();
        key(Key::F6);
        key(Key::End);
        settle();
        let end = message_x(&message);
        assert!(end < 0.);

        report(&view, Owner::Feedback, "An unrelated notice changed.");
        settle();
        assert_eq!(message_x(&message), end);
        key(Key::LeftArrow);
        assert!(message_x(&message) > end);
        key(Key::Home);
        assert_eq!(message_x(&message), 0.);
        key(Key::RightArrow);
        assert!(message_x(&message) < 0.);

        let changed = format!("New EQ result. {message}");
        update_setting_result(&view, receipt, &changed, Action::None);
        settle();
        assert_eq!(message_x(&changed), 0.);
        view.hide().unwrap();
    }

    #[test]
    fn focus_copy_real_publication_keeps_occurrence_without_stealing_other_focus() {
        use slint::platform::{Key, PointerEventButton, WindowEvent};
        const EXACT: &str = "Focused error A 音楽 😀\r\n  x  y\nlast  ";
        fn settle(v: &MainWindow) {
            for _ in 0..3 {
                slint::platform::update_timers_and_animations();
                v.window().take_snapshot().unwrap();
            }
        }
        fn key(v: &MainWindow, text: slint::SharedString) {
            v.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            v.window().dispatch_event(WindowEvent::KeyReleased { text });
            slint::platform::update_timers_and_animations();
        }
        fn copy(v: &MainWindow) {
            v.window().dispatch_event(WindowEvent::KeyPressed {
                text: Key::Control.into(),
            });
            key(v, "c".into());
            v.window().dispatch_event(WindowEvent::KeyReleased {
                text: Key::Control.into(),
            });
            settle(v);
        }
        fn click(v: &MainWindow, y: f32) {
            let position = slint::LogicalPosition::new(20., y);
            v.window().dispatch_event(WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            });
            v.window().dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
            settle(v);
        }
        let v = super::super::tests::isolated_component();
        v.set_ready(true);
        v.set_fields_available(true);
        v.set_motion_speed_index(3);
        v.window().set_size(slint::PhysicalSize::new(1144, 700));
        v.show().unwrap();
        v.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        let copied = Rc::new(RefCell::new(Vec::<String>::new()));
        let sink = copied.clone();
        register_copy_with_writer(&v, move |_, request| {
            sink.borrow_mut().push(request.text.to_string());
            Ok(())
        });
        let info = "Settings saved 音楽 😀";
        setting_result(&v, Owner::Audio, Severity::Info, info);
        settle(&v);
        click(&v, 16.);
        copy(&v);
        assert_eq!(&*copied.borrow(), &[info]);
        copied.borrow_mut().clear();
        resolve_callback(&v, Owner::Audio);
        settle(&v);

        shutdown(&v, EXACT, true);
        settle(&v);
        let a = v.get_notification_rows().row_data(0).unwrap();
        let old_token = format!("{}:{}", a.id, a.generation);
        drop(a);
        click(&v, 16.);
        copy(&v);
        assert_eq!(
            &*copied.borrow(),
            &[EXACT],
            "keyboard precondition reaches the real registered copy callback"
        );
        copied.borrow_mut().clear();
        click(&v, 16.);
        report(&v, Owner::Queue, "Unrelated B");
        settle(&v);
        copy(&v);
        assert_eq!(
            &*copied.borrow(),
            &[EXACT],
            "C3: model replacement must preserve the focused occurrence A"
        );
        copy(&v);
        assert_eq!(
            copied.borrow().len(),
            2,
            "copy completion's own publication preserves focus too"
        );
        let actions = Rc::new(RefCell::new(Vec::new()));
        let sink = actions.clone();
        v.on_notification_action(move |id, token| {
            sink.borrow_mut().push((id.to_string(), token.to_string()))
        });
        click(&v, 16.);
        key(&v, Key::Tab.into());
        report(&v, Owner::Audio, "Unrelated C");
        settle(&v);
        copy(&v);
        assert_eq!(
            copied.borrow().len(),
            2,
            "publication must not return an Action's focus to the message"
        );
        key(&v, Key::Return.into());
        assert_eq!(
            &*actions.borrow(),
            &[(
                old_token.split(':').next().unwrap().to_string(),
                "ack:1".into()
            )]
        );
        let dismiss = Rc::new(RefCell::new(Vec::new()));
        let sink = dismiss.clone();
        v.on_notification_dismiss(move |id| sink.borrow_mut().push(id.to_string()));
        click(&v, 16.);
        key(&v, Key::Tab.into());
        key(&v, Key::Tab.into());
        report(&v, Owner::Source, "Unrelated D");
        settle(&v);
        copy(&v);
        assert_eq!(copied.borrow().len(), 2, "Dismiss keeps its own focus");
        key(&v, Key::Return.into());
        assert_eq!(&*dismiss.borrow(), &[old_token.split(':').next().unwrap()]);
        click(&v, 16.);
        v.set_section(2);
        v.set_settings_category(1);
        v.set_audio_exclusive(true);
        v.set_audio_fixed(true);
        settle(&v);
        v.invoke_focus_settings_rate();
        settle(&v);
        let edits = Rc::new(RefCell::new(Vec::new()));
        let sink = edits.clone();
        v.on_audio_edit(move |field, text| sink.borrow_mut().push((field, text.to_string())));
        report(&v, Owner::Library, "Unrelated editor publication");
        settle(&v);
        copy(&v);
        assert_eq!(
            copied.borrow().len(),
            2,
            "publication must not steal editor focus"
        );
        key(&v, "7".into());
        key(&v, Key::Return.into());
        assert!(
            edits.borrow().iter().any(|(_, text)| text.contains('7')),
            "the real rate editor retains keyboard input"
        );
        v.set_section(0);
        settle(&v);
        click(&v, 16.);
        shutdown(&v, "Replacement generation A2", true);
        settle(&v);
        copy(&v);
        assert_eq!(
            copied.borrow().len(),
            2,
            "a replacement generation must not inherit A's copy focus"
        );
        v.invoke_notification_copy(old_token.into());
        assert_eq!(
            copied.borrow().len(),
            2,
            "the old generation cannot acquire a clipboard request"
        );
        // B is now first. Its unrelated predecessors have been removed and the
        // fixed window still receives actual keyboard input through the root.
        click(&v, 16.);
        let id = v
            .get_notification_rows()
            .row_data(0)
            .unwrap()
            .id
            .parse::<u64>()
            .unwrap();
        let h = hub(&v);
        h.borrow_mut().center.clear_display(id);
        h.borrow_mut().dirty = true;
        project(&v);
        settle(&v);
        copy(&v);
        assert_eq!(
            copied.borrow().len(),
            2,
            "removed focus cannot fall through to the next row"
        );
        click(&v, 16.);
        for n in 0..16 {
            occurrence(
                &v,
                Owner::Queue,
                100 + n,
                0,
                &format!("Bounded new ordinary {n}"),
            );
            settle(&v);
        }
        copy(&v);
        assert_eq!(
            copied.borrow().len(),
            2,
            "eviction never grants another row the previous focus"
        );
        assert!(v.get_notification_rows().row_count() <= notifications::MAX_ENTRIES);
        assert!(!v.get_notification_copy_busy());
        v.hide().unwrap();
    }
}
