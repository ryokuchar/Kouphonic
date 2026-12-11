//! One bounded editor draft and one bounded selected-track page.
use super::{
    ArtistSelectorRow, DisplayState, MainWindow, finish_action_feedback_text, send,
    notification_root::setting_result, notifications::{Owner, Severity},
};
use kouphonic::application::{Application, ApplicationSnapshot, Command};
use kouphonic::metadata::text::{Family, FieldId, TypedValue, ValueWarning};
use kouphonic::settings::{
    MetadataSettings,
    metadata::{ArtistSelector, NativeFamily},
};
use slint::{ComponentHandle, Model, ModelRc, SharedString};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[path = "ui/details_text.rs"]
pub(crate) mod details_text;
#[path = "ui/details_width.rs"]
mod details_width;
#[cfg(test)]
#[path = "../dev/tests/metadata_display_information.rs"]
mod display_information_tests;
#[path = "ui/metadata_priority.rs"]
mod priority;
#[cfg(test)]
#[path = "../dev/tests/settings_priority.rs"]
mod settings_priority_tests;

#[derive(PartialEq, Eq)]
struct SaveKey {
    request: u64,
    pending: bool,
    submitted: Option<u64>,
    message: Arc<str>,
}
#[derive(PartialEq, Eq)]
struct RefreshKey {
    request: u64,
    mapping: u64,
    saved: u64,
    status: kouphonic::import::ImportStatus,
    reason: kouphonic::metadata::technical::ProbeStopReason,
    retired: bool,
    processed: u64,
    target: u64,
    committed: u64,
    errors: u64,
    offline: u64,
    stale: u64,
    cancel_requested: Option<u64>,
    message: Arc<str>,
}

