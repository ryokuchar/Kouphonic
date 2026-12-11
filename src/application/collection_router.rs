//! The sole Application-owned collection reply consumer and bounded client router.
//! A borrowed worker Reply is projected, dropped, then at most one step dispatches.
use super::*;
#[cfg(feature = "row-input-diagnostics")]
use crate::collections::navigation_timing as nt;
use crate::{
    collections::*,
    page::{PageBudget, PageBuilder},
    worker::collections::{self as w, actions, groups, playlists, selection},
};
use std::mem::size_of;
use std::sync::atomic::AtomicU8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum CollectionClient {
    Table,
    Display,
    Playlists,
    Catalog,
    Actions,
    QueueDisplay,
    Groups,
}
const CLIENTS: usize = 7;

const WORK_PENDING: u8 = 1;
const EVENT_POSTED: u8 = 2;
const SERVICE_ARMED: u8 = 4;
struct ContinuationWake {
    alive: AtomicBool,
    state: AtomicU8,
    post: Box<dyn Fn(CollectionContinuationDelivery) -> bool + Send + Sync>,
}
impl ContinuationWake {
    fn signal(self: &Arc<Self>) {
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            let post = state & (EVENT_POSTED | SERVICE_ARMED) == 0;
            let next = state | WORK_PENDING | if post { EVENT_POSTED } else { 0 };
            match self
                .state
                .compare_exchange_weak(state, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) if !post => return,
                Ok(_) => break,
                Err(actual) => state = actual,
            }
        }
        // Only confirmed refusal releases the transport slot. A panic may have
        // queued an event first, so its unknown outcome relies on fallback.
        let posted = if self.alive.load(Ordering::Acquire) {
            #[cfg(feature = "row-input-diagnostics")]
            nt::record(nt::Kind::WakePost,0,[0;4]);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                (self.post)(CollectionContinuationDelivery(Arc::downgrade(self)))
            }))
        } else {
            Ok(false)
        };
        if matches!(posted, Ok(false)) {
            self.state.fetch_and(!EVENT_POSTED, Ordering::AcqRel);
        }
    }
}
/// Affine receipt for the one posted event. Dropping it is not delivery.
pub struct CollectionContinuationDelivery(std::sync::Weak<ContinuationWake>);
impl CollectionContinuationDelivery {
    fn finish(self, arm: bool) -> bool {
        let Some(wake) = self.0.upgrade() else {
            return false;
        };
        let mut state = wake.state.load(Ordering::Acquire);
        loop {
            if state & EVENT_POSTED == 0 {
                return false;
            }
            let ready = arm && wake.alive.load(Ordering::Acquire) && state & WORK_PENDING != 0;
            let next = (state & !EVENT_POSTED) | if ready { SERVICE_ARMED } else { 0 };
            match wake
                .state
                .compare_exchange_weak(state, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return ready,
                Err(actual) => state = actual,
            }
        }
    }
    /// Actual event delivery transfers its slot to at most one armed turn.
    pub fn delivered(self) -> bool {
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::WakeDelivery,0,[0;4]);
        self.finish(true)
    }
    /// Delivery with no live view acknowledges transport without arming work.
    pub fn discard(self) {
        let _ = self.finish(false);
    }
}
/// Owns only notification lifetime, never a result, request or page reservation.
/// Registration is affine; a late callback cannot clear a replacement latch.
pub struct CollectionContinuationSubscription(Arc<ContinuationWake>);
impl CollectionContinuationSubscription {
    /// Weak producer for the same affine transport used by collection replies.
    /// It queues notification only and never owns/consumes artwork resources.
    pub fn signal_callback(&self) -> Arc<dyn Fn() + Send + Sync> {
        let weak = Arc::downgrade(&self.0);
        Arc::new(move || { if let Some(wake) = weak.upgrade() { wake.signal(); } })
    }
    pub fn pending(&self) -> bool {
        self.0.alive.load(Ordering::Acquire)
            && self.0.state.load(Ordering::Acquire) & WORK_PENDING != 0
    }
    pub fn service_ready(&self) -> bool {
        self.pending() && self.0.state.load(Ordering::Acquire) & SERVICE_ARMED != 0
    }
    /// Fallback consumes work, never an undelivered event or armed timer slot.
    pub fn take_pending(&self) -> bool {
        let state = self.0.state.fetch_and(!WORK_PENDING, Ordering::AcqRel);
        self.0.alive.load(Ordering::Acquire) && state & WORK_PENDING != 0
    }
    /// Call at timer entry, before any guard or presentation. A subsequent
    /// completion may queue the next turn; do not clear its latch at exit.
    pub fn begin_service(&self) -> bool {
        let mut state = self.0.state.load(Ordering::Acquire);
        loop {
            if state & SERVICE_ARMED == 0 {
                return false;
            }
            match self.0.state.compare_exchange_weak(
                state,
                state & !(WORK_PENDING | SERVICE_ARMED),
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return self.0.alive.load(Ordering::Acquire) && state & WORK_PENDING != 0,
                Err(actual) => state = actual,
            }
        }
    }
    pub fn disable(&self) {
        self.0.alive.store(false, Ordering::Release);
        self.0
            .state
            .fetch_and(!(WORK_PENDING | SERVICE_ARMED), Ordering::AcqRel);
    }
}
impl Drop for CollectionContinuationSubscription {
    fn drop(&mut self) {
        self.disable();
    }
}
fn continuation(client: CollectionClient, request: &w::Request) -> bool {
    if matches!(
        (client, request),
        (CollectionClient::Groups, w::Request::GroupsSelection(_))
            | (
                CollectionClient::Actions,
                w::Request::GroupsSelection(groups::Request::RetireCapture(_))
            )
    ) {
        return true;
    }
    matches!(
        (client, request),
        (
            CollectionClient::QueueDisplay,
            w::Request::Count(_)
                | w::Request::BeginCount(_)
                | w::Request::BeginRank { .. }
                | w::Request::Scan(_)
                | w::Request::Members { .. }
                | w::Request::RichMembers { .. }
        ) | (
            CollectionClient::Display,
            w::Request::Selection(
                selection::Request::Summary(_)
                    | selection::Request::InspectPoint { .. }
                    | selection::Request::BuildScope(_)
                    | selection::Request::ScopePage { .. }
                    | selection::Request::RichPage { .. }
                    | selection::Request::FieldPage { .. }
            )
        ) | (
            CollectionClient::Table,
            w::Request::Selection(
                selection::Request::OpenScope { .. }
                    | selection::Request::RebindPresentation { .. }
                    | selection::Request::BuildScope(_)
                    | selection::Request::Click { .. }
                    | selection::Request::ContinueRange(_)
                    | selection::Request::OpenCapture { .. }
                    | selection::Request::BuildCapture(_)
                    | selection::Request::RetireCapture(_)
                    | selection::Request::RetireScope(_)
                    | selection::Request::Reclaim
                    | selection::Request::BeginAll { .. }
                    | selection::Request::ContinueAll { .. }
                    | selection::Request::CancelAll { .. }
                    | selection::Request::RetireAll { .. }
                    | selection::Request::AllSummary { .. }
            )
        ) | (
            CollectionClient::Playlists,
            w::Request::PlaylistsSelection(
                playlists::Request::OpenScope { .. }
                    | playlists::Request::OpenDetailScope { .. }
                    | playlists::Request::Click { .. }
                    | playlists::Request::InspectPoint { .. }
                    | playlists::Request::OpenCapture { .. }
                    | playlists::Request::BuildCapture(_)
                    | playlists::Request::RetireCapture(_)
                    | playlists::Request::RetireScope(_)
                    | playlists::Request::Reclaim
                    | playlists::Request::BeginAll { .. }
                    | playlists::Request::ContinueAll { .. }
                    | playlists::Request::CancelAll { .. }
                    | playlists::Request::RetireAll { .. }
                    | playlists::Request::AllSummary { .. }
            )
        ) | (
            CollectionClient::Catalog,
            w::Request::Playlists { .. }
                | w::Request::PlaylistCount
                | w::Request::Summary(_)
                | w::Request::FieldGroups { .. }
                | w::Request::ValueGroup { .. }
                | w::Request::BeginCount(_)
                | w::Request::Scan(_)
        ) | (
            CollectionClient::Actions,
            w::Request::Action(
                actions::Request::Admit { .. }
                    | actions::Request::AdmitOrdered { .. }
                    | actions::Request::AdmitPlaylists { .. }
                    | actions::Request::AdmitGroups { .. }
                    | actions::Request::Continue(_)
                    | actions::Request::Prepared(_)
                    | actions::Request::Outcome(_)
                    | actions::Request::Retire(_)
            )
        ) | (
            CollectionClient::Actions,
            w::Request::Selection(
                selection::Request::OpenCapture { .. } | selection::Request::RetireCapture(_)
            )
        ) | (
            CollectionClient::Actions,
            w::Request::PlaylistsSelection(
                playlists::Request::OpenCapture { .. }
                    | playlists::Request::OpenSingleCapture { .. }
                    | playlists::Request::BuildCapture(_)
                    | playlists::Request::RetireCapture(_)
                    | playlists::Request::BeginDelete(_)
                    | playlists::Request::ContinueDelete(_)
                    | playlists::Request::DeleteOutcome(_)
                    | playlists::Request::CancelDelete(_)
                    | playlists::Request::RetireDelete(_)
                    | playlists::Request::RecoverDelete(_)
                    | playlists::Request::RetireRecoveredDelete(_)
                    | playlists::Request::Reclaim
            )
        ) | (
            CollectionClient::Actions,
            w::Request::Reclaim
                | w::Request::CreatePlaylist(_)
                | w::Request::Rename { .. }
                | w::Request::RemoveOne { .. }
        )
    )
}
#[derive(Clone, Debug)]
pub struct CollectionRow {
    pub stamp: CollectionStamp,
    pub name: Arc<str>,
    pub temporary: bool,
    pub count: Option<u64>,
    pub last_play_sequence: u64,
    pub has_cursor: bool,
}
/// Retain beside every copied catalog/selection projection and its text clones.
#[derive(Clone, Debug)]
pub struct CollectionLease(#[allow(dead_code)] Arc<PageBuilder>);
pub struct DynamicReply(Box<w::Reply>);
impl std::fmt::Debug for DynamicReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicReply")
            .field("request_id", &self.0.request_id())
            .finish_non_exhaustive()
    }
}
impl DynamicReply {
    pub fn result(&self) -> Result<&w::Response, &crate::worker::LibraryError> {
        self.0.result()
    }
    pub fn into_field_page(self) -> Result<Arc<crate::page::FieldPage>, &'static str> {
        (*self.0)
            .into_field_page()
            .map_err(|_| "Unexpected packed field reply")
    }
}
#[derive(Debug)]
pub enum CollectionPayload {
    /// Original unique reply retained until the bounded frontend conversion retires it.
    Dynamic(DynamicReply),
    Selection(selection::Response),
    Rich {
        stamp: selection::ScopeStamp,
        page: Arc<Page>,
        positions: Vec<(u64, bool)>,
        next_start: Option<u64>,
        inspected: usize,
    },
    PlaylistsSelection(playlists::Response),
    Action(actions::Response),
    Catalog {
        revision: u64,
        next_after: Option<PlaylistId>,
        rows: Vec<CollectionRow>,
    },
    Summary(CollectionRow),
    Members {
        stamp: CollectionStamp,
        rows: Vec<CollectionMember>,
        next_after: Option<u64>,
        inspected: usize,
    },
    RichMembers {
        stamp: CollectionStamp,
        page: Arc<Page>,
        positions: Vec<u64>,
        next_after: Option<u64>,
        inspected: usize,
    },
    State(CollectionState),
    Number(u64),
    OptionalNumber(Option<u64>),
    Scan(Option<w::ScanToken>),
    ScanProgress {
        token: w::ScanToken,
        progress: ScanProgress,
    },
    Stamp(CollectionStamp),
    Done,
    Reclaimed(CollectionCleanup),
    StaleReclaimed(StaleCleanup),
    TombstonesReclaimed(TombstoneCleanup),
    Neighbor(NeighborStep),
    Pin(w::PinToken),
    Draft(w::DraftToken),
    Outcome(SnapshotOutcome),
    Cursor(Option<QueueCursor>),
    Selected(Option<QueueId>),
    DeleteRecord(Option<crate::collections::playlists::DeleteReceipt>),
}
#[derive(Debug)]
pub struct CollectionCompletion {
    /// Original worker Reply ID, diagnostic-only; zero means no worker reply.
    #[cfg(feature = "row-input-diagnostics")]
    pub diagnostic_worker_request: u64,
    pub client: CollectionClient,
    pub local_ticket: u64,
    pub result: Result<CollectionPayload, Arc<str>>,
    /// Original typed policy refusal, captured before bounded text projection.
    /// Cleanup/storage failures never acquire this classification.
    pub policy: Option<CollectionError>,
    /// Exact Playlist Reclaim SQL failure with a confirmed rolled-back transaction.
    /// False for other requests, admission refusals and uncertain/terminal failures.
    pub reclaim_rolled_back: bool,
    pub admission: Option<Admission>,
    pub lease: Option<CollectionLease>,
    pub control: bool,
}
pub type CollectionAdmissionError = (CommandAdmission, Box<w::Request>);
/// Issued only by the mailbox's synchronized document gate. Private fields
/// prevent callers from upgrading stale snapshots or inventing a serial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldActionProof {
    serial: u64,
    registry: crate::library_fields::projection::RegistryStamp,
}
#[derive(Default)]
struct FieldDocumentGate {
    serial: u64,
    proof: Option<FieldActionProof>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldIntent {
    Fresh,
    Original,
}
fn field_intent(request: &w::Request) -> FieldIntent {
    let fresh = match request {
        // A catalog cursor carries no registered original-owner token. Every
        // such page is fresh admission, even when after is present. Retained
        // pages remain visible while the document gate is closed.
        w::Request::FieldGroups { .. } | w::Request::ValueGroup { .. } => true,
        w::Request::GroupsSelection(r) => matches!(
            r,
            groups::Request::OpenScope { .. }
                | groups::Request::Click { .. }
                | groups::Request::BeginAll { .. }
                | groups::Request::OpenCapture { .. }
        ),
        w::Request::Selection(r) => matches!(
            r,
            selection::Request::OpenScope { .. }
                | selection::Request::RebindPresentation { .. }
                | selection::Request::Click { .. }
                | selection::Request::BeginAll { .. }
                | selection::Request::OpenCapture { .. }
        ),
        // Admit transfers a registered immutable capture, hence is original
        // progress. It cannot construct or recapture a fresh source.
        _ => false,
    };
    if fresh {
        FieldIntent::Fresh
    } else {
        FieldIntent::Original
    }
}
struct Submission {
    client: CollectionClient,
    local: u64,
    request: w::Request,
}
struct Waiting {
    client: CollectionClient,
    local: u64,
    global: u64,
    projection: Option<PageBuilder>,
    continuation: bool,
    playlist_reclaim: bool,
}

fn reclaim_rolled_back(playlist_reclaim: bool, error: &crate::worker::LibraryError) -> bool {
    // This exact worker branch has one runtime_transaction and no later fallible
    // work. RuntimeCleanup is terminal; it must never acquire this proof.
    playlist_reclaim && matches!(error, crate::worker::LibraryError::Sql(_))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FieldSaveSeal {
    request: u64,
    sequence: u64,
}
impl FieldSaveSeal {
    pub(super) fn matches_request(self, request: u64) -> bool {
        self.request == request
    }
}
pub(super) struct Mailbox {
    inbox: VecDeque<Submission>,
    completed: VecDeque<CollectionCompletion>,
    waiting: Option<Waiting>,
    busy: [bool; CLIENTS],
    last_local: [u64; CLIENTS],
    budget: PageBudget,
    pub(super) artwork: Option<crate::worker::artwork_authority::Client>,
    field_document_gate: FieldDocumentGate,
    pending_field_save: Option<FieldSaveSeal>,
    field_save_sequence: u64,
    draining: bool,
    prefer_frontend: bool,
    allow_queue: bool,
    grant: Option<QueueTicket>,
    acknowledgments: VecDeque<QueueAcknowledgment>,
    last_ack: Option<QueueAcknowledgment>,
    lost_acknowledgments: u64,
    controls: VecDeque<(u64, CollectionControl)>,
    control_busy: bool,
    control_last: u64,
    receipts: Option<receipts::State>,
    continuation_wake: Option<Arc<ContinuationWake>>,
    publication_edge: bool,
    #[cfg(test)]
    switch_inspect_hold: Option<TestSwitchInspect>,
}
impl Default for Mailbox {
    fn default() -> Self {
        Self {
            // These owner queues retain backing after first use. Admission uses
            // logical length, so dormant capacity need not be allocated at startup.
            inbox: VecDeque::new(),
            completed: VecDeque::new(),
            waiting: None,
            busy: [false; CLIENTS],
            last_local: [0; CLIENTS],
            budget: PageBudget::new(),
            artwork: None,
            field_document_gate: FieldDocumentGate::default(),
            pending_field_save: None,
            field_save_sequence: 0,
            draining: false,
            prefer_frontend: false,
            allow_queue: false,
            grant: None,
            acknowledgments: VecDeque::new(),
            last_ack: None,
            lost_acknowledgments: 0,
            controls: VecDeque::with_capacity(1),
            control_busy: false,
            control_last: 0,
            receipts: Some(Default::default()),
            continuation_wake: None,
            publication_edge: false,
            #[cfg(test)]
            switch_inspect_hold: None,
        }
    }
}
impl Mailbox {
    fn reserve_inbox_slot(&mut self) {
        // Fresh admission or the popped request still owns a logical client.
        // Both insertion directions must retain the same bounded backing.
        if self.inbox.len() == self.inbox.capacity() {
            let target = self.inbox.capacity().saturating_mul(2).clamp(1, CLIENTS);
            self.inbox.reserve_exact(target - self.inbox.len());
        }
    }
    fn push_submission(&mut self, submission: Submission) {
        self.reserve_inbox_slot();
        self.inbox.push_back(submission);
    }
    fn restore_submission(&mut self, submission: Submission) {
        self.reserve_inbox_slot();
        self.inbox.push_front(submission);
    }
    /// Caller must retain this mailbox lock through actual fresh inbox/slot
    /// insertion. A separately sampled boolean is not admission authority.
    pub(super) fn field_proof_current(&self, proof: Option<FieldActionProof>) -> bool {
        self.pending_field_save.is_none()
            && proof.is_some()
            && proof == self.field_document_gate.proof
    }
    /// Caller owns slot -> mailbox locks through Save insertion. All fallible
    /// checks precede the original seal/serial/proof mutation.
    pub(super) fn begin_field_save(
        &mut self,
        request: u64,
        proof: Option<FieldActionProof>,
        require_proof: bool,
    ) -> Option<FieldSaveSeal> {
        if request == 0
            || self.draining
            || self.pending_field_save.is_some()
            || (require_proof && !self.field_proof_current(proof))
        {
            return None;
        }
        let sequence = self.field_save_sequence.checked_add(1)?;
        let serial = self.field_document_gate.serial.checked_add(1)?;
        let seal = FieldSaveSeal { request, sequence };
        self.field_save_sequence = sequence;
        self.pending_field_save = Some(seal);
        self.field_document_gate.serial = serial;
        self.field_document_gate.proof = None;
        Some(seal)
    }
    pub(super) fn finish_field_save(&mut self, seal: FieldSaveSeal) -> bool {
        if self.pending_field_save != Some(seal) {
            return false;
        }
        self.pending_field_save = None;
        true
    }
    pub(super) fn field_save_pending(&self) -> bool {
        self.pending_field_save.is_some()
    }
    pub(super) fn unsealed_document_serial(&self) -> Option<u64> {
        self.pending_field_save
            .is_none()
            .then_some(self.field_document_gate.serial)
    }
}
#[derive(Clone, Copy, Debug)]
pub enum CollectionControl {
    ReadDeleteRecord,
    WriteDeleteRecord(crate::collections::playlists::DeleteReceipt),
    ClearDeleteRecord(crate::collections::playlists::DeleteReceipt),
}
#[path = "collection_receipts.rs"]
mod receipts;

fn payload(request: &w::Request) -> bool {
    matches!(
        request,
        w::Request::Queues
            | w::Request::Playlists { .. }
            | w::Request::Summary(_)
            | w::Request::Members { .. }
            | w::Request::RichMembers { .. }
            | w::Request::Cursor(_)
            | w::Request::Selection(
                selection::Request::RichPage { .. }
                    | selection::Request::ScopePage { .. }
                    | selection::Request::CapturePage { .. }
            )
    )
}
fn draining_request(request: &w::Request) -> bool {
    if let w::Request::GroupsSelection(request) = request {
        return request.terminal();
    }
    matches!(
        request,
        w::Request::Action(actions::Request::Outcome(_) | actions::Request::Retire(_),)
            | w::Request::Selection(
                selection::Request::RetireCapture(_)
                    | selection::Request::RetireScope(_)
                    | selection::Request::Reclaim
                    | selection::Request::AllSummary { .. }
                    | selection::Request::CancelAll { .. }
                    | selection::Request::RetireAll { .. },
            )
            | w::Request::PlaylistsSelection(
                playlists::Request::RetireCapture(_)
                    | playlists::Request::RetireScope(_)
                    | playlists::Request::Reclaim
                    | playlists::Request::AllSummary { .. }
                    | playlists::Request::CancelAll { .. }
                    | playlists::Request::RetireAll { .. }
                    | playlists::Request::DeleteOutcome(_)
                    | playlists::Request::CancelDelete(_)
                    | playlists::Request::RetireDelete(_)
                    | playlists::Request::RecoverDelete(_)
                    | playlists::Request::RetireRecoveredDelete(_),
            )
            | w::Request::Outcome(_)
            | w::Request::RecoverOutcome(_)
            | w::Request::RetireDraft(_)
            | w::Request::Release(_)
            | w::Request::Reclaim
    )
}
fn safe_frontend(request: &w::Request) -> bool {
    if matches!(request, w::Request::Delete { stamp, .. } | w::Request::RemoveOne { stamp, .. } if matches!(stamp.id, CollectionId::Queue(_)))
    {
        return false;
    }
    !matches!(
        request,
        w::Request::Queues
            | w::Request::PublishQueue { .. }
            | w::Request::Publish(_)
            | w::Request::Select { .. }
            | w::Request::Checkpoint { .. }
            | w::Request::RecordPlaying(_)
            | w::Request::AppendOne { .. }
            | w::Request::Action(
                actions::Request::PublishQueue { .. } | actions::Request::Publish(_)
            )
    )
}

#[cfg(test)]
struct TestSwitchInspect {
    destination: QueueId,
    original: Option<w::Reply>,
    captured: Option<(u64, u64, u64)>, // request, library revision, operation
    released: bool,
}
#[cfg(test)]
pub(crate) struct CollectionSwitchInspectHold(std::sync::Weak<Shared>);
#[cfg(test)]
impl CollectionSwitchInspectHold {
    pub(crate) fn release(&self) {
        let Some(shared) = self.0.upgrade() else {
            return;
        };
        let changed = {
            let mut mailbox = shared.collections.lock().unwrap();
            if let Some(hold) = mailbox.switch_inspect_hold.as_mut() {
                let changed = !hold.released;
                hold.released = true;
                changed
            } else {
                false
            }
        };
        if changed {
            shared.signal_work();
        }
    }
}
#[cfg(test)]
impl Drop for CollectionSwitchInspectHold {
    fn drop(&mut self) {
        self.release();
    }
}

impl Owner {
    pub(super) fn close_field_document_gate(&self) -> Option<u64> {
        let mut m = self
            .shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        m.field_document_gate.proof = None;
        m.field_document_gate.serial = m.field_document_gate.serial.checked_add(1)?;
        Some(m.field_document_gate.serial)
    }
    pub(super) fn open_field_document_gate(
        &self,
        serial: u64,
        registry: crate::library_fields::projection::RegistryStamp,
    ) -> Option<FieldActionProof> {
        let mut m = self
            .shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if m.field_document_gate.serial != serial
            || m.pending_field_save.is_some()
            || m.draining
            || self.shared.closing.load(Ordering::Acquire)
        {
            return None;
        }
        let proof = FieldActionProof { serial, registry };
        m.field_document_gate.proof = Some(proof);
        Some(proof)
    }
}
impl Application {
    /// Test-only original-reply hold. UI observes scalars, never polls/owns Reply.
    #[cfg(test)]
    pub(crate) fn test_hold_queue_inspect(
        &self,
        destination: QueueId,
    ) -> Result<CollectionSwitchInspectHold, CommandAdmission> {
        let mut mailbox = self
            .shared
            .collections
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if mailbox.switch_inspect_hold.is_some() {
            return Err(CommandAdmission::Busy);
        }
        mailbox.switch_inspect_hold = Some(TestSwitchInspect {
            destination,
            original: None,
            captured: None,
            released: false,
        });
        Ok(CollectionSwitchInspectHold(Arc::downgrade(&self.shared)))
    }
    #[cfg(test)]
    pub(crate) fn test_held_queue_inspect(&self) -> Option<(u64, u64, u64)> {
        self.shared
            .collections
            .try_lock()
            .ok()?
            .switch_inspect_hold
            .as_ref()?
            .captured
    }
    #[cfg(test)]
    pub(crate) fn test_latest_command_id(&self) -> u64 {
        self.shared.next_command.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(crate) fn with_collection_snapshot_held(&self, test: impl FnOnce()) {
        let _snapshot = self.shared.snapshot.lock().unwrap();
        test();
    }
    #[cfg(test)]
    pub(crate) fn with_collection_commands_held(&self, test: impl FnOnce()) {
        let _commands = self.shared.commands.lock().unwrap();
        test();
    }
    /// One original frontend lifetime per Application. The callback queues a UI
    /// event only; it must not consume results or synchronously present.
    pub fn register_collection_continuation(
        &self,
        post: impl Fn(CollectionContinuationDelivery) -> bool + Send + Sync + 'static,
    ) -> Result<CollectionContinuationSubscription, CommandAdmission> {
        let mut mailbox = self
            .shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if mailbox.continuation_wake.is_some() {
            return Err(CommandAdmission::Invalid);
        }
        let wake = Arc::new(ContinuationWake {
            alive: AtomicBool::new(true),
            state: AtomicU8::new(0),
            post: Box::new(post),
        });
        mailbox.continuation_wake = Some(wake.clone());
        Ok(CollectionContinuationSubscription(wake))
    }
    /// Confirmed refusal retains the original moved request for an explicit retry.
    pub fn try_collection_request(
        &self,
        client: CollectionClient,
        local: u64,
        request: w::Request,
    ) -> Result<(), CollectionAdmissionError> {
        self.collection_request_with_proof(client, local, request, None)
    }
    pub fn try_field_collection_request(
        &self,
        client: CollectionClient,
        local: u64,
        request: w::Request,
        proof: FieldActionProof,
    ) -> Result<(), CollectionAdmissionError> {
        self.collection_request_with_proof(client, local, request, Some(proof))
    }
    fn collection_request_with_proof(
        &self,
        client: CollectionClient,
        local: u64,
        request: w::Request,
        proof: Option<FieldActionProof>,
    ) -> Result<(), CollectionAdmissionError> {
        let fail = |error, request| Err((error, Box::new(request)));
        let commands = match self.shared.commands.try_lock() {
            Ok(lock) => lock,
            Err(_) => return fail(CommandAdmission::Busy, request),
        };
        if self.shared.closing.load(Ordering::Acquire) {
            return fail(CommandAdmission::Closed, request);
        }
        let mut mailbox = match self.shared.collections.try_lock() {
            Ok(lock) => lock,
            Err(_) => return fail(CommandAdmission::Busy, request),
        };
        if local == 0 || local <= mailbox.last_local[client as usize] || !safe_frontend(&request) {
            return fail(CommandAdmission::Invalid, request);
        }
        // Same-lock check + insertion is original admission. Dispatch never
        // rechecks a proof that may legitimately have become old meanwhile.
        if field_intent(&request) == FieldIntent::Fresh && !mailbox.field_proof_current(proof) {
            return fail(CommandAdmission::Superseded, request);
        }
        if mailbox.draining && !draining_request(&request) {
            return fail(CommandAdmission::Closed, request);
        }
        if mailbox.busy[client as usize] || mailbox.inbox.len() >= CLIENTS {
            return fail(CommandAdmission::Full, request);
        }
        mailbox.last_local[client as usize] = local;
        mailbox.busy[client as usize] = true;
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::Admission,0,[client as u64,local,nt::request_kind(&request),0]);
        mailbox.push_submission(Submission {
            client,
            local,
            request,
        });
        drop(mailbox);
        self.shared.signal_work_locked(&commands);
        Ok(())
    }
    pub fn take_collection_completion(&self) -> Option<CollectionCompletion> {
        let mut mailbox = self.shared.collections.try_lock().ok()?;
        let completion = mailbox.completed.pop_front()?;
        if completion.local_ticket != 0 {
            if completion.control {
                mailbox.control_busy = false;
            } else {
                mailbox.busy[completion.client as usize] = false;
            }
        }
        drop(mailbox);
        self.shared.signal_work();
        Some(completion)
    }
    pub fn collection_page_budget(&self) -> PageBudget {
        self.shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .budget
            .clone()
    }
    pub fn artwork_authority(&self) -> Option<crate::worker::artwork_authority::Client> {
        self.shared.collections.try_lock().ok()?.artwork.clone()
    }
    pub fn take_prepared_artwork(&self)->Option<crate::metadata::artwork::Core> {
        self.shared.prepared_artwork.lock().unwrap_or_else(|e|e.into_inner()).take()
    }
    pub fn queue_preparation_ready(&self, ticket: QueueTicket) -> bool {
        self.shared
            .collections
            .try_lock()
            .ok()
            .is_some_and(|m| m.grant == Some(ticket))
            && !self.shared.closing.load(Ordering::Acquire)
    }
    pub fn queue_preparation_current(&self, intent: &PreparationIntent) -> bool {
        intent.belongs_to(&self.shared)
            && intent.transport_action() == self.shared.latest_action.load(Ordering::Acquire)
            && !self.shared.closing.load(Ordering::Acquire)
    }
    /// Keep SQL alive: the UI driver must resolve/retire its owned protocol tokens,
    /// drop completions and join artwork before the final request_close call.
    pub fn begin_collection_close(&self) {
        self.shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .draining = true;
        self.shared.signal_work();
    }
    /// Quiescent router AND retired/transferred preparation reservation. The UI
    /// driver still owns the proof that all its scope/deletion tokens retired.
    pub fn collection_close_ready(&self) -> bool {
        let idle = self.shared.collections.try_lock().ok().is_some_and(|m| {
            m.inbox.is_empty()
                && m.waiting.is_none()
                && m.completed.is_empty()
                && m.controls.is_empty()
                && !m.control_busy
        });
        idle && self
            .shared
            .queue_preparation
            .try_lock()
            .ok()
            .is_some_and(|pending| pending.is_none())
    }
    /// A nonzero count is an explicit delivery limit, never success inference.
    pub fn queue_acknowledgments_lost(&self) -> u64 {
        self.shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .lost_acknowledgments
    }
    pub fn take_queue_acknowledgment(&self) -> Option<QueueAcknowledgment> {
        self.shared
            .collections
            .try_lock()
            .ok()?
            .acknowledgments
            .pop_front()
    }
    pub fn try_collection_control(
        &self,
        local: u64,
        control: CollectionControl,
    ) -> Result<(), CommandAdmission> {
        let commands = self
            .shared
            .commands
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        let mut mailbox = self
            .shared
            .collections
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if local == 0 || local <= mailbox.control_last {
            return Err(CommandAdmission::Invalid);
        }
        if mailbox.control_busy {
            return Err(CommandAdmission::Full);
        }
        mailbox.control_busy = true;
        mailbox.control_last = local;
        mailbox.controls.push_back((local, control));
        drop(mailbox);
        self.shared.signal_work_locked(&commands);
        Ok(())
    }
}
impl Owner {
    #[cfg(test)]
    fn test_poll_collection_reply(&mut self) -> Option<w::Reply> {
        {
            let mut mailbox = self.shared.collections.lock().unwrap();
            if let Some(hold) = mailbox.switch_inspect_hold.as_mut()
                && hold.original.is_some()
                && hold.released
            {
                return hold.original.take();
            }
        }
        // The same sole poll site supplies the original reply. Only a queue
        // destination Summary can be held; frontend replies are never diverted.
        let reply = self.library.poll_collection()?;
        let mut mailbox = self.shared.collections.lock().unwrap();
        let frontend = mailbox
            .waiting
            .as_ref()
            .is_some_and(|w| w.global == reply.request_id());
        if !frontend
            && self.view.queues.busy
            && let Some(hold) = mailbox.switch_inspect_hold.as_mut()
            && !hold.released
            && hold.captured.is_none()
            && let Ok(w::Response::Summary(summary)) = reply.result()
            && summary.view().stamp().id == CollectionId::Queue(hold.destination)
        {
            hold.captured = Some((
                reply.request_id(),
                summary.view().stamp().library_revision,
                self.view.queues.operation,
            ));
            hold.original = Some(reply);
            return None;
        }
        Some(reply)
    }
    pub(super) fn collection_queue_dispatch_allowed(&self) -> bool {
        self.shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .allow_queue
    }
    /// One polling site, used by ordinary turns and final queue checkpoint turns.
    pub(super) fn collection_tick(&mut self) -> bool {
        let mut continuation_ready = {
            let mut m = self
                .shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut m.publication_edge)
        };
        #[cfg(test)]
        let reply = self.test_poll_collection_reply();
        #[cfg(not(test))]
        let reply = self.library.poll_collection();
        if let Some(reply) = reply {
            #[cfg(feature = "row-input-diagnostics")]
            nt::record(nt::Kind::Pickup,reply.request_id(),[0;4]);
            let waiting = {
                let mut m = self
                    .shared
                    .collections
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if m.waiting
                    .as_ref()
                    .is_some_and(|w| w.global == reply.request_id())
                {
                    m.waiting.take()
                } else {
                    None
                }
            };
            if let Some(waiting) = waiting {
                let reclaim_rolled_back = reply
                    .result()
                    .err()
                    .is_some_and(|error| reclaim_rolled_back(waiting.playlist_reclaim, error));
                let policy = reply.result().as_ref().err().and_then(|error| match error {
                    crate::worker::LibraryError::Io(error) => error
                        .get_ref()
                        .and_then(|error| error.downcast_ref::<CollectionError>())
                        .copied(),
                    _ => None,
                });
                continuation_ready |= waiting.continuation;
                if let Ok(w::Response::Selection(selection::Response::Fields(page))) =
                    reply.result()
                {
                    self.remember_field_page(page.view());
                }
                #[cfg(feature = "row-input-diagnostics")]
                let diagnostic_worker_request = reply.request_id();
                let dynamic = matches!(
                    reply.result(),
                    Ok(w::Response::Groups(_)
                        | w::Response::GroupsSelection(_)
                        | w::Response::Selection(selection::Response::Fields(_)))
                );
                let (result, lease) = if dynamic {
                    (
                        Ok(CollectionPayload::Dynamic(DynamicReply(Box::new(reply)))),
                        None,
                    )
                } else {
                    let result = match reply.result() {
                        Ok(response) => project(response, waiting.projection),
                        Err(error) => (Err(bounded_error(&error.to_string())), None),
                    };
                    drop(reply);
                    result
                };
                self.shared
                    .collections
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .completed
                    .push_back(CollectionCompletion {
                        #[cfg(feature = "row-input-diagnostics")]
                        diagnostic_worker_request,
                        client: waiting.client,
                        local_ticket: waiting.local,
                        result,
                        policy,
                        reclaim_rolled_back,
                        admission: None,
                        lease,
                        control: false,
                    });
            } else {
                if !self.queue_consume_collection_reply(&reply) {
                    self.queue_unknown_collection_reply();
                }
                drop(reply);
            }
        }
        let slot_available = self.library.collection_slot_available();
        let (frontend, queue_allowed) = {
            let m = self
                .shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let frontend = !m.inbox.is_empty() || !m.controls.is_empty();
            (
                frontend,
                slot_available && m.waiting.is_none() && (!frontend || !m.prefer_frontend),
            )
        };
        {
            self.shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .allow_queue = queue_allowed;
        }
        self.queue_advance();
        {
            let mut m = self
                .shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            m.allow_queue = false;
            let grant = self
                .queue_preparation_ticket()
                .filter(|ticket| self.queue_preparation_ready(*ticket));
            continuation_ready |= m.grant != grant;
            m.grant = grant;
            continuation_ready |= std::mem::take(&mut m.publication_edge);
        }
        if self.queue_collection_waiting() {
            self.shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .prefer_frontend = true;
            return continuation_ready;
        }
        if !frontend {
            return continuation_ready;
        }
        let submission = {
            let mut m = self
                .shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if m.waiting.is_some() {
                return continuation_ready;
            }
            if let Some((local, control)) = m.controls.pop_front() {
                m.prefer_frontend = false;
                let mut receipts = m.receipts.take().expect("original receipt service");
                drop(m);
                let result = receipts
                    .execute(&self.paths, control)
                    .map(CollectionPayload::DeleteRecord)
                    .map_err(|e| bounded_error(&e.to_string()));
                self.shared
                    .collections
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .receipts = Some(receipts);
                self.shared
                    .collections
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .completed
                    .push_back(CollectionCompletion {
                        client: CollectionClient::Actions,
                        local_ticket: local,
                        result,
                        policy: None,
                        reclaim_rolled_back: false,
                        admission: None,
                        lease: None,
                        control: true,
                        #[cfg(feature = "row-input-diagnostics")]
                        diagnostic_worker_request: 0,
                    });
                return true;
            }
            // A dynamic result moved to the frontend does not release the
            // worker slot. Leave the original request queued through its drop.
            if !slot_available {
                return continuation_ready;
            }
            m.inbox.pop_front()
        };
        let Some(submission) = submission else {
            return continuation_ready;
        };
        let projection = if payload(&submission.request) {
            let budget = self
                .shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .budget
                .clone();
            #[cfg(test)]
            tests::before_page_reservation();
            match budget.reserve() {
                Ok(reservation) => Some(reservation),
                Err(_) => {
                    self.shared
                        .collections
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .restore_submission(submission);
                    return continuation_ready;
                }
            }
        } else {
            None
        };
        let global = self.next_request();
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::Dispatch,global,[submission.client as u64,submission.local,nt::request_kind(&submission.request),0]);
        let continuation = continuation(submission.client, &submission.request);
        let playlist_reclaim = matches!(
            &submission.request,
            w::Request::PlaylistsSelection(playlists::Request::Reclaim)
        );
        match self
            .library
            .try_collection(global, submission.request, Default::default())
        {
            Ok(()) => {
                let mut m = self
                    .shared
                    .collections
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                m.waiting = Some(Waiting {
                    client: submission.client,
                    local: submission.local,
                    global,
                    projection,
                    continuation,
                    playlist_reclaim,
                });
                m.prefer_frontend = false;
            }
            Err(error) => {
                self.shared
                    .collections
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .completed
                    .push_back(CollectionCompletion {
                        client: submission.client,
                        local_ticket: submission.local,
                        result: Err(bounded_error(&format!(
                            "Collection request was not admitted: {error:?}"
                        ))),
                        admission: Some(error),
                        policy: None,
                        reclaim_rolled_back: false,
                        lease: None,
                        control: false,
                        #[cfg(feature = "row-input-diagnostics")]
                        diagnostic_worker_request: 0,
                    });
            }
        }
        continuation_ready
    }
    /// Normal Owner::run calls this only on a new eligible completion edge,
    /// after publish has released its snapshot lock. Shutdown drain never does.
    pub(super) fn notify_collection_continuation(&self) {
        if self.shared.closing.load(Ordering::Acquire) {
            return;
        }
        let wake = self
            .shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .continuation_wake
            .clone();
        if let Some(wake) = wake {
            wake.signal();
        }
    }
    pub(super) fn collection_record_ack(&self, ack: Option<QueueAcknowledgment>) {
        if let Some(ack) = ack {
            let mut m = self
                .shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if m.last_ack != Some(ack) {
                if m.acknowledgments.len() == 32 {
                    m.acknowledgments.pop_front();
                    m.lost_acknowledgments = m.lost_acknowledgments.saturating_add(1);
                }
                m.acknowledgments.push_back(ack);
                m.last_ack = Some(ack);
                m.publication_edge = true;
            }
        }
    }
    pub(super) fn collection_shutdown_drain(&mut self) {
        // The normal UI path drains tokens before request_close. This fallback
        // still waits for the original in-flight result before SQL closes.
        self.shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .draining = true;
        {
            let mut m = self
                .shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            while let Some(item) = m.inbox.pop_front() {
                m.completed.push_back(CollectionCompletion {
                    client: item.client,
                    local_ticket: item.local,
                    result: Err("Collection request was not executed before final close.".into()),
                    admission: Some(Admission::Closed),
                    policy: None,
                    reclaim_rolled_back: false,
                    lease: None,
                    control: false,
                    #[cfg(feature = "row-input-diagnostics")]
                    diagnostic_worker_request: 0,
                });
            }
        }
        {
            let mut m = self
                .shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            while let Some((local, _)) = m.controls.pop_front() {
                m.completed.push_back(CollectionCompletion {
                    client: CollectionClient::Actions,
                    local_ticket: local,
                    result: Err("Receipt control was not executed before final close.".into()),
                    admission: Some(Admission::Closed),
                    policy: None,
                    reclaim_rolled_back: false,
                    lease: None,
                    control: true,
                    #[cfg(feature = "row-input-diagnostics")]
                    diagnostic_worker_request: 0,
                });
            }
        }
        loop {
            let waiting = self
                .shared
                .collections
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .waiting
                .is_some();
            if !waiting {
                break;
            }
            self.collection_tick();
            self.refresh_playback_snapshot();
            self.publish();
            thread::sleep(Duration::from_millis(2));
        }
    }
}
fn row(view: w::views::SummaryView<'_>) -> CollectionRow {
    CollectionRow {
        stamp: view.stamp(),
        name: view.name().into(),
        temporary: view.temporary(),
        count: view.count(),
        last_play_sequence: view.last_play_sequence(),
        has_cursor: view.has_cursor(),
    }
}
fn projection_error() -> Arc<str> {
    "Collection projection exceeds its admitted payload.".into()
}
fn charge(
    reservation: &mut Option<PageBuilder>,
    strings: usize,
    rows: usize,
) -> Result<(), Arc<str>> {
    reservation
        .as_mut()
        .ok_or_else(projection_error)?
        .charge_external(strings, rows)
        .map_err(|_| projection_error())
}
fn project(
    response: &w::Response,
    mut reservation: Option<PageBuilder>,
) -> (Result<CollectionPayload, Arc<str>>, Option<CollectionLease>) {
    let result = (|| {
        Ok(match response {
            w::Response::Groups(_) | w::Response::GroupsSelection(_) => {
                unreachable!("dynamic group reply is transferred before scalar projection");
            }
            w::Response::Selection(response) => match response {
                selection::Response::Fields(_) => {
                    unreachable!("dynamic field reply is transferred before scalar projection")
                }
                selection::Response::FieldAnchor(anchor) => {
                    CollectionPayload::Selection(selection::Response::FieldAnchor(*anchor))
                }
                selection::Response::FieldNeighbor(anchor) => {
                    CollectionPayload::Selection(selection::Response::FieldNeighbor(*anchor))
                }
                selection::Response::RichPage(page) => {
                    let rows = page.rows();
                    if rows.len() > 128 {
                        return Err(projection_error());
                    }
                    charge(&mut reservation, 0, 128 * size_of::<(u64, bool)>())?;
                    let mut builder = reservation.take().ok_or_else(projection_error)?;
                    let mut positions = Vec::with_capacity(128);
                    for row in rows {
                        builder
                            .push_projection_with_date(
                                row.track(),
                                row.title(),
                                row.artist(),
                                row.album(),
                                row.date(),
                            )
                            .map_err(|_| projection_error())?;
                        positions.push((row.ordinal(), row.checked()));
                    }
                    CollectionPayload::Rich {
                        stamp: page.stamp(),
                        page: builder.finish_at(
                            PageStamp {
                                query_generation: page.stamp().token.query_epoch(),
                                db_generation: page.stamp().library_revision,
                            },
                            0,
                        ),
                        positions,
                        next_start: page.next_start(),
                        inspected: page.inspected(),
                    }
                }
                selection::Response::Page(page) => {
                    let rows = page.rows();
                    if rows.len() > 128 {
                        return Err(projection_error());
                    }
                    charge(
                        &mut reservation,
                        0,
                        128 * size_of::<crate::collections::selection::SelectionRow>(),
                    )?;
                    CollectionPayload::Selection(selection::Response::Page(
                        crate::collections::selection::SelectionPage::new(
                            rows.map(|r| crate::collections::selection::SelectionRow {
                                track: r.track(),
                                ordinal: r.ordinal(),
                                checked: r.checked(),
                            })
                            .collect(),
                            page.next_after(),
                        ),
                    ))
                }
                selection::Response::Scope {
                    token,
                    library_revision,
                } => CollectionPayload::Selection(selection::Response::Scope {
                    token: *token,
                    library_revision: *library_revision,
                }),
                selection::Response::Progress(p) => {
                    CollectionPayload::Selection(selection::Response::Progress(*p))
                }
                selection::Response::Point(p) => {
                    CollectionPayload::Selection(selection::Response::Point(*p))
                }
                selection::Response::Summary(p) => {
                    CollectionPayload::Selection(selection::Response::Summary(*p))
                }
                selection::Response::Rebound(p) => {
                    CollectionPayload::Selection(selection::Response::Rebound(*p))
                }
                selection::Response::All { stamp, progress } => {
                    CollectionPayload::Selection(selection::Response::All {
                        stamp: *stamp,
                        progress: *progress,
                    })
                }
                selection::Response::RichProgress { stamp, progress } => {
                    CollectionPayload::Selection(selection::Response::RichProgress {
                        stamp: *stamp,
                        progress: *progress,
                    })
                }
                selection::Response::Click { range_pending } => {
                    CollectionPayload::Selection(selection::Response::Click {
                        range_pending: *range_pending,
                    })
                }
                selection::Response::Capture(p) => {
                    CollectionPayload::Selection(selection::Response::Capture(*p))
                }
                selection::Response::Done => {
                    CollectionPayload::Selection(selection::Response::Done)
                }
                selection::Response::Reclaimed(p) => {
                    CollectionPayload::Selection(selection::Response::Reclaimed(*p))
                }
            },
            w::Response::PlaylistsSelection(response) => {
                CollectionPayload::PlaylistsSelection(match response {
                    playlists::Response::Scope(p) => playlists::Response::Scope(*p),
                    playlists::Response::Point(p) => playlists::Response::Point(*p),
                    playlists::Response::All { token, progress } => playlists::Response::All {
                        token: *token,
                        progress: *progress,
                    },
                    playlists::Response::Capture(p) => playlists::Response::Capture(*p),
                    playlists::Response::Progress {
                        inspected,
                        complete,
                        count,
                    } => playlists::Response::Progress {
                        inspected: *inspected,
                        complete: *complete,
                        count: *count,
                    },
                    playlists::Response::Done => playlists::Response::Done,
                    playlists::Response::Reclaimed { removed, pending } => {
                        playlists::Response::Reclaimed {
                            removed: *removed,
                            pending: *pending,
                        }
                    }
                    playlists::Response::Deleting(p) => playlists::Response::Deleting(*p),
                    playlists::Response::Deleted(p) => playlists::Response::Deleted(*p),
                    playlists::Response::Recovered(p) => playlists::Response::Recovered(*p),
                })
            }
            w::Response::Action(response) => CollectionPayload::Action(match response {
                actions::Response::Admitted(p) => actions::Response::Admitted(*p),
                actions::Response::Progress { phase, inspected } => actions::Response::Progress {
                    phase: *phase,
                    inspected: *inspected,
                },
                actions::Response::Prepared(p) => actions::Response::Prepared(*p),
                actions::Response::Published(p) => actions::Response::Published(*p),
                actions::Response::Outcome(p) => actions::Response::Outcome(*p),
            }),
            w::Response::Playlists(page) => {
                let rows = page.rows();
                if rows.len() > 128 || page.rows().any(|r| r.name().len() > 512) {
                    return Err(projection_error());
                }
                let bytes = page.rows().map(|r| r.name().len()).sum();
                charge(&mut reservation, bytes, 128 * size_of::<CollectionRow>())?;
                CollectionPayload::Catalog {
                    revision: page.revision(),
                    next_after: page.next_after(),
                    rows: rows.map(row).collect(),
                }
            }
            w::Response::Summary(summary) => {
                let v = summary.view();
                if v.name().len() > 512 {
                    return Err(projection_error());
                }
                charge(&mut reservation, v.name().len(), size_of::<CollectionRow>())?;
                CollectionPayload::Summary(row(v))
            }
            w::Response::Members(page) => {
                if page.rows().len() > 128 {
                    return Err(projection_error());
                }
                if let Some(rows) = page.rich_rows() {
                    charge(&mut reservation, 0, 128 * size_of::<u64>())?;
                    let mut builder = reservation.take().ok_or_else(projection_error)?;
                    let mut positions = Vec::with_capacity(128);
                    for row in rows {
                        builder
                            .push_projection_with_date(
                                row.track(),
                                row.title(),
                                row.artist(),
                                row.album(),
                                row.date(),
                            )
                            .map_err(|_| projection_error())?;
                        positions.push(row.ordinal());
                    }
                    return Ok(CollectionPayload::RichMembers {
                        stamp: page.stamp(),
                        page: builder.finish_at(
                            PageStamp {
                                query_generation: page.stamp().generation.get() as u64,
                                db_generation: page.stamp().library_revision,
                            },
                            0,
                        ),
                        positions,
                        next_after: page.next_after(),
                        inspected: page.inspected(),
                    });
                }
                charge(&mut reservation, 0, 128 * size_of::<CollectionMember>())?;
                CollectionPayload::Members {
                    stamp: page.stamp(),
                    rows: page
                        .rows()
                        .map(|r| CollectionMember {
                            track: r.track(),
                            ordinal: r.ordinal(),
                        })
                        .collect(),
                    next_after: page.next_after(),
                    inspected: page.inspected(),
                }
            }
            w::Response::State(p) => CollectionPayload::State(*p),
            w::Response::Number(p) => CollectionPayload::Number(*p),
            w::Response::OptionalNumber(p) => CollectionPayload::OptionalNumber(*p),
            w::Response::Scan(p) => CollectionPayload::Scan(*p),
            w::Response::ScanProgress { token, progress } => CollectionPayload::ScanProgress {
                token: *token,
                progress: *progress,
            },
            w::Response::Stamp(p) => CollectionPayload::Stamp(*p),
            w::Response::Done => CollectionPayload::Done,
            w::Response::Reclaimed(p) => CollectionPayload::Reclaimed(*p),
            w::Response::StaleReclaimed(p) => CollectionPayload::StaleReclaimed(*p),
            w::Response::TombstonesReclaimed(p) => CollectionPayload::TombstonesReclaimed(*p),
            w::Response::Neighbor(p) => CollectionPayload::Neighbor(*p),
            w::Response::Pin(p) => CollectionPayload::Pin(*p),
            w::Response::Draft(p) => CollectionPayload::Draft(*p),
            w::Response::Outcome(p) => CollectionPayload::Outcome(*p),
            w::Response::Cursor(p) => {
                if let Some(c) = p {
                    if c.object_key.capacity() > 32768 || c.stream_fingerprint.capacity() > 2048 {
                        return Err(projection_error());
                    }
                    charge(
                        &mut reservation,
                        c.object_key.len() + c.stream_fingerprint.len(),
                        size_of::<QueueCursor>(),
                    )?;
                }
                CollectionPayload::Cursor(p.clone())
            }
            w::Response::Selected(p) => CollectionPayload::Selected(*p),
            w::Response::Queues(_) => {
                return Err("Queue catalog replies belong to the queue policy owner.".into());
            }
        })
    })();
    (result, reservation.map(|r| CollectionLease(Arc::new(r))))
}
#[cfg(test)]
#[path = "../../dev/tests/collection_router.rs"]
mod tests;

#[cfg(test)]
#[path = "../../dev/tests/startup_router_retention.rs"]
mod startup_retention;
