// GPL-3.0-only. Generated UI adapters; original capture/Driver owners retain work.
use super::interaction_actions::{
    self as a, Admission, DestinationChoice, DestinationKind, DismissReason, InteractionAction,
    PickerPhase, PickerSubmit, SourceSelector,
};
use super::*;
use crate::ui::{DestinationKind as UiKind, DestinationPickerRow};
#[derive(PartialEq)]
struct Projection {
    key: a::PickerKey,
    continuation: slint::SharedString,
    playlist_revision: slint::SharedString,
    queue_revision: slint::SharedString,
}
#[derive(Clone, Copy)]
pub(super) struct RowPlay {
    pub scope: s::ScopeStamp,
    pub track: TrackId,
    pub document: FieldActionProof,
    pub epoch: u64,
}

#[derive(Default)]
pub(super) struct Presentation {
    pub document: Cell<Option<FieldActionProof>>,
    pub row_play_cleanup: Cell<bool>,
    pending_row_play: Cell<Option<RowPlay>>,
    owned_intent: Cell<Option<a::IntentId>>,
    show_picker: Cell<bool>,
    origin: Cell<(i32, i32, i32)>,
    projection: RefCell<Option<Projection>>,
    opening: RefCell<Option<(a::PickerKey, slint::SharedString)>>,
    // The original Application receipt is affine cleanup evidence. Retain its
    // exact identity through both owner consumption and interaction ACK.
    terminal_receipt: RefCell<Option<kouphonic::application::QueuePreparationTerminalReceipt>>,
}
fn kind(value: UiKind) -> DestinationKind {
    match value {
        UiKind::Playlist => DestinationKind::Playlist,
        UiKind::Queue => DestinationKind::Queue,
    }
}
/// Keep exact editor text and its validation echo on the same shared string.
/// Equal publications reuse the current properties, preserving editor state.
fn draft_projection(
    exact: &str,
    current: slint::SharedString,
    current_normalized: slint::SharedString,
) -> (slint::SharedString, slint::SharedString, bool) {
    let normalized = super::super::playlist_presentation::normalized_name(exact).unwrap_or("");
    let valid = !normalized.is_empty();
    let draft = if current.as_str() == exact {
        current
    } else {
        exact.into()
    };
    let normalized = if normalized == draft.as_str() {
        draft.clone()
    } else if normalized == current_normalized.as_str() {
        current_normalized
    } else {
        normalized.into()
    };
    (draft, normalized, valid)
}
fn action(value: i32) -> Option<InteractionAction> {
    match value {
        0 => Some(InteractionAction::Play),
        1 | 2 => Some(InteractionAction::Destination),
        3 => Some(InteractionAction::Shuffle),
        _ => None,
    }
}
impl Coordinator {
    pub(super) fn observe_interaction_terminal_receipt(&self) {
        if self.interaction_ui.terminal_receipt.borrow().is_some() {
            return;
        }
        let ticket = self.action.borrow().as_ref().filter(|d| {
            d.done() && d.action_effect().publication == PublicationEffect::ReadbackRequired
        }).map(|d| d.ticket());
        let Some(receipt) = ticket.and_then(|t| self.app.queue_preparation_terminal_receipt(t)) else {
            return;
        };
        if self.interaction_readback_resolved(receipt.ticket(), receipt.outcome()) {
            *self.interaction_ui.terminal_receipt.borrow_mut() = Some(receipt);
        }
    }
    pub(super) fn acknowledge_interaction_terminal_receipt(&self) {
        // Driver retirement and its original release hooks precede receipt
        // consumption. Refusal retains the same token for ordinary progress.
        if self.action.borrow().is_some() {
            return;
        }
        let receipt = self.interaction_ui.terminal_receipt.borrow_mut().take();
        let Some(receipt) = receipt else { return; };
        let witness = receipt.clone();
        match self.app.acknowledge_queue_preparation_terminal_receipt(receipt) {
            Err(original) => {
                *self.interaction_ui.terminal_receipt.borrow_mut() = Some(original);
            }
            Ok(()) => {
                if !self.interaction_terminal_receipt_acknowledged(witness.ticket(), witness.outcome()) {
                    *self.interaction_ui.terminal_receipt.borrow_mut() = Some(witness);
                    self.error("Original terminal receipt consumption is confirmed; interaction cleanup acknowledgment is still pending.");
                }
            }
        }
    }
    pub(super) fn interaction_receipt_pending(&self) -> bool {
        self.interaction_ui.terminal_receipt.borrow().is_some()
    }
    pub(super) fn request_ui_interaction(
        &self,
        source: SourceSelector,
        action: InteractionAction,
        control: u32,
        document: Option<FieldActionProof>,
    ) {
        let play_epoch =
            (action != InteractionAction::Destination).then(|| self.app.transport_intent_epoch());
        self.submit_ui_interaction(source, action, control, document, play_epoch);
    }
    pub(super) fn request_row_play(&self, view: &MainWindow, request: RowPlay) {
        if !self.row_play_current(view, request) {
            return;
        }
        self.interaction_ui.pending_row_play.set(Some(request));
        self.supersede_row_play_capture();
        self.advance_row_play(view);
    }
    pub(super) fn supersede_row_play_capture(&self) {
        let active = self.interaction.borrow().row_play_session();
        if let Some(session) = active.filter(|s| {
            matches!(s.phase, PickerPhase::Preparing | PickerPhase::Choosing)
        }) {
            // Before a grant, retire the older capture through its original owner.
            self.dismiss_interaction(session.key, DismissReason::Navigation);
        }
    }
    pub(super) fn row_play_in_progress(&self) -> bool {
        self.interaction.borrow().row_play_session().is_some()
            || self.action.borrow().as_ref().is_some_and(Driver::is_keyboard_row_play)
            || self.keyboard_retirement.borrow().is_some()
            || self.interaction_ui.row_play_cleanup.get()
    }
    pub(super) fn discard_row_play(&self) {
        self.interaction_ui.pending_row_play.set(None);
    }
    #[cfg(test)]
    pub(super) fn pending_row_play_track(&self) -> Option<TrackId> {
        self.interaction_ui.pending_row_play.get().map(|request| request.track)
    }
    fn row_play_current(&self, view: &MainWindow, request: RowPlay) -> bool {
        !self.closing.get()
            && !self.fatal_sql.get()
            && !view.get_closing()
            && !view.get_track_table_busy()
            && !view.get_table_modal_blocked()
            && !view.get_license_open()
            && view.get_main_content_visible()
            && view.get_ready()
            && !view.get_sort_pending()
            && (view.get_songs_visible() || view.get_section() == 4 && view.get_detail_available())
            && self.table.live.get() == Some(request.scope)
            && self.table.capture_document() == Some(request.document)
            && self.app.transport_intent_epoch() == request.epoch
    }
    pub(super) fn advance_row_play(&self, view: &MainWindow) {
        let Some(request) = self.interaction_ui.pending_row_play.get() else {
            return;
        };
        if !self.row_play_current(view, request) {
            self.discard_row_play();
            return;
        }
        if self.row_play_in_progress() {
            return;
        }
        self.discard_row_play();
        self.submit_ui_interaction(
            SourceSelector::TrackRow {
                scope: request.scope,
                track: request.track,
            },
            InteractionAction::Play,
            100,
            Some(request.document),
            Some(request.epoch),
        );
    }
    fn submit_ui_interaction(
        &self,
        source: SourceSelector,
        action: InteractionAction,
        control: u32,
        document: Option<FieldActionProof>,
        play_epoch: Option<u64>,
    ) {
        if !matches!(
            source,
            SourceSelector::PlaylistRow { .. } | SourceSelector::CheckedPlaylists { .. }
        ) && document.is_none()
        {
            self.error("The field document is synchronizing. Use its current controls after synchronization.");
            return;
        }
        let Some(id) = self.interaction.borrow_mut().issue_intent() else {
            self.error("Another interaction is still pending.");
            return;
        };
        self.interaction_ui.document.set(document);
        if let Some(view) = self.view.upgrade() {
            let slot = match action {
                InteractionAction::Destination => 0,
                InteractionAction::Play => 1,
                InteractionAction::Shuffle => 2,
            };
            let origin = match source {
                SourceSelector::TrackRow { track, .. } => (
                    if view.get_section() == 4 { 1 } else { 0 },
                    self.table
                        .visible
                        .borrow()
                        .iter()
                        .find(|r| r.track == track)
                        .map_or(-1, |r| r.index as i32),
                    0,
                ),
                SourceSelector::CheckedTracks { .. } => {
                    (if view.get_section() == 4 { 1 } else { 0 }, -1, slot)
                }
                SourceSelector::GroupRow(handle) => {
                    let rows = view.get_group_values();
                    let index = (0..rows.row_count().min(128)).find(|&i| {
                        rows.row_data(i).is_some_and(|r| {
                            self.fields
                                .browser
                                .borrow()
                                .capture(
                                    &r.token,
                                    &view.get_group_scope(),
                                    &view.get_group_display(),
                                )
                                .ok()
                                == Some(handle)
                        })
                    });
                    (2, index.map_or(-1, |i| i as i32), slot + 1)
                }
                SourceSelector::CheckedGroups { .. } => (2, -1, slot),
                SourceSelector::PlaylistRow { stamp, .. } => {
                    let rows = view.get_playlist_rows();
                    let index = (0..rows.row_count().min(128)).find(|&i| {
                        rows.row_data(i)
                            .is_some_and(|r| r.token.as_str() == super::key(stamp))
                    });
                    (3, index.map_or(-1, |i| i as i32), slot + 1)
                }
                SourceSelector::CheckedPlaylists { .. } => (3, -1, slot),
            };
            self.interaction_ui.origin.set(origin);
        }
        self.interaction_ui
            .show_picker
            .set(action == InteractionAction::Destination);
        self.fields.group_operation_proof.set(document);
        let result = self.request_interaction(a::ExplicitIntent {
            id,
            source,
            action,
            origin: a::Origin {
                visit: self.keyboard_navigation.get(),
                control,
            },
            play_epoch,
        });
        self.interaction_ui
            .owned_intent
            .set(matches!(result, Admission::Accepted(_)).then_some(id));
        if matches!(result, Admission::Accepted(_))
            && matches!(
                source,
                SourceSelector::TrackRow { .. } | SourceSelector::CheckedTracks { .. }
            )
        {
            self.table.redirect_interaction_capture(true);
        }
        if matches!(result, Admission::Accepted(_)) {
            self.discard_row_play();
        } else {
            self.error(format!("Action was not admitted: {result:?}"));
        }
    }
    pub(super) fn interaction_ui_callbacks(owner: &Rc<Self>, view: &MainWindow) {
        let weak = Rc::downgrade(owner);
        view.on_interaction_navigation(move || {
            if let Some(o) = weak.upgrade() {
                o.discard_row_play();
                let session = o.interaction.borrow().session();
                if let Some(s) = session {
                    o.dismiss_interaction(s.key, DismissReason::Navigation);
                }
                if let Some(v) = o.view.upgrade() {
                    v.set_destination_picker_open(false);
                }
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_group_action(move |token, code, scope, display| {
            let Some(o) = weak.upgrade() else { return };
            let Some(action) = action(code) else { return };
            let handle = o.fields.browser.borrow().capture(&token, &scope, &display);
            match handle {
                Ok(h) => o.request_ui_interaction(
                    SourceSelector::GroupRow(h),
                    action,
                    300 + code as u32,
                    o.field_document(),
                ),
                Err(e) => o.error(e),
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_group_bulk_action(move |code, display| {
            let Some(o) = weak.upgrade() else { return };
            let Some(action) = action(code) else { return };
            let proof = {
                let groups = o.groups.borrow();
                if groups.display_key() != display.as_str() {
                    return;
                }
                groups.proof()
            };
            if let Some(display) = proof {
                o.request_ui_interaction(
                    SourceSelector::CheckedGroups { display },
                    action,
                    400 + code as u32,
                    o.field_document(),
                );
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_action(move |code, token, revision, bulk| {
            let Some(o) = weak.upgrade() else { return };
            if code == PlaylistAction::Delete {
                if !o.interaction_busy() {
                    o.playlist_action(code, &token, &revision, bulk);
                } else {
                    o.error("Another captured action is pending.");
                }
                return;
            }
            if !o.revision_matches(&revision) {
                o.error("The Playlist page changed.");
                return;
            }
            let Some(scope) = o.selection.borrow().scope() else {
                return;
            };
            let source = if bulk {
                SourceSelector::CheckedPlaylists { scope }
            } else {
                let Some(row) = o.lookup(&token, &revision, false) else {
                    return;
                };
                SourceSelector::PlaylistRow {
                    scope,
                    stamp: row.stamp,
                }
            };
            let action = match code {
                PlaylistAction::Play => InteractionAction::Play,
                PlaylistAction::Shuffle => InteractionAction::Shuffle,
                PlaylistAction::AddPlaylist | PlaylistAction::AddQueue => {
                    InteractionAction::Destination
                }
                _ => return,
            };
            o.request_ui_interaction(source, action, if bulk { 600 } else { 500 }, None);
        });
        let weak = Rc::downgrade(owner);
        view.on_picker_issue_request(move |session| {
            let Some(o) = weak.upgrade() else {
                return "".into();
            };
            let key = o.interaction.borrow().resolve_key(&session);
            key.and_then(|k| o.interaction.borrow_mut().issue_submit(k))
                .map(|id| id.opaque().into())
                .unwrap_or_default()
        });
        let weak = Rc::downgrade(owner);
        view.on_picker_draft_edited(move |session, column, exact| {
            if let Some(o) = weak.upgrade() {
                let key = o.interaction.borrow().resolve_key(&session);
                if let Some(key) = key {
                    o.interaction
                        .borrow_mut()
                        .edit_draft(key, kind(column), &exact);
                }
                if let Some(v) = o.view.upgrade() {
                    o.publish_interaction_ui(&v);
                }
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_picker_append(move |session, column, token, revision, request| {
            let Some(o) = weak.upgrade() else { return };
            let Some(v) = o.view.upgrade() else { return };
            let key = o.interaction.borrow().resolve_key(&session);
            let Some(key) = key else { return };
            let submit = o.interaction.borrow().resolve_submit(key, &request);
            let Some(request) = submit else {
                o.error("This destination request is no longer current.");
                return;
            };
            let column = kind(column);
            let stamp = match column {
                DestinationKind::Playlist => {
                    if revision != v.get_picker_playlist_revision() {
                        None
                    } else {
                        o.destinations.borrow().page().and_then(|p| {
                            p.rows
                                .iter()
                                .find(|r| {
                                    format!(
                                        "{}@{}",
                                        super::key(r.stamp),
                                        o.destination_revision.borrow()
                                    ) == token.as_str()
                                })
                                .map(|r| r.stamp)
                        })
                    }
                }
                DestinationKind::Queue => o.queue.destination_stamp(&token, &revision),
            };
            let Some(stamp) = stamp else {
                o.error("The destination page changed. Use its current Add control.");
                return;
            };
            let result = o.submit_picker(PickerSubmit {
                key,
                request,
                kind: column,
                choice: DestinationChoice::Existing(stamp),
            });
            if !matches!(result, Admission::Accepted(_)) {
                o.error(format!("Destination was not admitted: {result:?}"));
            }
            o.publish_interaction_ui(&v);
        });
        let weak = Rc::downgrade(owner);
        view.on_picker_create(move |session, column, name, request| {
            let Some(o) = weak.upgrade() else { return };
            let key = o.interaction.borrow().resolve_key(&session);
            let Some(key) = key else { return };
            let submit = o.interaction.borrow().resolve_submit(key, &request);
            let Some(request) = submit else { return };
            let result = o.submit_picker(PickerSubmit {
                key,
                request,
                kind: kind(column),
                choice: DestinationChoice::Create(name.to_string()),
            });
            if !matches!(result, Admission::Accepted(_)) {
                o.error(format!("Create was not admitted: {result:?}"));
            }
            if let Some(v) = o.view.upgrade() {
                o.publish_interaction_ui(&v);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_picker_page_requested(move |session, column, cursor, revision| {
            let Some(o) = weak.upgrade() else { return };
            if column != UiKind::Playlist {
                return;
            };
            if o.interaction.borrow().resolve_key(&session).is_some()
                && o.destination_revision.borrow().as_str() == revision.as_str()
            {
                o.page(&cursor, true);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_picker_dismissed(move |session| {
            if let Some(o) = weak.upgrade() {
                let key = o.interaction.borrow().resolve_key(&session);
                if let Some(key) = key {
                    o.dismiss_interaction(key, DismissReason::Backdrop);
                }
                if let Some(v) = o.view.upgrade() {
                    v.set_destination_picker_open(false);
                }
            }
        });
    }
    pub(super) fn interaction_ready_sources(&self) {
        let session = self.interaction.borrow().session();
        let Some(session) = session.filter(|s| s.phase == PickerPhase::Preparing) else {
            return;
        };
        if self.interaction_ui.owned_intent.get() != Some(session.intent) {
            return;
        }
        let menu = self.table.actions.borrow().menu().filter(|m| m.ready);
        let source = if let Some(menu) = menu {
            Some(a::PreparedSource::track(menu.token, menu.serial))
        } else {
            self.staging
                .borrow()
                .as_ref()
                .filter(|s| s.ready && !s.retiring && !s.halted)
                .and_then(|s| s.capture)
                .map(a::PreparedSource::playlists)
        };
        if let Some(source) = source
            && let Err(returned) = self.interaction_source_ready(session.intent, source)
        {
            // Descriptor stays with its original owner; retire only an exact match.
            match returned.source.into_original() {
                Source::Track { capture, serial } => {
                    if self
                        .table
                        .actions
                        .borrow()
                        .menu()
                        .is_some_and(|m| m.token == capture && m.serial == serial)
                    {
                        self.table.actions.borrow_mut().dismiss();
                    }
                }
                Source::Playlists { capture } => {
                    if let Some(stage) = self
                        .staging
                        .borrow_mut()
                        .as_mut()
                        .filter(|s| s.capture == Some(capture))
                    {
                        stage.retiring = true;
                    }
                }
                Source::Groups { capture } => {
                    if self
                        .groups
                        .borrow()
                        .owns_intent_capture(session.intent, capture)
                    {
                        self.groups.borrow_mut().dismiss_intent(session.intent);
                    }
                }
            }
            self.error(format!(
                "Prepared source was rejected: {:?}",
                returned.reason
            ));
            self.dismiss_interaction(session.key, DismissReason::Navigation);
        }
    }
    pub(super) fn publish_interaction_ui(&self, view: &MainWindow) {
        let session = self.interaction.borrow().session();
        if self.interaction_ui.owned_intent.get().is_none() {
            return;
        }
        let outcome = self.interaction.borrow_mut().take_outcome();
        if let Some(outcome) = outcome
            && matches!(
                outcome.disposition,
                a::Disposition::Rejected | a::Disposition::ReadbackRequired
            )
        {
            self.error(outcome.message);
        }
        let Some(session) = session else {
            self.interaction_ui.document.set(None);
            if self.table.actions.borrow().capture_drained() {
                self.table.redirect_interaction_capture(false);
            }
            view.set_destination_picker_open(false);
            self.interaction_ui.opening.borrow_mut().take();
            let focus = self.interaction.borrow_mut().take_focus();
            if let Some((_key, origin, source)) = focus
                && !self.closing.get()
                && origin.visit == self.keyboard_navigation.get()
            {
                let current = match source {
                    SourceSelector::TrackRow { scope, track } => {
                        self.table.live.get() == Some(scope)
                            && self.table.visible.borrow().iter().any(|r| r.track == track)
                    }
                    SourceSelector::CheckedTracks { scope } => self.table.live.get() == Some(scope),
                    SourceSelector::GroupRow(h) => self.fields.browser.borrow().accepts(h),
                    SourceSelector::CheckedGroups { display } => {
                        self.groups.borrow().proof() == Some(display)
                    }
                    SourceSelector::PlaylistRow { scope, stamp } => {
                        self.selection.borrow().scope() == Some(scope)
                            && self
                                .catalog
                                .borrow()
                                .page()
                                .is_some_and(|p| p.rows.iter().any(|r| r.stamp == stamp))
                    }
                    SourceSelector::CheckedPlaylists { scope } => {
                        self.selection.borrow().scope() == Some(scope)
                    }
                };
                if current {
                    let (kind, index, region) = self.interaction_ui.origin.get();
                    view.invoke_restore_interaction_control(kind, index, region);
                } else {
                    view.invoke_collection_focus();
                }
            }
            self.interaction_ui.owned_intent.set(None);
            return;
        };
        if !self.interaction_ui.show_picker.get() {
            view.set_destination_picker_open(false);
            return;
        }
        let visible = matches!(
            session.phase,
            PickerPhase::Choosing | PickerPhase::Submitted(_)
        );
        let new_opening = self.interaction_ui.opening.borrow().as_ref()
            .is_none_or(|(key, _)| *key != session.key);
        if new_opening {
            *self.interaction_ui.opening.borrow_mut() = Some((session.key, session.key.opaque().into()));
            self.destinations.borrow_mut().reset(None);
            self.interaction_ui.projection.borrow_mut().take();
        }
        let opening = self.interaction_ui.opening.borrow().as_ref().unwrap().1.clone();
        let state = self.interaction.borrow();
        let choosing = session.phase == PickerPhase::Choosing && !state.has_pending_submit();
        view.set_picker_session(opening);
        view.set_picker_source_ready(choosing);
        view.set_picker_pending(!choosing);
        for column in [DestinationKind::Playlist, DestinationKind::Queue] {
            let exact = state.draft(session.key, column).unwrap_or("");
            match column {
                DestinationKind::Playlist => {
                    let (draft, normalized, valid) = draft_projection(
                        exact, view.get_picker_playlist_draft(), view.get_picker_normalized_playlist(),
                    );
                    if view.get_picker_playlist_draft() != draft {
                        view.set_picker_playlist_draft(draft.clone());
                    }
                    if view.get_picker_validated_playlist() != draft {
                        view.set_picker_validated_playlist(draft);
                    }
                    if view.get_picker_normalized_playlist() != normalized {
                        view.set_picker_normalized_playlist(normalized);
                    }
                    view.set_picker_can_create_playlist(valid);
                }
                DestinationKind::Queue => {
                    let (draft, normalized, valid) = draft_projection(
                        exact, view.get_picker_queue_draft(), view.get_picker_normalized_queue(),
                    );
                    if view.get_picker_queue_draft() != draft {
                        view.set_picker_queue_draft(draft.clone());
                    }
                    if view.get_picker_validated_queue() != draft {
                        view.set_picker_validated_queue(draft);
                    }
                    if view.get_picker_normalized_queue() != normalized {
                        view.set_picker_normalized_queue(normalized);
                    }
                    view.set_picker_can_create_queue(
                        valid && view.get_queue_user_count() < 16,
                    );
                }
            }
        }
        let message = {
            let destinations = self.destinations.borrow();
            let error = destinations.error().unwrap_or_else(|| state.message());
            let current = view.get_picker_playlist_error();
            if current.as_str() == error { current } else { error.into() }
        };
        drop(state);
        let current = view.get_picker_playlist_revision();
        let playlist_revision = if current.as_str() == self.destination_revision.borrow().as_str() {
            current
        } else {
            self.destination_revision.borrow().as_str().into()
        };
        // Compare the continuation and revision independently; no concatenated
        // scratch key or new string ownership is needed for equal projections.
        let revisions = Projection {
            key: session.key,
            continuation: view.get_destination_next(),
            playlist_revision: playlist_revision.clone(),
            queue_revision: view.get_queue_revision(),
        };
        if self.interaction_ui.projection.borrow().as_ref() != Some(&revisions) {
            let playlists = view.get_playlist_destinations();
            let queues = view.get_queue_choices();
            let pcount = playlists.row_count().min(128);
            let mut firstq = -1;
            let mut lastq = -1;
            for index in 0..queues.row_count().min(17) {
                if queues.row_data(index).is_some_and(|r| !r.temporary) {
                    if firstq < 0 {
                        firstq = index as i32;
                    }
                    lastq = index as i32;
                }
            }
            view.set_picker_first_playlist(if pcount > 0 { 0 } else { -1 });
            view.set_picker_last_playlist(pcount as i32 - 1);
            view.set_picker_first_queue(firstq);
            view.set_picker_last_queue(lastq);
            view.set_picker_playlists(ModelRc::new(slint::MapModel::new(
                playlists,
                |r: PlaylistRow| DestinationPickerRow {
                    token: r.token,
                    label: r.name,
                    ready: r.ready,
                    enabled: r.ready,
                    reason: "".into(),
                },
            )));
            view.set_picker_queues(ModelRc::new(slint::MapModel::new(
                queues,
                |r: crate::ui::QueueChoice| DestinationPickerRow {
                    token: r.token,
                    label: r.name,
                    ready: true,
                    enabled: !r.temporary,
                    reason: if r.temporary {
                        "Temporary queue cannot accept appended tracks.".into()
                    } else {
                        "".into()
                    },
                },
            )));
            *self.interaction_ui.projection.borrow_mut() = Some(revisions);
        }
        view.set_picker_playlist_revision(playlist_revision);
        view.set_picker_queue_revision(view.get_queue_revision());
        view.set_picker_previous(view.get_destination_previous());
        view.set_picker_next(view.get_destination_next());
        view.set_picker_playlist_loading(self.destinations.borrow().busy());
        view.set_picker_playlist_error(message);
        if !view.get_picker_queue_error().is_empty() {
            view.set_picker_queue_error(Default::default());
        }
        view.set_destination_picker_open(visible && !self.closing.get());
    }
}