#[derive(Default)]
pub(super) struct Editor {
    draft: MetadataSettings,
    // Share the last owner-published baseline. Local edit feedback must not
    // depend on acquiring a second, deliberately nonblocking snapshot.
    saved: Arc<MetadataSettings>,
    loaded: bool,
    base: u64,
    submitted: Option<u64>,
    // Success replaces this exact saved Arc, even for a normalized no-op.
    // Retain it across stale/pending snapshots until this request's ACK.
    submitted_saved: Option<Arc<MetadataSettings>>,
    sequence: u64,
    dialog: Option<String>,
    dialog_baseline: Option<MetadataSettings>,
    visible: Option<bool>,
    details: Option<(u64, u64, u64)>,
    details_error: Option<String>,
    information: Option<Arc<kouphonic::library_fields::information::Information>>,
    information_target: Option<Arc<kouphonic::metadata::artwork::DisplayTarget>>,
    popup_target: Option<Arc<kouphonic::metadata::artwork::DisplayTarget>>,
    // A same-target reopen still needs a newer original Details reply.
    popup_after_request: u64,
    information_proof:Option<kouphonic::application::FieldActionProof>,
    information_visit:i32,
    saved_label: Option<u64>,
    save: Option<SaveKey>,
    refresh: Option<(RefreshKey, SharedString)>,
    displayed: Option<DisplayedActions>,
}
/// Small command context from the last completed owner projection. Callbacks
/// never acquire a fresher snapshot and accidentally target an unseen request.
#[derive(Clone, Copy)]
struct DisplayedActions {
    saved_revision: u64,
    refresh_request: Option<u64>,
    cancelling: bool,
    details_request: u64,
    details_pending: bool,
    details_next: bool,
}
impl DisplayedActions {
    fn of(snapshot: &ApplicationSnapshot) -> Self {
        let metadata = &snapshot.metadata;
        let refresh = metadata.refresh;
        Self {
            saved_revision: metadata.saved.revision,
            refresh_request: (refresh.request_id != 0 && !refresh.retired)
                .then_some(refresh.request_id),
            cancelling: metadata.cancel_requested == Some(refresh.request_id),
            details_request: metadata.details_request,
            details_pending: metadata.details_pending,
            details_next: metadata
                .details
                .as_ref()
                .is_some_and(|page| page.next_after_value.is_some()),
        }
    }
}
#[derive(Clone, Copy)]
enum MetadataAction {
    Refresh,
    Cancel,
    Page(bool),
}
fn action_command(editor: &Editor, action: MetadataAction) -> Result<Command, &'static str> {
    let displayed = editor
        .displayed
        .filter(|_| editor.loaded)
        .ok_or("Metadata presentation is not ready. Please try again.")?;
    match action {
        MetadataAction::Refresh => {
            if editor.submitted.is_some() || editor.draft.artist != editor.saved.artist {
                return Err("Save or discard metadata edits before rereading existing tracks.");
            }
            if displayed.refresh_request.is_some() {
                return Err("Wait for the displayed metadata reread to retire.");
            }
            Ok(Command::RefreshMetadata {
                saved_revision: displayed.saved_revision,
            })
        }
        MetadataAction::Cancel => {
            let request_id = displayed
                .refresh_request
                .filter(|_| !displayed.cancelling)
                .ok_or("There is no displayed metadata reread available to cancel.")?;
            Ok(Command::CancelMetadataRefresh { request_id })
        }
        MetadataAction::Page(next) => {
            if displayed.details_request == 0
                || displayed.details_pending
                || (next && !displayed.details_next)
            {
                return Err("The displayed metadata page is not ready for that action.");
            }
            Ok(Command::MetadataPage {
                next,
                request_id: displayed.details_request,
            })
        }
    }
}
struct DraftProjection {
    rows: Option<ModelRc<ArtistSelectorRow>>,
    dirty: bool,
    validation: SharedString,
}
impl DraftProjection {
    fn of(editor: &Editor, replace_rows: bool) -> Self {
        Self {
            rows: replace_rows.then(|| draft_rows(editor)),
            dirty: editor.draft.artist != editor.saved.artist,
            validation: editor
                .draft
                .mapping()
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default()
                .into(),
        }
    }
    fn apply(self, view: &MainWindow) {
        if let Some(rows) = self.rows {
            view.set_metadata_rows(rows);
        }
        view.set_metadata_dirty(self.dirty);
        view.set_metadata_validation(self.validation);
    }
}
fn draft_rows(editor: &Editor) -> ModelRc<ArtistSelectorRow> {
    ModelRc::new(slint::VecModel::from(
        editor
            .draft
            .artist
            .iter()
            .map(|row| ArtistSelectorRow {
                family: row.family.index(),
                key: row.key.as_str().into(),
                description: row.description.as_deref().unwrap_or("").into(),
            })
            .collect::<Vec<_>>(),
    ))
}
#[cfg(test)]
fn rows(view: &MainWindow, editor: &Editor) {
    view.set_metadata_rows(draft_rows(editor));
}
#[cfg(test)]
fn draft_status(view: &MainWindow, editor: &Editor, saved: &MetadataSettings) {
    let mut projection = DraftProjection::of(editor, false);
    projection.dirty = editor.draft.artist != saved.artist;
    projection.apply(view);
}
fn register_draft_callbacks(view: &MainWindow, editor: &Rc<RefCell<Editor>>) {
    register_priority_callbacks(view, editor);
    {
        let editor = editor.clone();
        let weak = view.as_weak();
        view.on_metadata_edit(move |index,field,text| {
            let Some(view) = weak.upgrade() else { return; };
            let mut editor = editor.borrow_mut(); if !editor.loaded || view.get_closing() || editor.submitted.is_some() || index < 0 { return; }
            let Some(row) = editor.draft.artist.get_mut(index as usize) else { return; };
            if text.len() > 512 {
                let rows = draft_rows(&editor);
                drop(editor);
                view.set_metadata_rows(rows);
                view.set_metadata_validation("Each draft key or description is limited to 512 UTF-8 bytes; saved selectors must meet the narrower native limits.".into());
                return;
            }
            match field {
                0 => { row.family = NativeFamily::from_index((row.family.index()+1)%3).unwrap(); }
                1 => row.key = text.to_string(),
                2 => row.description = (!text.is_empty()).then(|| text.to_string()),
                _ => return,
            }
            let projection = DraftProjection::of(&editor, field == 0);
            drop(editor);
            projection.apply(&view);
        });
    }
    {
        let editor = editor.clone();
        let weak = view.as_weak();
        view.on_metadata_reorder(move |index, direction| {
            let Some(view) = weak.upgrade() else { return };
            let mut editor = editor.borrow_mut();
            if !editor.loaded
                || view.get_closing()
                || editor.submitted.is_some()
                || index < 0
                || index as usize >= editor.draft.artist.len()
            {
                return;
            }
            let index = index as usize;
            if direction == 0 {
                editor.draft.artist.remove(index);
            } else {
                let next = index as i32 + direction;
                if next < 0 || next as usize >= editor.draft.artist.len() {
                    return;
                }
                editor.draft.artist.swap(index, next as usize);
            }
            let projection = DraftProjection::of(&editor, true);
            drop(editor);
            projection.apply(&view);
        });
    }
    {
        let editor = editor.clone();
        let weak = view.as_weak();
        view.on_metadata_add(move || {
            let Some(view) = weak.upgrade() else { return };
            let mut editor = editor.borrow_mut();
            if !editor.loaded
                || view.get_closing()
                || editor.submitted.is_some()
                || editor.draft.artist.len() >= 32
            {
                return;
            }
            editor.draft.artist.push(ArtistSelector {
                family: NativeFamily::Vorbis,
                key: String::new(),
                description: None,
            });
            let projection = DraftProjection::of(&editor, true);
            drop(editor);
            projection.apply(&view);
        });
    }
    {
        let editor = editor.clone();
        let weak = view.as_weak();
        view.on_metadata_discard(move || {
            if let Some(view) = weak.upgrade() {
                let mut editor = editor.borrow_mut();
                if !editor.loaded || view.get_closing() || editor.submitted.is_some() {
                    return;
                }
                editor.draft = editor.saved.as_ref().clone();
                editor.base = editor.draft.revision;
                let projection = DraftProjection::of(&editor, true);
                drop(editor);
                projection.apply(&view);
            }
        });
    }
}
fn register_priority_callbacks(view: &MainWindow, editor: &Rc<RefCell<Editor>>) {
    let weak = view.as_weak();
    let owner = editor.clone();
    view.on_metadata_open(move || {
        let Some(view) = weak.upgrade() else {
            return;
        };
        let mut editor = owner.borrow_mut();
        if !editor.loaded
            || !view.get_ready()
            || view.get_closing()
            || editor.submitted.is_some()
            || editor.dialog.is_some()
        {
            return;
        }
        let text = priority::format(&editor.draft);
        editor.dialog_baseline = Some(editor.draft.clone());
        editor.dialog = Some(text.clone());
        drop(editor);
        view.set_metadata_dialog_text(text.into());
        view.set_metadata_dialog_error("".into());
        view.set_metadata_dialog_open(true);
    });
    let weak = view.as_weak();
    let owner = editor.clone();
    view.on_metadata_text_edited(move |text| {
        let Some(view) = weak.upgrade() else { return; };
        let mut editor = owner.borrow_mut();
        if !view.get_ready() || view.get_closing() || editor.submitted.is_some() || editor.dialog.is_none() { return; }
        // One UI-owned text buffer, bounded at admission. An oversized edit is
        // refused visibly and rehydrated instead of silently truncating input.
        if text.len() > priority::MAX_TEXT_BYTES {
            let previous = editor.dialog.as_deref().unwrap_or_default().to_owned();
            drop(editor);
            view.set_metadata_dialog_text(previous.into());
            view.set_metadata_dialog_error("The editor text limit was exceeded. The previous draft is retained; shorten it before saving.".into());
            return;
        }
        let error = priority::parse(&text,editor.draft.revision).err().unwrap_or_default();
        editor.dialog = Some(text.to_string());
        drop(editor);
        view.set_metadata_dialog_text(text);
        view.set_metadata_dialog_error(error.into());
    });
    let weak = view.as_weak();
    let owner = editor.clone();
    view.on_metadata_commit(move || {
        let Some(view) = weak.upgrade() else {
            return;
        };
        let mut editor = owner.borrow_mut();
        if !view.get_ready() || view.get_closing() || editor.submitted.is_some() {
            return;
        }
        let Some(text) = &editor.dialog else {
            return;
        };
        let parsed = priority::parse(text, editor.draft.revision);
        let draft = match parsed {
            Ok(draft) => draft,
            Err(error) => {
                drop(editor);
                view.set_metadata_dialog_error(error.into());
                return;
            }
        };
        editor.draft = draft;
        let projection = DraftProjection::of(&editor, true);
        drop(editor);
        projection.apply(&view);
        view.set_metadata_dialog_error("".into());
        // Same application admission, CAS revision and matching durable ACK.
        view.invoke_metadata_save();
    });
    let weak = view.as_weak();
    let owner = editor.clone();
    view.on_metadata_dialog_cancel(move || {
        let Some(view) = weak.upgrade() else {
            return;
        };
        let mut editor = owner.borrow_mut();
        if view.get_closing() || editor.submitted.is_some() || editor.dialog.is_none() {
            return;
        }
        editor.dialog = None;
        // Restore exactly the pre-open draft, including any previously retained
        // failed save. Popup edits do not leak through Cancel.
        if let Some(baseline) = editor.dialog_baseline.take() {
            editor.draft = baseline;
        }
        let projection = DraftProjection::of(&editor, true);
        drop(editor);
        projection.apply(&view);
        view.set_metadata_dialog_error("".into());
        view.set_metadata_dialog_open(false);
        view.set_metadata_dialog_text("".into());
    });
}
pub(super) fn register(
    view: &MainWindow,
    app: &Rc<Application>,
    state: &Rc<RefCell<DisplayState>>,
) -> Rc<RefCell<Editor>> {
    let editor = Rc::new(RefCell::new(Editor::default()));
    register_draft_callbacks(view, &editor);
    {
        let editor=editor.clone();let app=app.clone();let weak=view.as_weak();
        view.on_information_open(move |token| {
            let Some(view)=weak.upgrade() else{return};
            if token!=view.get_information_token() || token.is_empty() || !view.get_ready() || !content_projection_active(&view) || view.get_table_modal_blocked(){return;}
            let Some(target)=editor.borrow().information_target.clone() else{return};
            let Some(snapshot)=app.snapshot() else{return};
            if token.as_str()!=super::information_ui::token(&snapshot,view.get_information_visit()) || view.get_information_visit()==i32::MAX {return;}
            // The backend returns this exact Arc in its capture acknowledgment.
            // Give every opening its own identity, including a same-target reopen.
            let target = Arc::new(target.as_ref().clone());
            if app.try_command(Command::MetadataCapture(target.clone())).is_ok(){
                let mut editor = editor.borrow_mut();
                editor.popup_target = Some(target);
                editor.popup_after_request = snapshot.metadata.details_request;
                editor.details = None;
                editor.details_error = None;
                drop(editor);
                view.set_metadata_details_body(ModelRc::default());view.set_metadata_details_values("".into());view.set_metadata_details_message("Loading captured track metadata…".into());
                view.set_metadata_details_wrap_text(ModelRc::default());
                view.invoke_show_information_popup();
            }
        });
    }
    {
        let editor = editor.clone();
        let app = app.clone();
        let weak = view.as_weak();
        view.on_metadata_save(move || {
            let Some(view) = weak.upgrade() else { return };
            let mut editor = editor.borrow_mut();
            if !editor.loaded
                || editor.submitted.is_some()
                || !view.get_ready()
                || view.get_closing()
            {
                return;
            }
            if let Err(error) = editor.draft.mapping() {
                let message = error.to_string();
                drop(editor);
                setting_result(&view, Owner::Metadata, Severity::Error, &message);
                view.set_metadata_validation(message.into());
                return;
            }
            let Ok(id) = app.allocate_settings_request() else {
                drop(editor);
                let message = "Metadata save request sequence exhausted.";
                setting_result(&view, Owner::Metadata, Severity::Error, message);
                view.set_metadata_validation(message.into());
                return;
            };
            editor.sequence = id;
            let admitted = app.try_save_metadata(editor.draft.clone(), editor.base, id);
            if admitted.is_ok() {
                editor.submitted = Some(id);
                editor.submitted_saved = Some(editor.saved.clone());
            }
            drop(editor);
            match admitted {
                Ok(()) => {
                    view.set_metadata_saving(true);
                    view.set_metadata_save_message(
                        "Save requested; waiting for storage acknowledgment…".into(),
                    );
                }
                Err(error) => {
                    let message = format!(
                        "Save was not accepted: {error:?}. Your draft is retained; try again."
                    );
                    setting_result(&view, Owner::Metadata, Severity::Error, &message);
                    view.set_metadata_validation(message.clone().into());
                    // Admission errors do not become durable-save outcomes.
                    if view.get_metadata_dialog_open() {
                        view.set_metadata_save_message(message.into());
                    }
                }
            }
        });
    }
    let app = app.clone();
    let state = state.clone();
    register_action_callbacks(view, &editor, move |view, command| match command {
        Ok(command) => {
            send(&app, view, &state, command);
        }
        Err(message) => finish_action_feedback_text(view, &state, || Some(message.into())),
    });
    editor
}
fn register_action_callbacks(
    view: &MainWindow,
    editor: &Rc<RefCell<Editor>>,
    submit: impl Fn(&MainWindow, Result<Command, &'static str>) + 'static,
) {
    let submit = Rc::new(submit);
    {
        let editor = editor.clone();
        let weak = view.as_weak();
        let submit = submit.clone();
        view.on_metadata_refresh(move || {
            let Some(view) = weak.upgrade() else { return };
            if !view.get_ready() || view.get_closing() {
                return;
            }
            let command = action_command(&editor.borrow(), MetadataAction::Refresh);
            submit(&view, command);
        });
    }
    {
        let editor = editor.clone();
        let weak = view.as_weak();
        let submit = submit.clone();
        view.on_metadata_cancel(move || {
            let Some(view) = weak.upgrade() else { return };
            if !view.get_ready() || view.get_closing() {
                return;
            }
            let command = action_command(&editor.borrow(), MetadataAction::Cancel);
            submit(&view, command);
        });
    }
    {
        let editor = editor.clone();
        let weak = view.as_weak();
        view.on_metadata_page(move |next| {
            let Some(view) = weak.upgrade() else { return };
            if !details_actionable(&view) {
                return;
            }
            let command = action_command(&editor.borrow(), MetadataAction::Page(next));
            submit(&view, command);
        });
    }
}
pub(super) fn present(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    editor: &Rc<RefCell<Editor>>,
    app: &Application,
) {
    let editor_cell = editor;
    let mut editor = editor_cell.borrow_mut();
    let metadata = &snapshot.metadata;
    let projection_active = content_projection_active(view);
    project_information(view, snapshot, &mut editor, projection_active);
    let mut replace_rows = false;
    let mut close_dialog = false;
    let mut project_draft = !Arc::ptr_eq(&editor.saved, &metadata.saved);
    if project_draft {
        editor.saved = metadata.saved.clone();
    }
    if snapshot.presentation_ready && !editor.loaded {
        editor.loaded = true;
        editor.base = metadata.saved.revision;
        editor.draft = metadata.saved.as_ref().clone();
        replace_rows = true;
        project_draft = true;
    }
    if view.get_field_table_mode()
        && project_draft
        && editor.submitted.is_none()
        && editor.dialog.is_none()
    {
        editor.base = metadata.saved.revision;
        editor.draft = metadata.saved.as_ref().clone();
        replace_rows = true;
    }
    let owns_save = editor.submitted == Some(metadata.save_request);
    if owns_save && !metadata.save_pending {
        let matches_draft = metadata.saved.artist
            == editor
                .draft
                .normalized()
                .map(|s| s.artist)
                .unwrap_or_default();
        let durable = editor
            .submitted_saved
            .take()
            .is_some_and(|baseline| !Arc::ptr_eq(&baseline, &metadata.saved));
        editor.submitted = None;
        // A failed write must retain the original draft, including typed aliases.
        if metadata.saved.revision != editor.base
            || metadata.saved.artist
                == editor
                    .draft
                    .normalized()
                    .map(|s| s.artist)
                    .unwrap_or_default()
        {
            editor.base = metadata.saved.revision;
            editor.draft = metadata.saved.as_ref().clone();
            replace_rows = true;
            if matches_draft && durable && editor.dialog.take().is_some() {
                editor.dialog_baseline = None;
                close_dialog = true;
            }
        }
        project_draft = true;
    }
    let draft =
        (project_draft && editor.loaded).then(|| DraftProjection::of(&editor, replace_rows));
    let saving = editor.submitted.is_some() || metadata.save_pending;
    let saved_label = if editor.saved_label != Some(metadata.saved.revision) {
        editor.saved_label = Some(metadata.saved.revision);
        Some(SharedString::from(format!(
            "Saved revision {}",
            metadata.saved.revision
        )))
    } else {
        None
    };
    let save = SaveKey {
        request: metadata.save_request,
        pending: metadata.save_pending,
        submitted: editor.submitted,
        message: metadata.save_message.clone(),
    };
    // Callback feedback owns the message until an owner transition for this
    // request. Always process the actual acknowledgment above, even on a hit.
    let mut save_message = None;
    let mut save_notice = None;
    if editor.save.as_ref() != Some(&save) {
        if editor.submitted.is_none() || editor.submitted == Some(metadata.save_request) {
            save_message = Some(SharedString::from(metadata.save_message.as_ref()));
            if owns_save && (!metadata.save_pending || metadata.save_uncertain && !metadata.save_readback_pending) {
                let severity = if metadata.save_durable { Severity::Info } else { Severity::Error };
                save_notice = Some((severity, metadata.save_message.clone()));
            }
        }
        editor.save = Some(save);
    }
    let p = metadata.refresh;
    let active = p.request_id != 0 && !p.retired;
    let cancelling = metadata.cancel_requested == Some(p.request_id);
    let refresh = RefreshKey {
        request: p.request_id,
        mapping: p.mapping_revision,
        saved: metadata.saved.revision,
        status: p.status,
        reason: p.probe_stop_reason,
        retired: p.retired,
        processed: p.processed,
        target: p.target,
        committed: p.committed,
        errors: p.errors,
        offline: p.offline,
        stale: p.stale,
        cancel_requested: metadata.cancel_requested,
        message: metadata.refresh_message.clone(),
    };
    let refresh_message = if !editor
        .refresh
        .as_ref()
        .is_some_and(|(key, text)| *key == refresh && *text == view.get_metadata_refresh_message())
    {
        let status: SharedString = if p.request_id == 0 {
            metadata.refresh_message.as_ref().into()
        } else {
            let phase = super::presentation::import_probe_text(p, true)
                .map_or_else(|| format!("{:?}", p.status), str::to_owned);
            format!(
            "{}\nReread {} · captured settings {} · saved settings {} · {}{}\n{} / {} processed; {} committed; {} errors; {} offline; {} stale; {} remaining.{}",
            metadata.refresh_message,
            p.request_id,
            p.mapping_revision,
            metadata.saved.revision,
            phase,
            if !p.retired && p.finished() {
                "; waiting for actual retirement"
            } else {
                ""
            },
            p.processed,
            p.target,
            p.committed,
            p.errors,
            p.offline,
            p.stale,
            p.target.saturating_sub(p.processed),
            if metadata.cancel_requested == Some(p.request_id) {
                " Cancellation requested; waiting for current work to finish."
            } else {
                ""
            }
            ).into()
        };
        editor.refresh = Some((refresh, status.clone()));
        Some(status)
    } else {
        None
    };
    let mut displayed = DisplayedActions::of(snapshot);
    project_details(view, snapshot, &mut editor, projection_active, &mut displayed);
    editor.displayed = Some(displayed);
    let previous_visible = editor.visible;
    drop(editor);
    if let Some(draft) = draft {
        draft.apply(view);
    }
    if view.get_metadata_saving() != saving {
        view.set_metadata_saving(saving);
    }
    if close_dialog {
        view.set_metadata_dialog_error("".into());
        view.set_metadata_dialog_open(false);
    }
    if let Some(label) = saved_label {
        view.set_metadata_saved_label(label);
    }
    if let Some((severity, message)) = save_notice {
        setting_result(view, Owner::Metadata, severity, &message);
    }
    if let Some(message) = save_message {
        view.set_metadata_save_message(message);
    }
    if view.get_metadata_refresh_active() != active {
        view.set_metadata_refresh_active(active);
    }
    if view.get_metadata_cancelling() != cancelling {
        view.set_metadata_cancelling(cancelling);
    }
    if let Some(message) = refresh_message {
        view.set_metadata_refresh_message(message);
    }
    let visible = view.get_information_popup() && !view.get_closing();
    if previous_visible != Some(visible)
        && app.try_command(Command::MetadataVisible(visible)).is_ok()
    {
        editor_cell.borrow_mut().visible = Some(visible);
    }
}
/// Rich UI projections have no consumer while hidden/minimized. Canonical
/// Application snapshots and captured popup authority keep their original owners.
fn project_information(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    editor: &mut Editor,
    active: bool,
) {
    if !active {
        editor.information = None;
        editor.information_target = None;
        editor.information_proof = None;
        editor.information_visit = 0;
        // Empty projections still own admission. Retire the model itself;
        // row count cannot establish that its last owner has been released.
        view.set_information_rows(ModelRc::default());
        view.set_playing_artist_values(ModelRc::default());
        view.set_information_token("".into());
        view.set_information_has_target(false);
        return;
    }
    let info_current = super::information_ui::current(snapshot);
    let proof = snapshot.fields.action_proof();
    let visit = view.get_information_visit();
    let content_changed = editor.information.as_ref().map(Arc::as_ptr) != info_current.map(Arc::as_ptr)
        || editor.information_target.as_deref() != snapshot.artwork_target.as_deref()
        || editor.information_visit != visit;
    if content_changed {
        editor.information = super::information_ui::project(view, snapshot);
        editor.information_target = snapshot.artwork_target.clone();
        editor.information_visit = visit;
    }
    // An acknowledgment can change action authority while the rendered rows
    // and artist still describe the same source and field policy.
    if content_changed || editor.information_proof != proof {
        let token = super::information_ui::token(snapshot, visit);
        view.set_information_has_target(!token.is_empty());
        view.set_information_token(token.into());
        editor.information_proof = proof;
    }
    let message = if info_current.is_some_and(|i| i.roles.fields.iter().all(Option::is_none)) {
        "Information fields are unselected. Choose fields in Settings > Library."
    } else if snapshot.metadata.information_message.is_empty()
        && snapshot.metadata.information.is_some()
        && info_current.is_none()
    {
        "Information unavailable for this source observation."
    } else {
        snapshot.metadata.information_message.as_ref()
    };
    // Compare the live property before allocating. A local replacement must
    // still be repaired even when the owner observation itself is unchanged.
    if view.get_information_message().as_str() != message {
        view.set_information_message(message.into());
    }
}

fn content_projection_active(view: &MainWindow) -> bool {
    !view.get_closing()
        && view.window().is_visible()
        && !kouphonic::window::is_minimized(view.window())
}

fn details_actionable(view: &MainWindow) -> bool {
    view.get_ready()
        && !view.get_collection_recovery_visible()
        && !view.get_license_open()
        && content_projection_active(view)
        && view.get_information_popup()
        && view.get_metadata_details_capture_available()
        && !view.get_metadata_details_pending()
}

fn project_details(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    editor: &mut Editor,
    active: bool,
    displayed: &mut DisplayedActions,
) {
    let metadata = &snapshot.metadata;
    let popup = view.get_information_popup() && !view.get_closing();
    let target = editor.popup_target.as_ref().filter(|_| popup);
    // Value equality cannot distinguish two openings for the same track/source.
    // Application clones the admitted command Arc into both publications.
    let capture_current = target.is_some_and(|target| {
        metadata
            .captured
            .as_ref()
            .is_some_and(|captured| Arc::ptr_eq(captured, target))
    });
    let capture_resolved = target.is_some_and(|target| {
        metadata
            .capture_reply
            .as_ref()
            .is_some_and(|(reply, _)| Arc::ptr_eq(reply, target))
    });
    let fresh = metadata.details_request > editor.popup_after_request;
    let waiting = popup && (!capture_resolved || (capture_current && !fresh));
    let page = metadata.details.as_ref().filter(|page| {
        active
            && capture_current
            && fresh
            && target.is_some_and(|target| {
                page.track == target.track && page.db_generation == target.database
            })
    });
    let key = page.map(|page| {
        (
            metadata.details_request,
            page.metadata_revision,
            metadata.saved.registry.presentation_revision,
        )
    });
    if editor.details != key {
        editor.details_error = None;
        // Clear both root references before seeking another projection lease.
        view.set_metadata_details_values("".into());
        view.set_metadata_details_body(ModelRc::default());
        match page {
            None => editor.details = None,
            Some(page) => {
                match details_text::DetailsTextRows::capture(page, &metadata.saved.registry) {
                    Ok(Some(rows)) => {
                        editor.details = key;
                        // Keep the first page's width sample through later pages.
                        if view.get_metadata_details_wrap_text().row_count() == 0 {
                            view.set_metadata_details_wrap_text(details_width::sample(rows.text.as_str()));
                        }
                        view.set_metadata_details_values(rows.text.clone());
                        view.set_metadata_details_body(ModelRc::new(rows));
                    }
                    // The next turn retries the same current page after real release.
                    Ok(None) => editor.details = None,
                    Err(error) => {
                        editor.details = key;
                        editor.details_error = Some(error);
                    }
                }
            }
        }
    }
    let available = active
        && capture_current
        && fresh
        && metadata.details.as_ref().is_none_or(|page| {
            target.is_some_and(|target| {
                page.track == target.track && page.db_generation == target.database
            })
        });
    // Hidden status still follows its original owner; only rich projections
    // and action authority are retired when no presentation consumer exists.
    let pending = metadata.details_pending || waiting;
    view.set_metadata_details_capture_available(available);
    view.set_metadata_details_pending(pending);
    view.set_metadata_details_next(available && page.is_some_and(|p| p.next_after_value.is_some()));
    let message = if waiting {
        "Loading captured track metadata…"
    } else {
        editor
            .details_error
            .as_deref()
            .unwrap_or(metadata.details_message.as_ref())
    };
    if view.get_metadata_details_message().as_str() != message {
        view.set_metadata_details_message(message.into());
    }
    // Commands capture only the popup's displayed request, never an older
    // snapshot page or a hidden/closed popup's previously cached control.
    displayed.details_request = if available {
        metadata.details_request
    } else {
        0
    };
    displayed.details_pending = pending;
    displayed.details_next = view.get_metadata_details_next();
    if !popup {
        editor.popup_target = None;
    }
}

fn write_detail_text(
    out: &mut impl std::fmt::Write,
    values: &[kouphonic::worker::MetadataDetailValue],
) -> std::fmt::Result {
    for field in FieldId::ALL {
        let mut values = values.iter().filter(|v| v.field == field).peekable();
        writeln!(
            out,
            "{}{}",
            match field {
                FieldId::Title => "Title",
                FieldId::Artist => "Artist",
                FieldId::Album => "Album",
                FieldId::Date => "Date",
                FieldId::AlbumArtist => "Album artist",
                FieldId::TrackNumber => "Track number",
                FieldId::TrackTotal => "Track total",
                FieldId::DiscNumber => "Disc number",
                FieldId::DiscTotal => "Disc total",
                FieldId::Genre => "Genre",
                FieldId::Composer => "Composer",
                FieldId::OriginalArtist => "Original artist",
            },
            if field.is_list() {
                " (ordered list)"
            } else {
                ""
            }
        )?;
        if values.peek().is_none() {
            out.write_str("  No value on this page.\n")?;
        }
        for item in values {
            let s = &item.value.selector;
            let family = match s.family() {
                Family::Vorbis => "Vorbis",
                Family::Id3v2 => "ID3v2",
                Family::RiffInfo => "RIFF INFO",
            };
            write!(
                out,
                "  [{}] {}\n  {}:{}",
                item.ordinal + 1,
                item.value.text,
                family,
                s.key(),
            )?;
            if let Some(description) = s.description() {
                write!(out, " · description {description}")?;
            }
            if let Some(version) = item.value.id3_version {
                write!(out, " · ID3v2.{version}")?;
            }
            match &item.value.typed {
                Some(TypedValue::Decimal(number)) => write!(out, " · Number: {number}")?,
                Some(TypedValue::Number(number)) => write!(out, " · Number: {number}")?,
                Some(TypedValue::Date(date)) => {
                    write!(out, " · Calendar: {:04}", date.year)?;
                    if let Some(month) = date.month {
                        write!(out, "-{month:02}")?;
                    }
                    if let Some(day) = date.day {
                        write!(out, "-{day:02}")?;
                    }
                }
                None => {}
            }
            for warning in &item.value.warnings {
                out.write_str(" · Warning: ")?;
                out.write_str(match warning {
                    ValueWarning::ScalarConflict => "additional scalar values differ",
                    ValueWarning::InvalidNumber => "no checked number",
                    ValueWarning::InvalidDate => "no checked calendar date",
                    ValueWarning::ConflictingTotal => "totals disagree",
                    ValueWarning::NumberExceedsTotal => "number exceeds total",
                    ValueWarning::LiteralId3Genre => "ID3 genre is shown literally",
                })?;
            }
            out.write_char('\n')?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use std::{fs, path::PathBuf, time::Instant};

    #[test]
    fn information_message_coalesces_equal_owner_text_and_repairs_visible_replacement() {
        let view = super::super::tests::isolated_component();
        view.set_section(0);
        assert!(view.get_metadata_card_visible());
        let mut snapshot = ApplicationSnapshot::default();
        let mut editor = Editor::default();
        for message in ["", "Unicode 音 metadata observation retained."] {
            snapshot.metadata.information_message = message.into();
            project_information(&view, &snapshot, &mut editor, true);
            assert_eq!(view.get_information_message(), message);
            let (_, calls, bytes) = crate::performance_support::allocations(|| {
                for _ in 0..1000 {
                    project_information(&view, &snapshot, &mut editor, true);
                }
            });
            println!("INFORMATION_MESSAGE 1000 equal observations: allocations={calls} bytes={bytes}");
            assert_eq!((calls, bytes), (0, 0));
            view.set_information_message("Visible replacement".into());
            project_information(&view, &snapshot, &mut editor, true);
            assert_eq!(view.get_information_message(), message);
        }
    }

    #[test]
    fn recovery_nested_details_direct_callback_retains_underlying_presentation() {
        let view=super::super::tests::isolated_component();
        view.set_ready(true);view.show().unwrap();view.invoke_show_information_popup();
        view.set_metadata_details_pending(false);view.set_metadata_details_capture_available(true);
        let editor=local_editor(true);
        let calls=Rc::new(std::cell::Cell::new(0));let sink=calls.clone();
        register_action_callbacks(&view,&editor,move |_,_|sink.set(sink.get()+1));
        view.invoke_metadata_page(false);assert_eq!(calls.get(),1);
        view.set_collection_recovery_notice("Recovery covers Details".into());
        view.invoke_metadata_page(false);view.invoke_metadata_page(true);
        assert_eq!(calls.get(),1,"covered Rust callbacks cannot dispatch or publish feedback");
        assert!(view.get_information_popup());
        view.invoke_dismiss_collection_recovery();
        view.invoke_metadata_page(false);assert_eq!(calls.get(),2);
        view.hide().unwrap();
    }
    fn local_editor(loaded: bool) -> Rc<RefCell<Editor>> {
        let saved = Arc::new(MetadataSettings {
            revision: 7,
            artist: vec![
                ArtistSelector {
                    family: NativeFamily::Vorbis,
                    key: "ARTIST".into(),
                    description: None,
                },
                ArtistSelector {
                    family: NativeFamily::Id3v2,
                    key: "TPE1".into(),
                    description: None,
                },
            ],
            ..MetadataSettings::default()
        });
        Rc::new(RefCell::new(Editor {
            draft: saved.as_ref().clone(),
            saved,
            loaded,
            base: 7,
            ..Default::default()
        }))
    }

    #[test]
    fn non_eq_ui_metadata_local_edits_project_dirty_validation_and_discard_without_snapshot() {
        let view = super::super::tests::isolated_component();
        let editor = local_editor(true);
        register_draft_callbacks(&view, &editor);
        rows(&view, &editor.borrow());
        draft_status(&view, &editor.borrow(), &editor.borrow().saved);
        let original_rows = view.get_metadata_rows();
        // No Application or snapshot provider exists in these production local
        // callbacks. Owner mutex contention cannot suppress their projection.
        for _ in 0..4 {
            view.invoke_metadata_edit(0, 1, "PERFORMER".into());
            assert!(view.get_metadata_dirty());
            assert!(view.get_metadata_validation().is_empty());
            view.invoke_metadata_edit(0, 1, "ARTIST".into());
            assert!(!view.get_metadata_dirty());
        }
        assert_eq!(
            view.get_metadata_rows(),
            original_rows,
            "typing keeps the row model"
        );
        view.invoke_metadata_edit(0, 1, "".into());
        assert!(view.get_metadata_dirty());
        assert!(!view.get_metadata_validation().is_empty());
        view.invoke_metadata_edit(0, 1, "ARTIST".into());
        assert!(!view.get_metadata_dirty());
        assert!(view.get_metadata_validation().is_empty());
        view.invoke_metadata_add();
        assert!(view.get_metadata_dirty());
        assert!(!view.get_metadata_validation().is_empty());
        view.invoke_metadata_reorder(2, 0);
        assert!(!view.get_metadata_dirty());
        assert!(view.get_metadata_validation().is_empty());
        view.invoke_metadata_reorder(0, 1);
        assert!(view.get_metadata_dirty());
        view.invoke_metadata_reorder(1, -1);
        assert!(!view.get_metadata_dirty());
        view.invoke_metadata_edit(0, 2, "invalid Vorbis description".into());
        assert!(!view.get_metadata_validation().is_empty());
        view.invoke_metadata_discard();
        assert!(!view.get_metadata_dirty());
        assert!(view.get_metadata_validation().is_empty());
        assert_eq!(editor.borrow().draft, *editor.borrow().saved);
        assert_eq!(view.get_metadata_rows().row_data(0).unwrap().key, "ARTIST");
    }

    #[test]
    fn non_eq_ui_metadata_local_callbacks_preserve_unloaded_and_submitted_drafts() {
        let view = super::super::tests::isolated_component();
        let editor = local_editor(false);
        register_draft_callbacks(&view, &editor);
        let original = editor.borrow().draft.clone();
        for submitted in [None, Some(9)] {
            editor.borrow_mut().loaded = submitted.is_some();
            editor.borrow_mut().submitted = submitted;
            view.invoke_metadata_edit(0, 1, "CHANGED".into());
            view.invoke_metadata_reorder(0, 1);
            view.invoke_metadata_add();
            view.invoke_metadata_discard();
            assert_eq!(editor.borrow().draft, original);
            assert_eq!(editor.borrow().submitted, submitted);
            assert_eq!(view.get_metadata_rows().row_count(), 0);
        }
    }

    #[test]
    fn non_eq_ui_metadata_present_preserves_dirty_draft_and_discard_uses_new_baseline() {
        let view = super::super::tests::isolated_component();
        let root = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!(
                "metadata-baseline-ui-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Kouphonic.exe"), b"disposable UI fixture").unwrap();
        let app = Application::start_at(
            kouphonic::storage::AppPaths::from_executable(&root.join("Kouphonic.exe")).unwrap(),
        )
        .unwrap();
        wait(|| {
            app.snapshot()
                .is_some_and(|s| s.state == ApplicationState::Ready)
        });
        let editor = Rc::new(RefCell::new(Editor::default()));
        register_draft_callbacks(&view, &editor);
        let mut published = acquire_snapshot(&app);
        present(&view, &published, &editor, &app);
        let original_base = editor.borrow().base;
        view.invoke_metadata_edit(0, 1, "UNSAVED_ARTIST".into());
        assert!(view.get_metadata_dirty());
        let dirty = editor.borrow().draft.clone();
        let replacement = Arc::new(MetadataSettings {
            revision: original_base.checked_add(1).unwrap(),
            artist: vec![ArtistSelector {
                family: NativeFamily::Vorbis,
                key: "NEW_SAVED_ARTIST".into(),
                description: None,
            }],
            ..MetadataSettings::default()
        });
        // Exercise the real presenter with a new immutable published baseline.
        // This fixture does not mutate or claim a new durable owner save.
        published.metadata.saved = replacement.clone();
        present(&view, &published, &editor, &app);
        assert!(Arc::ptr_eq(&editor.borrow().saved, &replacement));
        assert_eq!(
            editor.borrow().draft,
            dirty,
            "publication preserves unsaved edits"
        );
        assert_eq!(
            editor.borrow().base,
            original_base,
            "no implicit draft rebase"
        );
        assert!(view.get_metadata_dirty());
        view.invoke_metadata_discard();
        assert_eq!(editor.borrow().draft, *replacement);
        assert_eq!(editor.borrow().base, replacement.revision);
        assert!(!view.get_metadata_dirty());
        assert!(view.get_metadata_validation().is_empty());
        assert_eq!(view.get_metadata_rows().row_count(), 1);
        assert_eq!(
            view.get_metadata_rows().row_data(0).unwrap().key,
            "NEW_SAVED_ARTIST"
        );
        view.invoke_metadata_discard();
        assert_eq!(editor.borrow().draft, *replacement);
        assert_eq!(editor.borrow().base, replacement.revision);
        assert!(!view.get_metadata_dirty());
        // UI-only publication never wrote the replacement mapping to the owner.
        assert_eq!(
            acquire_snapshot(&app).metadata.saved.revision,
            original_base
        );
        app.request_close();
        wait(|| {
            app.snapshot()
                .is_some_and(|s| s.state == ApplicationState::Closed)
        });
        drop(view);
        drop(editor);
        app.join().unwrap();
        let resolved = fs::canonicalize(&root).unwrap();
        let target = fs::canonicalize(std::env::current_exe().unwrap().parent().unwrap()).unwrap();
        assert!(resolved.starts_with(&target) && resolved != target);
        fs::remove_dir_all(resolved).unwrap();
    }

    #[test]
    fn non_eq_ui_metadata_details_keep_field_order_repeated_values_and_empty_fields() {
        use kouphonic::metadata::text::{SelectedValue, Selector};
        use kouphonic::worker::MetadataDetailValue;
        let value = |field, ordinal, text: &str, key: &str| MetadataDetailValue {
            index: ordinal,
            field,
            ordinal,
            value: SelectedValue {
                text: text.into(),
                selector: Selector::new(Family::Vorbis, key, None).unwrap(),
                id3_version: None,
                typed: None,
                warnings: Vec::new(),
            },
        };
        let mut number = value(FieldId::TrackNumber, 0, "03", "TRACKNUMBER");
        number.value.typed = Some(TypedValue::Number(3));
        number.value.warnings.push(ValueWarning::ConflictingTotal);
        let text = detail_text(&[
            value(FieldId::Artist, 0, "Artist 音楽", "ARTIST"),
            number,
            value(FieldId::Title, 0, "Title", "TITLE"),
            value(FieldId::Artist, 1, "Artist 音楽", "ARTIST"),
        ]);
        assert!(text.starts_with(concat!(
            "Title\n  [1] Title\n  Vorbis:TITLE\n",
            "Artist (ordered list)\n",
            "  [1] Artist 音楽\n  Vorbis:ARTIST\n",
            "  [2] Artist 音楽\n  Vorbis:ARTIST\n",
            "Album\n  No value on this page.\n",
            "Date\n  No value on this page.\n",
            "Album artist (ordered list)\n  No value on this page.\n",
            "Track number\n  [1] 03\n  Vorbis:TRACKNUMBER · Number: 3 · Warning: totals disagree\n",
        )));
        assert_eq!(text.matches("  No value on this page.\n").count(), 9);
        let empty = detail_text(&[]);
        assert_eq!(empty.matches("  No value on this page.\n").count(), 12);
    }

    #[test]
    fn integration_review_details_model_keeps_keyboard_value_continuation() {
        let setup = super::super::tests::isolated_component();
        drop(setup);
        let view = layout::DetailsProbe::new().unwrap();
        view.window().set_size(slint::LogicalSize::new(600., 400.));
        view.set_body(ModelRc::new(slint::VecModel::from(vec![
            SharedString::from("Exact admitted provenance and selected values"),
        ])));
        let more = Rc::new(std::cell::Cell::new(false));
        let captured = more.clone();
        view.on_page(move |next| captured.set(next));
        view.show().unwrap();
        let _ = view.window().take_snapshot().unwrap();
        for key in [
            slint::platform::Key::Tab,
            slint::platform::Key::Tab,
            slint::platform::Key::Space,
        ] {
            view.window()
                .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.into() });
            view.window()
                .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: key.into() });
        }
        assert!(
            more.get(),
            "More selected values remains reachable through the body model"
        );
        view.hide().unwrap();
    }
    mod layout {
        slint::slint! {
            import { MetadataSettingsPanel, ArtistSelectorRow } from "metadata_settings.slint";
            import { UiColors } from "workspace.slint";
            import { ScrollView } from "std-widgets.slint";
            import { MetadataDetailsPanel } from "metadata_details.slint";
            export component DetailsProbe inherits Window {
                in property <int> font-size: 14;
                in property <string> values;
                in property <[string]> body;
                callback page(bool);
                default-font-size: root.font-size * 1px; default-font-family: "Segoe UI";
                background: UiColors.window;
                out property <bool> labels-contained: card.labels-contained;
                out property <length> content-bottom: card.content-bottom;
                out property <length> content-height: card.content-height;
                public function bottom() { detail-scroll.content-y = min(0px,detail-scroll.visible-height - detail-scroll.content-height); }
                detail-scroll := ScrollView {
                    width: root.width; height: root.height; content-width: self.visible-width;
                    horizontal-scrollbar-policy: always-off; content-height: max(self.visible-height,card.height);
                    card := MetadataDetailsPanel {
                    width: max(0px,parent.visible-width - 14px);
                    available: true; next-page: true; values: root.values; body: root.body;
                    page(more) => { root.page(more); }
                    message: "Selected snapshot mapping 1. Latest attempt mapping 2: partial; last good values retained. More values are available on the next page.";
                    }
                }
            }
            export component Probe inherits Window {
                in property <int> font-size: 14;
                default-font-size: root.font-size * 1px; default-font-family: "Segoe UI";
                background: UiColors.window;
                out property <bool> labels-contained: panel.labels-contained;
                out property <length> panel-width: panel.width;
                out property <length> save-y: panel.save-y;
                out property <length> refresh-y: panel.refresh-y;
                out property <length> cancel-bottom: panel.cancel-bottom;
                out property <length> panel-height: panel.height;
                public function scroll-to(offset: length) { scroll.content-y = -clamp(offset,0px,max(0px,scroll.content-height - scroll.visible-height)); }
                scroll := ScrollView {
                    width: root.width; height: root.height; content-width: self.visible-width;
                    horizontal-scrollbar-policy: always-off;
                    content-height: max(self.visible-height,panel.height);
                    panel := MetadataSettingsPanel {
                        width: max(0px,parent.visible-width - 14px);
                        available: true; dirty: true; refresh-active: true; cancelling: true;
                        rows: [{family:1,key:"TXXX",description:"Artist: 演奏者"}];
                        saved-label: "Saved revision 9223372036854775807";
                        validation: "Artist field 1 duplicates an earlier normalized source. TP1 and TPE1 are the same field.";
                        message: "Save failed: existing settings were preserved. Your unsaved edits remain.";
                        refresh-message: "Reread 9 uses revision 2; saved revision 3. Cancel requested. Waiting for the current read and database work to retire. 2 / 10 processed; 1 committed; 1 error; 8 remaining.";
                    }
                }
            }
        }
    }
    fn wait(mut predicate: impl FnMut() -> bool) {
        let start = Instant::now();
        while !predicate() {
            assert!(start.elapsed() < Duration::from_secs(15));
            std::thread::yield_now();
        }
    }
    /// Test-only acquisition: Ready is a state observation, not a reservation of
    /// the owner's mutex for the following snapshot call. Never block the UI's
    /// production snapshot path or interpret temporary contention as a snapshot.
    fn snapshot_with<T>(
        mut try_snapshot: impl FnMut() -> Option<T>,
        timeout: Duration,
    ) -> Option<T> {
        let start = Instant::now();
        loop {
            if let Some(snapshot) = try_snapshot() {
                return Some(snapshot);
            }
            if start.elapsed() >= timeout {
                return None;
            }
            std::thread::yield_now();
        }
    }
    fn acquire_snapshot(app: &Application) -> ApplicationSnapshot {
        snapshot_with(|| app.snapshot(), Duration::from_secs(15))
            .expect("Timed out acquiring an application snapshot in the metadata UI test")
    }
    #[test]
    fn metadata_settings_snapshot_acquisition_retries_mutex_contention_after_ready() {
        let snapshot = std::sync::Mutex::new(ApplicationSnapshot {
            state: ApplicationState::Ready,
            ..Default::default()
        });
        assert_eq!(snapshot.try_lock().unwrap().state, ApplicationState::Ready);
        // Deterministically recreate the gap between the Ready observation and
        // the next read: the owner has acquired the mutex in that interval.
        let mut owner = Some(snapshot.lock().unwrap());
        assert!(snapshot.try_lock().is_err());
        let mut attempts = 0;
        let actual = snapshot_with(
            || {
                attempts += 1;
                if attempts == 4 {
                    drop(owner.take());
                }
                snapshot.try_lock().ok().map(|s| s.clone())
            },
            Duration::from_secs(15),
        )
        .unwrap();
        assert_eq!(attempts, 4);
        assert_eq!(actual.state, ApplicationState::Ready);
    }
    #[test]
    fn metadata_settings_snapshot_acquisition_timeout_does_not_fabricate_a_snapshot() {
        let snapshot = std::sync::Mutex::new(ApplicationSnapshot::default());
        let owner = snapshot.lock().unwrap();
        let mut attempts = 0;
        let actual = snapshot_with(
            || {
                attempts += 1;
                snapshot.try_lock().ok().map(|s| s.clone())
            },
            Duration::ZERO,
        );
        assert!(actual.is_none());
        assert_eq!(attempts, 1);
        assert!(snapshot.try_lock().is_err());
        assert_eq!(owner.state, ApplicationState::Starting);
    }
    fn export(image: &slint::SharedPixelBuffer<slint::Rgba8Pixel>, name: &str) {
        if let Some(directory) = std::env::var_os("KOUPHONIC_METADATA_LAYOUT_DIR") {
            use std::io::Write;
            let directory = PathBuf::from(directory);
            assert!(
                directory.is_absolute()
                    && directory
                        .starts_with(std::env::current_dir().unwrap().join("dev/artifacts"))
            );
            let mut file = std::io::BufWriter::new(
                fs::File::create_new(directory.join(format!("{name}.ppm"))).unwrap(),
            );
            write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
            for pixel in image.as_slice() {
                file.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
            }
            file.flush().unwrap();
        }
    }
    #[test]
    fn metadata_settings_ui_layout_max_fonts_minimum_windows_and_both_rails() {
        let view = super::super::tests::isolated_component();
        configure_window_palette(&view);
        view.set_ready(true);
        view.set_section(2);
        view.set_metadata_rows(ModelRc::new(slint::VecModel::from(vec![
            ArtistSelectorRow {
                family: 1,
                key: "TXXX".into(),
                description: "Artist: 演奏者".into(),
            },
        ])));
        view.set_metadata_saved_label("Saved revision 3 · Unsaved changes".into());
        view.set_metadata_validation(
            "Duplicate normalized source; TP1 and TPE1 are the same field.".into(),
        );
        view.set_metadata_dirty(true);
        view.set_metadata_refresh_active(true);
        view.set_metadata_cancelling(true);
        view.set_metadata_refresh_message(
            "Cancellation requested. Waiting for current read and database work to retire.".into(),
        );
        view.show().unwrap();
        let mut cases = Vec::new();
        for font in [14, 40] {
            for rail in [false, true] {
                for (width, height) in [(624., 441.), (1000., 700.)] {
                    project_presentation(
                        &view,
                        kouphonic::settings::PresentationSettings {
                            fonts: kouphonic::settings::FontSettings {
                                large: font,
                                regular: font,
                                sidebar: font,
                                current_lyric: 64,
                                other_lyrics: 64,
                            },
                            sidebar_expanded: rail,
                            ..Default::default()
                        },
                    );
                    view.window()
                        .set_size(slint::LogicalSize::new(width, height));
                    view.invoke_scroll_section(0.);
                    slint::platform::update_timers_and_animations();
                    let _ = view.window().take_snapshot().unwrap();
                    slint::platform::update_timers_and_animations();
                    let image = view.window().take_snapshot().unwrap();
                    export(&image, &format!("main-{font}-{rail}-{width}"));
                    let available = view.get_settings_content_width();
                    assert!(available > 100. && available < width);
                    cases.push((font, rail, width, height, available));
                    view.invoke_scroll_section(1_000_000.);
                    slint::platform::update_timers_and_animations();
                    let _ = view.window().take_snapshot().unwrap();
                    // Library is now an independent compact category; a tall
                    // client can contain it without needing a scroll offset.
                    assert!(view.get_settings_scroll_y() <= 0.);
                }
            }
        }
        view.hide().unwrap();
        drop(view);
        let probe = layout::Probe::new().unwrap();
        probe.show().unwrap();
        for (font, rail, width, height, available) in cases {
            probe.set_font_size(font as i32);
            probe
                .window()
                .set_size(slint::LogicalSize::new(available + 14., height));
            probe.invoke_scroll_to(0.);
            slint::platform::update_timers_and_animations();
            let _ = probe.window().take_snapshot().unwrap();
            slint::platform::update_timers_and_animations();
            let _ = probe.window().take_snapshot().unwrap();
            assert!(probe.get_panel_width() <= available + 0.5);
            assert!(
                probe.get_labels_contained(),
                "labels at {font}/{rail}/{width}, available {available}"
            );
            assert!(probe.get_refresh_y() > probe.get_save_y());
            assert!(
                probe.get_cancel_bottom() <= probe.get_panel_height() + 0.5,
                "panel overflow {font}/{rail}/{width}, available {available}: cancel {} panel {}",
                probe.get_cancel_bottom(),
                probe.get_panel_height()
            );
            probe.invoke_scroll_to(probe.get_save_y());
            slint::platform::update_timers_and_animations();
            export(
                &probe.window().take_snapshot().unwrap(),
                &format!("save-{font}-{rail}-{width}"),
            );
            probe.invoke_scroll_to(probe.get_refresh_y());
            slint::platform::update_timers_and_animations();
            export(
                &probe.window().take_snapshot().unwrap(),
                &format!("refresh-{font}-{rail}-{width}"),
            );
            println!(
                "METADATA_LAYOUT font={font} expanded={rail} client={width}x{height} available={available} panel={} save_y={} refresh_y={} bottom={}",
                probe.get_panel_width(),
                probe.get_save_y(),
                probe.get_refresh_y(),
                probe.get_cancel_bottom()
            );
        }
        probe.hide().unwrap();
    }
    #[test]
    fn metadata_settings_ui_edit_reorder_validate_save_ack_and_draft_retention() {
        let view = super::super::tests::isolated_component();
        let root = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!(
                "metadata-ui-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Kouphonic.exe"), b"disposable UI fixture").unwrap();
        let app = Rc::new(
            Application::start_at(
                kouphonic::storage::AppPaths::from_executable(&root.join("Kouphonic.exe")).unwrap(),
            )
            .unwrap(),
        );
        let state = Rc::new(RefCell::new(DisplayState::default()));
        let editor = register(&view, &app, &state);
        wait(|| {
            app.snapshot()
                .is_some_and(|s| s.state == ApplicationState::Ready)
        });
        let snapshot = acquire_snapshot(&app);
        // The production shell publishes availability before the settings editor.
        present_library_controls(&view, &snapshot);
        present(&view, &snapshot, &editor, &app);
        assert_eq!(view.get_metadata_rows().row_count(), 3);
        view.invoke_metadata_edit(1, 1, "TP1".into());
        view.invoke_metadata_add();
        view.invoke_metadata_edit(3, 0, "".into());
        view.invoke_metadata_edit(3, 1, "TPE1".into());
        assert!(view.get_metadata_validation().contains("duplicates"));
        view.invoke_metadata_save();
        assert!(editor.borrow().submitted.is_none());
        view.invoke_metadata_reorder(3, 0);
        view.invoke_metadata_reorder(1, -1);
        let save_draft = editor.borrow().draft.clone();
        assert!(save_draft.mapping().is_ok());
        // A known Busy refusal did not submit a write. Exercise the displayed
        // explicit retry while retaining the exact draft; never replay an
        // admitted/uncertain request or treat any other refusal as transient.
        wait(|| {
            view.invoke_metadata_save();
            if editor.borrow().submitted.is_some() {
                return true;
            }
            assert_eq!(
                view.get_metadata_validation().as_str(),
                "Save was not accepted: Busy. Your draft is retained; try again.",
                "Unexpected Save refusal: ready={} loaded={} closing={}",
                view.get_ready(),
                editor.borrow().loaded,
                view.get_closing(),
            );
            assert_eq!(editor.borrow().draft, save_draft);
            assert_eq!(acquire_snapshot(&app).metadata.save_request, 0);
            eprintln!("Legacy metadata fixture: explicit retry after known Busy nonadmission");
            false
        });
        assert!(editor.borrow().submitted.is_some());
        wait(|| {
            let s = acquire_snapshot(&app);
            present(&view, &s, &editor, &app);
            editor.borrow().submitted.is_none()
        });
        assert!(!view.get_metadata_dirty());
        assert_eq!(view.get_metadata_rows().row_data(0).unwrap().key, "TPE1");
        assert_eq!(acquire_snapshot(&app).metadata.saved.revision, 2);
        assert_eq!(acquire_snapshot(&app).metadata.refresh.request_id, 0);
        assert_eq!(acquire_snapshot(&app).import.request_id, 0);
        view.invoke_metadata_edit(0, 2, "invalid description".into());
        {
            let editor = editor.borrow();
            let row = &editor.draft.artist[0];
            assert_eq!(row.family, NativeFamily::Id3v2);
            assert_eq!(row.key, "TPE1");
            assert_eq!(row.description.as_deref(), Some("invalid description"));
            assert_eq!(
                row.selector().unwrap_err(),
                kouphonic::metadata::text::MappingError::InvalidSelector
            );
        }
        // The registry bridge reports the shared native-selector explanation;
        // descriptions remain exclusive to ID3 TXXX, without an old row prefix.
        assert_eq!(view.get_metadata_validation().as_str(), "Use a native ASCII key (up to 128 bytes), uppercase ID3/INFO IDs, and an exact nonempty description (up to 128 UTF-8 bytes) only for ID3 TXXX. Artwork and lyrics are excluded.");
        assert!(view.get_metadata_dirty());
        let before_request = acquire_snapshot(&app).metadata.save_request;
        view.invoke_metadata_save();
        assert!(editor.borrow().submitted.is_none());
        assert_eq!(acquire_snapshot(&app).metadata.save_request, before_request);
        assert_eq!(
            editor.borrow().draft.artist[0].description.as_deref(),
            Some("invalid description")
        );
        view.invoke_metadata_discard();
        assert!(!view.get_metadata_dirty());
        assert!(view.get_metadata_validation().is_empty());
        {
            let editor = editor.borrow();
            assert_eq!(&editor.draft, editor.saved.as_ref());
        }
        app.request_close();
        wait(|| {
            app.snapshot()
                .is_some_and(|s| s.state == ApplicationState::Closed)
        });
        drop(view);
        drop(state);
        drop(editor);
        Rc::try_unwrap(app).ok().unwrap().join().unwrap();
        let resolved = fs::canonicalize(&root).unwrap();
        assert!(resolved.starts_with(
            fs::canonicalize(std::env::current_exe().unwrap().parent().unwrap()).unwrap()
        ));
        fs::remove_dir_all(resolved).unwrap();
    }
    #[test]
    fn metadata_settings_ui_details_long_values_and_actions_fit() {
        let view = super::super::tests::isolated_component();
        configure_window_palette(&view);
        view.set_ready(true);
        view.show().unwrap();
        let mut cases = Vec::new();
        for font in [14, 40] {
            for rail in [false, true] {
                for (width, height) in [(624., 441.), (1000., 700.), (1600., 900.)] {
                    project_presentation(
                        &view,
                        kouphonic::settings::PresentationSettings {
                            fonts: kouphonic::settings::FontSettings {
                                large: font,
                                regular: font,
                                sidebar: font,
                                ..Default::default()
                            },
                            sidebar_expanded: rail,
                            ..Default::default()
                        },
                    );
                    view.window()
                        .set_size(slint::LogicalSize::new(width, height));
                    view.set_shown_scene(view.get_target_scene());
                    slint::platform::update_timers_and_animations();
                    let _ = view.window().take_snapshot().unwrap();
                    view.set_section(3);
                    slint::platform::update_timers_and_animations();
                    let _ = view.window().take_snapshot().unwrap();
                    let rect = CardRect {
                        width: view.get_settings_content_width(),
                        height: height - view.get_dock_height(),
                        ..Default::default()
                    };
                    assert!(rect.width > 0. && rect.height > 0.);
                    cases.push((font, rail, width, rect.width, rect.height));
                }
            }
        }
        view.hide().unwrap();
        drop(view);
        let probe = layout::DetailsProbe::new().unwrap();
        probe.set_values(format!("title\n{}\nartist (ordered list)\n[1] AC/DC\n[2] Artist: 演奏者\nalbum\nAlbum\ndate\n2026-10\ntrack_number\n03/12\ngenre (ordered list)\n(17)\ncomposer (ordered list)\nName\noriginal_artist (ordered list)\nName", "Long selected value 音楽 ".repeat(160)).into());
        probe.show().unwrap();
        for (font, rail, client, width, height) in cases {
            probe.set_font_size(font as i32);
            probe
                .window()
                .set_size(slint::LogicalSize::new(width + 14., height));
            slint::platform::update_timers_and_animations();
            let _ = probe.window().take_snapshot().unwrap();
            slint::platform::update_timers_and_animations();
            let _ = probe.window().take_snapshot().unwrap();
            assert!(
                probe.get_labels_contained(),
                "details labels {font}/{rail}/{client} ({width}x{height})"
            );
            assert!(probe.get_content_bottom() <= probe.get_content_height() + 0.5);
            probe.invoke_bottom();
            slint::platform::update_timers_and_animations();
            export(
                &probe.window().take_snapshot().unwrap(),
                &format!("details-{font}-{rail}-{client}"),
            );
            println!(
                "METADATA_DETAILS_LAYOUT font={font} expanded={rail} client={client} card={width}x{height}"
            );
        }
        probe.hide().unwrap();
    }
    #[test]
    fn metadata_settings_ui_compact_info_opens_popup_by_keyboard_and_escape_returns() {
        let view = super::super::tests::isolated_component();
        configure_window_palette(&view);
        view.set_ready(true);
        project_presentation(
            &view,
            kouphonic::settings::PresentationSettings {
                fonts: kouphonic::settings::FontSettings {
                    large: 40,
                    regular: 40,
                    sidebar: 40,
                    ..Default::default()
                },
                sidebar_expanded: true,
                ..Default::default()
            },
        );
        view.set_information_has_target(true);view.set_information_token("generated-layout-target".into());
        let weak=view.as_weak();view.on_information_open(move |_|{if let Some(view)=weak.upgrade(){view.invoke_show_information_popup();}});
        view.set_metadata_details_message("Selected snapshot mapping 1. Latest attempt mapping 2: partial; last good values retained.".into());
        view.set_metadata_details_values("Title\n[1] Original\nArtist (ordered list)\n[1] AC/DC\n[2] 演奏者\nAlbum\nAlbum\nDate\n2026-10".into());
        view.show().unwrap();
        view.window().set_size(slint::LogicalSize::new(624., 441.));
        view.set_shown_scene(view.get_target_scene());
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
        view.invoke_focus_metadata_card();
        super::super::tests::key(&view, slint::platform::Key::Return);
        assert_eq!(view.get_section(), 0);
        assert!(view.get_information_popup() && view.get_metadata_card_visible());
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
        slint::platform::update_timers_and_animations();
        export(
            &view.window().take_snapshot().unwrap(),
            "details-main-40-true-624",
        );
        super::super::tests::key(&view, slint::platform::Key::Escape);
        assert_eq!(view.get_section(), 0);
        // Information remains available on Songs after returning from Details.
        assert!(view.get_metadata_card_visible());
        view.hide().unwrap();
    }
}

