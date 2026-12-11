//! Single-mailbox presentation protocol. The composition owner submits requests,
//! borrows the matching reply here, then drops it before submitting another.
//! No SQL connection, polling consumer, bulk mutation or playback policy lives here.
use kouphonic::{
    query::TrackId,
    worker::collections::selection::{
        AllPhase, AllProgress, CaptureKind, CaptureToken, Request, Response, ScopeToken, Source,
    },
};
use std::sync::atomic::{AtomicU64, Ordering};

/// Logical ordered view, independent of per-page/image/checkbox publication.
/// The host renews navigation BEFORE leaving/replacing a view, even A->B->A.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyboardContext {
    pub scope: String,
    pub navigation: String,
}
impl KeyboardContext {
    fn bounded(&self) -> bool {
        [&self.scope, &self.navigation]
            .iter()
            .all(|s| !s.is_empty() && s.len() <= 128 && s.capacity() <= 128)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardAction {
    Select,
    Activate,
}
/// A key target may be cold. It is never a pointer descriptor or mouse ticket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyboardTarget {
    pub context: KeyboardContext,
    pub index: i32,
    pub action: KeyboardAction,
}
pub struct KeyboardReady<A> {
    pub target: KeyboardTarget,
    pub track: TrackId,
    pub admission: A,
}
pub enum KeyboardProgress<A> {
    Pending,
    Retired(A),
    Ready(KeyboardReady<A>),
}
/// One original admission, taken at the key event BEFORE viewport demand.
/// A is the host's affine row/preparation authority, not a closure that mints
/// fresh authority after a page arrives. Displaced/retired owners are returned
/// for their existing terminal disposition. There is no SQL work or polling.
pub struct KeyboardContinuation<A> {
    pending: Option<(KeyboardTarget, A)>,
}
impl<A> Default for KeyboardContinuation<A> {
    fn default() -> Self {
        Self { pending: None }
    }
}
impl<A> KeyboardContinuation<A> {
    /// Retire the previous key first, including when the new target is invalid.
    /// Rejected new admission is returned unchanged; never silently replaced.
    pub fn begin(&mut self, target: KeyboardTarget, admission: A) -> Result<(), A> {
        if self.pending.is_some() || target.index < 0 || !target.context.bounded() {
            return Err(admission);
        }
        self.pending = Some((target, admission));
        Ok(())
    }
    pub fn target(&self) -> Option<&KeyboardTarget> {
        self.pending.as_ref().map(|p| &p.0)
    }
    pub fn retire(&mut self) -> Option<A> {
        self.pending.take().map(|p| p.1)
    }
    /// Host validates the current exact ordered scope and cached page stamp
    /// before passing a row. A missing page waits; a different scope retires.
    /// A row for another index cannot fulfill this intent. Consume once BEFORE
    /// focus/publication, then submit with the retained original admission.
    pub fn advance(
        &mut self,
        current: &KeyboardContext,
        row: Option<(i32, TrackId)>,
    ) -> KeyboardProgress<A> {
        let Some((target, _)) = self.pending.as_ref() else {
            return KeyboardProgress::Pending;
        };
        if !current.bounded() || target.context != *current {
            return KeyboardProgress::Retired(self.retire().unwrap());
        }
        if row.is_none_or(|r| r.0 != target.index) {
            return KeyboardProgress::Pending;
        }
        let (target, admission) = self.pending.take().unwrap();
        KeyboardProgress::Ready(KeyboardReady {
            target,
            track: row.unwrap().1,
            admission,
        })
    }
}

/// Host-validated identity at the input boundary. Strings are opaque exact
/// incarnations, never numeric values transported through Slint floats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PressIntent {
    pub track: Option<TrackId>,
    pub index: i32,
    pub scope: String,
    pub display: String,
    pub capture: String,
    pub checked: bool,
    pub shift: bool,
    pub action: i32,
}
impl PressIntent {
    fn bounded(&self) -> bool {
        !self.scope.is_empty()
            && !self.display.is_empty()
            && [&self.scope, &self.display, &self.capture]
                .iter()
                .all(|s| s.len() <= 128 && s.capacity() <= 128)
            && match self.action {
                0..=3 => self.track.is_some() && self.index >= 0 && self.capture.is_empty(),
                4 | 11 | 12 => self.track.is_none() && self.index == -1 && self.capture.is_empty(),
                10 => self.track.is_none() && self.index == -1 && self.capture.starts_with("h:"),
                5..=9 => self.track.is_none() && self.index == -1 && !self.capture.is_empty(),
                _ => false,
            }
    }
}
static PRESS_OWNER: AtomicU64 = AtomicU64::new(1);
/// Exactly one mouse Down record. The host invalidates synchronously BEFORE
/// ANY model/scope/sort/revision/selection publication, including A->B->A.
pub struct PressIntents {
    owner: u64,
    serial: u64,
    active: Option<(String, PressIntent)>,
}
impl Default for PressIntents {
    fn default() -> Self {
        Self {
            owner: PRESS_OWNER
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
                .expect("press owner exhausted"),
            serial: 0,
            active: None,
        }
    }
}
impl PressIntents {
    pub fn invalidate(&mut self) -> String {
        self.active = None;
        self.serial = self
            .serial
            .checked_add(1)
            .expect("press incarnation exhausted");
        format!("b{}:{}", self.owner, self.serial)
    }
    pub fn begin(&mut self, current: PressIntent) -> Option<String> {
        self.invalidate();
        if !current.bounded() {
            return None;
        }
        self.serial = self.serial.checked_add(1)?;
        let ticket = format!("p{}:{}", self.owner, self.serial);
        self.active = Some((ticket.clone(), current));
        Some(ticket)
    }
    fn retire_non_row_press(&mut self) {
        if self.active.as_ref().is_some_and(|(_, intent)| intent.action != 2) {
            self.invalidate();
        }
    }
    pub fn retire_changed_check(&mut self, track: TrackId) {
        if self.active.as_ref().is_some_and(|(_, intent)| {
            intent.track == Some(track) && matches!(intent.action, 0 | 2 | 3)
        }) {
            self.invalidate();
        }
    }
    /// current MUST be independently resolved/validated against the host's live
    /// identity, not accepted solely because Slint supplied matching strings.
    /// Consume before any focus/callback publication; duplicate use always fails.
    pub fn consume(&mut self, ticket: &str, current: &PressIntent) -> Option<PressIntent> {
        if self.active.as_ref().is_none_or(|p| p.0 != ticket) {
            return None;
        }
        let (expected, intent) = self.active.take()?;
        (expected == ticket && intent == *current && current.bounded()).then_some(intent)
    }
    pub fn cancel(&mut self, ticket: &str) {
        if self.active.as_ref().is_some_and(|p| p.0 == ticket) {
            self.invalidate();
        }
    }
    /// Keyboard/accessibility mint no mouse ticket. This cancels a pending
    /// mouse and returns only the freshly host-validated immediate descriptor.
    pub fn immediate(&mut self, current: PressIntent) -> Option<PressIntent> {
        self.invalidate();
        current.bounded().then_some(current)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    AddPlaylist,
    AddQueue,
    Play,
    RemoveFromPlaylist,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Menu {
    pub serial: u64,
    pub kind: CaptureKind,
    pub token: CaptureToken,
    pub ready: bool,
}
#[derive(Clone, Copy, Debug)]
enum Pending {
    AllBegin(u64, bool),
    AllStep(u64, u64, bool),
    AllSummary(u64),
    AllRetire(u64),
    Open(u64),
    Rebind(u64),
    Click,
    Range,
    Capture(u64, CaptureKind),
    Build,
    RetireCapture,
    RetireScope,
    Inspect,
    Reclaim,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Busy,
    NoScope,
    NoMenu,
    NotReady,
    Stale,
    NotDetail,
    Exhausted,
}

/// At most one in-flight request, one scope, one unsubmitted capture, and one
/// latest replacement source. Large checkbox sets and their order remain in SQL.
#[derive(Default)]
pub struct TableActions {
    pub presses: PressIntents,
    last_all: Option<AllProgress>,
    all: Option<AllProgress>,
    all_desired: Option<(u64, bool)>,
    all_serial: u64,
    all_cancel: bool,
    all_reconcile: bool,
    epoch: u64,
    serial: u64,
    request_id: u64,
    pending: Option<(u64, Pending)>,
    pending_epoch: u64,
    scope: Option<ScopeToken>,
    desired: Option<(Source, u64, u64)>,
    retired: bool,
    suspended: bool,
    dismissed: bool,
    range: bool,
    reclaim: bool,
    reclaim_again: bool,
    cleanup_known: bool,
    menu: Option<Menu>,
    detail: bool,
    /// Focus/current-song state is never modified by checkbox/menu operations.
    pub focused: Option<TrackId>,
    pub input_queued: bool,
}
impl TableActions {
    pub fn scope(&self) -> Option<ScopeToken> {
        (!self.retired && !self.suspended)
            .then_some(self.scope)
            .flatten()
    }
    pub fn quiescent(&self) -> bool {
        self.scope.is_none()
            && self.menu.is_none()
            && self.pending.is_none()
            && self.desired.is_none()
            && self.all.is_none()
            && self.all_desired.is_none()
            && !self.range
            && !self.reclaim
    }
    /// Hidden/cancelled capture owners remain live until original retirement.
    pub fn capture_owned(&self) -> bool {
        self.menu.is_some()
            || self.pending.is_some_and(|(_, p)| {
                matches!(
                    p,
                    Pending::Capture(..) | Pending::Build | Pending::RetireCapture
                )
            })
    }
    pub fn capture_drained(&self) -> bool {
        !self.capture_owned() && !self.reclaim
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
            || self.range
            || self.reclaim
            || self.all.is_some()
            || self.all_desired.is_some()
    }
    pub fn all_progress(&self) -> Option<AllProgress> {
        self.all.or(self.last_all)
    }
    pub fn all_pending(&self) -> bool {
        self.all_desired.is_some() || self.all.is_some_and(|p| p.phase.pending())
    }
    pub fn selection_ready(&self) -> bool {
        self.scope().is_some() && !self.pending() && !self.input_queued
    }
    /// Newer intent cancels a real committed prefix before a fresh Begin.
    pub fn select_all(&mut self, checked: bool) -> Result<(), Refusal> {
        if self.scope().is_none() {
            return Err(Refusal::NoScope);
        }
        if self.range
            || self.reclaim
            || (self.pending.is_some() && self.all.is_none() && self.all_desired.is_none())
        {
            return Err(Refusal::Busy);
        }
        self.all_serial = self.all_serial.checked_add(1).ok_or(Refusal::Exhausted)?;
        self.all_desired = Some((self.all_serial, checked));
        self.all_cancel = self.all.is_some();
        Ok(())
    }
    pub fn cancel_all(&mut self) {
        self.presses.invalidate();
        self.all_desired = None;
        self.all_cancel = true;
    }
    /// Only after an accepted request has become uncertain. Preserve its owner;
    /// query the retained operation rather than repeat Begin or Continue.
    pub fn reconcile_all(&mut self, id: u64) -> Result<(), Refusal> {
        let (expected, pending) = self.pending.ok_or(Refusal::Stale)?;
        if expected != id
            || !matches!(
                pending,
                Pending::AllBegin(..)
                    | Pending::AllStep(..)
                    | Pending::AllSummary(..)
                    | Pending::AllRetire(..)
            )
        {
            return Err(Refusal::Stale);
        }
        if let Pending::AllBegin(operation, checked) = pending {
            self.all = Some(AllProgress {
                operation,
                step: 0,
                checked,
                phase: AllPhase::Preparing,
                inspected: 0,
                visited: 0,
                applied: 0,
                checked_count: 0,
                total: None,
            });
        }
        self.pending = None;
        self.all_reconcile = true;
        Ok(())
    }
    pub fn replace_scope(
        &mut self,
        source: Source,
        query: u64,
        display: u64,
    ) -> Result<(), Refusal> {
        self.presses.invalidate();
        self.epoch = self.epoch.checked_add(1).ok_or(Refusal::Exhausted)?;
        self.detail = matches!(source, Source::Members { .. });
        self.last_all = None;
        self.all_desired = None;
        self.desired = Some((source, query, display));
        self.retired = true;
        self.suspended = false;
        self.dismissed = true;
        Ok(())
    }
    pub fn leave(&mut self) {
        self.presses.invalidate();
        self.epoch = self.epoch.saturating_add(1);
        self.last_all = None;
        self.all_desired = None;
        self.desired = None;
        self.retired = true;
        self.suspended = false;
        self.dismissed = true;
    }
    /// Suspend only a settled owner. Captures or unfinished mutations retain
    /// their normal retirement path rather than being silently transplanted.
    pub fn suspend_presentation(&mut self) -> bool {
        if !self.selection_ready() || self.menu.is_some() || self.desired.is_some() {
            return false;
        }
        self.presses.invalidate();
        self.suspended = true;
        true
    }
    pub fn rebind_presentation(
        &mut self,
        registry: std::sync::Arc<kouphonic::library_fields::FieldRegistry>,
        display_epoch: u64,
    ) -> Result<(u64, Request), Refusal> {
        if !self.suspended || self.retired {
            return Err(Refusal::Stale);
        }
        self.issue(
            Pending::Rebind(self.epoch),
            Request::RebindPresentation {
                token: self.scope.ok_or(Refusal::NoScope)?,
                registry,
                display_epoch,
            },
        )
    }
    pub fn dismiss(&mut self) {
        self.presses.invalidate();
        self.dismissed = true;
    }
    #[cfg(test)]
    pub fn retained_menu_for_test(&self) -> Option<Menu> {
        self.menu
    }
    pub fn menu(&self) -> Option<Menu> {
        (!self.retired && !self.dismissed)
            .then_some(self.menu)
            .flatten()
    }
    fn issue(&mut self, pending: Pending, request: Request) -> Result<(u64, Request), Refusal> {
        if self.pending.is_some() {
            return Err(Refusal::Busy);
        }
        self.request_id = self.request_id.checked_add(1).ok_or(Refusal::Exhausted)?;
        self.pending = Some((self.request_id, pending));
        self.pending_epoch = self.epoch;
        Ok((self.request_id, request))
    }
    fn live(&self) -> Result<ScopeToken, Refusal> {
        if self.pending() {
            return Err(Refusal::Busy);
        }
        self.scope
            .filter(|_| !self.retired && !self.suspended)
            .ok_or(Refusal::NoScope)
    }
    /// Immediate indexed operation; never emits BuildScope.
    pub fn click(
        &mut self,
        track: TrackId,
        checked: bool,
        shift: bool,
    ) -> Result<(u64, Request), Refusal> {
        let token = self.live()?;
        self.last_all = None;
        self.issue(
            Pending::Click,
            Request::Click {
                token,
                track,
                checked,
                shift,
            },
        )
    }
    pub fn inspect(&mut self, track: TrackId) -> Result<(u64, Request), Refusal> {
        let token = self.live()?;
        self.issue(Pending::Inspect, Request::InspectPoint { token, track })
    }
    /// The callback must run at menu opening. Checked captures freeze here,
    /// before asynchronous preparation; SingleRow ignores all checkbox state.
    pub fn open_menu(&mut self, kind: CaptureKind) -> Result<(u64, Request), Refusal> {
        self.presses.invalidate();
        self.open_capture(kind)
    }
    pub fn capture_row_play(&mut self, track: TrackId) -> Result<(u64, Request), Refusal> {
        self.open_capture(CaptureKind::SingleRow(track))
    }
    fn open_capture(&mut self, kind: CaptureKind) -> Result<(u64, Request), Refusal> {
        if kind == CaptureKind::Checked && self.input_queued {
            return Err(Refusal::Busy);
        }
        let token = if matches!(kind, CaptureKind::SingleRow(_)) {
            if self.pending.is_some() || self.reclaim || self.range {
                return Err(Refusal::Busy);
            }
            self.scope().ok_or(Refusal::NoScope)?
        } else {
            self.live()?
        };
        if self.menu.is_some() {
            return Err(Refusal::Busy);
        }
        self.serial = self.serial.checked_add(1).ok_or(Refusal::Exhausted)?;
        self.dismissed = false;
        self.issue(
            Pending::Capture(self.serial, kind),
            Request::OpenCapture { token, kind },
        )
    }
    pub fn target(&self, serial: u64, action: Action) -> Result<CaptureToken, Refusal> {
        let menu = self.menu().ok_or(Refusal::NoMenu)?;
        if menu.serial != serial {
            return Err(Refusal::Stale);
        }
        if !menu.ready {
            return Err(Refusal::NotReady);
        }
        if action == Action::RemoveFromPlaylist
            && (!self.detail || menu.kind == CaptureKind::Checked)
        {
            return Err(Refusal::NotDetail);
        }
        Ok(menu.token)
    }
    /// Call ONLY after the bulk owner acknowledges independent ownership of the
    /// captured target. Rejection retains the menu. Never use this as admission.
    pub fn action_admitted(&mut self, serial: u64) -> Result<(), Refusal> {
        self.presses.retire_non_row_press();
        // A matching SQL admission can arrive after presentation dismissal or
        // scope retirement was requested. Detach that exact internal capture;
        // visibility is not ownership and cannot undo a completed transfer.
        let menu = self.menu.ok_or(Refusal::NoMenu)?;
        if menu.serial != serial {
            return Err(Refusal::Stale);
        }
        self.menu = None;
        self.dismissed = true;
        Ok(())
    }
    /// Invalidate only reclamation knowledge after the original action owner
    /// has retired. Live scope/checks/captures stay owned by their existing tokens.
    pub fn action_retired(&mut self) {
        self.presses.retire_non_row_press();
        self.reclaim = true;
        self.cleanup_known = false;
        self.reclaim_again |= self
            .pending
            .is_some_and(|(_, pending)| matches!(pending, Pending::Reclaim));
    }
    pub fn reclaiming(&self) -> bool {
        self.reclaim
            || self
                .pending
                .is_some_and(|(_, pending)| matches!(pending, Pending::Reclaim))
    }
    /// One bounded continuation per composition scheduling turn; no busy loop.
    pub fn next(&mut self) -> Option<(u64, Request)> {
        if self.pending.is_some() {
            return None;
        }
        if self.suspended {
            return None;
        }
        if self.reclaim || !self.cleanup_known {
            self.reclaim_again = false;
            return self.issue(Pending::Reclaim, Request::Reclaim).ok();
        }
        if self.retired {
            if let Some(token) = self.scope {
                return self
                    .issue(Pending::RetireScope, Request::RetireScope(token))
                    .ok();
            }
            self.menu = None;
            self.range = false;
            if let Some((source, query_epoch, display_epoch)) = self.desired.take() {
                return self
                    .issue(
                        Pending::Open(self.epoch),
                        Request::OpenScope {
                            source,
                            query_epoch,
                            display_epoch,
                        },
                    )
                    .ok();
            }
            return None;
        }
        if let Some(menu) = self.menu {
            if self.dismissed {
                return self
                    .issue(Pending::RetireCapture, Request::RetireCapture(menu.token))
                    .ok();
            }
            if !menu.ready {
                return self
                    .issue(Pending::Build, Request::BuildCapture(menu.token))
                    .ok();
            }
        }
        if let Some(all) = self.all {
            let token = self.scope?;
            let operation = all.operation;
            if self.all_reconcile {
                return self
                    .issue(
                        Pending::AllSummary(operation),
                        Request::AllSummary { token, operation },
                    )
                    .ok();
            }
            if !all.phase.pending() {
                return self
                    .issue(
                        Pending::AllRetire(operation),
                        Request::RetireAll { token, operation },
                    )
                    .ok();
            }
            let step = all.step.checked_add(1)?;
            return self
                .issue(
                    Pending::AllStep(operation, step, self.all_cancel),
                    if self.all_cancel {
                        Request::CancelAll {
                            token,
                            operation,
                            step,
                        }
                    } else {
                        Request::ContinueAll {
                            token,
                            operation,
                            step,
                        }
                    },
                )
                .ok();
        }
        if let Some((operation, checked)) = self.all_desired {
            return self
                .issue(
                    Pending::AllBegin(operation, checked),
                    Request::BeginAll {
                        token: self.scope?,
                        operation,
                        checked,
                    },
                )
                .ok();
        }
        if self.range {
            return self
                .issue(Pending::Range, Request::ContinueRange(self.scope?))
                .ok();
        }
        None
    }
    /// A confirmed admission refusal is safe to retry by the caller. No unknown
    /// execution outcome may use this method: await the original matching reply.
    pub fn not_admitted(&mut self, id: u64) -> Result<(), Refusal> {
        if self.pending.is_none_or(|p| p.0 != id) {
            return Err(Refusal::Stale);
        }
        let (_, pending) = self.pending.take().unwrap();
        // Open's moved Source cannot be reconstructed; caller reissues its latest
        // replace_scope after admission refusal. Other continuation state survives.
        if matches!(pending, Pending::Open(_) | Pending::Rebind(_)) {
            self.retired = true;
            self.suspended = false;
        }
        Ok(())
    }
    /// Capture housekeeping leaves the row and its table scope in place.
    pub fn reply_preserves_presses(&self, id: u64, response: &Response, hidden: bool) -> bool {
        self.pending.is_some_and(|(expected, pending)| {
            expected == id
                && match (pending, response) {
                    (Pending::Reclaim, Response::Reclaimed(_)) => true,
                    (Pending::Capture(..), Response::Capture(_))
                    | (Pending::RetireCapture, Response::Done) => hidden,
                    _ => false,
                }
        })
    }
    #[cfg(test)]
    pub fn accept(&mut self, id: u64, response: &Response) -> Result<(), Refusal> {
        self.accept_with_capture_visibility(id, response, false)
    }
    pub fn accept_with_capture_visibility(
        &mut self,
        id: u64,
        response: &Response,
        hidden: bool,
    ) -> Result<(), Refusal> {
        let (expected, pending) = self.pending.ok_or(Refusal::Stale)?;
        if expected != id {
            return Err(Refusal::Stale);
        }
        if !self.reply_preserves_presses(id, response, hidden) && !matches!(
            pending,
            Pending::Click
                | Pending::Range
                | Pending::AllBegin(..)
                | Pending::AllStep(..)
                | Pending::AllRetire(..)
                | Pending::AllSummary(..)
                | Pending::Inspect
        ) {
            self.presses.invalidate();
        }
        let valid = match (pending, response) {
            (Pending::AllBegin(operation, checked), Response::All { stamp, progress })
                if self.scope == Some(stamp.token)
                    && progress.operation == operation
                    && progress.checked == checked =>
            {
                self.all = Some(*progress);
                if self.all_desired == Some((operation, checked)) {
                    self.all_desired = None;
                }
                self.all_cancel |= self.all_desired.is_some();
                true
            }
            (Pending::AllStep(operation, step, cancel), Response::All { stamp, progress })
                if self.scope == Some(stamp.token)
                    && progress.operation == operation
                    && progress.step == step
                    && (cancel == (progress.phase == AllPhase::Cancelled)) =>
            {
                self.all = Some(*progress);
                true
            }
            (Pending::AllSummary(operation), Response::All { stamp, progress })
                if self.scope == Some(stamp.token) && progress.operation == operation =>
            {
                self.all = Some(*progress);
                self.all_reconcile = false;
                if self.all_desired.is_some_and(|p| p.0 == operation) {
                    self.all_desired = None;
                }
                self.all_cancel |= self.all_desired.is_some();
                true
            }
            (Pending::AllRetire(operation), Response::All { stamp, progress })
                if self.scope == Some(stamp.token)
                    && progress.operation == operation
                    && progress.phase == AllPhase::Retired =>
            {
                self.last_all = self.all;
                self.all = None;
                self.all_cancel = false;
                self.all_reconcile = false;
                true
            }
            (Pending::Open(epoch), Response::Scope { token, .. }) => {
                self.scope = Some(*token);
                self.retired = epoch != self.epoch || self.desired.is_some();
                true
            }
            (Pending::Rebind(epoch), Response::Rebound(summary))
                if self.scope.is_some_and(|old| {
                    old.table_scope() == summary.stamp.token.table_scope()
                        && old.query_epoch() == summary.stamp.token.query_epoch()
                        && old.display_epoch() < summary.stamp.token.display_epoch()
                }) =>
            {
                self.scope = Some(summary.stamp.token);
                self.suspended = false;
                self.retired |= epoch != self.epoch;
                true
            }
            (Pending::Click | Pending::Range, Response::Click { range_pending }) => {
                self.range = *range_pending;
                true
            }
            (Pending::Capture(serial, kind), Response::Capture(token)) => {
                self.menu = Some(Menu {
                    serial,
                    kind,
                    token: *token,
                    ready: matches!(kind, CaptureKind::SingleRow(_)),
                });
                true
            }
            (Pending::Build, Response::Progress(p)) => {
                if let Some(menu) = &mut self.menu {
                    menu.ready = p.complete;
                }
                true
            }
            (Pending::RetireCapture, Response::Done) => {
                self.menu = None;
                self.reclaim = true;
                true
            }
            (Pending::RetireScope, Response::Done) => {
                self.all = None;
                self.all_cancel = false;
                self.all_reconcile = false;
                self.scope = None;
                self.menu = None;
                self.range = false;
                self.reclaim = true;
                true
            }
            (Pending::Reclaim, Response::Reclaimed(progress)) => {
                self.reclaim = progress.pending || std::mem::take(&mut self.reclaim_again);
                self.cleanup_known = !self.reclaim;
                true
            }
            (Pending::Inspect, Response::Point(_)) => true,
            _ => false,
        };
        if !valid {
            return Err(Refusal::Stale);
        }
        self.pending = None;
        Ok(())
    }
    /// Matching terminal worker error. Stop publication and retire the scope;
    /// this never replays a potentially executed click/capture.
    pub fn reply_current(&self, id: u64) -> Result<bool, Refusal> {
        if self.pending.is_none_or(|pending| pending.0 != id) {
            return Err(Refusal::Stale);
        }
        Ok(self.pending_epoch == self.epoch)
    }
    pub fn failure_is_read(&self, id: u64) -> Result<bool, Refusal> {
        self.reply_current(id)?;
        Ok(matches!(
            self.pending.map(|pending| pending.1),
            Some(Pending::Open(_) | Pending::Rebind(_) | Pending::Inspect)
        ))
    }
    pub fn failed(&mut self, id: u64) -> Result<bool, Refusal> {
        if self.pending.is_none_or(|p| p.0 != id) {
            return Err(Refusal::Stale);
        }
        let current = self.pending_epoch == self.epoch;
        if matches!(self.pending.map(|p| p.1), Some(Pending::AllStep(..))) {
            self.reconcile_all(id)?;
            self.all_cancel = true;
            return Ok(current);
        }
        self.pending = None;
        if current {
            self.leave();
        }
        Ok(current)
    }
}
