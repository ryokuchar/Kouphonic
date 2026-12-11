// GPL-3.0-only. Child of collections_binding: finite UI correlation only.
// The original Selection/TableActions/Staging, Driver and Reply consumer own work.
use super::group_checks::{GroupAdmission, GroupCaptureRequest, GroupCaptureTarget};
pub(super) use super::group_checks::{IntentId, InteractionAction};
use super::*;
use crate::ui::field_groups_ui::GroupHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PickerKey(u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SubmitId(u64);
impl PickerKey {
    pub fn opaque(self) -> String {
        format!("picker:{}", self.0)
    }
}
impl SubmitId {
    pub fn opaque(self) -> String {
        format!("submit:{}", self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Admission {
    Accepted(IntentId),
    Busy,
    Stale,
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DestinationKind {
    Playlist,
    Queue,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DismissReason {
    #[cfg(test)]
    Escape,
    Backdrop,
    Navigation,
    Close,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickerPhase {
    Preparing,
    Choosing,
    Submitted(SubmitId),
    Detached(SubmitId),
    Retiring,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Disposition {
    Completed,
    Rejected,
    ReadbackRequired,
}

/// The integrator captures these from the current typed owner, before focus.
/// `visit` is Coordinator::keyboard_navigation, renewed on every navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Origin {
    pub visit: u64,
    pub control: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourceSelector {
    TrackRow {
        scope: s::ScopeStamp,
        track: TrackId,
    },
    CheckedTracks {
        scope: s::ScopeStamp,
    },
    GroupRow(GroupHandle),
    CheckedGroups {
        display: g::DisplayProof,
    },
    PlaylistRow {
        scope: p::ScopeToken,
        stamp: CollectionStamp,
    },
    CheckedPlaylists {
        scope: p::ScopeToken,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ExplicitIntent {
    pub id: IntentId,
    pub source: SourceSelector,
    pub action: InteractionAction,
    pub origin: Origin,
    pub play_epoch: Option<u64>,
}
impl ExplicitIntent {
    fn is_row_play(self) -> bool {
        self.action == InteractionAction::Play
            && matches!(self.source, SourceSelector::TrackRow { .. })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PickerSession {
    pub key: PickerKey,
    pub intent: IntentId,
    pub origin: Origin,
    pub phase: PickerPhase,
}
pub(super) enum DestinationChoice {
    /// Produced only by the current typed destination resolver, including its
    /// session/column revision check. Submission rechecks the actual stamp.
    Existing(CollectionStamp),
    /// Exact draft echo is verified against the session-owned draft.
    Create(String),
}
pub(super) struct PickerSubmit {
    pub key: PickerKey,
    pub request: SubmitId,
    pub kind: DestinationKind,
    pub choice: DestinationChoice,
}
/// Non-Clone descriptor; tokens remain with their original capture owner.
pub(super) struct PreparedSource {
    source: Source,
}
pub(super) struct SourceReturn {
    pub source: PreparedSource,
    pub reason: Admission,
}
impl PreparedSource {
    /// Rejection returns the exact descriptor to the integrator's original
    /// token/serial-matched capture retirement lane.
    pub fn into_original(self) -> Source {
        self.source
    }
    pub fn track(token: s::CaptureToken, serial: u64) -> Self {
        Self {
            source: Source::Track {
                capture: token,
                serial,
            },
        }
    }
    pub fn groups(token: g::CaptureToken) -> Self {
        Self {
            source: Source::Groups { capture: token },
        }
    }
    pub fn playlists(token: p::CaptureToken) -> Self {
        Self {
            source: Source::Playlists { capture: token },
        }
    }
}
#[derive(Clone, Debug)]
pub(super) struct PickerOutcome {
    pub key: PickerKey,
    pub request: SubmitId,
    pub disposition: Disposition,
    pub message: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AdmitStatus {
    Emitted,
    AcceptedOrUncertain,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AdmitObservation<T> {
    ticket: T,
    local: u64,
    status: AdmitStatus,
}
struct AdmitEvidence<T> {
    current: Option<AdmitObservation<T>>,
    earlier_possible: bool,
}
impl<T> Default for AdmitEvidence<T> {
    fn default() -> Self {
        Self {
            current: None,
            earlier_possible: false,
        }
    }
}
impl<T: Copy + Eq> AdmitEvidence<T> {
    fn emitted(&mut self, ticket: T, local: u64) {
        if self
            .current
            .is_some_and(|p| p.ticket == ticket && p.local == local)
        {
            return;
        }
        // Only matching known nonexecution may erase an observation. If a
        // later Admit appears while the earlier one is unresolved, retain it.
        self.earlier_possible |= self.current.is_some();
        self.current = Some(AdmitObservation {
            ticket,
            local,
            status: AdmitStatus::Emitted,
        });
    }
    fn accepted(&mut self, ticket: T, local: u64) -> bool {
        let Some(p) = self
            .current
            .as_mut()
            .filter(|p| p.ticket == ticket && p.local == local)
        else {
            return false;
        };
        p.status = AdmitStatus::AcceptedOrUncertain;
        true
    }
    fn not_admitted(&mut self, ticket: T, local: u64) -> bool {
        if !self
            .current
            .is_some_and(|p| p.ticket == ticket && p.local == local)
        {
            return false;
        }
        self.current = None;
        true
    }
    fn possible(&self) -> bool {
        self.earlier_possible || self.current.is_some()
    }
}
fn is_admit(request: &w::Request) -> bool {
    matches!(
        request,
        w::Request::Action(
            w::actions::Request::Admit { .. }
                | w::actions::Request::AdmitOrdered { .. }
                | w::actions::Request::AdmitGroups { .. }
                | w::actions::Request::AdmitPlaylists { .. }
        )
    )
}
struct Active {
    intent: ExplicitIntent,
    session: PickerSession,
    seed: u64,
    capture_started: bool,
    driver: Option<QueueTicket>,
    admission: AdmitEvidence<QueueTicket>,
    uncertain_reported: bool,
    terminal_receipt: Option<PreparationReceipt<QueueTicket>>,
    terminal_message: String,
    issued_submit: Option<SubmitId>,
    pending_submit: Option<PickerSubmit>,
    drafts: [String; 2],
    focus_allowed: bool,
}
#[derive(Default)]
pub(super) struct State {
    serial: u64,
    active: Option<Active>,
    closing: bool,
    exhausted: bool,
    outcome: Option<PickerOutcome>,
    focus: Option<(PickerKey, Origin, SourceSelector)>,
    message: String,
}
impl State {
    pub fn resolve_key(&self, opaque: &str) -> Option<PickerKey> {
        self.session()
            .map(|s| s.key)
            .filter(|k| k.opaque() == opaque)
    }
    pub fn resolve_submit(&self, key: PickerKey, opaque: &str) -> Option<SubmitId> {
        self.active
            .as_ref()
            .filter(|a| a.session.key == key)?
            .issued_submit
            .filter(|id| id.opaque() == opaque)
    }
    pub fn draft(&self, key: PickerKey, kind: DestinationKind) -> Option<&str> {
        self.active
            .as_ref()
            .filter(|a| a.session.key == key)
            .map(|a| a.drafts[column(kind)].as_str())
    }
    fn issue(&mut self) -> Option<u64> {
        let next = self.serial.checked_add(1);
        if let Some(next) = next {
            self.serial = next;
        } else {
            self.exhausted = true;
        }
        next
    }
    pub fn session(&self) -> Option<PickerSession> {
        self.active.as_ref().map(|a| a.session)
    }
    pub(super) fn has_pending_submit(&self) -> bool {
        self.active.as_ref().is_some_and(|a| a.pending_submit.is_some())
    }
    pub fn row_play_session(&self) -> Option<PickerSession> {
        self.active
            .as_ref()
            .filter(|active| active.intent.is_row_play())
            .map(|active| active.session)
    }
    pub fn message(&self) -> &str {
        &self.message
    }
    #[cfg(test)]
    pub fn diagnostic_state(&self) -> String {
        self.active.as_ref().map(|a|format!("session={:?} capture_started={} driver={:?} admission={:?}/{} terminal={:?} issued_submit={:?} focus_allowed={} message={:?}",
            a.session,a.capture_started,a.driver,a.admission.current,a.admission.earlier_possible,
            a.terminal_receipt,a.issued_submit,a.focus_allowed,self.message))
            .unwrap_or_else(||format!("inactive closing={} exhausted={} message={:?}",self.closing,self.exhausted,self.message))
    }
    pub fn busy(&self) -> bool {
        self.active.is_some() || self.closing || self.exhausted
    }
    pub fn take_outcome(&mut self) -> Option<PickerOutcome> {
        self.outcome.take()
    }
    pub fn take_focus(&mut self) -> Option<(PickerKey, Origin, SourceSelector)> {
        self.focus.take()
    }
    pub fn issue_intent(&mut self) -> Option<IntentId> {
        if self.busy() {
            return None;
        }
        self.issue().map(IntentId)
    }
    pub fn issue_submit(&mut self, key: PickerKey) -> Option<SubmitId> {
        self.issue_submit_for(key, false)
    }
    fn issue_automatic_submit(&mut self, key: PickerKey) -> Option<SubmitId> {
        self.issue_submit_for(key, true)
    }
    fn issue_submit_for(&mut self, key: PickerKey, automatic: bool) -> Option<SubmitId> {
        if !self.active.as_ref().is_some_and(|a| {
            a.session.key == key
                && a.session.phase == PickerPhase::Choosing
                && a.pending_submit.is_none()
                && (a.intent.action != InteractionAction::Destination) == automatic
        }) {
            return None;
        }
        let id = SubmitId(self.issue()?);
        self.active.as_mut()?.issued_submit = Some(id);
        Some(id)
    }
    pub fn edit_draft(&mut self, key: PickerKey, kind: DestinationKind, exact: &str) -> bool {
        let Some(a) = self.active.as_mut().filter(|a| {
            a.session.key == key
                && a.session.phase == PickerPhase::Choosing
                && a.pending_submit.is_none()
                && a.intent.action == InteractionAction::Destination
        }) else {
            return false;
        };
        // Bounded exact draft; validation, including Unicode scalars, is the
        // existing CollectionName admission. Oversize input cannot be retained.
        if exact.len() > kouphonic::collections::MAX_NAME_BYTES {
            return false;
        }
        let draft = &mut a.drafts[column(kind)];
        if exact.len() <= draft.capacity() {
            exact.clone_into(draft);
        } else {
            // Grow to the admitted input size, avoiding geometric capacity
            // beyond the 512-byte per-column draft bound.
            *draft = exact.into();
        }
        a.issued_submit = None;
        true
    }
    fn reserve(&mut self, intent: ExplicitIntent) -> Admission {
        if self.closing || self.exhausted {
            return Admission::Unavailable;
        }
        if self.active.is_some() {
            return Admission::Busy;
        }
        // IDs are minted by this exact State, cannot be supplied by Slint.
        if intent.id.0 == 0 || intent.id.0 != self.serial {
            return Admission::Stale;
        }
        let Some(key) = self.issue().map(PickerKey) else {
            return Admission::Unavailable;
        };
        self.focus = None;
        self.outcome = None;
        self.message = "Preparing selected source…".into();
        self.active = Some(Active {
            intent,
            session: PickerSession {
                key,
                intent: intent.id,
                origin: intent.origin,
                phase: PickerPhase::Preparing,
            },
            seed: key.0 ^ 0x9e3779b97f4a7c15,
            capture_started: false,
            driver: None,
            admission: AdmitEvidence::default(),
            uncertain_reported: false,
            terminal_receipt: None,
            terminal_message: String::new(),
            issued_submit: None,
            pending_submit: None,
            drafts: Default::default(),
            focus_allowed: !intent.is_row_play(),
        });
        Admission::Accepted(intent.id)
    }
    fn finish(&mut self, disposition: Disposition, message: String, visit: u64) {
        let Some(a) = self.active.take() else {
            return;
        };
        self.message = message.clone();
        if let PickerPhase::Submitted(request) | PickerPhase::Detached(request) = a.session.phase {
            self.outcome = Some(PickerOutcome {
                key: a.session.key,
                request,
                disposition,
                message,
            });
        }
        if a.focus_allowed && !self.closing && a.intent.origin.visit == visit {
            self.focus = Some((a.session.key, a.intent.origin, a.intent.source));
        }
    }
}
fn column(kind: DestinationKind) -> usize {
    match kind {
        DestinationKind::Playlist => 0,
        DestinationKind::Queue => 1,
    }
}

// BEGIN_PREPARATION_RECEIPT_CORE
/// Scalar observation of the original Application receipt. This is not a new
/// SQL/release owner; Application must retain its matching receipt until ACK.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PreparationReceipt<T> {
    ticket: T,
    outcome: kouphonic::collections::SnapshotOutcome,
    driver_retired: bool,
    acknowledged: bool,
}
impl<T: Copy + Eq> PreparationReceipt<T> {
    fn new(ticket: T, outcome: kouphonic::collections::SnapshotOutcome) -> Option<Self> {
        use kouphonic::collections::SnapshotOutcome as O;
        matches!(outcome, O::Published(_) | O::Retired(_)).then_some(Self {
            ticket,
            outcome,
            driver_retired: false,
            acknowledged: false,
        })
    }
    fn matches(&self, ticket: T, outcome: kouphonic::collections::SnapshotOutcome) -> bool {
        self.ticket == ticket && self.outcome == outcome
    }
    fn driver_retired(&mut self, ticket: T, driver_present: bool) -> bool {
        if self.ticket != ticket || driver_present {
            return false;
        }
        self.driver_retired = true;
        true
    }
    fn acknowledge(&mut self, ticket: T, outcome: kouphonic::collections::SnapshotOutcome) -> bool {
        if !self.matches(ticket, outcome) {
            return false;
        }
        self.acknowledged = true;
        true
    }
    fn release_ready(&self, ticket: T, driver_present: bool, source_drained: bool) -> bool {
        self.ticket == ticket
            && self.driver_retired
            && self.acknowledged
            && !driver_present
            && source_drained
    }
}
// END_PREPARATION_RECEIPT_CORE

impl Coordinator {
    /// Every legacy capture/management entry must also consult this predicate.
    pub(super) fn interaction_busy(&self) -> bool {
        self.interaction.borrow().busy()
    }
    fn interaction_existing_owner(&self, intent: ExplicitIntent) -> bool {
        self.detail_delete.borrow().is_some() || self.action.borrow().is_some()
            || self.source.borrow().is_some()
            || self.staging.borrow().is_some()
            || self.dialog.borrow().is_some()
            || !self.deletion.borrow().close_ready()
            || self.keyboard.borrow().target().is_some_and(|target| {
                !intent.is_row_play() || target.action == KeyboardAction::Activate
            })
            || self.keyboard_retirement.borrow().is_some()
            || self.groups.borrow().capture_owned()
            || self.table.actions.borrow().capture_owned()
    }
    fn interaction_current(&self, intent: ExplicitIntent) -> bool {
        if !intent.is_row_play() && intent.origin.visit != self.keyboard_navigation.get() {
            return false;
        }
        match intent.source {
            SourceSelector::GroupRow(handle) => self.fields.browser.borrow().accepts(handle),
            SourceSelector::CheckedGroups { display } => {
                self.groups.borrow().proof() == Some(display)
            }
            SourceSelector::TrackRow { scope, .. } => {
                self.table.live.get() == Some(scope)
                    && self.table.actions.borrow().scope() == Some(scope.token)
            }
            SourceSelector::CheckedTracks { scope } => {
                self.table.live.get() == Some(scope)
                    && self.table.actions.borrow().scope() == Some(scope.token)
                    && self.table.selection_ready()
                    && self.table.summary_current.get()
                    && self.checked.get() > 0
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
        }
    }
    pub(super) fn request_interaction(&self, intent: ExplicitIntent) -> Admission {
        if self.closing.get() || self.fatal_sql.get() {
            return Admission::Unavailable;
        }
        if self.interaction_busy() || self.interaction_existing_owner(intent) {
            return Admission::Busy;
        }
        if !self.interaction_current(intent) {
            return Admission::Stale;
        }
        let result = self.interaction.borrow_mut().reserve(intent);
        if matches!(result, Admission::Accepted(_)) {
            self.start_interaction_capture();
        }
        if matches!(result, Admission::Accepted(_)) && self.interaction.borrow().active.is_none() {
            Admission::Unavailable
        } else {
            result
        }
    }
    pub(super) fn retire_stale_preparing_row_play(&self) {
        let state = self.interaction.borrow();
        let stale = state.active.as_ref()
            .filter(|a| {
                a.intent.is_row_play()
                    && matches!(a.session.phase, PickerPhase::Preparing | PickerPhase::Choosing)
            })
            .filter(|a| {
                !self.interaction_current(a.intent)
                    || a.intent.play_epoch.is_some_and(|epoch| {
                        self.app.transport_intent_epoch() != epoch
                            || self.interaction_ui.document.get() != self.table.capture_document()
                    })
            })
            .map(|a| a.session.key);
        drop(state);
        if let Some(key) = stale {
            self.dismiss_interaction(key, DismissReason::Navigation);
        }
    }
    fn start_interaction_capture(&self) {
        let intent = {
            let state = self.interaction.borrow();
            let Some(a) = state
                .active
                .as_ref()
                .filter(|a| a.session.phase == PickerPhase::Preparing && !a.capture_started)
            else {
                return;
            };
            a.intent
        };
        if !self.interaction_current(intent) {
            self.interaction.borrow_mut().finish(
                Disposition::Rejected,
                "The original source changed.".into(),
                self.keyboard_navigation.get(),
            );
            return;
        }
        let admission = match intent.source {
            SourceSelector::GroupRow(handle) => {
                if !self.groups.borrow().capture_available() {
                    self.interaction.borrow_mut().finish(
                        Disposition::Rejected,
                        "The original group owner is unavailable.".into(),
                        self.keyboard_navigation.get(),
                    );
                    return;
                }
                let proof = self.groups.borrow().proof();
                match proof {
                    Some(display) => {
                        self.groups
                            .borrow_mut()
                            .prepare_capture(GroupCaptureRequest {
                                intent: intent.id,
                                action: intent.action,
                                target: GroupCaptureTarget::Row(g::CheckHandle {
                                    display,
                                    group: handle.id,
                                }),
                            })
                    }
                    None => GroupAdmission::Busy,
                }
            }
            SourceSelector::CheckedGroups { display: _ } => self
                .groups
                .borrow_mut()
                .prepare_capture(GroupCaptureRequest {
                    intent: intent.id,
                    action: intent.action,
                    target: GroupCaptureTarget::Checked,
                }),
            SourceSelector::TrackRow { track, .. } => self.capture_interaction_tracks(
                s::CaptureKind::SingleRow(track),
                intent.is_row_play(),
            ),
            SourceSelector::CheckedTracks { .. } => {
                self.capture_interaction_tracks(s::CaptureKind::Checked, false)
            }
            SourceSelector::PlaylistRow {
                scope,
                stamp:
                    CollectionStamp {
                        id: CollectionId::Playlist(id),
                        ..
                    },
            } => {
                self.stage_interaction(scope, p::CaptureKind::SingleRow(id));
                GroupAdmission::Accepted
            }
            SourceSelector::CheckedPlaylists { scope }
                if !self.selection.borrow().busy()
                    && self.selection.borrow().checked_count() > 0 =>
            {
                self.stage_interaction(scope, p::CaptureKind::Checked);
                GroupAdmission::Accepted
            }
            _ => GroupAdmission::Stale,
        };
        let mut state = self.interaction.borrow_mut();
        match admission {
            GroupAdmission::Accepted => {
                if let Some(a) = state.active.as_mut() {
                    a.capture_started = true;
                }
            }
            GroupAdmission::Busy => state.message = "Preparing selected row…".into(),
            GroupAdmission::Stale | GroupAdmission::Unavailable => state.finish(
                Disposition::Rejected,
                "Source capture is unavailable.".into(),
                self.keyboard_navigation.get(),
            ),
        }
    }
    fn capture_interaction_tracks(&self, kind: s::CaptureKind, row_play: bool) -> GroupAdmission {
        if self.table.has_queued() {
            return GroupAdmission::Busy;
        }
        let request = match kind {
            s::CaptureKind::SingleRow(track) if row_play => {
                self.table.actions.borrow_mut().capture_row_play(track)
            }
            _ => self.table.actions.borrow_mut().open_menu(kind),
        };
        match request {
            Ok(request) => {
                self.table.queue(request, self.interaction_ui.document.get());
                GroupAdmission::Accepted
            }
            Err(super::super::library_intent::table_actions::Refusal::Busy) => GroupAdmission::Busy,
            Err(_) => GroupAdmission::Unavailable,
        }
    }
    fn stage_interaction(&self, scope: p::ScopeToken, kind: p::CaptureKind) {
        *self.staging.borrow_mut() = Some(Staging {
            action: PlaylistAction::AddPlaylist,
            scope,
            kind,
            capture: None,
            ready: false,
            retiring: false,
            halted: false,
            unresolved_capture: false,
            error: None,
            recovery: TerminalRecovery::default(),
        });
    }
    fn prepared_source_matches(&self, intent: IntentId, source: &Source) -> bool {
        let state = self.interaction.borrow();
        let Some(a) = state.active.as_ref().filter(|a| a.intent.id == intent) else {
            return false;
        };
        match (a.intent.source, source) {
            (
                SourceSelector::GroupRow(_) | SourceSelector::CheckedGroups { .. },
                Source::Groups { capture },
            ) => self.groups.borrow().owns_intent_capture(intent, *capture),
            (SourceSelector::TrackRow { track, .. }, Source::Track { capture, serial }) => {
                self.table.actions.borrow().menu().is_some_and(|m| {
                    m.ready
                        && m.serial == *serial
                        && m.token == *capture
                        && m.kind == s::CaptureKind::SingleRow(track)
                })
            }
            (SourceSelector::CheckedTracks { .. }, Source::Track { capture, serial }) => {
                self.table.actions.borrow().menu().is_some_and(|m| {
                    m.ready
                        && m.serial == *serial
                        && m.token == *capture
                        && m.kind == s::CaptureKind::Checked
                })
            }
            (
                SourceSelector::PlaylistRow { .. } | SourceSelector::CheckedPlaylists { .. },
                Source::Playlists { capture },
            ) => self.staging.borrow().as_ref().is_some_and(|s| {
                s.ready && !s.retiring && !s.halted && s.capture == Some(*capture)
            }),
            _ => false,
        }
    }
    pub(super) fn interaction_source_ready(
        &self,
        intent: IntentId,
        source: PreparedSource,
    ) -> Result<(), SourceReturn> {
        let current = self.interaction.borrow().active.as_ref().is_some_and(|a| {
            a.intent.id == intent
                && a.capture_started
                && a.session.phase == PickerPhase::Preparing
                && (!a.intent.is_row_play() || self.interaction_current(a.intent))
        });
        if !current || !self.prepared_source_matches(intent, &source.source) {
            return Err(SourceReturn {
                source,
                reason: Admission::Stale,
            });
        }
        if self.source.borrow().is_some() || self.action.borrow().is_some() {
            return Err(SourceReturn {
                source,
                reason: Admission::Busy,
            });
        }
        *self.source.borrow_mut() = Some(source.source);
        let action = {
            let mut state = self.interaction.borrow_mut();
            let a = state.active.as_mut().expect("Matched ready source");
            a.session.phase = PickerPhase::Choosing;
            a.intent.action
        };
        self.interaction.borrow_mut().message.clear();
        if action == InteractionAction::Destination {
            self.destinations.borrow_mut().reset(None);
        } else {
            self.advance_automatic_submission();
        }
        Ok(())
    }
    fn advance_automatic_submission(&self) {
        use kouphonic::application::CommandAdmission;
        let Some((key, original, intent)) = self
            .interaction
            .borrow()
            .active
            .as_ref()
            .filter(|a| {
                a.session.phase == PickerPhase::Choosing
                    && a.intent.action != InteractionAction::Destination
            })
            .map(|a| (a.session.key, a.issued_submit, a.intent.id))
        else {
            return;
        };
        let request = original.unwrap_or_else(|| {
            self.interaction
                .borrow_mut()
                .issue_automatic_submit(key)
                .expect("Current automatic Temporary submission")
        });
        match self.begin_interaction_driver(
            key,
            request,
            w::actions::Destination::Temporary,
            PreparedDestination::Temporary,
        ) {
            Ok(()) => {}
            Err(CommandAdmission::Busy | CommandAdmission::Full)
                if self.interaction.borrow().active.as_ref()
                    .is_some_and(|active| active.issued_submit == Some(request)) => {}
            Err(CommandAdmission::Superseded) => self.dismiss_interaction(key, DismissReason::Navigation),
            Err(_) => {
                // A known refused automatic action has no destination-picker
                // visit to resume. Reject visibly and retire its original
                // source; a later attempt requires fresh explicit user intent.
                {
                    let mut state = self.interaction.borrow_mut();
                    let message = state
                        .outcome
                        .as_ref()
                        .filter(|o| o.key == key && o.request == request)
                        .map(|o| o.message.clone())
                        .unwrap_or_else(|| "Playback preparation was not admitted.".into());
                    state.message = message.clone();
                    state.outcome = Some(PickerOutcome {
                        key,
                        request,
                        disposition: Disposition::Rejected,
                        message,
                    });
                    if let Some(a) = state.active.as_mut() {
                        a.session.phase = PickerPhase::Retiring;
                        a.issued_submit = None;
                    }
                }
                let message = self.interaction.borrow().message.clone();
                self.retire_interaction_source(intent);
                // Automatic actions never opened a picker. Use the existing
                // notification owner as well as the correlated outcome so
                // refusal remains visible without a dialog to receive it.
                self.error(message);
            }
        }
    }
    pub(super) fn submit_picker(&self, submit: PickerSubmit) -> Admission {
        use kouphonic::application::CommandAdmission;

        let (intent, valid) = {
            let state = self.interaction.borrow();
            let Some(a) = state.active.as_ref() else {
                return Admission::Stale;
            };
            (
                a.intent.id,
                a.intent.action == InteractionAction::Destination
                    && a.session.key == submit.key
                    && a.session.phase == PickerPhase::Choosing
                    && a.pending_submit.is_none()
                    && a.issued_submit == Some(submit.request),
            )
        };
        if !valid || self.closing.get() {
            return Admission::Stale;
        }
        let (target, prepared) = match &submit.choice {
            DestinationChoice::Existing(stamp) => {
                let stamp = *stamp;
                let current = match (submit.kind, stamp.id) {
                    (DestinationKind::Playlist, CollectionId::Playlist(_)) => {
                        self.destinations.borrow().page().is_some_and(|p| {
                            p.rows.iter().any(|r| r.stamp == stamp && !r.temporary)
                        })
                    }
                    (DestinationKind::Queue, CollectionId::Queue(_)) => {
                        // Check the same published catalog that issued the Add
                        // control. The worker still checks the exact SQL stamp.
                        self.queue.contains_destination(stamp)
                    }
                    _ => false,
                };
                if !current {
                    return Admission::Stale;
                }
                (
                    w::actions::Destination::Append(stamp),
                    PreparedDestination::Append(stamp),
                )
            }
            DestinationChoice::Create(exact) => {
                let equal = self
                    .interaction
                    .borrow()
                    .active
                    .as_ref()
                    .is_some_and(|a| a.drafts[column(submit.kind)].as_str() == exact.as_str());
                let Ok(name) = CollectionName::new(exact) else {
                    return Admission::Stale;
                };
                if !equal {
                    return Admission::Stale;
                }
                match submit.kind {
                    DestinationKind::Playlist => (
                        w::actions::Destination::CreatePlaylist(name),
                        PreparedDestination::CreatePlaylist,
                    ),
                    DestinationKind::Queue => (
                        w::actions::Destination::CreateQueue(name),
                        PreparedDestination::CreateQueue,
                    ),
                }
            }
        };
        match self.begin_interaction_driver(submit.key, submit.request, target, prepared) {
            Ok(()) => Admission::Accepted(intent),
            Err(CommandAdmission::Busy | CommandAdmission::Full) => {
                let mut state = self.interaction.borrow_mut();
                let Some(active) = state.active.as_mut()
                    .filter(|a| a.issued_submit == Some(submit.request)) else {
                    return Admission::Unavailable;
                };
                active.pending_submit = Some(submit);
                Admission::Accepted(intent)
            }
            Err(_) => Admission::Unavailable,
        }
    }
    fn begin_interaction_driver(
        &self,
        key: PickerKey,
        request: SubmitId,
        target: w::actions::Destination,
        prepared: PreparedDestination,
    ) -> Result<(), kouphonic::application::CommandAdmission> {
        use kouphonic::application::CommandAdmission;
        if self.action.borrow().is_some() || self.keyboard_retirement.borrow().is_some() {
            return Err(CommandAdmission::Busy);
        }
        let (id, seed, action, play_epoch) = {
            let state = self.interaction.borrow();
            let Some(a) = state.active.as_ref().filter(|a| {
                a.session.key == key
                    && a.session.phase == PickerPhase::Choosing
                    && a.issued_submit == Some(request)
            }) else {
                return Err(CommandAdmission::Invalid);
            };
            (a.intent.id, a.seed, a.intent.action, a.intent.play_epoch)
        };
        // Hold original source and (for Groups) mutable owner across grant,
        // handoff and Driver installation. No publication/callback intervenes.
        let mut source = self.source.borrow_mut();
        let Some(frozen) = source.as_ref() else {
            return Err(CommandAdmission::Invalid);
        };
        if !self.prepared_source_matches(id, frozen) {
            return Err(CommandAdmission::Invalid);
        }
        let input = match frozen {
            Source::Groups { capture } => Input::CapturedGroups {
                capture: *capture,
                order: if action == InteractionAction::Shuffle {
                    w::actions::TrackOrder::Shuffle { seed }
                } else {
                    w::actions::TrackOrder::Stored
                },
            },
            Source::Track { capture, serial } => Input::OrderedMenuTrack {
                capture: *capture,
                serial: *serial,
                order: if action == InteractionAction::Shuffle {
                    w::actions::TrackOrder::Shuffle { seed }
                } else {
                    w::actions::TrackOrder::Stored
                },
            },
            Source::Playlists { capture } => Input::CapturedPlaylists {
                capture: *capture,
                order: if action == InteractionAction::Shuffle {
                    PlaylistOrder::Shuffle { seed }
                } else {
                    PlaylistOrder::Stored
                },
            },
        };
        let mut groups = self.groups.borrow_mut();
        if let Input::CapturedGroups { capture, .. } = input
            && !groups.owns_intent_capture(id, capture)
        {
            return Err(CommandAdmission::Invalid);
        }
        let grant = match self
            .app
            .begin_queue_preparation_at(prepared, play_epoch)
        {
            Ok(grant) => grant,
            Err(error @ CommandAdmission::Superseded) => return Err(error),
            Err(error @ (CommandAdmission::Busy | CommandAdmission::Full))
                if error == CommandAdmission::Full
                    || self.app.queue_preparation_cleanup_status() == Ok(true) =>
            {
                // Keep the exact captured source and request through transient
                // admission contention. A newer row, navigation or transport
                // action can still retire this original capture.
                return Err(error);
            }
            Err(error) => {
                let mut state = self.interaction.borrow_mut();
                // Consume this exact submit even on confirmed nonadmission.
                // Another attempt requires a fresh explicit Rust-issued ID.
                state.active.as_mut().unwrap().issued_submit = None;
                state.outcome = Some(PickerOutcome {
                    key,
                    request,
                    disposition: Disposition::Rejected,
                    message: format!("Preparation was not admitted: {error:?}"),
                });
                return Err(error);
            }
        };
        // With the original owner borrowed and exact preflight above this cannot
        // race. Never construct an owning Driver before a fallible handoff.
        if let Input::CapturedGroups { capture, .. } = input {
            groups
                .handoff_capture(id, capture)
                .expect("Preflighted original group owner under the same mutable borrow");
        }
        let ticket = grant.ticket();
        *self.action.borrow_mut() = Some(Driver::new(grant, input, target));
        source.take();
        if matches!(input, Input::CapturedPlaylists { .. }) {
            self.staging.borrow_mut().take();
        }
        self.action_dialog.set(None);
        self.action_queue_create.set(false);
        self.action_transferred.set(false);
        let mut state = self.interaction.borrow_mut();
        let a = state.active.as_mut().unwrap();
        a.session.phase = PickerPhase::Submitted(request);
        a.issued_submit = None;
        a.driver = Some(ticket);
        Ok(())
    }
    pub(super) fn dismiss_interaction(&self, key: PickerKey, reason: DismissReason) {
        let (id, started, submitted) = {
            let mut state = self.interaction.borrow_mut();
            let Some(a) = state.active.as_mut().filter(|a| a.session.key == key) else {
                return;
            };
            if matches!(
                a.session.phase,
                PickerPhase::Detached(_) | PickerPhase::Retiring
            ) {
                return;
            }
            a.focus_allowed &= !matches!(reason, DismissReason::Navigation | DismissReason::Close);
            a.issued_submit = None;
            a.pending_submit = None;
            let submitted = match a.session.phase {
                PickerPhase::Submitted(r) => {
                    a.session.phase = PickerPhase::Detached(r);
                    true
                }
                _ => {
                    a.session.phase = PickerPhase::Retiring;
                    false
                }
            };
            (a.intent.id, a.capture_started, submitted)
        };
        if submitted {
            if let Some(driver) = self.action.borrow_mut().as_mut() {
                driver.cancel();
            }
            return;
        }
        if !started {
            self.interaction.borrow_mut().finish(
                Disposition::Rejected,
                String::new(),
                self.keyboard_navigation.get(),
            );
            return;
        }
        self.retire_interaction_source(id);
    }
    fn retire_interaction_source(&self, id: IntentId) {
        let selector = self
            .interaction
            .borrow()
            .active
            .as_ref()
            .map(|a| a.intent.source);
        self.source.borrow_mut().take(); // descriptor only; original owner drains
        match selector {
            Some(SourceSelector::GroupRow(_) | SourceSelector::CheckedGroups { .. }) => {
                self.groups.borrow_mut().dismiss_intent(id)
            }
            Some(SourceSelector::TrackRow { .. } | SourceSelector::CheckedTracks { .. }) => {
                self.table.actions.borrow_mut().dismiss()
            }
            Some(SourceSelector::PlaylistRow { .. } | SourceSelector::CheckedPlaylists { .. }) => {
                if let Some(stage) = self.staging.borrow_mut().as_mut() {
                    stage.retiring = true;
                }
            }
            None => (),
        }
    }
    /// Called only at the original matching capture-retire/reclaim completion
    /// edge. Especially for TableActions, hidden menu() is NOT retirement proof.
    pub(super) fn interaction_source_retired(&self, id: IntentId) {
        let selector = self
            .interaction
            .borrow()
            .active
            .as_ref()
            .filter(|a| {
                a.intent.id == id && a.session.phase == PickerPhase::Retiring && a.driver.is_none()
            })
            .map(|a| a.intent.source);
        let retiring = selector.is_some_and(|s| self.interaction_capture_drained(s));
        if retiring {
            self.interaction.borrow_mut().finish(
                Disposition::Rejected,
                String::new(),
                self.keyboard_navigation.get(),
            );
        }
    }
    fn interaction_capture_drained(&self, selector: SourceSelector) -> bool {
        match Some(selector) {
            Some(SourceSelector::GroupRow(_) | SourceSelector::CheckedGroups { .. }) => {
                self.groups.borrow().capture_idle()
            }
            Some(SourceSelector::TrackRow { .. } | SourceSelector::CheckedTracks { .. }) => {
                self.table.actions.borrow().capture_drained()
            }
            Some(SourceSelector::PlaylistRow { .. } | SourceSelector::CheckedPlaylists { .. }) => {
                self.staging.borrow().is_none()
                    && !self.pending.borrow().iter().any(|p| {
                        matches!(
                            p.route,
                            Route::StageCapture | Route::StageBuild | Route::StageRetire
                        )
                    })
            }
            None => false,
        }
    }
    /// Join the parent's existing completed-Driver removal predicate with this
    /// one. An ACK whose publication is still unknown retains the original
    /// Driver/correlation; it cannot unlock another mutation or a fresh source.
    pub(super) fn interaction_driver_releasable(&self, ticket: QueueTicket) -> bool {
        self.interaction
            .borrow()
            .active
            .as_ref()
            .filter(|a| a.driver == Some(ticket))
            .is_none_or(|a| a.terminal_receipt.is_some())
    }
    /// Observe the original request before enqueue and before each dispatch
    /// attempt of a retained request. Duplicate same-route observation is inert.
    pub(super) fn interaction_driver_request_started(
        &self,
        ticket: QueueTicket,
        local: u64,
        request: &w::Request,
    ) -> bool {
        if !is_admit(request) {
            return false;
        }
        let mut state = self.interaction.borrow_mut();
        let Some(a) = state.active.as_mut().filter(|a| a.driver == Some(ticket)) else {
            return false;
        };
        a.admission.emitted(ticket, local);
        true
    }
    pub(super) fn interaction_driver_request_accepted(
        &self,
        ticket: QueueTicket,
        local: u64,
    ) -> bool {
        self.interaction
            .borrow_mut()
            .active
            .as_mut()
            .filter(|a| a.driver == Some(ticket))
            .is_some_and(|a| a.admission.accepted(ticket, local))
    }
    /// Call only when the original route proves that Admit acquired no action,
    /// including a refused enqueue, facade refusal, or typed worker refusal.
    /// It never clears an earlier unresolved Admit or changes Driver ownership.
    pub(super) fn interaction_driver_not_admitted(&self, ticket: QueueTicket, local: u64) -> bool {
        self.interaction
            .borrow_mut()
            .active
            .as_mut()
            .filter(|a| a.driver == Some(ticket))
            .is_some_and(|a| a.admission.not_admitted(ticket, local))
    }
    /// Only the original Application/readback owner may call this with the
    /// matching ticket's actual terminal receipt. No mutation is replayed.
    pub(super) fn interaction_readback_resolved(
        &self,
        ticket: QueueTicket,
        outcome: kouphonic::collections::SnapshotOutcome,
    ) -> bool {
        use kouphonic::collections::SnapshotOutcome;
        let Some(receipt) = PreparationReceipt::new(ticket, outcome) else {
            return false;
        };
        if let Some(original) = self
            .interaction
            .borrow()
            .active
            .as_ref()
            .filter(|a| a.driver == Some(ticket))
            .and_then(|a| a.terminal_receipt)
        {
            return original.matches(ticket, outcome);
        }
        let Some((target, message)) = self
            .action
            .borrow()
            .as_ref()
            .filter(|d| {
                d.ticket() == ticket
                    && d.done()
                    && d.action_effect().publication == PublicationEffect::ReadbackRequired
            })
            .map(|d| {
                (
                    d.action_effect().target,
                    d.error.clone().unwrap_or_default(),
                )
            })
        else {
            return false;
        };
        let published = match outcome {
            SnapshotOutcome::Published(id) | SnapshotOutcome::Retired(Some(id)) => Some(id),
            _ => None,
        };
        if let Some(id) = published {
            let expected = match target {
                EffectTarget::Existing(stamp) => id == stamp.id,
                EffectTarget::NewPlaylist => matches!(id, CollectionId::Playlist(_)),
                EffectTarget::NewQueue | EffectTarget::Temporary => {
                    matches!(id, CollectionId::Queue(_))
                }
            };
            if !expected {
                return false;
            }
        }
        {
            let mut state = self.interaction.borrow_mut();
            let Some(a) = state.active.as_mut().filter(|a| {
                a.driver == Some(ticket) && a.uncertain_reported && a.admission.possible()
            }) else {
                return false;
            };
            if let Some(original) = a.terminal_receipt {
                return original.matches(ticket, outcome);
            }
            a.terminal_receipt = Some(receipt);
            a.terminal_message = message;
            state.message =
                "Original terminal receipt accepted; waiting for source cleanup.".into();
        }
        // Publish the actual receipt's target, never a newer Queue head or ACK
        // inference. The interaction remains busy through original cleanup.
        if let Some(view) = self.view.upgrade() {
            self.invalidate_action_effect(
                &view,
                ActionEffect {
                    target,
                    publication: published.map_or(
                        PublicationEffect::NotPublished,
                        PublicationEffect::Published,
                    ),
                },
            );
        }
        true
    }
    /// Root calls after removing this exact done Driver and invoking its
    /// original Groups/TableActions/Staging release hooks. A missing hook never
    /// turns absence of pixels or a newer Driver into successful retirement.
    pub(super) fn interaction_driver_retired(&self, ticket: QueueTicket) -> bool {
        let present = self.action.borrow().is_some();
        let accepted = self
            .interaction
            .borrow_mut()
            .active
            .as_mut()
            .filter(|a| a.driver == Some(ticket))
            .and_then(|a| a.terminal_receipt.as_mut())
            .is_some_and(|r| r.driver_retired(ticket, present));
        if accepted {
            self.finish_interaction_receipt();
        }
        accepted
    }
    /// Call only after the original Application owner acknowledges consuming
    /// the exact retained receipt. Failed/unknown ACK retains both owners.
    pub(super) fn interaction_terminal_receipt_acknowledged(
        &self,
        ticket: QueueTicket,
        outcome: kouphonic::collections::SnapshotOutcome,
    ) -> bool {
        let accepted = self
            .interaction
            .borrow_mut()
            .active
            .as_mut()
            .filter(|a| a.driver == Some(ticket))
            .and_then(|a| a.terminal_receipt.as_mut())
            .is_some_and(|r| r.acknowledge(ticket, outcome));
        if accepted {
            self.finish_interaction_receipt();
        }
        accepted
    }
    fn finish_interaction_receipt(&self) {
        let original = self.interaction.borrow().active.as_ref().and_then(|a| {
            a.terminal_receipt
                .map(|r| (r, a.intent.source, a.terminal_message.clone()))
        });
        let Some((receipt, selector, message)) = original else {
            return;
        };
        if !receipt.release_ready(
            receipt.ticket,
            self.action.borrow().is_some(),
            self.interaction_capture_drained(selector),
        ) {
            return;
        }
        let disposition = match receipt.outcome {
            kouphonic::collections::SnapshotOutcome::Retired(None) => Disposition::Rejected,
            _ => Disposition::Completed,
        };
        self.interaction
            .borrow_mut()
            .finish(disposition, message, self.keyboard_navigation.get());
    }
    pub(super) fn advance_interaction(&self, _view: &MainWindow, _snapshot: &ApplicationSnapshot) {
        // Called at genuine original progress edges, before completed Driver
        // removal. It never consumes Application replies or polls SQL.
        self.start_interaction_capture();
        let missing_track_capture = self.interaction.borrow().active.as_ref()
            .filter(|a| a.capture_started && a.session.phase == PickerPhase::Preparing)
            .filter(|a| matches!(
                a.intent.source,
                SourceSelector::TrackRow { .. } | SourceSelector::CheckedTracks { .. }
            ))
            .filter(|_| !self.table.actions.borrow().capture_owned())
            .map(|a| a.session.key);
        if let Some(key) = missing_track_capture {
            self.error("The original track capture could not complete. Repeat the action.");
            self.dismiss_interaction(key, DismissReason::Navigation);
        }
        let prepared = self.groups.borrow().prepared_capture();
        if let Some(prepared) = prepared {
            let preparing = self.interaction.borrow().active.as_ref().is_some_and(|a| {
                a.intent.id == prepared.intent
                    && a.intent.action == prepared.action
                    && a.session.phase == PickerPhase::Preparing
            });
            if preparing {
                let _ = self.interaction_source_ready(
                    prepared.intent,
                    PreparedSource::groups(prepared.token),
                );
            }
        }
        self.advance_automatic_submission();
        let pending = self.interaction.borrow_mut().active.as_mut()
            .and_then(|a| a.pending_submit.take());
        if let Some(submit) = pending {
            let result = self.submit_picker(submit);
            if !matches!(result, Admission::Accepted(_)) {
                self.error(format!("Destination was not admitted: {result:?}"));
            }
        }
        let completion = {
            let state = self.interaction.borrow();
            let ticket = state.active.as_ref().and_then(|a| a.driver);
            self.action
                .borrow()
                .as_ref()
                .filter(|d| Some(d.ticket()) == ticket && d.done())
                .map(|d| (d.action_effect(), d.error.clone().unwrap_or_default()))
        };
        if let Some((effect, message)) = completion.filter(|_| {
            self.interaction
                .borrow()
                .active
                .as_ref()
                .is_none_or(|a| a.terminal_receipt.is_none())
        }) {
            let unadmitted = self
                .interaction
                .borrow()
                .active
                .as_ref()
                .filter(|a| !a.admission.possible())
                .map(|a| a.intent.id);
            let disposition = match effect.publication {
                PublicationEffect::Completed | PublicationEffect::Published(_) => {
                    Disposition::Completed
                }
                PublicationEffect::NotPublished => Disposition::Rejected,
                _ if unadmitted.is_some() => Disposition::Rejected,
                _ => Disposition::ReadbackRequired,
            };
            if disposition == Disposition::ReadbackRequired {
                let mut state = self.interaction.borrow_mut();
                let a = state.active.as_mut().unwrap();
                if let PickerPhase::Submitted(request) | PickerPhase::Detached(request) =
                    a.session.phase
                {
                    let key = a.session.key;
                    if !a.uncertain_reported {
                        a.uncertain_reported = true;
                        state.outcome = Some(PickerOutcome {
                            key,
                            request,
                            disposition,
                            message,
                        });
                    }
                    state.message =
                        "The original action requires readback; do not replay it.".into();
                }
            } else {
                if disposition == Disposition::Rejected
                    && let Some(id) = unadmitted
                {
                    // An untransferred table capture still belongs to its source.
                    self.retire_interaction_source(id);
                }
                self.interaction.borrow_mut().finish(
                    disposition,
                    message,
                    self.keyboard_navigation.get(),
                );
            }
        }
        let retiring_group = self
            .interaction
            .borrow()
            .active
            .as_ref()
            .filter(|a| {
                a.session.phase == PickerPhase::Retiring
                    && matches!(
                        a.intent.source,
                        SourceSelector::GroupRow(_) | SourceSelector::CheckedGroups { .. }
                    )
            })
            .map(|a| a.intent.id);
        if let Some(id) = retiring_group
            && self.groups.borrow().capture_idle()
        {
            self.interaction_source_retired(id);
        }
        let retiring = self
            .interaction
            .borrow()
            .active
            .as_ref()
            .filter(|a| a.session.phase == PickerPhase::Retiring && a.driver.is_none())
            .map(|a| a.intent.id);
        if let Some(id) = retiring {
            self.interaction_source_retired(id);
        }
        self.finish_interaction_receipt();
    }
    pub(super) fn begin_interaction_close(&self) {
        let key = {
            let mut state = self.interaction.borrow_mut();
            state.closing = true;
            state.focus = None;
            state.session().map(|s| s.key)
        };
        if let Some(key) = key {
            self.dismiss_interaction(key, DismissReason::Close);
        }
    }
    pub(super) fn interaction_close_ready(&self) -> bool {
        self.interaction.borrow().active.is_none()
    }
    pub(super) fn interaction_close_blocked(&self) -> Option<String> {
        if self.interaction_close_ready() {
            return None;
        }
        if self.action.borrow().as_ref().is_some_and(|d| {
            d.done()
                && d.action_effect().publication == PublicationEffect::ReadbackRequired
                && self.interaction.borrow().active.as_ref().is_some_and(|a| {
                    a.driver == Some(d.ticket())
                        && a.admission.possible()
                        && a.terminal_receipt.is_none()
                })
        }) {
            return Some("The action still needs confirmation. Its result and recovery records are preserved; no action will be replayed.".into());
        }
        if self.action.borrow().is_none()
            && self
                .interaction
                .borrow()
                .active
                .as_ref()
                .is_some_and(|a| a.terminal_receipt.is_some_and(|r| !r.driver_retired))
        {
            return Some("Original Driver retirement acknowledgment is pending; receipt ownership is preserved.".into());
        }
        if self
            .interaction
            .borrow()
            .active
            .as_ref()
            .is_some_and(|a| a.terminal_receipt.is_some_and(|r| !r.acknowledged))
        {
            return Some("Original preparation terminal receipt acknowledgment is pending; ownership is preserved.".into());
        }
        self.action
            .borrow()
            .as_ref()
            .filter(|d| d.blocked())
            .and_then(|d| d.error.clone())
            .or_else(|| self.groups.borrow().blocked().map(str::to_owned))
            .or_else(|| {
                self.staging
                    .borrow()
                    .as_ref()
                    .filter(|s| s.halted)
                    .and_then(|s| s.error.clone())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interaction_refusal_evidence_exact_current_refusal_preserves_earlier_unknown() {
        // Scalar protocol proof only; no backend ticket/token is forged.
        let mut evidence = AdmitEvidence::<u64>::default();
        evidence.emitted(7, 1);
        assert!(!evidence.not_admitted(8, 1));
        assert!(!evidence.not_admitted(7, 2));
        assert!(evidence.accepted(7, 1));
        assert!(evidence.possible());
        // Matching completion.admission can prove even a facade-accepted
        // request unexecuted; there is then no receipt to wait for.
        assert!(evidence.not_admitted(7, 1));
        assert!(!evidence.possible());
        evidence.emitted(7, 2);
        assert!(evidence.accepted(7, 2));
        evidence.emitted(7, 3);
        assert!(evidence.not_admitted(7, 3));
        assert!(
            evidence.possible(),
            "a later refusal cannot erase earlier unresolved work"
        );
        assert!(
            !evidence.not_admitted(7, 2),
            "old feedback cannot rebind to the current lane"
        );
    }
    // Protocol tests exercise exact identity and bounded state without forging
    // backend tokens. Actual SQL/capture/Driver checks live in group_checks_root.
    fn reserve(state: &mut State) -> (IntentId, PickerKey) {
        let id = state.issue_intent().unwrap();
        // A selector is irrelevant to these correlation-only tests; the root
        // owner tests supply genuine typed source authority below.
        let group = GroupHandle {
            stamp: crate::ui::field_groups_ui::CatalogStamp {
                registry: kouphonic::library_fields::projection::RegistryStamp {
                    incarnation: 1,
                    presentation_revision: 1,
                    extraction_revision: 1,
                },
                database_revision: 1,
                field: kouphonic::library_fields::FieldId::ARTIST,
                request: 1,
                display_generation: 1,
            },
            id: kouphonic::query::GroupId::new(1).unwrap(),
        };
        assert_eq!(
            state.reserve(ExplicitIntent {
                id,
                source: SourceSelector::GroupRow(group),
                action: InteractionAction::Destination,
                origin: Origin {
                    visit: 1,
                    control: 0,
                },
                play_epoch: None,
            }),
            Admission::Accepted(id)
        );
        (id, state.session().unwrap().key)
    }
    #[test]
    fn interaction_backend_one_slot_ids_and_stale_origin() {
        let mut s = State::default();
        let (_, key) = reserve(&mut s);
        assert!(s.issue_intent().is_none());
        assert!(s.issue_submit(key).is_none());
        s.finish(Disposition::Rejected, String::new(), 2);
        assert!(s.take_focus().is_none());
        let (_, next) = reserve(&mut s);
        assert_ne!(key, next);
    }
    #[test]
    fn interaction_backend_create_echo_submit_once_and_close_focus() {
        let mut s = State::default();
        let (_, key) = reserve(&mut s);
        s.active.as_mut().unwrap().session.phase = PickerPhase::Choosing;
        assert!(s.edit_draft(key, DestinationKind::Playlist, " New Playlist "));
        let first = s.issue_submit(key).unwrap();
        assert!(s.edit_draft(key, DestinationKind::Queue, "New Queue"));
        assert!(s.active.as_ref().unwrap().issued_submit.is_none());
        let second = s.issue_submit(key).unwrap();
        assert_ne!(first, second);
        s.active.as_mut().unwrap().session.phase = PickerPhase::Detached(second);
        assert!(s.issue_submit(key).is_none());
        s.closing = true;
        s.finish(
            Disposition::ReadbackRequired,
            "Original result unresolved".into(),
            1,
        );
        let outcome = s.take_outcome().unwrap();
        assert_eq!(outcome.key, key);
        assert_eq!(outcome.request, second);
        assert_eq!(outcome.disposition, Disposition::ReadbackRequired);
        assert!(s.take_focus().is_none());
    }
    #[test]
    fn collection_actions_editing_draft_reuse_keeps_submit_invalidation() {
        let mut state = State::default();
        let (_, key) = reserve(&mut state);
        state.active.as_mut().unwrap().session.phase = PickerPhase::Choosing;
        let exact = "😀".repeat(128);
        assert!(state.edit_draft(key, DestinationKind::Playlist, &exact));
        let original = state.issue_submit(key).unwrap();
        for (label, value) in [("equal", exact.as_str()), ("shorter", "音楽")] {
            let (accepted, calls, bytes) = crate::performance_support::allocations(||
                state.edit_draft(key, DestinationKind::Playlist, value));
            println!("collection_actions_editing draft_{label} rust_calls={calls} rust_requested_bytes={bytes}");
            assert!(accepted);
            assert_eq!(state.draft(key, DestinationKind::Playlist), Some(value));
            assert!(state.active.as_ref().unwrap().issued_submit.is_none());
            assert_ne!(state.issue_submit(key).unwrap(), original);
        }
        let issued = state.active.as_ref().unwrap().issued_submit;
        assert!(!state.edit_draft(key, DestinationKind::Playlist, &"x".repeat(513)));
        assert_eq!(state.active.as_ref().unwrap().issued_submit, issued);
        assert_eq!(state.draft(key, DestinationKind::Playlist), Some("音楽"));
        assert_eq!(state.draft(key, DestinationKind::Queue), Some(""));
        for size in [129, 257, 512] {
            assert!(state.edit_draft(key, DestinationKind::Queue, &"x".repeat(size)));
            assert!(state.active.as_ref().unwrap().drafts[column(DestinationKind::Queue)].capacity() <= 512);
        }
    }
}