#[cfg(test)]
#[path = "../dev/tests/metadata_presenter_s8.rs"]
mod s8_tests;

#[cfg(test)]
#[path = "../dev/tests/ui_metadata_actions.rs"]
mod action_tests;

#[cfg(test)]
mod import_recovery_tests {
    use super::*;
    use kouphonic::{import::ImportStatus as S, metadata::technical::ProbeStopReason as R};
    use std::time::{Duration, Instant};

    #[test]
    fn composed_import_recovery_metadata_publisher_phase_cause_cancel_and_retirement() {
        let sandbox = kouphonic::test_support::Sandbox::new("metadata-recovery-publisher");
        let app = Application::start_at(sandbox.paths.clone()).unwrap();
        let view = super::super::tests::isolated_component();
        view.set_ready(true);
        let editor = Rc::new(RefCell::new(Editor::default()));
        let mut snapshot = ApplicationSnapshot {
            presentation_ready: true,
            ..Default::default()
        };
        snapshot.metadata.refresh.request_id = 61;
        snapshot.metadata.refresh.mapping_revision = 2;
        snapshot.metadata.refresh.metadata_refresh = true;
        snapshot.metadata.refresh.target = 9;
        snapshot.metadata.refresh.processed = 4;
        snapshot.metadata.refresh.committed = 3;
        snapshot.metadata.refresh.errors = 1;
        let cases = [
            (
                S::WaitingForPlayback,
                R::None,
                "Metadata reread waiting for decoder availability",
            ),
            (S::Scanning, R::None, "Scanning"),
            (
                S::RetiringProbe,
                R::AvailabilityExpired,
                "Decoder wait expired; waiting for the original request",
            ),
            (
                S::RetiringProbe,
                R::DeliveryUnavailable,
                "The decoder owner did not service the request; waiting",
            ),
            (
                S::RetiringProbe,
                R::UserCancel,
                "Cancellation requested; waiting for the original request",
            ),
            (
                S::RetiringProbe,
                R::EngineClosing,
                "Closing; waiting for the original decoder request",
            ),
            (
                S::Deferred,
                R::AvailabilityExpired,
                "Metadata reread deferred: decoder availability wait expired. Last-good metadata was kept.",
            ),
            (
                S::Deferred,
                R::DeliveryUnavailable,
                "Metadata reread deferred: the decoder owner did not service the request. Last-good metadata was kept.",
            ),
            (S::Cancelled, R::UserCancel, "Cancelled"),
            (
                S::Cancelled,
                R::EngineClosing,
                "Metadata reread cancelled because the decoder owner is closing.",
            ),
            (S::Failed, R::None, "Failed"),
            (S::Completed, R::None, "Completed"),
        ];
        for (status, reason, expected) in cases {
            snapshot.metadata.refresh.status = status;
            snapshot.metadata.refresh.probe_stop_reason = reason;
            present(&view, &snapshot, &editor, &app);
            let text = view.get_metadata_refresh_message();
            assert!(text.contains(expected), "{text}");
            assert!(text.contains("4 / 9 processed; 3 committed; 1 errors"));
            assert!(view.get_metadata_refresh_active());
            assert!(matches!(
                action_command(&editor.borrow(), MetadataAction::Cancel),
                Ok(Command::CancelMetadataRefresh { request_id: 61 })
            ));
            view.set_metadata_refresh_message("Callback feedback".into());
            present(&view, &snapshot, &editor, &app);
            assert_eq!(view.get_metadata_refresh_message(), text);
        }
        snapshot.metadata.refresh.request_id = 62;
        snapshot.metadata.refresh.status = S::RetiringProbe;
        snapshot.metadata.refresh.probe_stop_reason = R::UserCancel;
        present(&view, &snapshot, &editor, &app);
        assert!(view.get_metadata_refresh_message().contains("Reread 62"));
        assert!(matches!(
            action_command(&editor.borrow(), MetadataAction::Cancel),
            Ok(Command::CancelMetadataRefresh { request_id: 62 })
        ));
        snapshot.metadata.cancel_requested = Some(61); // stale A cancel cannot target B.
        present(&view, &snapshot, &editor, &app);
        assert!(!view.get_metadata_cancelling());
        snapshot.metadata.cancel_requested = Some(62);
        present(&view, &snapshot, &editor, &app);
        assert!(view.get_metadata_cancelling());
        assert!(action_command(&editor.borrow(), MetadataAction::Cancel).is_err());
        snapshot.metadata.refresh.status = S::Cancelled;
        snapshot.metadata.refresh.retired = true;
        present(&view, &snapshot, &editor, &app);
        assert!(!view.get_metadata_refresh_active());
        assert!(action_command(&editor.borrow(), MetadataAction::Cancel).is_err());
        app.request_close();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !app
            .snapshot()
            .is_some_and(|s| s.state == kouphonic::application::ApplicationState::Closed)
        {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        app.join().unwrap();
    }
}

fn write_field_detail_text(
    out: &mut impl std::fmt::Write,
    values: &[kouphonic::worker::metadata::FieldDetailValue],
    registry: &kouphonic::library_fields::FieldRegistry,
) -> std::fmt::Result {
    for field in &registry.fields {
        out.write_str(&field.name)?;
        out.write_char('\n')?;
        let mut found = false;
        for item in values.iter().filter(|v| v.field == field.id) {
            found = true;
            let v = &item.value;
            let o = &v.origin;
            write!(
                out,
                "  [{}] {}\n  {}: {} · Native occurrence {}",
                item.ordinal + 1,
                v.text,
                super::field_settings::family_label(o.family),
                o.selector.editor_line(),
                o.occurrence + 1
            )?;
            if let Some(version) = o.id3_version {
                write!(out, " · ID3v2.{version}")?;
            }
            if let Some(kind) = o.data_type {
                write!(out, " · MP4 data type {kind}")?;
            }
            if let Some(position) = o.value_position {
                write!(out, " · Value {}", position + 1)?;
            }
            if let Some(original) = &o.original_text {
                write!(out, " · Original text: {original:?}")?;
            }
            if let Some(code) = o.original_code {
                if matches!(o.selector.key(), "trkn" | "disk") {
                    write!(out, " · Original component: {code}")?;
                } else {
                    write!(out, " · Original code: {code}")?;
                }
            }
            if let Some(TypedValue::Date(date)) = &v.typed {
                write!(out, " · Checked date: {date:?}")?;
            }
            for warning in &v.warnings {
                write!(out, " · Warning: {warning:?}")?;
            }
            out.write_char('\n')?;
        }
        if !found {
            out.write_str("  No value on this page.\n")?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../dev/tests/ui_model_retention.rs"]
mod model_retention_tests;

// Legacy text fixtures share the production streaming formatter.
#[cfg(test)]
fn detail_text(values: &[kouphonic::worker::MetadataDetailValue]) -> String {
    let mut text = String::new();
    write_detail_text(&mut text, values).expect("String formatting");
    text
}
